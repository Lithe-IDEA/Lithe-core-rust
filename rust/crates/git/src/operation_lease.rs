//! Resource-scoped coordination of Lithe's own Git writers.
//!
//! Every Git mutation Core performs declares the repository state it changes as
//! a set of [`Claim`]s. Two writers conflict only when they claim the same
//! resource in the same repository, so deleting one branch never waits for an
//! unrelated branch update, fetch or push. A conflicting writer waits in a
//! bounded, cancellable queue instead of failing immediately; it reports
//! [`ErrorCode::GitOperationConflict`] with nothing changed when the request's
//! deadline or [`MAX_LEASE_WAIT`] ends the wait, and `cancelled` when the user
//! cancels it.
//!
//! State machine of one acquisition:
//!
//! ```text
//! resolve claims ──► free? ──yes──► held ──drop──► released (wake waiters)
//!                      │ no
//!                      ▼
//!                   waiting ──cancelled──► cancelled (nothing held)
//!                      │ └──deadline / cap──► git_operation_conflict (nothing held)
//!                      └──holder released──► free?
//! ```
//!
//! Acquisition is all-or-nothing. A thread never conflicts with leases it
//! already holds, so a writer may add claims it can only name after reading
//! repository state (the remote a push resolves to, the configuration written
//! after it succeeds). Such nested claims are only ever remote-tracking refs or
//! configuration, and no holder of those waits for a branch or
//! checkout, so nested waits cannot form a cycle. The bounded wait remains the
//! last line of defence.
//!
//! Leases only order writers inside this process. Git's own lock files still
//! protect against terminals and other tools, and every reviewed mutation keeps
//! comparing its expected state right before it changes anything.

use super::*;
use lithe_workspace::fs;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Upper bound for waiting behind another Lithe Git writer when the request
/// carries no earlier deadline.
pub(super) const MAX_LEASE_WAIT: Duration = Duration::from_secs(120);
/// Interval at which a waiting writer re-checks cancellation and its deadline.
const WAIT_POLL: Duration = Duration::from_millis(50);

/// Repository state a writer changes, named relative to the request's checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Claim {
    /// Unknown effect, such as a raw compatibility command: conflicts with all.
    Repository,
    /// This worktree's files, index, HEAD and in-progress operation, together
    /// with the branch it currently has checked out.
    Checkout,
    /// Every worktree's checkout, for operations that move or delete checkouts.
    AllCheckouts,
    /// Only the branch this worktree has checked out (detached HEAD: nothing).
    CurrentBranch,
    /// One local branch; a short name means `refs/heads/<name>`.
    Branch(String),
    /// Every local branch, when the affected name is only known later.
    AllBranches,
    /// Remote-tracking refs of one remote.
    Remote(String),
    /// Remote-tracking refs of every remote.
    AllRemotes,
    /// The repository configuration file.
    Config,
    /// The user's global configuration file on this host.
    UserConfig,
    Tags,
    Stash,
    /// Lithe's history recovery references.
    RecoveryRefs,
    /// Linked worktree administration.
    Worktrees,
    /// This worktree's `FETCH_HEAD`.
    FetchHead,
    /// The repository's `info/exclude` file.
    LocalExclude,
    /// The repository's Git hooks directory.
    Hooks,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Resource {
    Repository,
    Checkout(PathBuf),
    AllCheckouts,
    Branch(String),
    AllBranches,
    Remote(String),
    AllRemotes,
    Config,
    UserConfig,
    Tags,
    Stash,
    RecoveryRefs,
    Worktrees,
    FetchHead(PathBuf),
    LocalExclude,
    Hooks,
}

