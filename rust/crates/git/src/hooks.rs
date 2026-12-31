//! Git hook inspection and safe cross-platform enable/disable operations.
//!
//! Hooks are resolved through `git rev-parse --path-format=absolute --git-path hooks`,
//! which respects both `core.hooksPath` and linked worktree common directories.
//! On Unix, enabling or disabling toggles POSIX execute bits (`chmod +x` / `-x`).
//! On Windows, where NTFS carries no POSIX execute bits and Git for Windows executes
//! any non-`.sample` hook file, disabling renames the file with the `.lithe-disabled`
//! suffix and refuses to overwrite an existing conflict. Custom `core.hooksPath`
//! directories and remote workspaces are reported read-only to avoid dirtying tracked
//! directories such as `.husky/` or mutating shared external hook directories.

use super::{capture_git_with_options, git_path, operation_lease, validate_root};
use lithe_platform::fs::{add_execute_bits, clear_execute_bits, mode_is_executable};
use lithe_platform::Platform;
use lithe_protocol::{CoreError, ErrorCode};
use lithe_workspace::fs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Suffix applied when disabling a hook on platforms without POSIX execute bits.
pub const DISABLED_SUFFIX: &str = ".lithe-disabled";

/// Suffix Git assigns to template hook scripts that are not executed.
const SAMPLE_SUFFIX: &str = ".sample";

