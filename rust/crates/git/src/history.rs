//! Bounded Git reference snapshots and incrementally consumable history pages.

use super::{
    capture_explicit_config, command_value, execute_git_readonly,
    execute_git_readonly_with_environment, git_process, parse_commit, parse_reference,
    readonly_command, validate_root, GitCommandRequest, GitCommandResponse,
    GIT_COMMIT_DATE_ARGUMENT, INTERNAL_REF_PREFIX, REFERENCE_FORMAT,
};
use crate::contracts::{
    GitCommitResponse, GitHistoryCursorCloseResponse, GitHistoryPageResponse, GitHistoryResponse,
    GitReferenceResponse, GitReferencesResponse,
};
pub(crate) use lithe_core_rules::workbench::{DEFAULT_MAX_HISTORY_COMMITS, MAX_LOG_COMMITS};
use lithe_git_host::{OutputShutdown, ProcessTree};
use lithe_protocol::{cancellation, CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{hash_map::RandomState, HashSet};
use std::hash::BuildHasher;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const DEFAULT_HISTORY_LIMIT: usize = 300;
const RECENT_BRANCH_LIMIT: usize = 5;
const RECENT_BRANCH_REFLOG_LIMIT: &str = "100";
const DEFAULT_BRANCH_FALLBACKS: [&str; 2] = ["main", "master"];
const HISTORY_CURSOR_IDLE_TTL: Duration = Duration::from_secs(120);
const HISTORY_CURSOR_REAPER_INTERVAL: Duration = Duration::from_secs(1);
const HISTORY_PAGE_DEADLINE: Duration = Duration::from_secs(30);
const HISTORY_CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const HISTORY_STREAM_POLL_INTERVAL: Duration = Duration::from_millis(10);
const MAX_HISTORY_SESSIONS: usize = 8;
/// Largest page `git.historyLocate` accepts; keeps one locate response bounded.
const MAX_LOCATE_LIMIT: usize = 500;
/// Default number of pages one locate request may read before returning a cursor.
const DEFAULT_LOCATE_MAX_PAGES: usize = 20;
/// Hard budget that bounds a single locate call's subprocess work.
const MAX_LOCATE_PAGES: usize = 100;
/// Full Git object id length compared by `git.historyLocate`.
const LOCATE_TARGET_LENGTH: usize = 40;

static HISTORY_SESSIONS: OnceLock<Mutex<HistorySessionRegistry>> = OnceLock::new();
static HISTORY_REAPER: OnceLock<()> = OnceLock::new();
static NEXT_HISTORY_CURSOR: AtomicU64 = AtomicU64::new(1);
// Tokens belong to the Core process that owned the original cursor.
static HISTORY_RESUME_KEY: OnceLock<RandomState> = OnceLock::new();

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Backward-compatible request for references and the first bounded history page.
pub struct GitHistoryRequest {
    pub(crate) root: String,
    #[serde(default)]
    pub(crate) reference: Option<String>,
    #[serde(default = "default_history_limit")]
    pub(crate) limit: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Request for repository references and identity metadata.
pub struct GitReferencesRequest {
    pub(crate) root: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Request for one bounded page of commit history from an optional reference.
pub struct GitHistoryPageRequest {
    pub(crate) root: String,
    #[serde(default)]
    pub(crate) reference: Option<String>,
    /// Traversal order is fixed for the lifetime of a cursor. Omission keeps
    /// existing clients on topology order; macOS opts into IDEA's date order.
    #[serde(default)]
    pub order: HistoryOrder,
    #[serde(default)]
    pub(crate) cursor: Option<String>,
    /// Deprecated compatibility field; new callers omit it and continue with `cursor`.
    #[serde(default)]
    pub offset: Option<usize>,
    #[serde(default = "default_history_limit")]
    pub(crate) limit: usize,
    /// Most commits the stream reads in all, `1..=MAX_LOG_COMMITS`; omission is
    /// `DEFAULT_MAX_HISTORY_COMMITS`. The first page fixes it for the cursor, and a
    /// continuation omits it or repeats the same value.
    #[serde(default)]
    pub(crate) max_commits: Option<usize>,
    /// Enables issuing resume tokens when opening a new cursor.
    #[serde(default)]
    pub(crate) track_resume: bool,
    /// The token from the last page paired with its cursor.
    #[serde(default)]
    pub(crate) resume_token: Option<String>,
}

/// Git-native ordering policies that both preserve child-before-parent order.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum HistoryOrder {
    /// Group branch histories, preserving the original API behavior.
    #[default]
    Topo,
    /// Order by committer date whenever topology permits, as IDEA Normal does.
    Date,
}

impl HistoryOrder {
    fn argument(self) -> &'static str {
        match self {
            Self::Topo => "--topo-order",
            Self::Date => "--date-order",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Request to release an incremental history cursor that will not be consumed further.
pub struct GitHistoryCursorCloseRequest {
    pub(crate) root: String,
    pub(crate) cursor: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Request to locate one commit while appending bounded pages to a loaded window.
pub struct GitHistoryLocateRequest {
    pub(crate) root: String,
    /// Full reference to traverse; omission means all references, like
    /// `git.historyPage`.
    #[serde(default)]
    pub reference: Option<String>,
    /// Traversal order bound to the cursor; omission keeps topology order.
    #[serde(default)]
    pub order: HistoryOrder,
    /// Complete object id of the commit to find.
    pub target: String,
    /// Continuation cursor the platform currently holds; `None` starts at the
    /// first page of a new stream.
    #[serde(default)]
    pub cursor: Option<String>,
    /// The optional history resume token paired with the cursor.
    #[serde(default)]
    pub resume_token: Option<String>,
    /// Commits read per page; bounded to `1..=500`.
    #[serde(default = "default_history_limit")]
    pub limit: usize,
    /// Page budget for this call; bounded to `1..=100`.
    #[serde(default = "default_locate_max_pages")]
    pub max_pages: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
/// Pages appended by one locate request plus the continuation state the
/// platform must keep to continue the window.
pub struct GitHistoryLocateResponse {
    /// Whether `target` was among the commits read by this call.
    pub found: bool,
    /// Every commit read by this call in reading order, starting after the
    /// request cursor. Whole pages are returned because the continuation cursor
    /// must stay aligned with the commits the platform appends.
    pub commits: Vec<GitCommitResponse>,
    /// Cursor after the last page read; `null` once the history is exhausted.
    pub next_cursor: Option<String>,
    /// Prefix token from the same page as `nextCursor` for a tracked stream.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_token: Option<String>,
    /// The cursor's prefix changed and the platform must reload its history window.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub history_changed: bool,
    /// Whether more commits exist after the returned pages.
    pub has_more: bool,
    /// Number of pages actually read, which may be below `maxPages`.
    pub pages_loaded: usize,
}

fn default_history_limit() -> usize {
    DEFAULT_HISTORY_LIMIT
}

fn default_locate_max_pages() -> usize {
    DEFAULT_LOCATE_MAX_PAGES
}

/// Returns the legacy combined history snapshot while newer clients migrate to pages.
pub fn history(request: GitHistoryRequest) -> Result<GitHistoryResponse, CoreError> {
    let references = references(GitReferencesRequest {
        root: request.root.clone(),
    })?;
    let page = history_page(GitHistoryPageRequest {
        root: request.root.clone(),
        reference: request.reference,
        order: HistoryOrder::default(),
        cursor: None,
        offset: None,
        limit: request.limit,
        max_commits: None,
        track_resume: false,
        resume_token: None,
    })?;
    if let Some(cursor) = page.next_cursor.as_deref() {
        if let Err(error) = close_history_cursor(GitHistoryCursorCloseRequest {
            root: request.root,
            cursor: cursor.to_string(),
        }) {
            // The legacy snapshot is complete; WARN reports cursor cleanup only.
            lithe_diagnostics::core_events::core_failed(
                "vcs.history.cleanup_failed",
                "cursor",
                &error,
            );
        }
    }
    Ok(GitHistoryResponse {
        references: references.references,
        recent_references: references.recent_references,
        commits: page.commits,
        has_more: page.has_more,
        user_name: references.user_name,
        user_email: references.user_email,
    })
}

/// Returns references separately so paging and branch selection do not rescan them.
///
/// Every Git process costs several milliseconds, more on Windows, so one config read
/// and one `for-each-ref` answer the usual case.
pub fn references(request: GitReferencesRequest) -> Result<GitReferencesResponse, CoreError> {
    let root = validate_root(&request.root)?;
    let config = ReferenceConfig::read(&root);
    let listing = list_references(&root, &[], &["refs/heads", "refs/remotes", "refs/tags"])?;
    if listing.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Git references failed")
                .with_details(listing.output),
        );
    }
    let mut references = listing
        .output
        .lines()
        .filter_map(parse_reference)
        .collect::<Vec<_>>();
    if references.iter().any(|reference| {
        reference.kind == "local"
            && reference.upstream_short_name.is_none()
            && config.may_track(&reference.short_name)
    }) {
        resolve_narrow_tracking(&root, &mut references)?;
    }
    let recent_references = recent_local_references(
        &root,
        &references,
        &remote_head(&listing.output),
        RECENT_BRANCH_LIMIT,
    );
    Ok(GitReferencesResponse {
        references,
        recent_references,
        user_name: config.user_name,
        user_email: config.user_email,
    })
}

/// Lists refs in the columns [`parse_reference`] reads.
fn list_references(
    root: &str,
    configuration: &[String],
    namespaces: &[&str],
) -> Result<GitCommandResponse, CoreError> {
    let mut arguments = configuration.to_vec();
    arguments.extend([
        "for-each-ref".to_string(),
        "--sort=refname".to_string(),
        format!("--format={REFERENCE_FORMAT}"),
    ]);
    arguments.extend(namespaces.iter().map(ToString::to_string));
    // `upstream:track` is evaluated independently for each local branch. A fixed
    // locale keeps its machine-parsed ahead/behind labels deterministic.
    execute_git_readonly_with_environment(
        root,
        &arguments,
        None,
        &[("LC_ALL".to_string(), "C".to_string())],
    )
}

/// The settings the reference list needs, from a single config read.
#[derive(Default)]
struct ReferenceConfig {
    user_name: Option<String>,
    user_email: Option<String>,
    /// Branches with a configured `merge`, or `None` when the config could not be read.
    merging: Option<HashSet<String>>,
}

impl ReferenceConfig {
    fn read(root: &str) -> Self {
        let arguments = [
            "config",
            "-z",
            "--get-regexp",
            r"^(user\.(name|email)|branch\..*\.merge)$",
        ]
        .map(String::from);
        // Like the commits and branches these settings describe, ignore GIT_CONFIG.
        match capture_explicit_config(root, &arguments) {
            // Exit 1 means that no key matched.
            Ok(result) if matches!(result.exit_code, 0 | 1) => {
                Self::parse(&String::from_utf8_lossy(&result.stdout))
            }
            _ => Self::default(),
        }
    }

    fn parse(output: &str) -> Self {
        let mut config = Self::default();
        let mut merging = HashSet::new();
        for entry in output.split('\0') {
            // A key without `=` has no value and no line break.
            let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
            // The last value wins, as with `git config --get`.
            let value = || Some(value.trim().to_string()).filter(|value| !value.is_empty());
            match key {
                "user.name" => config.user_name = value(),
                "user.email" => config.user_email = value(),
                _ => {
                    let branch = key
                        .strip_prefix("branch.")
                        .and_then(|key| key.strip_suffix(".merge"));
                    merging.extend(branch.map(str::to_string));
                }
            }
        }
        config.merging = Some(merging);
        config
    }

    /// Git resolves no upstream for a branch without `branch.<name>.merge`.
    fn may_track(&self, branch: &str) -> bool {
        self.merging
            .as_ref()
            .is_none_or(|merging| merging.contains(branch))
    }
}

/// Fills in upstreams that a narrow fetch refspec hides.
///
/// Such a refspec can leave `%(upstream)` empty even when branch.remote/merge and the
/// tracking ref exist. Let Git resolve that configuration with a conventional mapping
/// for this read only.
fn resolve_narrow_tracking(
    root: &str,
    references: &mut [GitReferenceResponse],
) -> Result<(), CoreError> {
    let remotes = readonly_command(GitCommandRequest {
        root: root.to_string(),
        arguments: vec!["remote".to_string()],
        input: None,
    })?;
    if remotes.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Git remotes failed")
                .with_details(remotes.output),
        );
    }
    let mut mappings = Vec::new();
    for remote in remotes.output.lines() {
        // `git remote` can list URL-shaped promisor config names. Check a
        // concrete tracking ref before adding a mapping to the shared read.
        let namespace = format!("refs/remotes/{remote}");
        if super::references::is_invalid_ref_name(&format!("{namespace}/x")) {
            continue;
        }
        mappings.extend([
            "-c".to_string(),
            format!("remote.{remote}.fetch=+refs/heads/*:{namespace}/*"),
        ]);
    }
    if mappings.is_empty() {
        return Ok(());
    }
    let tracking = list_references(root, &mappings, &["refs/heads"])?;
    if tracking.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Git tracking references failed")
                .with_details(tracking.output),
        );
    }
    let mut tracked: std::collections::HashMap<_, _> = tracking
        .output
        .lines()
        .filter_map(parse_reference)
        .map(|reference| (reference.full_name.clone(), reference))
        .collect();
    for reference in references
        .iter_mut()
        .filter(|reference| reference.kind == "local" && reference.upstream_short_name.is_none())
    {
        if let Some(tracking) = tracked.remove(&reference.full_name) {
            *reference = tracking;
        }
    }
    Ok(())
}