impl Resource {
    fn conflicts(&self, other: &Self) -> bool {
        use Resource::*;
        match (self, other) {
            (Repository, _) | (_, Repository) => true,
            (Checkout(a), Checkout(b)) => a == b,
            (AllCheckouts, Checkout(_) | AllCheckouts) | (Checkout(_), AllCheckouts) => true,
            (Branch(a), Branch(b)) => a == b,
            (AllBranches, Branch(_) | AllBranches) | (Branch(_), AllBranches) => true,
            (Remote(a), Remote(b)) => a == b,
            (AllRemotes, Remote(_) | AllRemotes) | (Remote(_), AllRemotes) => true,
            (FetchHead(a), FetchHead(b)) => a == b,
            (a, b) => a == b,
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Repository => "repository".into(),
            Self::Checkout(_) | Self::AllCheckouts => "working tree".into(),
            Self::Branch(name) => format!("branch {}", short_branch(name)),
            Self::AllBranches => "branches".into(),
            Self::Remote(name) => format!("remote {name}"),
            Self::AllRemotes => "remotes".into(),
            Self::Config => "repository configuration".into(),
            Self::UserConfig => "global configuration".into(),
            Self::Tags => "tags".into(),
            Self::Stash => "stash".into(),
            Self::RecoveryRefs => "history recovery".into(),
            Self::Worktrees => "worktrees".into(),
            Self::FetchHead(_) => "FETCH_HEAD".into(),
            Self::LocalExclude => "local exclude file".into(),
            Self::Hooks => "hooks".into(),
        }
    }
}

fn short_branch(name: &str) -> &str {
    name.strip_prefix("refs/heads/").unwrap_or(name)
}

fn full_branch(name: &str) -> String {
    if name.starts_with("refs/heads/") {
        name.to_string()
    } else {
        format!("refs/heads/{name}")
    }
}

struct Holder {
    id: u64,
    owner: thread::ThreadId,
    operation: String,
    /// Repository common directory, or host identity for user configuration.
    scope: PathBuf,
    resource: Resource,
}

#[derive(Default)]
struct Registry {
    next_id: u64,
    holders: Vec<Holder>,
}

impl Registry {
    /// The first lease of another thread that holds state `wanted` overlaps.
    fn blocker(&self, owner: thread::ThreadId, wanted: &[(PathBuf, Resource)]) -> Option<&Holder> {
        self.holders.iter().find(|holder| {
            holder.owner != owner
                && wanted.iter().any(|(scope, resource)| {
                    holder.scope == *scope && holder.resource.conflicts(resource)
                })
        })
    }
}

fn registry() -> &'static (Mutex<Registry>, Condvar) {
    static REGISTRY: OnceLock<(Mutex<Registry>, Condvar)> = OnceLock::new();
    REGISTRY.get_or_init(|| (Mutex::new(Registry::default()), Condvar::new()))
}

fn coordination_failed() -> CoreError {
    CoreError::new(ErrorCode::Unknown, "Git operation coordination failed")
}

/// Held claims of one writer; dropping it releases them and wakes waiters.
#[must_use = "the claims are released as soon as the lease is dropped"]
pub(super) struct OperationLease {
    id: Option<u64>,
}

impl OperationLease {
    /// Acquires `claims` for `operation` in the repository containing `root`.
    ///
    /// A directory that is not a repository yet has nothing to coordinate; the
    /// owning command still validates it and reports its normal error.
    pub(super) fn acquire(
        root: &str,
        operation: &str,
        claims: &[Claim],
    ) -> Result<Self, CoreError> {
        if claims.is_empty() {
            return Ok(Self { id: None });
        }
        let Some(location) = Location::resolve(root)? else {
            return Ok(Self { id: None });
        };
        let wanted = location.resources(claims)?;
        Self::acquire_resources(operation, wanted)
    }