/// Standard client-side Git hooks, ordered by typical workflow lifecycle.
pub const STANDARD_CLIENT_HOOKS: &[&str] = &[
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-merge-commit",
    "post-merge",
    "pre-push",
    "pre-rebase",
    "post-checkout",
    "post-rewrite",
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
/// Request to list the hooks active or present in a repository's hooks directory.
pub struct GitHooksRequest {
    /// Repository or worktree root directory.
    pub root: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
/// Request to enable or disable one hook in the repository's default hooks directory.
pub struct GitSetHookEnabledRequest {
    /// Repository or worktree root directory.
    pub root: String,
    /// Canonical hook name (without `.lithe-disabled` suffix).
    pub name: String,
    /// Target enabled state.
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Where the effective Git hooks directory configuration originated.
pub enum GitHooksSource {
    /// Default `<commondir>/hooks` with no `core.hooksPath` override.
    Default,
    /// `core.hooksPath` configured in the repository's local config.
    RepositoryConfig,
    /// `core.hooksPath` configured in the user's global Git config.
    GlobalConfig,
    /// `core.hooksPath` configured in the system Git config.
    SystemConfig,
    /// `core.hooksPath` configured in the worktree config.
    WorktreeConfig,
    /// `core.hooksPath` configured from another source (such as command-line `-c`).
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Observed execution status of one hook file.
pub enum GitHookStatus {
    /// Hook file will be executed by Git when its event fires.
    Active,
    /// Hook file exists on Unix without POSIX execute bits.
    DisabledByPermission,
    /// Hook file was disabled by appending `.lithe-disabled`.
    DisabledBySuffix,
    /// Template `.sample` hook file ignored by Git.
    Sample,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// One hook file discovered in the repository's effective hooks directory.
pub struct GitHookEntry {
    /// Canonical hook name without `.lithe-disabled`; `.sample` files keep their file name.
    pub name: String,
    /// Native path to the hook file on disk.
    pub path: String,
    /// Execution status of the hook file.
    pub status: GitHookStatus,
    /// Whether Git treats the file as executable on the host platform.
    pub executable: bool,
    /// Whether the hook is currently enabled.
    pub enabled: bool,
    /// Whether Lithe permits toggling this hook in place.
    pub toggleable: bool,
    /// Whether `name` is a standard client-side Git hook.
    pub standard: bool,
    /// File size in bytes.
    pub size_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Snapshot of the repository's effective Git hooks directory and discovered hooks.
pub struct GitHooksResponse {
    /// Resolved native path of the effective hooks directory.
    pub directory: String,
    /// Whether the resolved hooks directory currently exists on disk.
    pub directory_exists: bool,
    /// Configuration provenance of the hooks directory.
    pub source: GitHooksSource,
    /// Raw configured `core.hooksPath` value when overridden.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configured_path: Option<String>,
    /// Whether Lithe allows enabling/disabling hooks in this directory.
    pub editable: bool,
    /// Machine-readable reason when `editable` is `false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_only_reason: Option<String>,
    /// Hooks discovered in `directory`, ordered deterministically.
    pub hooks: Vec<GitHookEntry>,
}

/// Lists all hook files in the repository's effective hooks directory.
pub fn list_hooks(request: GitHooksRequest) -> Result<GitHooksResponse, CoreError> {
    let root = validate_root(&request.root)?;
    let resolved = resolve_hooks_directory(&root)?;
    let (editable, read_only_reason) =
        editability_for_source(resolved.source, lithe_workspace::is_remote());

    let directory_exists = fs::is_dir(&resolved.directory).map_err(|error| {
        CoreError::new(ErrorCode::Unknown, "Could not inspect Git hooks directory")
            .with_details(error.to_string())
    })?;
    let mut hooks = Vec::new();
    let platform = super::repository::git_path_platform();
    if directory_exists {
        let entries = fs::read_dir(&resolved.directory).map_err(|error| {
            CoreError::new(ErrorCode::Unknown, "Could not list Git hooks directory")
                .with_details(error.to_string())
        })?;
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if fs::is_transport_failure(&error) => {
                    return Err(CoreError::new(
                        ErrorCode::Unknown,
                        "Could not list Git hooks directory",
                    )
                    .with_details(error.to_string()));
                }
                Err(_) => continue,
            };
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let metadata = match fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if fs::is_transport_failure(&error) => {
                    return Err(
                        CoreError::new(ErrorCode::Unknown, "Could not inspect Git hook")
                            .with_details(error.to_string()),
                    );
                }
                Err(_) => continue,
            };
            if !metadata.is_file() {
                continue;
            }
            let mode = (metadata.mode() != 0).then_some(metadata.mode());
            let Some(classified) = classify_hook_entry(&file_name, mode, platform, editable) else {
                continue;
            };
            hooks.push(GitHookEntry {
                name: classified.name,
                path: path.to_string_lossy().into_owned(),
                status: classified.status,
                executable: classified.executable,
                enabled: classified.enabled,
                toggleable: classified.toggleable,
                standard: classified.standard,
                size_bytes: metadata.len(),
            });
        }
    }
    sort_hooks(&mut hooks);

    Ok(GitHooksResponse {
        directory: resolved.directory.to_string_lossy().into_owned(),
        directory_exists,
        source: resolved.source,
        configured_path: resolved.configured_path,
        editable,
        read_only_reason: read_only_reason.map(str::to_string),
        hooks,
    })
}

/// Enables or disables one hook in the repository's default hooks directory.
pub fn set_hook_enabled(request: GitSetHookEnabledRequest) -> Result<GitHookEntry, CoreError> {
    let root = validate_root(&request.root)?;
    let name = validate_hook_name(&request.name)?.to_string();
    let _lease = operation_lease::OperationLease::acquire(
        &root,
        "setHookEnabled",
        &[operation_lease::Claim::Hooks],
    )?;

    let resolved = resolve_hooks_directory(&root)?;
    let (editable, read_only_reason) =
        editability_for_source(resolved.source, lithe_workspace::is_remote());
    if !editable {
        let reason = match read_only_reason {
            Some("remoteWorkspace") => "Git hooks in remote workspaces are read-only",
            Some("customHooksPath") => "Git hooks managed by core.hooksPath are read-only",
            _ => "Git hooks in this repository are read-only",
        };
        return Err(CoreError::new(ErrorCode::InvalidRequest, reason));
    }

    if !fs::is_dir(&resolved.directory).unwrap_or(false) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git hooks directory does not exist",
        ));
    }
    let canonical_dir = fs::canonicalize(&resolved.directory).map_err(|error| {
        CoreError::new(ErrorCode::Unknown, "Could not resolve Git hooks directory")
            .with_details(error.to_string())
    })?;

    let active_path = resolved.directory.join(&name);
    let disabled_path = resolved.directory.join(format!("{name}{DISABLED_SUFFIX}"));
    let active_exists = inspect_regular_hook_file(&canonical_dir, &active_path)?;
    let disabled_exists = inspect_regular_hook_file(&canonical_dir, &disabled_path)?;

    if !active_exists && !disabled_exists {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            format!("Git hook '{name}' was not found"),
        ));
    }

    let final_path = match Platform::HOST {
        Platform::Unix => {
            if request.enabled {
                if active_exists {
                    add_execute_bits(&active_path).map_err(hook_io_error)?;
                } else {
                    fs::rename(&disabled_path, &active_path).map_err(hook_io_error)?;
                    add_execute_bits(&active_path).map_err(hook_io_error)?;
                }
                active_path
            } else if active_exists {
                clear_execute_bits(&active_path).map_err(hook_io_error)?;
                active_path
            } else {
                disabled_path
            }
        }
        Platform::Windows => {
            if request.enabled {
                if disabled_exists {
                    if active_exists {
                        return Err(CoreError::new(
                            ErrorCode::InvalidRequest,
                            format!(
                                "Cannot enable hook '{name}' because an active hook with the same name already exists"
                            ),
                        ));
                    }
                    fs::rename(&disabled_path, &active_path).map_err(hook_io_error)?;
                }
                active_path
            } else if active_exists {
                if disabled_exists {
                    return Err(CoreError::new(
                        ErrorCode::InvalidRequest,
                        format!(
                            "Cannot disable hook '{name}' because '{name}{DISABLED_SUFFIX}' already exists"
                        ),
                    ));
                }
                fs::rename(&active_path, &disabled_path).map_err(hook_io_error)?;
                disabled_path
            } else {
                disabled_path
            }
        }
    };

    let file_name = final_path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| CoreError::new(ErrorCode::Unknown, "Invalid hook file name"))?;
    let metadata = fs::metadata(&final_path).map_err(hook_io_error)?;
    let mode = (metadata.mode() != 0).then_some(metadata.mode());
    let classified = classify_hook_entry(file_name, mode, Platform::HOST, true)
        .ok_or_else(|| CoreError::new(ErrorCode::Unknown, "Could not classify updated hook"))?;
    Ok(GitHookEntry {
        name: classified.name,
        path: final_path.to_string_lossy().into_owned(),
        status: classified.status,
        executable: classified.executable,
        enabled: classified.enabled,
        toggleable: classified.toggleable,
        standard: classified.standard,
        size_bytes: metadata.len(),
    })
}