/// What a reference listing says about `refs/remotes/origin/HEAD`.
#[derive(Debug, PartialEq, Eq)]
enum RemoteHead {
    /// It points to this branch of the remote.
    Branch(String),
    /// Nothing was ever fetched from `origin`, or its HEAD is not symbolic.
    Absent,
    /// It is not listed: it does not exist, or the branch it points to is gone.
    Unlisted,
}

fn remote_head(listing: &str) -> RemoteHead {
    let mut origin = listing
        .lines()
        .filter(|line| line.starts_with("refs/remotes/origin/"))
        .peekable();
    if origin.peek().is_none() {
        return RemoteHead::Absent;
    }
    let Some(head) = origin.find(|line| line.starts_with("refs/remotes/origin/HEAD\t")) else {
        return RemoteHead::Unlisted;
    };
    let target = head.rsplit('\t').next().unwrap_or_default();
    target
        .strip_prefix("refs/remotes/origin/")
        .map_or(RemoteHead::Absent, |branch| {
            RemoteHead::Branch(branch.to_string())
        })
}

/// Returns the next page from one bounded Git log stream.
pub fn history_page(request: GitHistoryPageRequest) -> Result<GitHistoryPageResponse, CoreError> {
    if request.cursor.is_some() && request.offset.is_some() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git history page cannot combine cursor and offset",
        ));
    }
    if let Some(max_commits) = request.max_commits {
        if !(1..=MAX_LOG_COMMITS).contains(&max_commits) {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Git history maxCommits must be between 1 and 100000",
            ));
        }
        if request.offset.is_some() {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Git history page cannot combine offset and maxCommits",
            ));
        }
    }
    if (request.track_resume || request.resume_token.is_some()) && request.offset.is_some() {
        return Err(invalid_history_resume());
    }
    if request.resume_token.is_some() && request.cursor.as_deref().is_none_or(str::is_empty) {
        return Err(invalid_history_resume());
    }
    if let Some(offset) = request.offset {
        return offset_history_page(
            request.root,
            request.reference,
            request.order,
            offset,
            request.limit,
        );
    }
    let root = validate_root(&request.root)?;
    validate_reference(request.reference.as_deref())?;
    let token = request
        .resume_token
        .as_deref()
        .map(|token| HistoryResumeToken::parse(token, &request, &root))
        .transpose()?;
    cleanup_expired_history_sessions();

    let deadline = Instant::now() + HISTORY_PAGE_DEADLINE;
    let live = request
        .cursor
        .as_deref()
        .map(take_history_session)
        .transpose()?
        .flatten();
    let (mut session, lease) = if let Some((session, lease)) = live {
        if session.root != root
            || session.host_key != lithe_workspace::identity_key(std::path::Path::new(&root))
            || session.reference != request.reference
            || session.order != request.order
            || request
                .max_commits
                .is_some_and(|max_commits| max_commits != session.max_commits)
        {
            let cursor = session.cursor.clone();
            lease.store(session)?;
            return Err(invalid_history_cursor(&cursor));
        }
        if (request.track_resume && session.prefix.is_none())
            || token.is_some_and(|token| !session.matches_resume(token))
        {
            lease.store(session)?;
            return Err(invalid_history_resume());
        }
        (session, lease)
    } else {
        let max_commits = match (request.cursor.as_deref(), token) {
            (_, Some(token)) => token.max_commits,
            (Some(cursor), None) => return Err(invalid_history_cursor(cursor)),
            (None, None) => request.max_commits.unwrap_or(DEFAULT_MAX_HISTORY_COMMITS),
        };
        cancellation::check()?;
        // Git cannot walk an unborn HEAD. A fresh reader sees empty history;
        // a recovering reader must replace the prefix it already loaded.
        if request.reference.as_deref() == Some("HEAD") {
            let head_probe = readonly_command(GitCommandRequest {
                root: root.clone(),
                arguments: vec![
                    "rev-parse".to_string(),
                    "--verify".to_string(),
                    "HEAD^{commit}".to_string(),
                ],
                input: None,
            })?;
            if head_probe.exit_code != 0 && super::commit_state::is_unborn(&root)? {
                cancellation::check()?;
                return Ok(empty_history_page(token.is_some()));
            }
        }
        if let Some(reference) = request.reference.as_deref() {
            if token.is_some()
                && reference.starts_with("refs/")
                && !super::references::is_invalid_ref_name(reference)
                && history_reference_missing(&root, reference, deadline)?
            {
                cancellation::check()?;
                return Ok(empty_history_page(true));
            }
        }
        let lease = reserve_history_session_slot(request.cursor.as_deref())?;
        let mut session = HistorySession::start(
            root,
            request.reference,
            request.order,
            max_commits,
            request.track_resume || token.is_some(),
        )?;
        if let Some(token) = token {
            let matches = session.replay_prefix(token, deadline)?;
            session.check_page(deadline)?;
            if !matches {
                session.close_reason = "history_changed";
                return Ok(empty_history_page(true));
            }
        }
        (session, lease)
    };

    let limit = request.limit.clamp(
        1,
        session.max_commits.saturating_sub(session.emitted).max(1),
    );
    let page = session.read_page(limit, deadline);
    match page {
        Ok((commits, has_more, limit_reached)) => {
            session.check_page(deadline)?;
            let next_cursor = has_more.then(|| session.cursor.clone());
            let resume_token = has_more.then(|| session.resume_token()).flatten();
            if has_more {
                session.last_access = Instant::now();
                lease.store(session)?;
            } else {
                session.close_reason = "limit_reached";
                drop(session);
            }
            Ok(GitHistoryPageResponse {
                commits,
                next_cursor,
                resume_token,
                history_changed: false,
                next_offset: None,
                has_more,
                limit_reached,
            })
        }
        Err(error) => {
            drop(session);
            Err(error)
        }
    }
}

fn empty_history_page(history_changed: bool) -> GitHistoryPageResponse {
    GitHistoryPageResponse {
        commits: Vec::new(),
        next_cursor: None,
        resume_token: None,
        history_changed,
        next_offset: None,
        has_more: false,
        limit_reached: false,
    }
}

/// Only a confirmed missing qualified reference can replace the history read
/// with a reload. A broken reference or Git transport error must still fail.
fn history_reference_missing(
    root: &str,
    reference: &str,
    deadline: Instant,
) -> Result<bool, CoreError> {
    history_reference_missing_with(reference, |args| {
        cancellation::check()?;
        if Instant::now() >= deadline {
            return Err(CoreError::new(
                ErrorCode::TimedOut,
                "Git history reference lookup timed out",
            ));
        }
        execute_git_readonly(
            root,
            &args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>(),
            None,
        )
    })
}

fn history_reference_missing_with(
    reference: &str,
    inspect: impl Fn(&[&str]) -> Result<super::GitCommandResponse, CoreError>,
) -> Result<bool, CoreError> {
    let exact = inspect(&["show-ref", "--exists", reference])?;
    match exact.exit_code {
        0 => return Ok(false),
        2 => return Ok(true),
        1 | 129 => {}
        _ => return Err(history_failure(exact.stderr.as_bytes())),
    }
    let quiet_revision =
        |name| inspect(&["rev-parse", "--verify", "--quiet", "--end-of-options", name]);
    // The older quiet probe reports absence with no diagnostics. Its exit 1
    // can also carry diagnostics for broken refs, which must not request a reload.
    let probe = quiet_revision(reference)?;
    let absent = match probe.exit_code {
        0 => false,
        1 if probe.stderr.is_empty() => true,
        _ => return Err(history_failure(probe.stderr.as_bytes())),
    };
    if absent {
        // A loose ancestor ref makes the files backend report a lookup error
        // for a missing descendant. Older Git's quiet probe also reports that
        // descendant as absent, even when the ancestor itself is broken.
        let mut descendant = reference;
        while let Some((ancestor, _)) = descendant.rsplit_once('/') {
            if !ancestor.starts_with("refs/") {
                break;
            }
            descendant = ancestor;
            let candidate = quiet_revision(ancestor)?;
            match candidate.exit_code {
                0 if candidate.stderr.is_empty() => {}
                1 if candidate.stderr.is_empty() => continue,
                _ => return Err(history_failure(candidate.stderr.as_bytes())),
            }
            // The exact verification checks that the ref's object exists.
            // rev-parse can also resolve other refs by abbreviation.
            let verified = inspect(&["show-ref", "--verify", "--quiet", ancestor])?;
            match verified.exit_code {
                0 => return Ok(true),
                1 if verified.stderr.is_empty() => continue,
                _ => return Err(history_failure(verified.stderr.as_bytes())),
            }
        }
    }
    if exact.exit_code == 129 {
        // Older supported Git releases do not implement --exists.
        return Ok(absent);
    }
    Err(history_failure(exact.stderr.as_bytes()))
}

/// Finds one commit inside a loaded history window without leaking cursors.
///
/// The platform owns the visible window and passes the continuation cursor it
/// holds. Core reads whole pages until the target appears, the budget is used
/// up, or the history ends, and returns the continuation state in the same
/// response. Intermediate streams reuse the single cursor of the page session,
/// so a caller only ever receives the cursor it can continue with; a failed
/// page releases the session instead of leaving it for the idle reaper.
pub fn history_locate(
    request: GitHistoryLocateRequest,
) -> Result<GitHistoryLocateResponse, CoreError> {
    if !(1..=MAX_LOCATE_LIMIT).contains(&request.limit) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git history locate limit must be between 1 and 500",
        ));
    }
    if !(1..=MAX_LOCATE_PAGES).contains(&request.max_pages) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git history locate page budget must be between 1 and 100",
        ));
    }
    let target = validate_locate_target(&request.target)?;
    let mut cursor = request.cursor.clone();
    let mut resume_token = request.resume_token;
    let mut commits = Vec::new();
    let mut pages_loaded = 0;
    loop {
        let page = match history_page(GitHistoryPageRequest {
            root: request.root.clone(),
            reference: request.reference.clone(),
            order: request.order,
            cursor: cursor.clone(),
            offset: None,
            limit: request.limit,
            max_commits: None,
            track_resume: false,
            resume_token: resume_token.take(),
        }) {
            Ok(page) => page,
            Err(error) => {
                // An invalid first request leaves its caller's cursor usable.
                // Locate owns any continuation returned by a page it already read.
                if pages_loaded > 0 {
                    release_locate_cursor(&request.root, cursor.take());
                }
                return Err(error);
            }
        };
        if page.history_changed {
            return Ok(GitHistoryLocateResponse {
                found: false,
                commits: Vec::new(),
                next_cursor: None,
                resume_token: None,
                history_changed: true,
                has_more: false,
                pages_loaded: 0,
            });
        }
        pages_loaded += 1;
        let found = page
            .commits
            .iter()
            .any(|commit| commit.hash.eq_ignore_ascii_case(&target));
        cursor = page.next_cursor;
        resume_token = page.resume_token;
        // Whole pages are appended so the returned commits and the continuation
        // cursor stay aligned; truncating at the hit would skip the commits
        // after it forever.
        commits.extend(page.commits);
        if !page.has_more {
            // Defensive: a continuation without more commits is a spent stream.
            release_locate_cursor(&request.root, cursor.take());
            resume_token = None;
        }
        if found || cursor.is_none() || pages_loaded >= request.max_pages {
            let has_more = cursor.is_some();
            return Ok(GitHistoryLocateResponse {
                found,
                commits,
                next_cursor: cursor,
                resume_token,
                history_changed: false,
                has_more,
                pages_loaded,
            });
        }
    }
}