    fn acquire_resources(
        operation: &str,
        wanted: Vec<(PathBuf, Resource)>,
    ) -> Result<Self, CoreError> {
        let (lock, released) = registry();
        let owner = thread::current().id();
        let started = Instant::now();
        let mut registry = lock.lock().map_err(|_| coordination_failed())?;
        loop {
            let blocking = registry
                .blocker(owner, &wanted)
                .map(|holder| (holder.operation.clone(), holder.resource.describe()));
            let Some((blocking_operation, resource)) = blocking else {
                registry.next_id += 1;
                let id = registry.next_id;
                registry
                    .holders
                    .extend(wanted.into_iter().map(|(scope, resource)| Holder {
                        id,
                        owner,
                        operation: operation.to_string(),
                        scope,
                        resource,
                    }));
                return Ok(Self { id: Some(id) });
            };
            let conflict = || {
                CoreError::new(
                    ErrorCode::GitOperationConflict,
                    "Another Git operation is still changing the same repository state; nothing was changed",
                )
                .with_details(format!("{blocking_operation} is using the {resource}"))
            };
            match lithe_protocol::cancellation::check() {
                Ok(()) => {}
                Err(error) if matches!(error.code, ErrorCode::TimedOut) => return Err(conflict()),
                Err(error) => return Err(error),
            }
            if started.elapsed() >= MAX_LEASE_WAIT {
                return Err(conflict());
            }
            registry = released
                .wait_timeout(registry, WAIT_POLL)
                .map_err(|_| coordination_failed())?
                .0;
        }
    }
}

impl Drop for OperationLease {
    fn drop(&mut self) {
        let Some(id) = self.id else {
            return;
        };
        let (lock, released) = registry();
        // A poisoned registry can only come from a panic while it was locked;
        // the holders list itself is still consistent, so keep releasing.
        let mut registry = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        registry.holders.retain(|holder| holder.id != id);
        drop(registry);
        released.notify_all();
    }
}

/// Canonical identity of the repository and worktree a request addresses.
struct Location {
    common: PathBuf,
    git_dir: PathBuf,
}

impl Location {
    fn resolve(root: &str) -> Result<Option<Self>, CoreError> {
        // Keep coordination probes outside the command trace: pre-Git argument
        // errors must retain their existing standard invalid_request envelope.
        let resolved = capture_git_with_options(
            root,
            &[
                "rev-parse".into(),
                "--path-format=absolute".into(),
                "--git-common-dir".into(),
                "--absolute-git-dir".into(),
            ],
            None,
            true,
        )?;
        if resolved.exit_code != 0 {
            return Ok(None);
        }
        let output = std::str::from_utf8(&resolved.stdout).map_err(|_| {
            CoreError::new(
                ErrorCode::InvalidRequest,
                "Unsupported Git metadata path encoding",
            )
        })?;
        let mut lines = output.lines().map(str::trim);
        let (Some(common), Some(git_dir)) = (lines.next(), lines.next()) else {
            return Ok(None);
        };
        Ok(Some(Self {
            common: canonical_key(Path::new(common))?,
            git_dir: canonical_key(Path::new(git_dir))?,
        }))
    }

    fn resources(&self, claims: &[Claim]) -> Result<Vec<(PathBuf, Resource)>, CoreError> {
        let mut resources = Vec::with_capacity(claims.len() + 1);
        let mut current_branch = None;
        for claim in claims {
            let resource = match claim {
                Claim::Repository => Resource::Repository,
                Claim::Checkout => {
                    if let Some(branch) = self.current_branch(&mut current_branch)? {
                        resources.push((self.common.clone(), Resource::Branch(branch)));
                    }
                    Resource::Checkout(self.git_dir.clone())
                }
                Claim::AllCheckouts => Resource::AllCheckouts,
                Claim::CurrentBranch => match self.current_branch(&mut current_branch)? {
                    Some(branch) => Resource::Branch(branch),
                    None => continue,
                },
                Claim::Branch(name) => Resource::Branch(full_branch(name)),
                Claim::AllBranches => Resource::AllBranches,
                Claim::Remote(name) => Resource::Remote(name.clone()),
                Claim::AllRemotes => Resource::AllRemotes,
                Claim::Config => Resource::Config,
                Claim::UserConfig => {
                    resources.push((host_scope(), Resource::UserConfig));
                    continue;
                }
                Claim::Tags => Resource::Tags,
                Claim::Stash => Resource::Stash,
                Claim::RecoveryRefs => Resource::RecoveryRefs,
                Claim::Worktrees => Resource::Worktrees,
                Claim::FetchHead => Resource::FetchHead(self.git_dir.clone()),
                Claim::LocalExclude => Resource::LocalExclude,
                Claim::Hooks => Resource::Hooks,
            };
            resources.push((self.common.clone(), resource));
        }
        Ok(resources)
    }

