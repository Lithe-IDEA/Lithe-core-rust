//! Which watched paths can change a workspace's repositories, without filesystem access.
//!
//! Two watchers feed repository re-discovery: the Git metadata watches of one
//! checkout, and the workspace watch of the project folder. Both ask what a
//! path can change — repository topology, ignore evaluation, or nothing — and
//! both must answer with the case sensitivity of the workspace that was
//! observed rather than of the host that observes it, so a client reading a
//! remote POSIX workspace classifies that workspace's paths as POSIX.

use lithe_platform::names::same_file_name;
use lithe_platform::paths::{is_absolute_path, slash_separated, RelativePathKey};
use lithe_platform::Platform;
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Largest page of paths one request may carry.
pub const MAX_WATCH_PATHS: usize = 1024;

/// Largest number of discovered repository identifiers one request may carry.
pub const MAX_WATCH_REPOSITORIES: usize = 1024;

/// Longest path text one request may carry, in bytes.
const MAX_PATH_BYTES: usize = 131_068;

/// Path syntax of the workspace whose paths a watcher observed.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WatchPathPlatform {
    /// POSIX syntax: only `/` separates names, and names compare exactly.
    Posix,
    /// Windows syntax: `/` and `\` separate names, and names compare without case.
    Windows,
}

impl WatchPathPlatform {
    /// The platform rules the answers follow.
    pub const fn platform(self) -> Platform {
        match self {
            Self::Posix => Platform::Unix,
            Self::Windows => Platform::Windows,
        }
    }
}

/// What one watched workspace path can change.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspacePathEffect {
    /// The path names the workspace root itself, which no rule reads.
    Root,
    /// A `.gitignore` file, whose rules change tracked and visible membership.
    IgnoreRule,
    /// Git state that can change repository topology or local excludes.
    GitStructural,
    /// Git churn that cannot: the index, objects, refs and logs.
    GitChurn,
    /// A discovered repository, or a folder that contains one.
    Repository,
    /// Any other path; the workspace's own watcher owns it.
    Other,
}

/// One watched workspace path and what a change to it can change.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacePathClassification {
    /// The path as `/`-separated workspace-relative text, once `.` and `..` segments are resolved.
    pub path: String,
    /// What a change to `path` can change.
    pub effect: WorkspacePathEffect,
}

/// The Git administrative directories one checkout's metadata watches observe.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitMetadataEffectsContext {
    /// Worktree-private Git administrative directory.
    pub git_directory: String,
    /// Git administrative directory shared with related worktrees; empty when the
    /// checkout has none of its own.
    #[serde(default)]
    pub git_common_directory: String,
}

/// The administrative directory an observed metadata path lies below.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MetadataBase {
    /// The worktree's own Git directory.
    GitDirectory,
    /// The Git directory shared with related worktrees.
    GitCommonDirectory,
}

/// The watched entry an observed metadata path names below one base.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MetadataWatchEntry {
    /// One entry directly below the base that changes ignore evaluation.
    Direct,
    /// `info/exclude` below the base.
    InfoExclude,
}

/// One administrative directory an observed metadata path lies below, and the
/// watched entry it names there.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataBaseMatch {
    /// The directory the path lies below.
    pub base: MetadataBase,
    /// The watched entry the path names below it.
    pub entry: MetadataWatchEntry,
}

/// What one observed Git metadata path can change.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataPathEffects {
    /// The path can change repository topology or local excludes.
    pub affects_repositories: bool,
    /// The path can change Git's ignore evaluation.
    pub affects_ignore_rules: bool,
    /// The watched entries the path names, in `gitDirectory`, `gitCommonDirectory` order.
    pub matches: Vec<MetadataBaseMatch>,
}

/// One path's components once separators, `.` and `..` are resolved.
struct CleanedPath {
    absolute: bool,
    parts: Vec<String>,
}

impl CleanedPath {
    fn new(text: &str, platform: Platform) -> Self {
        let slashed = slash_separated(text, platform);
        let absolute = is_absolute_path(&slashed, platform);
        let mut parts: Vec<String> = Vec::new();
        for part in slashed.split('/') {
            match part {
                "" | "." => {}
                ".." => match parts.last() {
                    Some(last) if last != ".." => {
                        parts.pop();
                    }
                    // A `..` above a root names nothing; a relative path keeps it.
                    _ if absolute => {}
                    _ => parts.push("..".to_owned()),
                },
                other => parts.push(other.to_owned()),
            }
        }
        Self { absolute, parts }
    }