/// Requires the complete object id so a short or symbolic value cannot match a
/// different commit than the caller selected, and folds the hex case because
/// Git reports lowercase ids while hosts may forward the selected text verbatim.
fn validate_locate_target(target: &str) -> Result<String, CoreError> {
    if target.len() != LOCATE_TARGET_LENGTH || !target.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git history locate target must be a complete 40-character commit hash",
        ));
    }
    Ok(target.to_ascii_lowercase())
}

/// Releases a locate continuation the caller will never receive.
fn release_locate_cursor(root: &str, cursor: Option<String>) {
    let Some(cursor) = cursor else {
        return;
    };
    if let Err(error) = close_history_cursor(GitHistoryCursorCloseRequest {
        root: root.to_string(),
        cursor,
    }) {
        // The failed page already ended its stream; report cleanup only.
        lithe_diagnostics::core_events::core_failed("vcs.history.cleanup_failed", "cursor", &error);
    }
}

/// Preserves the original offset contract for callers that have not migrated to cursors.
fn offset_history_page(
    root: String,
    reference: Option<String>,
    order: HistoryOrder,
    offset: usize,
    requested_limit: usize,
) -> Result<GitHistoryPageResponse, CoreError> {
    if offset >= DEFAULT_MAX_HISTORY_COMMITS {
        return Ok(GitHistoryPageResponse {
            commits: Vec::new(),
            next_cursor: None,
            resume_token: None,
            history_changed: false,
            next_offset: None,
            has_more: false,
            limit_reached: false,
        });
    }
    validate_reference(reference.as_deref())?;
    let root = validate_root(&root)?;
    if reference.as_deref() == Some("HEAD") {
        let head_probe = readonly_command(GitCommandRequest {
            root: root.clone(),
            arguments: vec![
                "rev-parse".to_string(),
                "--verify".to_string(),
                "HEAD^{commit}".to_string(),
            ],
            input: None,
        })?;
        if head_probe.exit_code != 0 && super::commit_state::is_unborn(&root)? {
            return Ok(GitHistoryPageResponse {
                commits: Vec::new(),
                next_cursor: None,
                resume_token: None,
                history_changed: false,
                next_offset: None,
                has_more: false,
                limit_reached: false,
            });
        }
    }
    let limit = requested_limit.clamp(1, DEFAULT_MAX_HISTORY_COMMITS - offset);
    let mut arguments = vec!["log".to_string()];
    if let Some(reference) = reference {
        arguments.push(reference);
    } else {
        arguments.extend([
            format!("--exclude={INTERNAL_REF_PREFIX}*"),
            "--all".to_string(),
        ]);
    }
    arguments.extend([
        order.argument().to_string(),
        "--decorate=short".to_string(),
        format!("--decorate-refs-exclude={INTERNAL_REF_PREFIX}*"),
        "--skip".to_string(),
        offset.to_string(),
        "-n".to_string(),
        limit.saturating_add(1).to_string(),
        GIT_COMMIT_DATE_ARGUMENT.to_string(),
        "--pretty=format:%H%x1f%h%x1f%P%x1f%an%x1f%ae%x1f%ad%x1f%s%x1f%D".to_string(),
    ]);
    let output = readonly_command(GitCommandRequest {
        root,
        arguments,
        input: None,
    })?;
    if output.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Git history failed")
                .with_details(output.output),
        );
    }
    let mut commits = output
        .output
        .lines()
        .filter_map(parse_commit)
        .collect::<Vec<_>>();
    let has_more =
        commits.len() > limit && offset.saturating_add(limit) < DEFAULT_MAX_HISTORY_COMMITS;
    commits.truncate(limit);
    let next_offset = has_more.then_some(offset.saturating_add(commits.len()));
    Ok(GitHistoryPageResponse {
        commits,
        next_cursor: None,
        resume_token: None,
        history_changed: false,
        next_offset,
        has_more,
        limit_reached: false,
    })
}

/// Releases a cursor early so its Git child process and reader threads can terminate.
pub fn close_history_cursor(
    request: GitHistoryCursorCloseRequest,
) -> Result<GitHistoryCursorCloseResponse, CoreError> {
    let root = validate_root(&request.root)?;
    cleanup_expired_history_sessions();
    let session = {
        let mut registry = history_sessions()
            .lock()
            .map_err(history_session_lock_error)?;
        if registry
            .sessions
            .get(&request.cursor)
            .is_some_and(|session| {
                session.root != root
                    || session.host_key
                        != lithe_workspace::identity_key(std::path::Path::new(&root))
            })
        {
            return Err(invalid_history_cursor(&request.cursor));
        }
        registry.sessions.remove(&request.cursor)
    };
    let closed = session.is_some();
    if let Some(mut session) = session {
        session.close_reason = "explicit_close";
    }
    Ok(GitHistoryCursorCloseResponse { closed })
}

enum HistoryStreamMessage {
    Line(String),
    ReadFailed(String),
    End,
}

struct HistorySession {
    cursor: String,
    root: String,
    host_key: std::path::PathBuf,
    remote: Option<super::remote_history::RemoteHistory>,
    reference: Option<String>,
    /// Prevents a continuation from silently switching traversal policies.
    order: HistoryOrder,
    local: Option<HistoryProcess>,
    /// Why the owner is releasing an unfinished stream, independent of the exit code.
    close_reason: &'static str,
    /// Simulates a failed wait without spawning or reaping an OS process.
    #[cfg(test)]
    wait_error: Option<std::io::Error>,
    receiver: Option<Receiver<HistoryStreamMessage>>,
    stdout_reader: Option<JoinHandle<()>>,
    stderr_reader: Option<JoinHandle<Vec<u8>>>,
    pending: Option<GitCommitResponse>,
    emitted: usize,
    /// Digest of only the commits sent to an opted-in reader, in traversal order.
    prefix: Option<Sha256>,
    /// Most commits the stream reads, fixed by its first page.
    max_commits: usize,
    last_access: Instant,
    finished: bool,
    /// Records the one `git log` process this cursor owns when it ends.
    trace: Option<super::command_trace::Trace>,
}

#[derive(Default)]
struct HistorySessionRegistry {
    sessions: std::collections::HashMap<String, HistorySession>,
    /// Sessions that are starting or temporarily checked out for a page read.
    in_flight: usize,
    /// An active tracked cursor is unavailable for replay until its request finishes.
    reading: HashSet<String>,
}

/// Accounts for a live session while it is outside the registry map.
struct HistorySessionLease {
    active: bool,
    cursor: Option<String>,
}

impl HistorySessionLease {
    fn new(cursor: Option<String>) -> Self {
        Self {
            active: true,
            cursor,
        }
    }

    fn release(&self, registry: &mut HistorySessionRegistry) {
        registry.in_flight = registry.in_flight.saturating_sub(1);
        if let Some(cursor) = &self.cursor {
            registry.reading.remove(cursor);
        }
    }

    fn store(mut self, session: HistorySession) -> Result<(), CoreError> {
        let mut registry = history_sessions()
            .lock()
            .map_err(history_session_lock_error)?;
        self.release(&mut registry);
        registry.sessions.insert(session.cursor.clone(), session);
        self.active = false;
        Ok(())
    }
}

impl Drop for HistorySessionLease {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if let Ok(mut registry) = history_sessions().lock() {
            self.release(&mut registry);
        }
    }
}

#[derive(Clone, Copy, Hash)]
struct HistoryResumeToken {
    emitted: usize,
    max_commits: usize,
    fingerprint: [u8; 32],
}

impl HistoryResumeToken {
    fn parse(value: &str, request: &GitHistoryPageRequest, root: &str) -> Result<Self, CoreError> {
        if value.len() > 100 {
            return Err(invalid_history_resume());
        }
        let parts = value.split(':').collect::<Vec<_>>();
        let ["1", emitted, max_commits, hash, tag] = parts.as_slice() else {
            return Err(invalid_history_resume());
        };
        let emitted: usize = emitted.parse().map_err(|_| invalid_history_resume())?;
        let max_commits: usize = max_commits.parse().map_err(|_| invalid_history_resume())?;
        if !(1..max_commits).contains(&emitted)
            || max_commits > MAX_LOG_COMMITS
            || request
                .max_commits
                .is_some_and(|limit| limit != max_commits)
            || hash.len() != 64
            || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            || tag.len() != 16
        {
            return Err(invalid_history_resume());
        }
        let mut fingerprint = [0; 32];
        for (offset, byte) in fingerprint.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hash[offset * 2..offset * 2 + 2], 16)
                .map_err(|_| invalid_history_resume())?;
        }
        let token = Self {
            emitted,
            max_commits,
            fingerprint,
        };
        let tag = u64::from_str_radix(tag, 16).map_err(|_| invalid_history_resume())?;
        if tag
            != token.tag(
                root,
                request.reference.as_deref(),
                request.order,
                request
                    .cursor
                    .as_deref()
                    .ok_or_else(invalid_history_resume)?,
            )
        {
            return Err(invalid_history_resume());
        }
        Ok(token)
    }

    /// A process-local keyed tag binds the prefix, cursor, repository and transport scope
    /// so an arbitrary missing cursor or a different host cannot start a recovery walk.
    fn tag(self, root: &str, reference: Option<&str>, order: HistoryOrder, cursor: &str) -> u64 {
        let host = lithe_workspace::current();
        HISTORY_RESUME_KEY.get_or_init(RandomState::new).hash_one((
            self,
            root,
            host.as_ref().map(lithe_workspace::Host::session_id),
            reference,
            order,
            cursor,
        ))
    }
}

fn invalid_history_resume() -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        "Invalid Git history resume token",
    )
}

/// Length framing preserves commit boundaries and exact decoration text in the fingerprint.
fn hash_history_commit(prefix: &mut Sha256, commit: &GitCommitResponse) {
    for field in [commit.hash.as_bytes(), commit.decorations.as_bytes()] {
        prefix.update((field.len() as u64).to_be_bytes());
        prefix.update(field);
    }
    // A shallow boundary can change Git's reported parents for the same object.
    prefix.update((commit.parent_hashes.len() as u64).to_be_bytes());
    for parent in &commit.parent_hashes {
        prefix.update((parent.len() as u64).to_be_bytes());
        prefix.update(parent.as_bytes());
    }
}