    /// Reads the checked-out branch from `HEAD` without starting Git.
    fn current_branch(
        &self,
        cached: &mut Option<Option<String>>,
    ) -> Result<Option<String>, CoreError> {
        if let Some(branch) = cached {
            return Ok(branch.clone());
        }
        let branch = match fs::read_to_string(self.git_dir.join("HEAD")) {
            Ok(text) => text
                .trim()
                .strip_prefix("ref: ")
                .filter(|reference| reference.starts_with("refs/heads/"))
                .map(str::to_string),
            Err(error) if fs::is_transport_failure(&error) => return Err(io_error(error)),
            // log-exempt: Expected absence: without a readable HEAD the checkout claim alone orders writers.
            Err(_) => None,
        };
        *cached = Some(branch.clone());
        Ok(branch)
    }
}

fn host_scope() -> PathBuf {
    lithe_workspace::identity_key(Path::new("/"))
}

fn canonical_key(path: &Path) -> Result<PathBuf, CoreError> {
    Ok(lithe_workspace::identity_key(
        &super::repository::canonicalize_simplified(path).map_err(io_error)?,
    ))
}

fn io_error(error: std::io::Error) -> CoreError {
    if fs::is_transport_failure(&error) {
        if let Err(cancelled) = lithe_protocol::cancellation::check() {
            return cancelled;
        }
        if error.kind() == std::io::ErrorKind::TimedOut {
            return CoreError::new(ErrorCode::TimedOut, error.to_string());
        }
    }
    CoreError::from(error)
}

/// Reports whether a Lithe writer currently owns the index of the worktree
/// whose canonical Git directories are given, so optional index maintenance
/// stays out of its way. Writers of refs, remotes or configuration do not
/// touch the index and do not suppress it.
pub(super) fn checkout_busy(common_dir: &Path, git_dir: &Path) -> bool {
    let common = lithe_workspace::identity_key(common_dir);
    let checkout = Resource::Checkout(lithe_workspace::identity_key(git_dir));
    let Ok(registry) = registry().0.lock() else {
        return true;
    };
    registry.holders.iter().any(|holder| {
        holder.scope == common
            && matches!(
                holder.resource,
                Resource::Repository | Resource::Checkout(_) | Resource::AllCheckouts
            )
            && holder.resource.conflicts(&checkout)
    })
}