    /// The cleaned path as `/`-separated text.
    fn text(&self) -> String {
        let joined = self.parts.join("/");
        if self.absolute {
            format!("/{joined}")
        } else if joined.is_empty() {
            ".".to_owned()
        } else {
            joined
        }
    }
}

/// Whether the Git administrative entry `first`, followed by `second` when the
/// path names one, can change Git's ignore evaluation.
fn ignore_rule_entry(first: &str, second: Option<&str>, platform: Platform) -> bool {
    ["HEAD", "config", "config.worktree"]
        .iter()
        .any(|name| same_file_name(first, name, platform))
        || (same_file_name(first, "info", platform)
            && second.is_none_or(|next| same_file_name(next, "exclude", platform)))
}

/// Whether the Git administrative entry `first`, followed by `second` when the
/// path names one, can change repository topology or local excludes.
fn structural_git_entry(first: &str, second: Option<&str>, platform: Platform) -> bool {
    ignore_rule_entry(first, second, platform)
        || ["worktrees", "modules"]
            .iter()
            .any(|name| same_file_name(first, name, platform))
}

/// Skip non-workspace identifiers and prepare each repository once per batch.
fn repository_keys(ids: &[String], platform: Platform) -> Vec<RelativePathKey<'_>> {
    ids.iter()
        .filter(|id| !id.is_empty() && *id != "." && !id.starts_with(".."))
        .map(|id| RelativePathKey::new(id, platform))
        .collect()
}

fn touches_repository(
    path: &str,
    repositories: &[RelativePathKey<'_>],
    platform: Platform,
) -> bool {
    let key = RelativePathKey::new(path, platform);
    // A bare trailing separator does not name a child repository.
    repositories
        .iter()
        .any(|id| id.suffix_from(&key).is_some_and(|rest| rest != "/"))
}

/// What a change to the workspace-relative `path` can change, given the
/// identifiers of the repositories discovered in that workspace.
///
/// The first rule that matches wins: an ignore file, then a `.git` entry, then a
/// discovered repository. A path inside `.git` whose first entry can change
/// repository topology or local excludes is structural; every other entry is
/// churn.
pub fn classify_workspace_path(
    path: &str,
    repositories: &[String],
    platform: Platform,
) -> WorkspacePathClassification {
    let repositories = repository_keys(repositories, platform);
    classify_folded_workspace_path(path, &repositories, platform)
}

/// `classify_workspace_path` against repository identifiers already folded for `platform`, so a
/// batch of paths folds each identifier once instead of once per path.
fn classify_folded_workspace_path(
    path: &str,
    repositories: &[RelativePathKey<'_>],
    platform: Platform,
) -> WorkspacePathClassification {
    let cleaned = CleanedPath::new(path, platform);
    let text = cleaned.text();
    let effect = if cleaned.parts.is_empty() {
        WorkspacePathEffect::Root
    } else if cleaned
        .parts
        .last()
        .is_some_and(|last| same_file_name(last, ".gitignore", platform))
    {
        WorkspacePathEffect::IgnoreRule
    } else if let Some(index) = cleaned
        .parts
        .iter()
        .position(|part| same_file_name(part, ".git", platform))
    {
        let rest = &cleaned.parts[index + 1..];
        if rest.is_empty()
            || structural_git_entry(&rest[0], rest.get(1).map(String::as_str), platform)
        {
            WorkspacePathEffect::GitStructural
        } else {
            WorkspacePathEffect::GitChurn
        }
    } else if touches_repository(&text, repositories, platform) {
        WorkspacePathEffect::Repository
    } else {
        WorkspacePathEffect::Other
    };
    WorkspacePathClassification { path: text, effect }
}

/// The components `path` names below `base`, when it lies below it.
fn relative_parts<'a>(
    path: &'a CleanedPath,
    base: &CleanedPath,
    platform: Platform,
) -> Option<&'a [String]> {
    (path.absolute == base.absolute
        && path.parts.len() > base.parts.len()
        && base.parts.iter().zip(&path.parts).all(|(base, part)| {
            RelativePathKey::new(base, platform) == RelativePathKey::new(part, platform)
        }))
    .then(|| &path.parts[base.parts.len()..])
}