impl HistorySession {
    /// Starts `git log` for at most `max_commits` commits, plus one that only tells whether the
    /// history goes on past them.
    fn start(
        root: String,
        reference: Option<String>,
        order: HistoryOrder,
        max_commits: usize,
        track_resume: bool,
    ) -> Result<Self, CoreError> {
        cancellation::check()?;
        let mut arguments = vec!["log".to_string()];
        if let Some(reference) = reference.as_deref() {
            arguments.push(reference.to_string());
        } else {
            arguments.extend([
                format!("--exclude={INTERNAL_REF_PREFIX}*"),
                "--all".to_string(),
            ]);
        }
        arguments.extend([
            order.argument().to_string(),
            "--decorate=short".to_string(),
            format!("--decorate-refs-exclude={INTERNAL_REF_PREFIX}*"),
            "-n".to_string(),
            (max_commits + 1).to_string(),
            GIT_COMMIT_DATE_ARGUMENT.to_string(),
            "--pretty=format:%H%x1f%h%x1f%P%x1f%an%x1f%ae%x1f%ad%x1f%s%x1f%D".to_string(),
        ]);
        // Refused before the trace, as no Git starts in safe mode.
        super::execution_policy::require_project_code()?;
        let trace = super::command_trace::Trace::begin(&root, &arguments, false);
        let remote = match super::remote_history::RemoteHistory::start(&root, &arguments) {
            Ok(remote) => remote,
            Err(error) => {
                trace.finish(Some(&error));
                return Err(error);
            }
        };
        if let Some(remote) = remote {
            return Ok(Self {
                cursor: format!(
                    "git-history-cursor-{}",
                    NEXT_HISTORY_CURSOR.fetch_add(1, Ordering::Relaxed)
                ),
                host_key: lithe_workspace::identity_key(std::path::Path::new(&root)),
                root,
                reference,
                order,
                remote: Some(remote),
                local: None,
                close_reason: "read_aborted",
                #[cfg(test)]
                wait_error: None,
                receiver: None,
                stdout_reader: None,
                stderr_reader: None,
                pending: None,
                emitted: 0,
                prefix: track_resume.then(Sha256::new),
                max_commits,
                last_access: Instant::now(),
                finished: false,
                trace: Some(trace),
            });
        }
        let (local, stdout, mut stderr) = match spawn_history_process(&root, &arguments) {
            Ok(process) => process,
            Err(error) => {
                trace.finish(Some(&error));
                return Err(error);
            }
        };
        // A single-slot channel propagates backpressure to Git instead of buffering the
        // entire repository history between page requests.
        let (sender, receiver) = mpsc::sync_channel(1);
        let stdout_reader = thread::spawn(move || read_history_stream(stdout, sender));
        let stderr_reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Err(error) = stderr.read_to_end(&mut bytes) {
                // One reader completion, not per chunk: WARN explains partial diagnostics.
                lithe_diagnostics::core_events::recovery_failed(
                    "vcs.history.read_failed",
                    "stderr",
                    &format!("{:?}", error.kind()),
                    "io",
                );
            }
            bytes
        });
        let cursor = format!(
            "git-history-cursor-{}",
            NEXT_HISTORY_CURSOR.fetch_add(1, Ordering::Relaxed)
        );
        Ok(Self {
            cursor,
            host_key: std::path::PathBuf::from(&root),
            remote: None,
            root,
            reference,
            order,
            local: Some(local),
            close_reason: "read_aborted",
            #[cfg(test)]
            wait_error: None,
            receiver: Some(receiver),
            stdout_reader: Some(stdout_reader),
            stderr_reader: Some(stderr_reader),
            pending: None,
            emitted: 0,
            prefix: track_resume.then(Sha256::new),
            max_commits,
            last_access: Instant::now(),
            finished: false,
            trace: Some(trace),
        })
    }

    /// Reads the next page of at most `limit` commits and returns it, whether more follow, and
    /// whether the stream stopped at `max_commits` while the history goes on.
    fn read_page(
        &mut self,
        limit: usize,
        deadline: Instant,
    ) -> Result<(Vec<GitCommitResponse>, bool, bool), CoreError> {
        let mut commits = Vec::with_capacity(limit);
        if let Some(commit) = self.pending.take() {
            commits.push(commit);
        }
        while commits.len() < limit && self.emitted + commits.len() < self.max_commits {
            let Some(commit) = self.next_commit(deadline)? else {
                break;
            };
            commits.push(commit);
        }
        self.emitted += commits.len();
        if let Some(prefix) = &mut self.prefix {
            for commit in &commits {
                hash_history_commit(prefix, commit);
            }
        }
        if self.finished {
            return Ok((commits, false, false));
        }
        if self.emitted >= self.max_commits {
            // Git was asked for one commit past the bound; it only tells that the history
            // goes on, and is never returned.
            let beyond = self.next_commit(deadline)?.is_some();
            return Ok((commits, false, beyond));
        }
        self.pending = self.next_commit(deadline)?;
        Ok((commits, self.pending.is_some(), false))
    }

    /// Replays the previous window under the same deadline as its requested next page.
    /// Only the running digest survives each iteration.
    fn replay_prefix(
        &mut self,
        token: HistoryResumeToken,
        deadline: Instant,
    ) -> Result<bool, CoreError> {
        let mut prefix = Sha256::new();
        for _ in 0..token.emitted {
            let Some(commit) = self.next_commit(deadline)? else {
                return Ok(false);
            };
            hash_history_commit(&mut prefix, &commit);
        }
        self.prefix = Some(prefix);
        self.emitted = token.emitted;
        Ok(self.matches_resume(token))
    }

    fn matches_resume(&self, token: HistoryResumeToken) -> bool {
        self.emitted == token.emitted
            && self.max_commits == token.max_commits
            && self.prefix.as_ref().is_some_and(|prefix| {
                <[u8; 32]>::from(prefix.clone().finalize()) == token.fingerprint
            })
    }

    fn resume_token(&self) -> Option<String> {
        let hash = self.prefix.as_ref()?.clone().finalize();
        let token = HistoryResumeToken {
            emitted: self.emitted,
            max_commits: self.max_commits,
            fingerprint: hash.into(),
        };
        let tag = token.tag(
            &self.root,
            self.reference.as_deref(),
            self.order,
            &self.cursor,
        );
        Some(format!(
            "1:{}:{}:{hash:x}:{tag:016x}",
            token.emitted, token.max_commits
        ))
    }

    fn next_commit(&mut self, deadline: Instant) -> Result<Option<GitCommitResponse>, CoreError> {
        if let Some(remote) = &mut self.remote {
            while let Some(line) = remote.next_line(deadline)? {
                if let Some(commit) = parse_commit(&line) {
                    return Ok(Some(commit));
                }
            }
            self.finish_process(Some(deadline))?;
            return Ok(None);
        }
        loop {
            self.check_page(deadline)?;
            let message = self
                .receiver
                .as_ref()
                .ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::ProcessFailed,
                        "Git history stream was unavailable",
                    )
                })?
                .recv_timeout(
                    HISTORY_STREAM_POLL_INTERVAL
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
            match message {
                Ok(HistoryStreamMessage::Line(line)) => {
                    if let Some(commit) = parse_commit(&line) {
                        return Ok(Some(commit));
                    }
                }
                Ok(HistoryStreamMessage::ReadFailed(details)) => {
                    return Err(CoreError::new(
                        ErrorCode::ProcessFailed,
                        "Could not read Git history",
                    )
                    .with_details(details));
                }
                Ok(HistoryStreamMessage::End) | Err(RecvTimeoutError::Disconnected) => {
                    self.finish_process(Some(deadline))?;
                    return Ok(None);
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Capture the first error here. A second check after a request deadline
    /// reports cancellation because the first check set the cancellation flag.
    fn check_page(&mut self, deadline: Instant) -> Result<(), CoreError> {
        if let Err(error) = cancellation::check() {
            self.close_reason = match error.code {
                ErrorCode::TimedOut => "request_timeout",
                _ => "request_cancelled",
            };
            return Err(error);
        }
        if Instant::now() >= deadline {
            self.close_reason = "page_timeout";
            return Err(CoreError::new(
                ErrorCode::TimedOut,
                "Git history page timed out",
            ));
        }
        Ok(())
    }

    /// EOF only ends stdout. The child may still run, or a descendant may
    /// hold stderr. Keep the caller's cancellation scope on this thread.
    fn wait_for_exit(&mut self, deadline: Instant) -> Result<(), CoreError> {
        let mut pause = exit_backoff(deadline);
        loop {
            self.check_page(deadline)?;
            let Some(local) = &mut self.local else {
                return Ok(());
            };
            if let Some(status) = local.child.try_wait().map_err(history_wait_error)? {
                // A known Git failure wins over any later cancellation. The
                // cleanup path still drains the queued diagnostic bytes.
                if !status.success() || self.readers_finished() {
                    return Ok(());
                }
            }
            pause();
        }
    }

    fn readers_finished(&self) -> bool {
        self.stdout_reader
            .as_ref()
            .is_none_or(JoinHandle::is_finished)
            && self
                .stderr_reader
                .as_ref()
                .is_none_or(JoinHandle::is_finished)
    }

    fn finish_process(&mut self, deadline: Option<Instant>) -> Result<(), CoreError> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        let trace = self.trace.take();
        if let Some(remote) = self.remote.take() {
            if let Some(mut trace) = trace {
                let error = match remote.exit() {
                    Some((code, stderr)) => {
                        trace.observe(code, stderr);
                        (code != Some(0)).then(|| history_failure(stderr))
                    }
                    None => Some(closed_cursor()),
                };
                trace.finish(error.as_ref());
            }
            return Ok(());
        }

        let first_error = deadline.and_then(|end| self.wait_for_exit(end).err());
        let cleanup_end = Instant::now() + HISTORY_CLEANUP_TIMEOUT;
        // Observe a natural exit before disconnecting the reader. Closing the
        // pipe first may itself cause Git to exit with a write error.
        let (stopping, wait_result) = if let Some(mut local) = self.local.take() {
            let observed = local.child.try_wait();
            self.receiver.take();
            (
                !matches!(observed, Ok(Some(_))),
                Some(local.reap(observed, cleanup_end)),
            )
        } else {
            (false, None)
        };
        #[cfg(test)]
        let wait_result = wait_result.or_else(|| self.wait_error.take().map(Err));
        let Some(wait_result) = wait_result else {
            return Ok(());
        };
        let mut pause = exit_backoff(cleanup_end);
        while !self.readers_finished() && Instant::now() < cleanup_end {
            pause();
        }
        if let Some(reader) = self.stdout_reader.take() {
            join_reader(reader, "stdout-reader");
        }
        let stderr = self
            .stderr_reader
            .take()
            .and_then(|reader| join_reader(reader, "stderr-reader"))
            .unwrap_or_default();
        let status = match wait_result {
            Ok(status) => status,
            Err(error) => {
                let error = history_wait_error(error);
                if let Some(trace) = trace {
                    trace.finish(Some(&error));
                }
                if let Some(first) = first_error {
                    lithe_diagnostics::core_events::core_failed(
                        "vcs.history.cleanup_failed",
                        "wait",
                        &error,
                    );
                    return Err(first);
                }
                return Err(error);
            }
        };
        // A failed exit observed after cancellation must not turn an aborted
        // read into a second, contradictory Git failure.
        let interrupted = matches!(
            self.close_reason,
            "page_timeout" | "request_timeout" | "request_cancelled"
        );
        let error = if stopping || (interrupted && !status.success()) {
            Some(closed_cursor())
        } else if status.success() {
            None
        } else {
            Some(history_failure(&stderr))
        };
        if let Some(mut trace) = trace {
            trace.observe(status.code(), &stderr);
            let closing = stopping || interrupted || (deadline.is_none() && status.success());
            trace.finish_with_close_reason(error.as_ref(), closing.then_some(self.close_reason));
        }
        // Drop owns no page to fail. The trace still carries an observed
        // natural failure when a cursor is abandoned after Git has exited.
        first_error
            .or(error.filter(|_| deadline.is_some()))
            .map_or(Ok(()), Err)
    }
}

impl Drop for HistorySession {
    fn drop(&mut self) {
        if let Err(error) = self.finish_process(None) {
            // This owner stops the cursor without failing the completed page.
            lithe_diagnostics::core_events::core_failed(
                "vcs.history.cleanup_failed",
                "wait",
                &error,
            );
        }
    }
}

fn read_history_stream(stdout: impl Read, sender: SyncSender<HistoryStreamMessage>) {
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => {
                // log-exempt: User cancellation: the cursor owner dropped its receiver when closing the stream.
                let _ = sender.send(HistoryStreamMessage::End);
                break;
            }
            Ok(_) => {
                let normalized = line.trim_end_matches(['\r', '\n']).to_string();
                // log-exempt: User cancellation: closing the cursor drops the only receiver.
                if sender.send(HistoryStreamMessage::Line(normalized)).is_err() {
                    break;
                }
            }
            Err(error) => {
                // log-exempt: User cancellation: the cursor owner dropped its receiver when closing the stream.
                let _ = sender.send(HistoryStreamMessage::ReadFailed(error.to_string()));
                break;
            }
        }
    }
}