/// Claims of one `git.write` request that can be named from the request alone.
///
/// Writers whose remote is only known after reading configuration add it as a
/// nested claim once resolved (push, pushUpdate, updateBranch, remote branch
/// deletion).
pub(super) fn write_claims(request: &GitWriteRequest) -> Vec<Claim> {
    use Claim::*;
    let named_branch = || {
        request
            .name
            .as_deref()
            .map_or(AllBranches, |name| Branch(name.to_string()))
    };
    let referenced_branch = || referenced_local_branch(request).map_or(AllBranches, Branch);
    // Requests without any reference act on the checked-out branch.
    let referenced_or_current = || {
        if request.reference.is_none() && request.git_reference.is_none() {
            CurrentBranch
        } else {
            referenced_branch()
        }
    };
    let mut claims = match request.operation.as_str() {
        "clone" => Vec::new(),
        "stage" | "unstage" | "discard" | "discardAll" | "stageAll" | "commit" | "ignore"
        | "cherryPick" | "revert" | "reset" | "checkoutRevision" => vec![Checkout],
        // Native merge, rebase and integration resolution can create or restore
        // Git's autostash depending on repository config or an earlier step,
        // shifting the shared stash stack.
        "merge" | "rebase" | "operationContinue" | "operationAbort" | "operationSkip" => {
            vec![Checkout, Stash]
        }
        "exclude" => vec![LocalExclude],
        "undoCommit" | "editCommitMessage" | "deleteCommit" | "squashCommits" => {
            vec![Checkout, RecoveryRefs]
        }
        "createBranch" if request.checkout => vec![Checkout, named_branch()],
        "createBranch" => vec![named_branch()],
        "publishBranch" => vec![Checkout, named_branch(), Remote("origin".into()), Config],
        "renameBranch" => vec![referenced_or_current(), named_branch(), Config],
        "setUpstream" | "unsetUpstream" => vec![named_branch(), Config],
        "deleteBranch" => vec![referenced_branch(), Config],
        "checkout" => vec![Checkout, referenced_branch(), Config],
        "checkoutAndRebase" => vec![Checkout, referenced_branch(), Config, Stash],
        "createWorktree" => {
            let branch = match request.worktree_mode.as_deref().unwrap_or("newBranch") {
                "newBranch" => named_branch(),
                "existingBranch" => referenced_branch(),
                _ => CurrentBranch,
            };
            vec![Worktrees, branch, Config]
        }
        "removeWorktree" | "repairWorktrees" => vec![Worktrees, AllCheckouts],
        "lockWorktree" | "unlockWorktree" | "pruneWorktrees" => vec![Worktrees],
        "updateBranch" => vec![referenced_branch()],
        "fetch" => {
            let remote = request
                .fetch_options
                .as_ref()
                .and_then(|options| options.remote.clone())
                .map_or(AllRemotes, Remote);
            vec![remote, Tags, FetchHead]
        }
        "pullReviewed" => {
            // Resolve the whole claim set before waiting. Another checkout can
            // still be in progress when Checkout reads the current branch.
            let mut claims = vec![Checkout, Config, Stash, AllRemotes];
            if let Some(target) = &request.expected_update {
                claims.push(Branch(target.branch.clone()));
                if target.upstream.starts_with("refs/heads/") {
                    claims.push(Branch(target.upstream.clone()));
                }
            }
            claims
        }
        "pull" if request.expected_branch.is_some() => vec![Checkout, Stash],
        "pull" => {
            let remote = request.remote.clone().map_or(AllRemotes, Remote);
            vec![Checkout, remote, Tags, FetchHead, Stash]
        }
        "deleteRemoteBranch" => Vec::new(),
        "push" => vec![referenced_or_current()],
        "pushUpdate" => vec![Checkout, Stash],
        "createTag" | "deleteTag" => vec![Tags],
        "stashPush" | "stashApply" | "stashPop" => vec![Checkout, Stash],
        "stashDrop" => vec![Stash],
        "addRemote" => vec![Config, request.name.clone().map_or(AllRemotes, Remote)],
        "renameRemote" => vec![
            Config,
            request.remote.clone().map_or(AllRemotes, Remote),
            request.name.clone().map_or(AllRemotes, Remote),
        ],
        "removeRemote" => vec![Config, request.remote.clone().map_or(AllRemotes, Remote)],
        "setRemoteUrl" | "setRemoteUrls" | "setPushRemote" | "setPushDefault" => vec![Config],
        // Unsupported operations fail validation; claim everything meanwhile.
        _ => vec![Repository],
    };
    // Lithe's and Git's autostash keep changes they cannot restore in the stash.
    if request.auto_stash && claims.contains(&Checkout) && !claims.contains(&Stash) {
        claims.push(Stash);
    }
    claims
}

/// The local branch a request references, when it can be named without Git.
fn referenced_local_branch(request: &GitWriteRequest) -> Option<String> {
    if let Some(reference) = &request.git_reference {
        return (reference.kind == "local").then(|| full_branch(&reference.full_name));
    }
    let reference = request.reference.as_deref()?;
    if request
        .reference_kind
        .as_deref()
        .is_some_and(|kind| kind != "local")
    {
        return None;
    }
    if reference.starts_with("refs/") && !reference.starts_with("refs/heads/") {
        return None;
    }
    Some(full_branch(reference))
}

#[cfg(test)]
mod tests;