struct ResolvedHooksDirectory {
    directory: PathBuf,
    source: GitHooksSource,
    configured_path: Option<String>,
}

fn resolve_hooks_directory(root: &str) -> Result<ResolvedHooksDirectory, CoreError> {
    let directory = git_path(root, "hooks")?;
    let (source, configured_path) = read_hooks_path_config(root)?;
    Ok(ResolvedHooksDirectory {
        directory,
        source,
        configured_path,
    })
}

fn read_hooks_path_config(root: &str) -> Result<(GitHooksSource, Option<String>), CoreError> {
    let args = [
        "config".to_string(),
        "--null".to_string(),
        "--show-scope".to_string(),
        "--show-origin".to_string(),
        "--get-all".to_string(),
        "core.hooksPath".to_string(),
    ];
    let output = capture_git_with_options(root, &args, None, true)?;
    if output.exit_code == 1 {
        return Ok((GitHooksSource::Default, None));
    }
    if output.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Could not inspect core.hooksPath")
                .with_details(String::from_utf8_lossy(&output.stderr).into_owned()),
        );
    }
    parse_hooks_path_config(&output.stdout)
}

fn parse_hooks_path_config(bytes: &[u8]) -> Result<(GitHooksSource, Option<String>), CoreError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CoreError::new(ErrorCode::ParseFailed, "core.hooksPath is not valid UTF-8"))?;
    let parts: Vec<&str> = text.split_terminator('\0').collect();
    if parts.is_empty() {
        return Ok((GitHooksSource::Default, None));
    }
    if !parts.len().is_multiple_of(3) {
        return Err(CoreError::new(
            ErrorCode::ParseFailed,
            "Git configuration provenance for core.hooksPath is malformed",
        ));
    }
    let last = &parts[parts.len() - 3..];
    let scope = match last[0] {
        "local" => GitHooksSource::RepositoryConfig,
        "global" => GitHooksSource::GlobalConfig,
        "system" => GitHooksSource::SystemConfig,
        "worktree" => GitHooksSource::WorktreeConfig,
        _ => GitHooksSource::Unknown,
    };
    let value = last[2].to_string();
    Ok((scope, Some(value)))
}