/// The error a nonzero `git log` exit returns, local or remote.
pub(super) fn history_failure(stderr: &[u8]) -> CoreError {
    CoreError::new(ErrorCode::ProcessFailed, "Git history failed")
        .with_details(String::from_utf8_lossy(stderr).trim().to_string())
}

/// A cursor closed before Git exited stopped the process on purpose.
fn closed_cursor() -> CoreError {
    CoreError::new(ErrorCode::Cancelled, "Git history cursor closed")
}

/// Git and its readers usually finish just after EOF or a stop signal. Only
/// a slow exit should pay the full cancellation polling interval.
fn exit_backoff(deadline: Instant) -> impl FnMut() {
    let mut delay = Duration::from_micros(100);
    move || {
        thread::sleep(delay.min(deadline.saturating_duration_since(Instant::now())));
        delay = (delay * 2).min(HISTORY_STREAM_POLL_INTERVAL);
    }
}

/// Own both readers' shutdown signal and the entire tree, including writers
/// that outlive the Git process.
struct HistoryProcess {
    child: Child,
    tree: ProcessTree,
    output: OutputShutdown,
}

impl HistoryProcess {
    fn reap(
        &mut self,
        observed: std::io::Result<Option<ExitStatus>>,
        end: Instant,
    ) -> std::io::Result<ExitStatus> {
        if !matches!(observed, Ok(Some(_))) {
            cleanup_result("kill", self.tree.kill());
        }
        cleanup_result("pipes", self.output.close());
        // The process may already have exited while the pipes were closing.
        let mut status = match observed {
            Ok(None) => self.child.try_wait(),
            other => other,
        };
        let mut pause = exit_backoff(end);
        while matches!(status, Ok(None)) {
            if Instant::now() >= end {
                status = Err(std::io::ErrorKind::TimedOut.into());
                break;
            }
            pause();
            status = self.child.try_wait();
        }
        // Reap the root first: on Unix even a zombie counts as a live member.
        cleanup_result(
            "tree",
            self.tree
                .terminate(end.saturating_duration_since(Instant::now())),
        );
        status.map(|exit| exit.expect("the root was reaped"))
    }
}

fn cleanup_result(stage: &str, result: std::io::Result<()>) {
    if let Err(error) = result {
        lithe_diagnostics::core_events::recovery_failed(
            "vcs.history.cleanup_failed",
            stage,
            &format!("{:?}", error.kind()),
            "io",
        );
    }
}

fn join_reader<T>(reader: JoinHandle<T>, stage: &str) -> Option<T> {
    let reason = if reader.is_finished() {
        match reader.join() {
            Ok(value) => return Some(value),
            Err(_) => "reader_panicked",
        }
    } else {
        "reader_timeout"
    };
    lithe_diagnostics::core_events::recovery_failed(
        "vcs.history.cleanup_failed",
        stage,
        reason,
        "thread",
    );
    None
}

fn history_wait_error(error: std::io::Error) -> CoreError {
    CoreError::new(
        ErrorCode::ProcessFailed,
        "Could not read Git history status",
    )
    .with_details(error.to_string())
}

/// Starts the local read-only walk with interruptible output pipes.
fn spawn_history_process(
    root: &str,
    arguments: &[String],
) -> Result<(HistoryProcess, impl Read + Send, impl Read + Send), CoreError> {
    let failed = |error: std::io::Error| {
        CoreError::new(ErrorCode::ProcessStartFailed, "Could not start Git history")
            .with_details(error.to_string())
    };
    let output = OutputShutdown::new().map_err(failed)?;
    let (stdout, out) = output.pipe().map_err(failed)?;
    let (stderr, err) = output.pipe().map_err(failed)?;
    let mut command = git_process()?;
    command
        .args(arguments)
        .current_dir(root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    ProcessTree::prepare(&mut command);
    let mut child = command.spawn().map_err(failed)?;
    let tree = ProcessTree::adopt(&mut child).map_err(failed)?;
    Ok((
        HistoryProcess {
            child,
            tree,
            output,
        },
        stdout,
        stderr,
    ))
}

fn validate_reference(reference: Option<&str>) -> Result<(), CoreError> {
    if reference.is_some_and(|value| value.starts_with('-') || value.contains('\0')) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git reference",
        ));
    }
    Ok(())
}

fn history_sessions() -> &'static Mutex<HistorySessionRegistry> {
    let registry = HISTORY_SESSIONS.get_or_init(|| Mutex::new(HistorySessionRegistry::default()));
    HISTORY_REAPER.get_or_init(|| {
        thread::Builder::new()
            .name("lithe-git-history-reaper".to_string())
            .spawn(|| loop {
                thread::sleep(HISTORY_CURSOR_REAPER_INTERVAL);
                cleanup_expired_history_sessions();
            })
            .expect("Git history reaper should start");
    });
    registry
}

fn history_session_lock_error<T>(error: std::sync::PoisonError<T>) -> CoreError {
    CoreError::new(
        ErrorCode::ProcessFailed,
        "Git history cursor state was unavailable",
    )
    .with_details(error.to_string())
}

fn take_history_session(
    cursor: &str,
) -> Result<Option<(HistorySession, HistorySessionLease)>, CoreError> {
    let mut registry = history_sessions()
        .lock()
        .map_err(history_session_lock_error)?;
    if registry.reading.contains(cursor) {
        return Err(invalid_history_cursor(cursor));
    }
    let Some(session) = registry.sessions.remove(cursor) else {
        return Ok(None);
    };
    registry.in_flight += 1;
    let reading = session.prefix.is_some().then(|| cursor.to_owned());
    if let Some(cursor) = &reading {
        registry.reading.insert(cursor.clone());
    }
    Ok(Some((session, HistorySessionLease::new(reading))))
}

fn cleanup_expired_history_sessions() {
    let expired = history_sessions().lock().ok().map(|mut registry| {
        take_expired_history_sessions(&mut registry, Instant::now(), HISTORY_CURSOR_IDLE_TTL)
    });
    // Release the registry lock before waiting for Git processes to exit.
    drop(expired);
}

fn take_expired_history_sessions(
    registry: &mut HistorySessionRegistry,
    now: Instant,
    ttl: Duration,
) -> Vec<HistorySession> {
    let cursors = registry
        .sessions
        .iter()
        .filter(|(_, session)| now.saturating_duration_since(session.last_access) >= ttl)
        .map(|(cursor, _)| cursor.clone())
        .collect::<Vec<_>>();
    cursors
        .into_iter()
        .filter_map(|cursor| registry.sessions.remove(&cursor))
        .map(|mut session| {
            session.close_reason = "idle_expired";
            session
        })
        .collect()
}

fn reserve_history_session_slot(reopening: Option<&str>) -> Result<HistorySessionLease, CoreError> {
    let evicted = {
        let mut registry = history_sessions()
            .lock()
            .map_err(history_session_lock_error)?;
        if let Some(cursor) = reopening {
            if registry.reading.contains(cursor) {
                return Err(invalid_history_cursor(cursor));
            }
        }
        let evicted = reserve_history_session_slot_from(&mut registry)?;
        if let Some(cursor) = reopening {
            registry.reading.insert(cursor.to_owned());
        }
        evicted
    };
    let lease = HistorySessionLease::new(reopening.map(str::to_owned));
    drop(evicted);
    Ok(lease)
}

fn reserve_history_session_slot_from(
    registry: &mut HistorySessionRegistry,
) -> Result<Vec<HistorySession>, CoreError> {
    let mut evicted = Vec::new();
    while registry.sessions.len() + registry.in_flight >= MAX_HISTORY_SESSIONS {
        let Some(cursor) = registry
            .sessions
            .iter()
            .min_by_key(|(_, session)| session.last_access)
            .map(|(cursor, _)| cursor.clone())
        else {
            return Err(CoreError::new(
                ErrorCode::ProcessFailed,
                "Too many Git history sessions are active",
            ));
        };
        if let Some(mut session) = registry.sessions.remove(&cursor) {
            session.close_reason = "evicted";
            evicted.push(session);
        }
    }
    registry.in_flight += 1;
    Ok(evicted)
}

fn invalid_history_cursor(cursor: &str) -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, "Invalid Git history cursor")
        .with_details(cursor.to_string())
}

/// Builds a bounded MRU list from Git's own checkout history.
fn recent_local_references(
    root: &str,
    references: &[GitReferenceResponse],
    remote_head: &RemoteHead,
    limit: usize,
) -> Vec<GitReferenceResponse> {
    let local_references = references
        .iter()
        .filter(|reference| reference.kind == "local")
        .collect::<Vec<_>>();
    let mut recent = Vec::with_capacity(limit.min(local_references.len()));

    if let Some(current) = local_references
        .iter()
        .find(|reference| reference.is_current)
    {
        append_recent_reference(&mut recent, &local_references, &current.short_name, limit);
    }

    if let Some(reflog) = command_value(
        root,
        &[
            "reflog",
            "show",
            "-n",
            RECENT_BRANCH_REFLOG_LIMIT,
            "--format=%gs",
            "HEAD",
        ],
    ) {
        for line in reflog.lines() {
            let Some(checkout) = line.strip_prefix("checkout: moving from ") else {
                continue;
            };
            let Some((source, destination)) = checkout.split_once(" to ") else {
                continue;
            };
            append_recent_reference(&mut recent, &local_references, destination, limit);
            append_recent_reference(&mut recent, &local_references, source, limit);
            if recent.len() >= limit {
                break;
            }
        }
    }

    if recent.len() < limit {
        let default_branch = match remote_head {
            RemoteHead::Branch(branch) => Some(branch.clone()),
            RemoteHead::Absent => None,
            RemoteHead::Unlisted => command_value(
                root,
                &[
                    "symbolic-ref",
                    "--quiet",
                    "--short",
                    "refs/remotes/origin/HEAD",
                ],
            )
            .map(|head| match head.split_once('/') {
                Some((_, branch)) => branch.to_string(),
                None => head,
            }),
        };
        if let Some(branch) = default_branch {
            append_recent_reference(&mut recent, &local_references, &branch, limit);
        }
    }
    for branch in DEFAULT_BRANCH_FALLBACKS {
        append_recent_reference(&mut recent, &local_references, branch, limit);
    }

    for reference in &local_references {
        append_recent_reference(&mut recent, &local_references, &reference.short_name, limit);
        if recent.len() >= limit {
            break;
        }
    }

    recent.into_iter().cloned().collect()
}

fn append_recent_reference<'a>(
    recent: &mut Vec<&'a GitReferenceResponse>,
    references: &[&'a GitReferenceResponse],
    raw_name: &str,
    limit: usize,
) {
    if recent.len() >= limit {
        return;
    }
    let name = raw_name.trim().trim_start_matches("refs/heads/");
    let Some(reference) = references
        .iter()
        .find(|reference| reference.short_name == name)
    else {
        return;
    };
    if !recent
        .iter()
        .any(|existing| existing.full_name == reference.full_name)
    {
        recent.push(*reference);
    }
}

/// Reads one optional repository configuration value without failing the snapshot.
#[cfg(test)]
mod tests {
    use super::{
        reserve_history_session_slot_from, take_expired_history_sessions, HistorySession,
        HistorySessionRegistry, MAX_HISTORY_SESSIONS,
    };
    use lithe_protocol::ErrorCode;
    use std::time::{Duration, Instant};