/// What an observed Git metadata path can change in the checkout `context` describes.
///
/// A path below the worktree's own Git directory or below the shared one is read
/// against each of them. `matches` names the entries a metadata watch of that
/// directory observes directly: one entry that changes ignore evaluation, or
/// `info/exclude`.
pub fn metadata_path_effects(
    context: &GitMetadataEffectsContext,
    path: &str,
    platform: Platform,
) -> MetadataPathEffects {
    let path = CleanedPath::new(path, platform);
    let mut bases = vec![(MetadataBase::GitDirectory, context.git_directory.as_str())];
    if !context.git_common_directory.is_empty()
        && context.git_common_directory != context.git_directory
    {
        bases.push((
            MetadataBase::GitCommonDirectory,
            context.git_common_directory.as_str(),
        ));
    }
    let mut effects = MetadataPathEffects {
        affects_repositories: false,
        affects_ignore_rules: false,
        matches: Vec::new(),
    };
    for (name, base) in bases {
        let Some(relative) = relative_parts(&path, &CleanedPath::new(base, platform), platform)
        else {
            continue;
        };
        let first = relative[0].as_str();
        let second = relative.get(1).map(String::as_str);
        effects.affects_repositories |= structural_git_entry(first, second, platform);
        effects.affects_ignore_rules |= ignore_rule_entry(first, second, platform);
        let entry = match relative.len() {
            1 if ignore_rule_entry(first, None, platform) => Some(MetadataWatchEntry::Direct),
            2 if same_file_name(first, "info", platform)
                && same_file_name(second.unwrap_or_default(), "exclude", platform) =>
            {
                Some(MetadataWatchEntry::InfoExclude)
            }
            _ => None,
        };
        if let Some(entry) = entry {
            effects
                .matches
                .push(MetadataBaseMatch { base: name, entry });
        }
    }
    effects
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetadataEffectsRequest {
    context: GitMetadataEffectsContext,
    paths: Vec<String>,
    platform: WatchPathPlatform,
}

/// `git.classifyMetadataEffects`: what each observed metadata path can change,
/// one answer per path in the same order.
pub fn metadata_effects_command(payload: Value) -> Result<Value, CoreError> {
    let request: MetadataEffectsRequest = serde_json::from_value(payload).map_err(|_| invalid())?;
    if request.paths.len() > MAX_WATCH_PATHS
        || !valid_path(&request.context.git_directory)
        || (!request.context.git_common_directory.is_empty()
            && !valid_path(&request.context.git_common_directory))
        || request.paths.iter().any(|path| !valid_path(path))
    {
        return Err(invalid());
    }
    let platform = request.platform.platform();
    let paths: Vec<_> = request
        .paths
        .iter()
        .map(|path| metadata_path_effects(&request.context, path, platform))
        .collect();
    Ok(json!({"paths": paths}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspacePathsRequest {
    paths: Vec<String>,
    #[serde(default)]
    repositories: Vec<String>,
    platform: WatchPathPlatform,
}

/// `git.classifyWorkspacePaths`: what each watched workspace path can change,
/// one answer per path in the same order.
pub fn workspace_paths_command(payload: Value) -> Result<Value, CoreError> {
    let request: WorkspacePathsRequest = serde_json::from_value(payload).map_err(|_| invalid())?;
    if request.paths.len() > MAX_WATCH_PATHS
        || request.repositories.len() > MAX_WATCH_REPOSITORIES
        || request
            .paths
            .iter()
            .chain(&request.repositories)
            .any(|text| text.len() > MAX_PATH_BYTES)
    {
        return Err(invalid());
    }
    let platform = request.platform.platform();
    let repositories = repository_keys(&request.repositories, platform);
    let paths: Vec<_> = request
        .paths
        .iter()
        .map(|path| classify_folded_workspace_path(path, &repositories, platform))
        .collect();
    Ok(json!({"paths": paths}))
}

fn valid_path(path: &str) -> bool {
    !path.is_empty() && path.len() <= MAX_PATH_BYTES
}

fn invalid() -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, "Invalid Git watch path batch")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repositories() -> Vec<String> {
        vec!["sub/child".to_owned(), "other".to_owned()]
    }

    #[test]
    fn ignore_files_and_git_entries_follow_the_workspace_platform() {
        for (path, windows, posix) in [
            (
                ".gitignore",
                WorkspacePathEffect::IgnoreRule,
                WorkspacePathEffect::IgnoreRule,
            ),
            (
                "src/.GitIgnore",
                WorkspacePathEffect::IgnoreRule,
                WorkspacePathEffect::Other,
            ),
            (
                ".git",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::GitStructural,
            ),
            (
                ".GIT",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::Other,
            ),
            (
                "sub/.git/HEAD",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::GitStructural,
            ),
            (
                "sub/.git/head",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::GitChurn,
            ),
            (
                "sub/.git/config",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::GitStructural,
            ),
            (
                "sub/.git/config.worktree",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::GitStructural,
            ),
            (
                "sub/.git/worktrees/linked/HEAD",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::GitStructural,
            ),
            (
                "sub/.git/modules/child/HEAD",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::GitStructural,
            ),
            (
                "sub/.git/info",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::GitStructural,
            ),
            (
                "sub/.git/info/exclude",
                WorkspacePathEffect::GitStructural,
                WorkspacePathEffect::GitStructural,
            ),
            (
                "sub/.git/info/attributes",
                WorkspacePathEffect::GitChurn,
                WorkspacePathEffect::GitChurn,
            ),
            (
                "sub/.git/index",
                WorkspacePathEffect::GitChurn,
                WorkspacePathEffect::GitChurn,
            ),
            (
                "sub/.git/objects/ab/abcdef",
                WorkspacePathEffect::GitChurn,
                WorkspacePathEffect::GitChurn,
            ),
            (
                "sub/.gitignore",
                WorkspacePathEffect::IgnoreRule,
                WorkspacePathEffect::IgnoreRule,
            ),
        ] {
            assert_eq!(
                classify_workspace_path(path, &[], Platform::Windows).effect,
                windows,
                "windows {path}"
            );
            assert_eq!(
                classify_workspace_path(path, &[], Platform::Unix).effect,
                posix,
                "posix {path}"
            );
        }
    }

    #[test]
    fn windows_separators_are_cleaned_and_posix_keeps_backslashes() {
        assert_eq!(
            classify_workspace_path(r"sub\.git\index", &[], Platform::Windows),
            WorkspacePathClassification {
                path: "sub/.git/index".to_owned(),
                effect: WorkspacePathEffect::GitChurn,
            }
        );
        assert_eq!(
            classify_workspace_path(r"sub\.git\index", &[], Platform::Unix),
            WorkspacePathClassification {
                path: r"sub\.git\index".to_owned(),
                effect: WorkspacePathEffect::Other,
            }
        );
        assert_eq!(
            classify_workspace_path("src/./nested/../Main.java", &[], Platform::Unix),
            WorkspacePathClassification {
                path: "src/Main.java".to_owned(),
                effect: WorkspacePathEffect::Other,
            }
        );
        assert_eq!(
            classify_workspace_path("src/nested/", &[], Platform::Unix).path,
            "src/nested"
        );
    }

    #[test]
    fn the_workspace_root_is_its_own_effect() {
        for path in ["", ".", "./", "src/.."] {
            assert_eq!(
                classify_workspace_path(path, &repositories(), Platform::Unix),
                WorkspacePathClassification {
                    path: ".".to_owned(),
                    effect: WorkspacePathEffect::Root,
                },
                "{path}"
            );
        }
    }

    #[test]
    fn discovered_repositories_and_their_ancestors_are_reported() {
        let repositories = repositories();
        for (path, effect) in [
            ("sub/child", WorkspacePathEffect::Repository),
            ("sub", WorkspacePathEffect::Repository),
            ("sub/child/src/Main.java", WorkspacePathEffect::Other),
            ("other", WorkspacePathEffect::Repository),
            ("others", WorkspacePathEffect::Other),
            ("sub/CHILD", WorkspacePathEffect::Other),
        ] {
            assert_eq!(
                classify_workspace_path(path, &repositories, Platform::Unix).effect,
                effect,
                "{path}"
            );
        }
        assert_eq!(
            classify_workspace_path("sub/CHILD", &repositories, Platform::Windows).effect,
            WorkspacePathEffect::Repository
        );
    }

    #[test]
    fn repository_comparison_keeps_unicode_case_and_component_boundaries() {
        let ids = ["École/Lib", "tools/", "..hidden/repo"].map(str::to_owned);
        for (platform, expected) in [
            (Platform::Windows, WorkspacePathEffect::Repository),
            (Platform::Unix, WorkspacePathEffect::Other),
        ] {
            for path in ["école", "école/lib"] {
                let answer = classify_workspace_path(path, &ids, platform);
                assert_eq!(answer.effect, expected, "{path}");
                assert_eq!(answer.path, path);
            }
            for path in ["Écol", "École/L", "tools", "..hidden"] {
                assert_eq!(
                    classify_workspace_path(path, &ids, platform).effect,
                    WorkspacePathEffect::Other,
                    "{path}"
                );
            }
        }
    }

    #[test]
    fn unusable_repository_identifiers_are_ignored() {
        let repositories: Vec<String> = ["", ".", "../outside", "..", "sub"]
            .map(str::to_owned)
            .into_iter()
            .collect();
        assert_eq!(
            classify_workspace_path("sub", &repositories, Platform::Unix).effect,
            WorkspacePathEffect::Repository
        );
        for path in ["", ".", "..", "../outside"] {
            assert_ne!(
                classify_workspace_path(path, &repositories, Platform::Unix).effect,
                WorkspacePathEffect::Repository,
                "{path}"
            );
        }
    }

    fn effects(
        context: &GitMetadataEffectsContext,
        path: &str,
        platform: Platform,
    ) -> MetadataPathEffects {
        metadata_path_effects(context, path, platform)
    }

    #[test]
    fn metadata_paths_below_either_git_directory_are_classified() {
        let context = GitMetadataEffectsContext {
            git_directory: "/w/main/.git/worktrees/linked".to_owned(),
            git_common_directory: "/w/main/.git".to_owned(),
        };
        for (path, repositories, ignore_rules) in [
            ("/w/main/.git/worktrees/linked/HEAD", true, true),
            ("/w/main/.git/worktrees/linked/config", true, true),
            ("/w/main/.git/worktrees/linked/config.worktree", true, true),
            // The shared directory reads the same path as `worktrees/linked/index`.
            ("/w/main/.git/worktrees/linked/index", true, false),
            ("/w/main/.git/HEAD", true, true),
            ("/w/main/.git/info", true, true),
            ("/w/main/.git/info/exclude", true, true),
            ("/w/main/.git/info/attributes", false, false),
            ("/w/main/.git/worktrees/other/HEAD", true, false),
            ("/w/main/.git/modules/child/HEAD", true, false),
            ("/w/main/.git/refs/heads/main", false, false),
            ("/w/main/.git/objects/ab/abcdef", false, false),
            ("/w/main/.git", false, false),
            ("/w/main/.git-other/HEAD", false, false),
            ("/w/other/.git/HEAD", false, false),
        ] {
            let answer = effects(&context, path, Platform::Unix);
            assert_eq!(answer.affects_repositories, repositories, "{path}");
            assert_eq!(answer.affects_ignore_rules, ignore_rules, "{path}");
        }
    }

    #[test]
    fn metadata_paths_name_the_watched_entries_of_each_base() {
        let context = GitMetadataEffectsContext {
            git_directory: "/w/main/.git/worktrees/linked".to_owned(),
            git_common_directory: "/w/main/.git".to_owned(),
        };
        assert_eq!(
            effects(&context, "/w/main/.git/HEAD", Platform::Unix).matches,
            vec![MetadataBaseMatch {
                base: MetadataBase::GitCommonDirectory,
                entry: MetadataWatchEntry::Direct,
            }]
        );
        assert_eq!(
            effects(&context, "/w/main/.git/info/exclude", Platform::Unix).matches,
            vec![MetadataBaseMatch {
                base: MetadataBase::GitCommonDirectory,
                entry: MetadataWatchEntry::InfoExclude,
            }]
        );
        assert_eq!(
            effects(
                &context,
                "/w/main/.git/worktrees/linked/config",
                Platform::Unix
            )
            .matches,
            vec![MetadataBaseMatch {
                base: MetadataBase::GitDirectory,
                entry: MetadataWatchEntry::Direct,
            }]
        );
        for path in [
            "/w/main/.git/worktrees/linked/index",
            "/w/main/.git/info/exclude/nested",
            "/w/main/.git/HEAD/nested",
        ] {
            assert!(
                effects(&context, path, Platform::Unix).matches.is_empty(),
                "{path}"
            );
        }
        let private = GitMetadataEffectsContext {
            git_directory: "/w/main/.git/worktrees/linked".to_owned(),
            git_common_directory: String::new(),
        };
        assert_eq!(
            effects(
                &private,
                "/w/main/.git/worktrees/linked/info/exclude",
                Platform::Unix
            )
            .matches,
            vec![MetadataBaseMatch {
                base: MetadataBase::GitDirectory,
                entry: MetadataWatchEntry::InfoExclude,
            }]
        );
    }

    #[test]
    fn metadata_paths_use_the_observed_workspace_platform() {
        let context = GitMetadataEffectsContext {
            git_directory: r"C:\w\main\.git".to_owned(),
            git_common_directory: String::new(),
        };
        assert!(effects(&context, r"c:\W\Main\.GIT\head", Platform::Windows).affects_repositories);
        assert!(!effects(&context, r"c:\W\Main\.GIT\head", Platform::Unix).affects_repositories);
        assert!(
            effects(
                &context,
                r"C:\w\main\.git\worktrees\linked\HEAD",
                Platform::Windows
            )
            .affects_repositories
        );
    }

    #[test]
    fn requests_reject_unbounded_or_unknown_input() {
        let context = json!({"gitDirectory": "/w/main/.git"});
        let too_many = vec!["/w/main/.git/HEAD"; MAX_WATCH_PATHS + 1];
        for payload in [
            json!({"paths": ["/w/main/.git/HEAD"]}),
            json!({"context": context, "paths": []}),
            json!({"context": context, "paths": ["/w/main/.git/HEAD"], "platform": "auto"}),
            json!({"context": context, "paths": [""], "platform": "posix"}),
            json!({"context": context, "paths": too_many, "platform": "posix"}),
            json!({"context": {"gitDirectory": ""}, "paths": [], "platform": "posix"}),
            json!({"context": context, "paths": [], "platform": "posix", "extra": 1}),
        ] {
            assert!(
                matches!(
                    metadata_effects_command(payload.clone()).unwrap_err().code,
                    ErrorCode::InvalidRequest
                ),
                "{payload}"
            );
        }
        let too_many = vec!["src/Main.java"; MAX_WATCH_PATHS + 1];
        let repositories = vec!["sub"; MAX_WATCH_REPOSITORIES + 1];
        for payload in [
            json!({"paths": ["src/Main.java"]}),
            json!({"paths": [], "platform": "auto"}),
            json!({"paths": too_many, "platform": "posix"}),
            json!({"paths": [], "repositories": repositories, "platform": "posix"}),
            json!({"paths": [], "platform": "posix", "extra": 1}),
        ] {
            assert!(
                matches!(
                    workspace_paths_command(payload.clone()).unwrap_err().code,
                    ErrorCode::InvalidRequest
                ),
                "{payload}"
            );
        }
    }

    #[test]
    fn commands_answer_every_path_in_order() {
        assert_eq!(
            metadata_effects_command(json!({
                "context": {"gitDirectory": "/w/main/.git", "gitCommonDirectory": "/w/main/.git"},
                "paths": ["/w/main/.git/index", "/w/main/.git/HEAD"],
                "platform": "posix"
            }))
            .unwrap(),
            json!({"paths": [
                {
                    "affectsRepositories": false,
                    "affectsIgnoreRules": false,
                    "matches": []
                },
                {
                    "affectsRepositories": true,
                    "affectsIgnoreRules": true,
                    "matches": [{"base": "gitDirectory", "entry": "direct"}]
                }
            ]})
        );
        assert_eq!(
            workspace_paths_command(json!({
                "paths": ["sub/.git/index", "src/Main.java"],
                "repositories": ["sub"],
                "platform": "posix"
            }))
            .unwrap(),
            json!({"paths": [
                {"path": "sub/.git/index", "effect": "gitChurn"},
                {"path": "src/Main.java", "effect": "other"}
            ]})
        );
    }
}