fn inspect_regular_hook_file(canonical_dir: &Path, candidate: &Path) -> Result<bool, CoreError> {
    let symlink_meta = match fs::symlink_metadata(candidate) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(hook_io_error(error)),
    };
    if symlink_meta.file_type().is_symlink() {
        let target = fs::canonicalize(candidate).map_err(|_| {
            CoreError::new(
                ErrorCode::InvalidRequest,
                "Git hook symbolic link target could not be resolved",
            )
        })?;
        if !target.starts_with(canonical_dir) {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Git hook symbolic link points outside the hooks directory",
            ));
        }
    }
    let meta = fs::metadata(candidate).map_err(hook_io_error)?;
    if !meta.is_file() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git hook path is not a regular file",
        ));
    }
    Ok(true)
}

fn hook_io_error(error: std::io::Error) -> CoreError {
    CoreError::new(ErrorCode::Unknown, "Could not update Git hook").with_details(error.to_string())
}

/// Validates a canonical hook name at the request boundary.
pub(crate) fn validate_hook_name(name: &str) -> Result<&str, CoreError> {
    if name.is_empty()
        || name != name.trim()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0'])
        || name.chars().any(char::is_control)
        || name.ends_with(SAMPLE_SUFFIX)
        || name.ends_with(DISABLED_SUFFIX)
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git hook name",
        ));
    }
    Ok(name)
}