    #[test]
    fn date_order_pages_interleave_branches_and_preserve_cursor_policy() {
        use serde_json::{json, Value};

        struct Repository {
            root: String,
            cursors: Vec<String>,
        }
        impl Drop for Repository {
            fn drop(&mut self) {
                for cursor in &self.cursors {
                    let _ = super::close_history_cursor(super::GitHistoryCursorCloseRequest {
                        root: self.root.clone(),
                        cursor: cursor.clone(),
                    });
                }
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }
        let path = std::env::temp_dir().join(format!(
            "lithe-history-order-{}-{}",
            std::process::id(),
            super::NEXT_HISTORY_CURSOR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let root = path.to_string_lossy().into_owned();
        let mut repository = Repository {
            root: root.clone(),
            cursors: Vec::new(),
        };
        std::fs::create_dir_all(&root).expect("create isolated repository");
        // Plumbing commands have no hooks, signing, or child helpers. Use the
        // production cancellation watchdog with a local deadline for each one.
        let git = |arguments: &[&str], environment: &[(String, String)]| {
            let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(3_000));
            let response = crate::execute_git_with_environment(
                &root,
                &arguments.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                None,
                true,
                environment,
            )
            .expect("bounded Git fixture command");
            assert_eq!(response.exit_code, 0, "{}", response.output);
            response.output.trim().to_string()
        };
        git(&["init", "-q"], &[]);
        let tree = git(&["write-tree"], &[]);
        let commit = |name: &str, minute: u32, parents: &[&str]| {
            let mut arguments = vec!["commit-tree", &tree, "-m", name];
            for parent in parents {
                arguments.extend(["-p", parent]);
            }
            git(
                &arguments,
                &[
                    ("GIT_AUTHOR_NAME".into(), "Graph fixture".into()),
                    ("GIT_AUTHOR_EMAIL".into(), "fixture@example.invalid".into()),
                    ("GIT_COMMITTER_NAME".into(), "Graph fixture".into()),
                    (
                        "GIT_COMMITTER_EMAIL".into(),
                        "fixture@example.invalid".into(),
                    ),
                    // Deliberately reversed author dates must not drive traversal.
                    (
                        "GIT_AUTHOR_DATE".into(),
                        format!("{} +0000", 1_700_010_000 - minute * 60),
                    ),
                    (
                        "GIT_COMMITTER_DATE".into(),
                        format!("{} +0000", 1_700_000_000 + minute * 60),
                    ),
                ],
            )
        };
        // A clock-skewed root is newer than its descendants, but must stay last.
        let base = commit("base", 70, &[]);
        let a1 = commit("a1", 20, &[&base]);
        let b1 = commit("b1", 30, &[&base]);
        let a2 = commit("a2", 40, &[&a1]);
        let b2 = commit("b2", 50, &[&b1]);
        let merge = commit("merge", 60, &[&a2, &b2]);
        git(&["update-ref", "HEAD", &merge], &[]);

        let page = |mut payload: Value| -> Value {
            payload["root"] = json!(root);
            let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(3_000));
            crate::test_envelope(crate::test_request(payload).and_then(super::history_page))
        };
        let subjects = |response: &Value| -> Vec<String> {
            assert_eq!(response["ok"], true, "{response}");
            response["data"]["commits"]
                .as_array()
                .expect("commits")
                .iter()
                .map(|commit| commit["subject"].as_str().expect("subject").to_string())
                .collect()
        };
        let request: Value = serde_json::from_str(include_str!(
            "../../../fixtures/git/history-page-date-request-v1.json"
        ))
        .expect("portable date-order request");
        let first = page(request.clone());
        // Register cleanup before assertions so failures cannot leak a stream.
        let cursor = first["data"]["nextCursor"]
            .as_str()
            .expect("cursor")
            .to_string();
        repository.cursors.push(cursor.clone());
        assert_eq!(subjects(&first), ["merge", "b2"]);
        let wrong_order = page(json!({"reference": "HEAD", "cursor": cursor, "limit": 2}));
        assert_eq!(wrong_order["ok"], false);
        assert_eq!(wrong_order["error"]["code"], "invalid_request");
        let second =
            page(json!({"reference": "HEAD", "order": "date", "cursor": cursor, "limit": 2}));
        assert_eq!(subjects(&second), ["a2", "b1"]);
        let third =
            page(json!({"reference": "HEAD", "order": "date", "cursor": cursor, "limit": 2}));
        assert_eq!(subjects(&third), ["a1", "base"]);
        assert_eq!(third["data"]["hasMore"], false);
        assert_eq!(third["data"]["nextCursor"], Value::Null);

        let offset = page(json!({"reference": "HEAD", "order": "date", "offset": 2, "limit": 2}));
        assert_eq!(subjects(&offset), ["a2", "b1"]);
        assert_eq!(offset["data"]["nextOffset"], 4);
        assert_eq!(
            subjects(&page(json!({"reference": "HEAD", "limit": 20}))),
            ["merge", "b2", "b1", "a2", "a1", "base"]
        );
        assert_eq!(
            subjects(&page(json!({"order": "date", "limit": 20}))),
            ["merge", "b2", "a2", "b1", "a1", "base"]
        );
        assert_eq!(
            page(json!({"order": "authorDate", "limit": 20}))["ok"],
            false
        );

        // The first page fixes how many commits the stream reads; the last page says the
        // history goes on past them, and a continuation cannot change the bound.
        let bounded =
            page(json!({"reference": "HEAD", "order": "date", "maxCommits": 3, "limit": 2}));
        let bounded_cursor = bounded["data"]["nextCursor"]
            .as_str()
            .expect("bounded cursor")
            .to_string();
        repository.cursors.push(bounded_cursor.clone());
        assert_eq!(subjects(&bounded), ["merge", "b2"]);
        assert_eq!(bounded["data"]["limitReached"], Value::Null);
        let rebound = page(json!({
            "reference": "HEAD", "order": "date", "cursor": bounded_cursor, "maxCommits": 4, "limit": 2
        }));
        assert_eq!(rebound["error"]["code"], "invalid_request", "{rebound}");
        let last = page(json!({
            "reference": "HEAD", "order": "date", "cursor": bounded_cursor, "maxCommits": 3, "limit": 2
        }));
        assert_eq!(subjects(&last), ["a2"]);
        assert_eq!(last["data"]["hasMore"], false);
        assert_eq!(last["data"]["nextCursor"], Value::Null);
        assert_eq!(last["data"]["limitReached"], true);
        let whole =
            page(json!({"reference": "HEAD", "order": "date", "maxCommits": 6, "limit": 20}));
        assert_eq!(subjects(&whole).len(), 6);
        assert_eq!(whole["data"]["hasMore"], false);
        assert_eq!(whole["data"]["limitReached"], Value::Null);
        for invalid in [
            json!({"maxCommits": 0}),
            json!({"maxCommits": super::MAX_LOG_COMMITS + 1}),
            json!({"maxCommits": 3, "offset": 0}),
        ] {
            assert_eq!(page(invalid)["error"]["code"], "invalid_request");
        }

        // Deepening the same prefix changes Git's reported parents of b2.
        let shallow = std::path::Path::new(&root).join(".git/shallow");
        std::fs::write(&shallow, format!("{b2}\n")).expect("set shallow boundary");
        let tracked = page(json!({
            "reference": "HEAD", "order": "date", "limit": 2, "trackResume": true
        }));
        let cursor = tracked["data"]["nextCursor"]
            .as_str()
            .expect("shallow cursor");
        repository.cursors.push(cursor.to_string());
        let token = tracked["data"]["resumeToken"]
            .as_str()
            .expect("shallow token");
        assert_eq!(subjects(&tracked), ["merge", "b2"]);
        assert_eq!(tracked["data"]["commits"][1]["parentHashes"], json!([]));
        assert!(
            super::close_history_cursor(super::GitHistoryCursorCloseRequest {
                root: root.clone(),
                cursor: cursor.to_string(),
            })
            .unwrap()
            .closed
        );
        std::fs::remove_file(shallow).expect("deepen the history fixture");
        let deepened = page(json!({"reference": "HEAD", "order": "date", "limit": 2}));
        if let Some(cursor) = deepened["data"]["nextCursor"].as_str() {
            repository.cursors.push(cursor.to_string());
        }
        assert_eq!(subjects(&deepened), ["merge", "b2"]);
        assert_eq!(deepened["data"]["commits"][1]["parentHashes"], json!([b1]));
        assert_eq!(
            deepened["data"]["commits"][1]["hash"],
            tracked["data"]["commits"][1]["hash"]
        );
        let changed = page(json!({
            "reference": "HEAD", "order": "date", "cursor": cursor, "resumeToken": token,
            "limit": 2
        }));
        assert_eq!(changed["data"]["historyChanged"], true, "{changed}");
        assert_eq!(changed["data"]["commits"], json!([]));
    }

    #[test]
    fn reference_config_keeps_the_last_identity_and_the_branches_that_merge() {
        let config = super::ReferenceConfig::parse(
            "user.name\nGlobal\0user.email\na@example.invalid\0user.name\n Local \0\
             branch.feat/Login.merge\nrefs/heads/login\0branch.bare.merge\0",
        );
        assert_eq!(config.user_name.as_deref(), Some("Local"));
        assert_eq!(config.user_email.as_deref(), Some("a@example.invalid"));
        assert!(config.may_track("feat/Login"));
        assert!(config.may_track("bare"));
        assert!(!config.may_track("main"));
        // An unreadable config must not hide a tracking branch.
        assert!(super::ReferenceConfig::default().may_track("main"));
        // An empty value unsets the identity, as with `git config --get`.
        let config = super::ReferenceConfig::parse("user.name\nGlobal\0user.name\0");
        assert_eq!(config.user_name, None);
    }

    #[test]
    fn remote_head_comes_from_the_reference_listing() {
        use super::{remote_head, RemoteHead};
        let line = |name: &str, target: &str| format!("{name}\t \t\t\tcommit\t\t{target}\n");
        let main = line("refs/remotes/origin/main", "");
        let head = line("refs/remotes/origin/HEAD", "refs/remotes/origin/team/main");
        assert_eq!(
            remote_head(&format!("{head}{main}")),
            RemoteHead::Branch("team/main".into())
        );
        // Git leaves a HEAD out of the listing when the branch it points to is gone.
        assert_eq!(remote_head(&main), RemoteHead::Unlisted);
        assert_eq!(
            remote_head(&line(
                "refs/remotes/upstream/HEAD",
                "refs/remotes/upstream/main"
            )),
            RemoteHead::Absent
        );
        // The alias is not offered as a branch of its own.
        assert!(super::parse_reference(head.trim_end_matches('\n')).is_none());
        assert!(super::parse_reference(main.trim_end_matches('\n')).is_some());
    }

    #[test]
    fn references_skip_url_promisor_but_recover_narrow_tracking() {
        struct Repository(std::path::PathBuf);
        impl Drop for Repository {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let path = std::env::temp_dir().join(format!("lithe-git-refs-{}", rand::random::<u64>()));
        std::fs::create_dir(&path).expect("create repository fixture");
        let repo = Repository(path);
        let root = repo.0.to_string_lossy().into_owned();
        let git = |args: &[&str]| {
            let _deadline = super::cancellation::Scope::begin(None, Some(3_000));
            let result = crate::execute_git_with_environment(
                &root,
                &args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>(),
                None,
                true,
                &[],
            )
            .expect("bounded Git fixture command");
            assert_eq!(result.exit_code, 0, "{args:?}: {}", result.output);
            result.output
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "Lithe Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["commit", "--allow-empty", "--no-gpg-sign", "-qm", "first"]);
        git(&["branch", "untracked"]);
        git(&["remote", "add", "-t", "other", "team/origin", "."]);
        git(&["update-ref", "refs/remotes/team/origin/main", "HEAD"]);
        git(&["config", "branch.main.remote", "team/origin"]);
        git(&["config", "branch.main.merge", "refs/heads/main"]);
        git(&[
            "config",
            "remote.https://example.invalid/repo.git.promisor",
            "true",
        ]);
        assert!(git(&["remote"])
            .lines()
            .any(|name| name == "https://example.invalid/repo.git"));
        assert!(
            git(&["for-each-ref", "--format=%(upstream)", "refs/heads/main"])
                .trim()
                .is_empty()
        );

        let _deadline = super::cancellation::Scope::begin(None, Some(3_000));
        let response = super::references(super::GitReferencesRequest { root }).expect("read refs");
        let upstream = |name: &str| {
            response
                .references
                .iter()
                .find(|reference| reference.full_name == name)
                .expect("local branch")
                .upstream_short_name
                .as_deref()
        };
        assert_eq!(upstream("refs/heads/untracked"), None);
        assert_eq!(upstream("refs/heads/main"), Some("team/origin/main"));
    }

    #[test]
    fn history_fingerprint_changes_when_only_parents_change() {
        use sha2::{Digest, Sha256};

        let record = ["commit", "short", "", "author", "email", "", "subject", ""].join("\u{1f}");
        let mut commit = super::parse_commit(&record).unwrap();
        let fingerprint = |commit: &super::GitCommitResponse| {
            let mut hash = Sha256::new();
            super::hash_history_commit(&mut hash, commit);
            hash.finalize()
        };
        let shallow = fingerprint(&commit);
        commit.parent_hashes.push("parent".into());
        assert_ne!(shallow, fingerprint(&commit));
    }

    #[test]
    fn expired_history_replays_the_exact_prefix_and_keeps_the_original_cap() {
        use super::{cancellation, GitHistoryPageResponse};
        use serde_json::{json, Value};

        struct Repo {
            root: String,
            cursors: std::cell::RefCell<Vec<String>>,
        }
        impl Repo {
            fn page(&self, mut payload: Value) -> GitHistoryPageResponse {
                payload["root"] = json!(self.root);
                let _deadline = cancellation::Scope::begin(None, Some(3_000));
                let page = super::history_page(crate::test_request(payload).unwrap())
                    .expect("history page");
                if let Some(cursor) = page.next_cursor.as_ref() {
                    self.cursors.borrow_mut().push(cursor.clone());
                }
                page
            }

            fn close(&self, cursor: &str) -> bool {
                super::close_history_cursor(super::GitHistoryCursorCloseRequest {
                    root: self.root.clone(),
                    cursor: cursor.to_owned(),
                })
                .expect("close history cursor")
                .closed
            }
        }
        impl Drop for Repo {
            fn drop(&mut self) {
                for cursor in self.cursors.get_mut() {
                    let _ = super::close_history_cursor(super::GitHistoryCursorCloseRequest {
                        root: self.root.clone(),
                        cursor: cursor.clone(),
                    });
                }
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }
        let root = std::env::temp_dir().join(format!(
            "lithe-history-resume-{}-{}",
            std::process::id(),
            super::NEXT_HISTORY_CURSOR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let repo = Repo {
            root: root.to_string_lossy().into_owned(),
            cursors: std::cell::RefCell::new(Vec::new()),
        };
        std::fs::create_dir_all(&root).expect("create repository fixture");
        let git = |args: &[&str]| {
            let _deadline = cancellation::Scope::begin(None, Some(3_000));
            let result = crate::execute_git_with_environment(
                &repo.root,
                &args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>(),
                None,
                true,
                &[],
            )
            .expect("bounded Git fixture command");
            assert_eq!(result.exit_code, 0, "{args:?}: {}", result.output);
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "Lithe Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        for name in ["first", "second", "third", "fourth"] {
            git(&["commit", "--allow-empty", "--no-gpg-sign", "-qm", name]);
        }

        let mut fixture: Value = serde_json::from_str(include_str!(
            "../../../fixtures/git/history-page-resume-v1.json"
        ))
        .expect("history resume fixture");
        let first = repo.page(fixture["openRequest"].clone());
        let cursor = first.next_cursor.as_deref().expect("tracked cursor");
        let token = first.resume_token.as_deref().expect("prefix token");
        assert_eq!(first.commits[0].subject, "fourth");
        let resume_request = &mut fixture["resumeRequest"];
        resume_request["cursor"] = json!(cursor);
        resume_request["resumeToken"] = json!(token);
        let second = repo.page(resume_request.clone());
        assert_eq!(second.next_cursor.as_deref(), Some(cursor));
        assert_eq!(second.commits[0].subject, "third");
        let next_token = second
            .resume_token
            .as_deref()
            .expect("extended prefix token");
        assert_ne!(next_token, token);
        resume_request["resumeToken"] = json!(next_token);

        // A page read that checked out the cursor still owns the stream. Closing cannot
        // find it in the registry, and a second reader cannot start a replacement.
        {
            let (session, lease) = super::take_history_session(cursor).unwrap().unwrap();
            assert!(!repo.close(cursor));
            let mut busy_request = resume_request.clone();
            busy_request["root"] = json!(repo.root);
            let error =
                super::history_page(crate::test_request(busy_request).unwrap()).unwrap_err();
            assert!(matches!(error.code, ErrorCode::InvalidRequest));
            lease.store(session).expect("publish checked-out cursor");
        }

        // Removing the cursor follows the same missing-session path as expiry, with no sleep.
        assert!(repo.close(cursor));
        {
            let id = format!("cancel-recovery-{cursor}");
            let _scope = cancellation::Scope::begin(Some(id.clone()), Some(3_000));
            assert!(cancellation::cancel(&id));
            let mut cancelled = resume_request.clone();
            cancelled["root"] = json!(repo.root);
            let error = super::history_page(crate::test_request(cancelled).unwrap()).unwrap_err();
            assert!(matches!(error.code, ErrorCode::Cancelled));
        }
        let third = repo.page(resume_request.clone());
        assert_eq!(third.commits[0].subject, "second");
        assert!(third.limit_reached, "the original cap was three commits");
        assert!(!third.history_changed);
        assert!(third.next_cursor.is_none());
        assert!(third.resume_token.is_none());

        let first = repo.page(fixture["openRequest"].clone());
        let cursor = first.next_cursor.as_deref().expect("tracked cursor");
        let token = first.resume_token.as_deref().expect("prefix token");
        assert!(repo.close(cursor));
        // The revision and order still match. Moving only a decoration on the already-read
        // commit invalidates the cached view just as rewriting that commit would.
        git(&["tag", "new-decoration", "HEAD"]);
        fixture["resumeRequest"]["cursor"] = json!(cursor);
        fixture["resumeRequest"]["resumeToken"] = json!(token);
        let changed = repo.page(fixture["resumeRequest"].clone());
        assert_eq!(
            serde_json::to_value(changed).unwrap(),
            fixture["historyChangedResponse"]
        );

        let mut selected = fixture["openRequest"].clone();
        selected["reference"] = json!("refs/heads/main");
        let first = repo.page(selected);
        let cursor = first
            .next_cursor
            .as_deref()
            .expect("selected branch cursor");
        let token = first
            .resume_token
            .as_deref()
            .expect("selected branch token");
        assert!(repo.close(cursor));
        git(&["branch", "-m", "renamed"]);
        let selected_resume = json!({
            "reference": "refs/heads/main", "order": "date", "cursor": cursor,
            "resumeToken": token, "limit": 1,
        });
        let changed = repo.page(selected_resume.clone());
        assert_eq!(
            serde_json::to_value(changed).unwrap(),
            fixture["historyChangedResponse"]
        );
        // Keep the same tracked root and reference but make the ref unreadable.
        // A broken ref must surface a Git error instead of requesting a reload.
        let ref_path = root.join(".git/refs/heads/main");
        std::fs::write(&ref_path, b"invalid reference\n").expect("corrupt selected fixture ref");
        {
            let mut broken = selected_resume.clone();
            broken["root"] = json!(repo.root);
            let _deadline = cancellation::Scope::begin(None, Some(3_000));
            let error = super::history_page(crate::test_request(broken).unwrap()).unwrap_err();
            assert!(matches!(error.code, ErrorCode::ProcessFailed));
        }
        std::fs::remove_file(ref_path).expect("remove corrupted fixture ref");
        let mut locate_missing = selected_resume;
        locate_missing["root"] = json!(repo.root);
        locate_missing["target"] = json!("f".repeat(40));
        let changed = super::history_locate(crate::test_request(locate_missing).unwrap()).unwrap();
        assert!(changed.history_changed);
        assert!(changed.commits.is_empty());
        assert_eq!(changed.pages_loaded, 0);

        git(&["branch", "release/v1"]);
        let reference = "refs/heads/release/v1";
        let mut open = fixture["openRequest"].clone();
        open["reference"] = json!(reference);
        let page = repo.page(open);
        let cursor = page.next_cursor.as_deref().expect("nested branch cursor");
        let token = page.resume_token.as_deref().expect("nested branch token");
        assert!(repo.close(cursor));
        git(&["branch", "-D", "release/v1"]);
        git(&["branch", "release"]);
        let changed = repo.page(json!({
            "reference": reference, "order": "date", "cursor": cursor,
            "resumeToken": token, "limit": 1,
        }));
        assert_eq!(
            serde_json::to_value(changed).unwrap(),
            fixture["historyChangedResponse"]
        );
        let legacy_missing = |reference| {
            let _deadline = cancellation::Scope::begin(None, Some(3_000));
            super::history_reference_missing_with(reference, |args| {
                let mut args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
                if args[0] == "show-ref" && args[1] == "--exists" {
                    // Model the unsupported option returned by Git before 2.46.
                    // The replacement option produces the genuine Git usage error.
                    args[1] = "--lithe-fixture-unsupported-option".into();
                    let result = super::execute_git_readonly(&repo.root, &args, None)?;
                    assert_eq!(result.exit_code, 129, "unsupported Git option");
                    return Ok(result);
                }
                super::execute_git_readonly(&repo.root, &args, None)
            })
        };
        assert!(legacy_missing("refs/heads/deleted").unwrap());
        assert!(legacy_missing(reference).unwrap());
        // A loose ancestor whose object is missing also blocks the descendant
        // path, but the broken replacement must keep Git's error visible.
        let broken_ancestor = root.join(".git/refs/heads/release");
        std::fs::write(&broken_ancestor, format!("{}\n", "1".repeat(40)))
            .expect("break the occupying fixture ref");
        {
            let _deadline = cancellation::Scope::begin(None, Some(3_000));
            let error = super::history_page(
                crate::test_request(json!({
                    "root": repo.root, "reference": reference, "order": "date", "cursor": cursor,
                    "resumeToken": token, "limit": 1,
                }))
                .unwrap(),
            )
            .expect_err("a broken ancestor cannot confirm that the selected ref was removed");
            assert!(matches!(error.code, ErrorCode::ProcessFailed));
        }
        let error = legacy_missing(reference).expect_err("old Git must reject a broken ancestor");
        assert!(matches!(error.code, ErrorCode::ProcessFailed));
        std::fs::remove_file(broken_ancestor).expect("remove the broken fixture ref");

        for name in ["fifth", "sixth", "seventh"] {
            git(&["commit", "--allow-empty", "--no-gpg-sign", "-qm", name]);
        }
        let mut open = fixture["openRequest"].clone();
        open["maxCommits"] = json!(7);
        let first = repo.page(open);
        let cursor = first.next_cursor.as_deref().expect("tracked locate cursor");
        let token = first.resume_token.as_deref().expect("tracked locate token");
        let locate = |cursor: &str, token: &str, max_pages: usize| {
            let _deadline = cancellation::Scope::begin(None, Some(3_000));
            let result = super::history_locate(
                crate::test_request(json!({
                    "root": repo.root, "reference": "HEAD", "target": "f".repeat(40),
                    "order": "date", "cursor": cursor, "resumeToken": token,
                    "limit": 1, "maxPages": max_pages,
                }))
                .unwrap(),
            )
            .expect("locate in tracked history");
            if let Some(cursor) = &result.next_cursor {
                repo.cursors.borrow_mut().push(cursor.clone());
            }
            result
        };
        let live = locate(cursor, token, 2);
        let live_token = live.resume_token.as_deref().expect("live locate token");
        assert_ne!(live_token, token);
        assert_eq!(live.next_cursor.as_deref(), Some(cursor));
        assert_eq!(live.pages_loaded, 2);
        assert_eq!(
            live.commits
                .iter()
                .map(|commit| commit.subject.as_str())
                .collect::<Vec<_>>(),
            ["sixth", "fifth"]
        );
        let stale = super::history_locate(
            crate::test_request(json!({
                "root": repo.root, "reference": "HEAD", "target": "f".repeat(40),
                "order": "date", "cursor": cursor, "resumeToken": token,
                "limit": 1, "maxPages": 1,
            }))
            .unwrap(),
        )
        .expect_err("locate rejects a stale token");
        assert!(matches!(stale.code, ErrorCode::InvalidRequest));
        let live = locate(cursor, live_token, 1);
        let live_token = live.resume_token.as_deref().expect("latest locate token");
        assert_eq!(live.next_cursor.as_deref(), Some(cursor));
        assert_eq!(live.commits[0].subject, "fourth");
        assert!(repo.close(cursor));

        let recovered = locate(cursor, live_token, 1);
        let new_cursor = recovered
            .next_cursor
            .as_deref()
            .expect("replacement cursor");
        let new_token = recovered
            .resume_token
            .as_deref()
            .expect("replacement token");
        assert_ne!(new_cursor, cursor);
        assert_ne!(new_token, live_token);
        assert_eq!(recovered.commits[0].subject, "third");
        let next = repo.page(json!({
            "reference": "HEAD", "order": "date", "cursor": new_cursor,
            "resumeToken": new_token, "limit": 1,
        }));
        assert_eq!(next.commits[0].subject, "second");
        assert_eq!(next.next_cursor.as_deref(), Some(new_cursor));
        assert!(next.resume_token.is_some());
        assert!(repo.close(new_cursor));

        let first = repo.page(fixture["openRequest"].clone());
        let cursor = first.next_cursor.as_deref().expect("tracked HEAD cursor");
        let token = first.resume_token.as_deref().expect("tracked HEAD prefix");
        assert!(repo.close(cursor));
        git(&["symbolic-ref", "HEAD", "refs/heads/unborn"]);
        let fresh = repo.page(fixture["openRequest"].clone());
        assert!(fresh.commits.is_empty());
        assert!(!fresh.has_more);
        assert!(!fresh.history_changed);
        fixture["resumeRequest"]["cursor"] = json!(cursor);
        fixture["resumeRequest"]["resumeToken"] = json!(token);
        let changed = repo.page(fixture["resumeRequest"].clone());
        assert_eq!(
            serde_json::to_value(changed).unwrap(),
            fixture["historyChangedResponse"]
        );

        let _deadline = cancellation::Scope::begin(None, Some(3_000));
        let untracked = super::history_page(
            crate::test_request(json!({
                "root": repo.root, "reference": "HEAD", "order": "date", "limit": 1, "cursor": cursor,
            }))
            .unwrap(),
        )
        .unwrap_err();
        assert!(matches!(untracked.code, ErrorCode::InvalidRequest));
        let missing_ref = super::history_page(
            crate::test_request(json!({
                "root": repo.root, "reference": "refs/heads/missing", "limit": 1,
            }))
            .unwrap(),
        )
        .unwrap_err();
        assert!(matches!(missing_ref.code, ErrorCode::ProcessFailed));
    }

    #[test]
    fn resume_token_rejects_wrong_cursor_repository_traversal_and_cap() {
        use serde_json::json;

        let root = "/test/repository";
        let token = super::HistoryResumeToken {
            emitted: 1,
            max_commits: 3,
            fingerprint: [0; 32],
        };
        let tag = token.tag(root, Some("HEAD"), super::HistoryOrder::Date, "the-cursor");
        let text = format!("1:1:3:{:064x}:{tag:016x}", 0);
        let mut request: super::GitHistoryPageRequest = serde_json::from_value(json!({
            "root": root, "reference": "HEAD", "order": "date", "cursor": "the-cursor",
        }))
        .unwrap();
        assert!(super::HistoryResumeToken::parse(&text, &request, root).is_ok());
        assert!(super::HistoryResumeToken::parse(&text, &request, "/another/root").is_err());
        request.max_commits = Some(4);
        assert!(super::HistoryResumeToken::parse(&text, &request, root).is_err());
        request.max_commits = None;
        request.order = super::HistoryOrder::Topo;
        assert!(super::HistoryResumeToken::parse(&text, &request, root).is_err());
        request.order = super::HistoryOrder::Date;
        request.reference = Some("refs/heads/another".into());
        assert!(super::HistoryResumeToken::parse(&text, &request, root).is_err());
        request.reference = Some("HEAD".into());
        request.cursor = Some("different-cursor".into());
        assert!(super::HistoryResumeToken::parse(&text, &request, root).is_err());
    }

    #[test]
    fn locate_request_defaults_and_response_shape_match_the_shared_fixture() {
        use serde_json::Value;
        use std::collections::BTreeSet;

        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/git/history-locate-v1.json"))
                .expect("history locate fixture should be valid JSON");

        let minimal: super::GitHistoryLocateRequest =
            serde_json::from_value(fixture["minimalRequest"].clone())
                .expect("minimal locate request should decode");
        assert_eq!(minimal.limit, 300);
        assert_eq!(minimal.max_pages, 20);
        assert_eq!(minimal.cursor, None);
        assert_eq!(minimal.resume_token, None);
        assert_eq!(minimal.reference, None);
        assert_eq!(minimal.order, super::HistoryOrder::Topo);

        let portable: super::GitHistoryLocateRequest =
            serde_json::from_value(fixture["request"].clone())
                .expect("portable locate request should decode");
        assert_eq!(portable.order, super::HistoryOrder::Topo);
        assert_eq!(portable.limit, 100);
        assert_eq!(portable.max_pages, 20);
        assert!(portable.cursor.is_some());
        assert!(portable.resume_token.is_some());

        let exhausted = serde_json::to_value(super::GitHistoryLocateResponse {
            found: false,
            commits: Vec::new(),
            next_cursor: None,
            resume_token: None,
            history_changed: false,
            has_more: false,
            pages_loaded: 1,
        })
        .expect("locate response should encode");
        assert_eq!(exhausted, fixture["responses"]["exhausted"].clone());
        let response_keys = |value: &Value| {
            value
                .as_object()
                .expect("locate response should be an object")
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            response_keys(&exhausted),
            response_keys(&fixture["responses"]["found"])
        );
        assert_eq!(
            response_keys(&exhausted),
            response_keys(&fixture["responses"]["budgetExhausted"])
        );
        let mut commit = super::parse_commit(
            &[
                "0123456789abcdef0123456789abcdef01234567",
                "0123456",
                "",
                "Lithe Test",
                "test@example.invalid",
                "2026/08/30 12:00 +0800",
                "Located commit",
                "HEAD -> feature/recent",
            ]
            .join("\u{1f}"),
        )
        .expect("portable commit should decode");
        commit.date_unix_seconds = None;
        let found_tracked = serde_json::to_value(super::GitHistoryLocateResponse {
            found: true,
            commits: vec![commit],
            next_cursor: Some("replacement-cursor-from-locate".into()),
            resume_token: Some("replacement-token-from-locate".into()),
            history_changed: false,
            has_more: true,
            pages_loaded: 1,
        })
        .expect("tracked locate response should encode");
        assert_eq!(found_tracked, fixture["responses"]["foundTracked"]);
        let changed = serde_json::to_value(super::GitHistoryLocateResponse {
            found: false,
            commits: Vec::new(),
            next_cursor: None,
            resume_token: None,
            history_changed: true,
            has_more: false,
            pages_loaded: 0,
        })
        .expect("changed history should encode");
        assert_eq!(changed, fixture["responses"]["historyChanged"]);
    }

    #[test]
    fn locate_rejects_out_of_budget_requests_before_reading_git() {
        let locate = |limit: usize, max_pages: usize, target: &str| {
            super::history_locate(super::GitHistoryLocateRequest {
                root: ".".to_string(),
                reference: None,
                order: super::HistoryOrder::default(),
                target: target.to_string(),
                cursor: None,
                resume_token: None,
                limit,
                max_pages,
            })
            .expect_err("the request should be rejected before any Git read")
        };
        let valid_target = "0123456789abcdef0123456789abcdef01234567";
        for (limit, max_pages) in [(0, 20), (501, 20)] {
            let error = locate(limit, max_pages, valid_target);
            assert!(matches!(error.code, ErrorCode::InvalidRequest));
            assert_eq!(
                error.message,
                "Git history locate limit must be between 1 and 500"
            );
        }
        for max_pages in [0, 101] {
            let error = locate(100, max_pages, valid_target);
            assert!(matches!(error.code, ErrorCode::InvalidRequest));
            assert_eq!(
                error.message,
                "Git history locate page budget must be between 1 and 100"
            );
        }
        for target in [
            "",
            "abc1234",
            "0123456789abcdef0123456789abcdef012345670",
            "zz23456789abcdef0123456789abcdef01234567",
        ] {
            let error = locate(100, 20, target);
            assert!(matches!(error.code, ErrorCode::InvalidRequest));
            assert_eq!(
                error.message,
                "Git history locate target must be a complete 40-character commit hash"
            );
        }
        assert_eq!(
            super::validate_locate_target("0123456789ABCDEF0123456789ABCDEF01234567")
                .expect("uppercase object ids should normalize"),
            valid_target
        );
    }

    fn finished_session(cursor: &str, last_access: Instant) -> HistorySession {
        HistorySession {
            host_key: std::path::PathBuf::new(),
            remote: None,
            cursor: cursor.to_string(),
            root: "/test/repository".to_string(),
            reference: None,
            order: super::HistoryOrder::default(),
            local: None,
            close_reason: "read_aborted",
            wait_error: None,
            receiver: None,
            stdout_reader: None,
            stderr_reader: None,
            pending: None,
            emitted: 0,
            prefix: None,
            max_commits: super::DEFAULT_MAX_HISTORY_COMMITS,
            last_access,
            finished: true,
            trace: None,
        }
    }

    #[test]
    fn local_page_deadline_reports_a_timeout() {
        let now = Instant::now();
        let mut session = finished_session("deadline", now);
        let error = session.next_commit(now).unwrap_err();
        assert!(matches!(error.code, ErrorCode::TimedOut), "{error:?}");
    }

    #[test]
    fn dropping_a_history_session_logs_a_failed_wait_once() {
        let mut session = finished_session("wait-error", Instant::now());
        session.finished = false;
        session.wait_error = Some(std::io::Error::other("simulated wait failure"));

        let ((), events) = lithe_diagnostics::core_events::capture::run(false, || drop(session));
        let mut failures = events
            .iter()
            .filter(|event| event.event == "vcs.history.cleanup_failed");
        let failure = failures.next().expect("failed wait must be logged");
        assert_eq!(failure.fields["stage"], "wait");
        assert_eq!(failure.fields["error_code"], "process_failed");
        assert_eq!(failure.fields["error_domain"], "core");
        assert!(failures.next().is_none(), "cleanup failure logged twice");
    }

    #[test]
    fn expired_sessions_are_removed_without_touching_recent_sessions() {
        let now = Instant::now();
        let mut registry = HistorySessionRegistry::default();
        registry.sessions.insert(
            "expired".to_string(),
            finished_session("expired", now - Duration::from_secs(121)),
        );
        registry.sessions.insert(
            "recent".to_string(),
            finished_session("recent", now - Duration::from_secs(119)),
        );

        let expired = take_expired_history_sessions(&mut registry, now, Duration::from_secs(120));

        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].cursor, "expired");
        assert_eq!(expired[0].close_reason, "idle_expired");
        assert!(registry.sessions.contains_key("recent"));
    }

    #[test]
    fn session_limit_counts_requests_that_are_still_in_flight() {
        let mut registry = HistorySessionRegistry {
            in_flight: MAX_HISTORY_SESSIONS,
            ..HistorySessionRegistry::default()
        };

        let error = match reserve_history_session_slot_from(&mut registry) {
            Ok(_) => panic!("a ninth in-flight session should be rejected"),
            Err(error) => error,
        };

        assert!(matches!(error.code, ErrorCode::ProcessFailed));
        assert_eq!(registry.in_flight, MAX_HISTORY_SESSIONS);
    }
}