/// Pure rule deciding whether hooks in a resolved directory can be toggled by Lithe.
pub(crate) const fn editability_for_source(
    source: GitHooksSource,
    is_remote: bool,
) -> (bool, Option<&'static str>) {
    if is_remote {
        return (false, Some("remoteWorkspace"));
    }
    if !matches!(source, GitHooksSource::Default) {
        return (false, Some("customHooksPath"));
    }
    (true, None)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClassifiedHook {
    pub(crate) name: String,
    pub(crate) status: GitHookStatus,
    pub(crate) executable: bool,
    pub(crate) enabled: bool,
    pub(crate) toggleable: bool,
    pub(crate) standard: bool,
}

/// Pure platform-parameterized classification of one file inside the hooks directory.
pub(crate) fn classify_hook_entry(
    file_name: &str,
    unix_mode: Option<u32>,
    platform: Platform,
    directory_editable: bool,
) -> Option<ClassifiedHook> {
    if file_name.is_empty() || file_name.starts_with('.') {
        return None;
    }
    if file_name.ends_with(SAMPLE_SUFFIX) {
        let base = file_name.strip_suffix(SAMPLE_SUFFIX).unwrap_or(file_name);
        return Some(ClassifiedHook {
            name: file_name.to_string(),
            status: GitHookStatus::Sample,
            executable: false,
            enabled: false,
            toggleable: false,
            standard: is_standard_hook(base),
        });
    }
    if let Some(base) = file_name.strip_suffix(DISABLED_SUFFIX) {
        if validate_hook_name(base).is_err() {
            return None;
        }
        return Some(ClassifiedHook {
            name: base.to_string(),
            status: GitHookStatus::DisabledBySuffix,
            executable: false,
            enabled: false,
            toggleable: directory_editable,
            standard: is_standard_hook(base),
        });
    }
    if validate_hook_name(file_name).is_err() {
        return None;
    }
    let (status, executable, enabled) = match platform {
        Platform::Unix => {
            let exec = unix_mode.is_some_and(mode_is_executable);
            if exec {
                (GitHookStatus::Active, true, true)
            } else {
                (GitHookStatus::DisabledByPermission, false, false)
            }
        }
        Platform::Windows => (GitHookStatus::Active, true, true),
    };
    Some(ClassifiedHook {
        name: file_name.to_string(),
        status,
        executable,
        enabled,
        toggleable: directory_editable,
        standard: is_standard_hook(file_name),
    })
}

fn is_standard_hook(name: &str) -> bool {
    STANDARD_CLIENT_HOOKS.contains(&name)
}

fn standard_hook_rank(name: &str) -> Option<usize> {
    STANDARD_CLIENT_HOOKS
        .iter()
        .position(|candidate| *candidate == name)
}

fn sort_hooks(hooks: &mut [GitHookEntry]) {
    hooks.sort_by(|left, right| {
        let left_sample = left.status == GitHookStatus::Sample;
        let right_sample = right.status == GitHookStatus::Sample;
        left_sample
            .cmp(&right_sample)
            .then_with(|| {
                let left_rank = standard_hook_rank(&left.name).unwrap_or(usize::MAX);
                let right_rank = standard_hook_rank(&right.name).unwrap_or(usize::MAX);
                left_rank.cmp(&right_rank)
            })
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.path.cmp(&right.path))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_unix_and_windows_hooks_as_data() {
        let unix_exec =
            classify_hook_entry("pre-commit", Some(0o100_755), Platform::Unix, true).unwrap();
        assert_eq!(unix_exec.status, GitHookStatus::Active);
        assert!(unix_exec.executable);
        assert!(unix_exec.enabled);
        assert!(unix_exec.toggleable);
        assert!(unix_exec.standard);

        let unix_noexec =
            classify_hook_entry("pre-commit", Some(0o100_644), Platform::Unix, true).unwrap();
        assert_eq!(unix_noexec.status, GitHookStatus::DisabledByPermission);
        assert!(!unix_noexec.executable);
        assert!(!unix_noexec.enabled);
        assert!(unix_noexec.toggleable);

        let win_active = classify_hook_entry("pre-push", None, Platform::Windows, true).unwrap();
        assert_eq!(win_active.status, GitHookStatus::Active);
        assert!(win_active.executable);
        assert!(win_active.enabled);
        assert!(win_active.toggleable);
        assert!(win_active.standard);

        for platform in Platform::ALL {
            let disabled =
                classify_hook_entry("commit-msg.lithe-disabled", None, platform, true).unwrap();
            assert_eq!(disabled.name, "commit-msg");
            assert_eq!(disabled.status, GitHookStatus::DisabledBySuffix);
            assert!(!disabled.executable);
            assert!(!disabled.enabled);
            assert!(disabled.toggleable);

            let sample =
                classify_hook_entry("pre-commit.sample", Some(0o755), platform, true).unwrap();
            assert_eq!(sample.name, "pre-commit.sample");
            assert_eq!(sample.status, GitHookStatus::Sample);
            assert!(!sample.enabled);
            assert!(!sample.toggleable);
            assert!(sample.standard);

            let readonly = classify_hook_entry("pre-commit", Some(0o755), platform, false).unwrap();
            assert!(!readonly.toggleable);
        }
    }

    #[test]
    fn editability_protects_custom_hooks_path_and_remote_workspaces() {
        assert_eq!(
            editability_for_source(GitHooksSource::Default, false),
            (true, None)
        );
        assert_eq!(
            editability_for_source(GitHooksSource::Default, true),
            (false, Some("remoteWorkspace"))
        );
        for source in [
            GitHooksSource::RepositoryConfig,
            GitHooksSource::GlobalConfig,
            GitHooksSource::SystemConfig,
            GitHooksSource::WorktreeConfig,
            GitHooksSource::Unknown,
        ] {
            assert_eq!(
                editability_for_source(source, false),
                (false, Some("customHooksPath"))
            );
        }
    }

    #[test]
    fn validates_hook_names_at_boundary() {
        assert!(validate_hook_name("pre-commit").is_ok());
        assert!(validate_hook_name("custom_hook").is_ok());
        for invalid in [
            "",
            " ",
            " pre-commit",
            "pre-commit ",
            ".",
            "..",
            "../pre-commit",
            "sub/pre-commit",
            "sub\\pre-commit",
            "pre-commit\n",
            "pre-commit.sample",
            "pre-commit.lithe-disabled",
        ] {
            assert!(
                validate_hook_name(invalid).is_err(),
                "expected invalid: {invalid:?}"
            );
        }
    }

    #[test]
    fn parses_nul_separated_hooks_path_provenance() {
        let bytes = b"global\0file:/home/u/.gitconfig\0/opt/global-hooks\0local\0file:.git/config\0.husky\0";
        let (source, value) = parse_hooks_path_config(bytes).unwrap();
        assert_eq!(source, GitHooksSource::RepositoryConfig);
        assert_eq!(value.as_deref(), Some(".husky"));
    }
}
