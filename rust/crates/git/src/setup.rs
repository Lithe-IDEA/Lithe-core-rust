//! Repository initialization, commit identity, and commit signing configuration.

use super::{capture_git_with_environment, validate_root, CoreError, ErrorCode, GitProcessOutput};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

// Git's config lock protects against external writers; this lock also orders
// initialization and identity writes originating in different Lithe windows.
static SETUP_WRITER: Mutex<()> = Mutex::new(());
const MAX_IDENTITY_BYTES: usize = 1024;
const MAX_SIGNING_KEY_BYTES: usize = 2048;
const MAX_SSH_PUBKEY_PREVIEW_BYTES: usize = 4096;
const GPG_LIST_TIMEOUT: Duration = Duration::from_secs(2);

/// Persistent config scope selected explicitly in Settings.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum GitIdentityScope {
    #[default]
    Local,
    Global,
}

impl GitIdentityScope {
    fn flag(self) -> &'static str {
        match self {
            Self::Local => "--local",
            Self::Global => "--global",
        }
    }
}

/// Existing workspace directory and the config scope to inspect.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSetupRequest {
    pub(crate) root: String,
    #[serde(default)]
    pub(crate) scope: GitIdentityScope,
    /// When true, probes read-only GPG secret key metadata and `~/.ssh/*.pub` files.
    #[serde(default)]
    pub(crate) include_signing_keys: bool,
}

/// Narrowly allowlisted commit identity and signing keys; arbitrary Git config is not exposed.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GitIdentityKey {
    /// Author name (`user.name`).
    Name,
    /// Author email (`user.email`).
    Email,
    /// Commit signing switch (`commit.gpgsign`).
    GpgSign,
    /// Commit signing format (`gpg.format`: `openpgp`, `ssh`, or `x509`).
    GpgFormat,
    /// Commit signing key identifier or public key path (`user.signingkey`).
    SigningKey,
}

impl GitIdentityKey {
    fn config_key(self) -> &'static str {
        match self {
            Self::Name => "user.name",
            Self::Email => "user.email",
            Self::GpgSign => "commit.gpgsign",
            Self::GpgFormat => "gpg.format",
            Self::SigningKey => "user.signingkey",
        }
    }
}

/// A read-only GPG or SSH signing key candidate discovered on the local host.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitSigningKeyCandidate {
    /// Git `gpg.format` value this candidate applies to (`"openpgp"` or `"ssh"`).
    pub format: String,
    /// Value written to `user.signingkey` (GPG long key ID or SSH `.pub` file path).
    pub key_id: String,
    /// Human-readable label shown in Settings (key ID + UID, or filename + comment).
    pub label: String,
}

/// Baseline configured value observed when the settings page loaded, used to
/// reject blind overwrites after an external modification to the config file.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitExpectedIdentityValue {
    /// Expected value in the target scope before writing; `None` expects the key to be unset.
    pub value: Option<String>,
}

/// Source scope and file reported by Git for an effective configuration value.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitConfigOrigin {
    /// Git config scope name (for example `"local"`, `"global"`, `"system"`, `"command"`).
    pub scope: String,
    /// Configuration file path reported by Git, with its `"file:"` prefix removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// A single atomic Git config edit. Null removes the selected scope's override.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitConfigureIdentityRequest {
    pub(crate) root: String,
    pub(crate) scope: GitIdentityScope,
    pub(crate) key: GitIdentityKey,
    pub(crate) value: Option<String>,
    /// Optional read baseline checked under the setup lock before writing.
    #[serde(default)]
    pub(crate) expected: Option<GitExpectedIdentityValue>,
    /// When true, includes read-only signing key candidates in the re-inspected response.
    #[serde(default)]
    pub(crate) include_signing_keys: bool,
}

/// Repository state is independent of history filters; effective values include
/// Git's normal config inheritance while configured values exclude includes.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSetupResponse {
    /// True when `root` is inside a Git working tree.
    pub is_repository: bool,
    /// True when the repository has at least one commit on `HEAD`.
    pub has_commits: bool,
    /// Current branch name, or `None` when detached or outside a repository.
    pub branch: Option<String>,
    /// Config scope reflected by `configured_*` fields and `target_file`.
    pub scope: GitIdentityScope,
    /// Explicitly configured `user.name` in `scope`.
    pub configured_name: Option<String>,
    /// Explicitly configured `user.email` in `scope`.
    pub configured_email: Option<String>,
    /// Effective `user.name` resolved across Git's config precedence.
    pub effective_name: Option<String>,
    /// Effective `user.email` resolved across Git's config precedence.
    pub effective_email: Option<String>,
    /// Source scope and file of `effective_name`, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_name_origin: Option<GitConfigOrigin>,
    /// Source scope and file of `effective_email`, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_email_origin: Option<GitConfigOrigin>,
    /// Explicitly configured `commit.gpgsign` in `scope`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configured_gpg_sign: Option<String>,
    /// Effective `commit.gpgsign` normalized to `"true"` / `"false"` when valid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_gpg_sign: Option<String>,
    /// Source scope and file of `effective_gpg_sign`, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_gpg_sign_origin: Option<GitConfigOrigin>,
    /// Explicitly configured `gpg.format` in `scope`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configured_gpg_format: Option<String>,
    /// Effective `gpg.format` (`"openpgp"`, `"ssh"`, `"x509"`), or `None` for Git's default (`openpgp`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_gpg_format: Option<String>,
    /// Source scope and file of `effective_gpg_format`, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_gpg_format_origin: Option<GitConfigOrigin>,
    /// Explicitly configured `user.signingkey` in `scope`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configured_signing_key: Option<String>,
    /// Effective `user.signingkey` resolved across Git's config precedence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_signing_key: Option<String>,
    /// Source scope and file of `effective_signing_key`, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_signing_key_origin: Option<GitConfigOrigin>,
    /// Read-only GPG and SSH signing key candidates discovered when requested.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_signing_keys: Vec<GitSigningKeyCandidate>,
    /// Target config file path that edits in `scope` write to, when resolvable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_file: Option<String>,
}

fn git(root: &str, arguments: &[&str]) -> Result<GitProcessOutput, CoreError> {
    if arguments.first() == Some(&"init")
        || arguments
            .iter()
            .any(|arg| matches!(*arg, "--replace-all" | "--unset-all"))
    {
        return super::capture_git_process(
            root,
            &arguments.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            None,
            false,
            &[("LC_ALL".into(), "C".into())],
            true,
        );
    }
    capture_git_with_environment(
        root,
        &arguments.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        None,
        false,
        &[("LC_ALL".into(), "C".into())],
    )
}

fn failed(output: &GitProcessOutput) -> CoreError {
    CoreError::new(ErrorCode::ProcessFailed, "Git setup operation failed")
        .with_details(String::from_utf8_lossy(&output.stderr).into_owned())
}

fn text(bytes: &[u8]) -> Result<String, CoreError> {
    String::from_utf8(bytes.to_vec())
        .map_err(|_| CoreError::new(ErrorCode::ProcessFailed, "Git identity is not valid UTF-8"))
}

fn is_repository(root: &str) -> Result<bool, CoreError> {
    let output = git(root, &["rev-parse", "--is-inside-work-tree"])?;
    if output.exit_code == 0 {
        if output.stdout == b"true\n" {
            return Ok(true);
        }
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git setup requires a working directory, not a bare repository",
        ));
    }
    // Do not treat unsafe ownership, malformed config or unreadable metadata as
    // an invitation to reinitialize an existing repository.
    if String::from_utf8_lossy(&output.stderr).contains("not a git repository") {
        return Ok(false);
    }
    Err(failed(&output))
}

fn config_value(
    root: &str,
    scope: Option<GitIdentityScope>,
    key: &str,
) -> Result<Option<String>, CoreError> {
    let mut arguments = vec!["config"];
    if let Some(scope) = scope {
        arguments.extend([scope.flag(), "--no-includes"]);
    }
    arguments.extend(["--null", "--get", "--", key]);
    let output = git(root, &arguments)?;
    match output.exit_code {
        0 => Ok(Some(
            text(&output.stdout)?.trim_end_matches('\0').to_string(),
        )),
        1 => Ok(None),
        _ => Err(failed(&output)),
    }
}

fn config_bool_value(
    root: &str,
    scope: GitIdentityScope,
    key: &str,
) -> Result<Option<String>, CoreError> {
    let output = git(
        root,
        &[
            "config",
            scope.flag(),
            "--no-includes",
            "--type=bool",
            "--null",
            "--get",
            "--",
            key,
        ],
    )?;
    match output.exit_code {
        0 => Ok(Some(
            text(&output.stdout)?.trim_end_matches('\0').to_string(),
        )),
        1 => Ok(None),
        // Malformed boolean in user config must not break inspecting the rest of the page.
        _ => config_value(root, Some(scope), key),
    }
}

fn parse_origin(raw_scope: &str, raw_origin: &str) -> GitConfigOrigin {
    let file = raw_origin
        .strip_prefix("file:")
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    GitConfigOrigin {
        scope: raw_scope.to_string(),
        file,
    }
}

fn config_value_with_origin(
    root: &str,
    key: &str,
) -> Result<(Option<String>, Option<GitConfigOrigin>), CoreError> {
    let output = git(
        root,
        &[
            "config",
            "--show-scope",
            "--show-origin",
            "--null",
            "--get",
            "--",
            key,
        ],
    )?;
    match output.exit_code {
        0 => {
            let decoded = text(&output.stdout)?;
            let mut parts = decoded.split('\0');
            let Some(scope) = parts.next() else {
                return Ok((None, None));
            };
            let Some(origin) = parts.next() else {
                return Ok((None, None));
            };
            let Some(value) = parts.next() else {
                return Ok((None, None));
            };
            Ok((Some(value.to_string()), Some(parse_origin(scope, origin))))
        }
        1 => Ok((None, None)),
        _ => Err(failed(&output)),
    }
}

fn target_config_file(
    root: &str,
    scope: GitIdentityScope,
    is_repository: bool,
    origins: &[Option<&GitConfigOrigin>],
) -> Option<String> {
    match scope {
        GitIdentityScope::Local => {
            if !is_repository {
                return None;
            }
            let output = git(
                root,
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-path",
                    "config",
                ],
            )
            .ok()?;
            if output.exit_code != 0 {
                return None;
            }
            let path = String::from_utf8(output.stdout).ok()?;
            let trimmed = path.trim_end_matches(['\r', '\n']);
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        GitIdentityScope::Global => {
            for origin in origins.iter().flatten() {
                if origin.scope == "global" {
                    if let Some(file) = &origin.file {
                        return Some(file.clone());
                    }
                }
            }
            if let Ok(output) = git(
                root,
                &["config", "--global", "--show-origin", "--null", "--list"],
            ) {
                if output.exit_code == 0 {
                    if let Ok(decoded) = String::from_utf8(output.stdout) {
                        if let Some(first_origin) = decoded.split('\0').next() {
                            if let Some(file) = first_origin
                                .strip_prefix("file:")
                                .filter(|path| !path.is_empty())
                            {
                                return Some(file.to_string());
                            }
                        }
                    }
                }
            }
            if let Ok(explicit) = std::env::var("GIT_CONFIG_GLOBAL") {
                if !explicit.is_empty() {
                    return Some(explicit);
                }
            }
            if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
                if !xdg.is_empty() {
                    let candidate = std::path::PathBuf::from(xdg).join("git").join("config");
                    if candidate.exists() {
                        return Some(candidate.to_string_lossy().into_owned());
                    }
                }
            }
            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
            Some(
                std::path::PathBuf::from(home)
                    .join(".gitconfig")
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }
}

fn config_bool_with_origin(
    root: &str,
    key: &str,
) -> Result<(Option<String>, Option<GitConfigOrigin>), CoreError> {
    let output = git(
        root,
        &[
            "config",
            "--show-scope",
            "--show-origin",
            "--type=bool",
            "--null",
            "--get",
            "--",
            key,
        ],
    )?;
    match output.exit_code {
        0 => {
            let decoded = text(&output.stdout)?;
            let mut parts = decoded.split('\0');
            let Some(scope) = parts.next() else {
                return Ok((None, None));
            };
            let Some(origin) = parts.next() else {
                return Ok((None, None));
            };
            let Some(value) = parts.next() else {
                return Ok((None, None));
            };
            Ok((Some(value.to_string()), Some(parse_origin(scope, origin))))
        }
        1 => Ok((None, None)),
        // Malformed boolean in user config must not break inspecting the rest of the page.
        _ => config_value_with_origin(root, key),
    }
}

fn unescape_gpg_colon_text(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() && bytes[i + 1] == b'x' {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 2] as char).to_digit(16),
                (bytes[i + 3] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses `gpg --list-secret-keys --keyid-format=long --with-colons` output into
/// deterministic signing key candidates without touching private key material.
fn parse_gpg_secret_keys_colons(stdout: &str) -> Vec<GitSigningKeyCandidate> {
    let mut keys: Vec<(String, Option<String>)> = Vec::new();
    let mut active_index: Option<usize> = None;
    for line in stdout.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        match fields.first().copied() {
            Some("sec") => {
                let validity = fields.get(1).copied().unwrap_or_default();
                let key_id = fields.get(4).copied().unwrap_or_default().trim();
                // Skip revoked, expired, disabled, or invalid secret keys.
                if key_id.is_empty() || matches!(validity, "r" | "e" | "d" | "i" | "n") {
                    active_index = None;
                    continue;
                }
                if !keys.iter().any(|(existing, _)| existing == key_id) {
                    keys.push((key_id.to_string(), None));
                    active_index = Some(keys.len() - 1);
                } else {
                    active_index = None;
                }
            }
            Some("uid") => {
                if let Some(index) = active_index {
                    let validity = fields.get(1).copied().unwrap_or_default();
                    if matches!(validity, "r" | "e" | "d" | "i") {
                        continue;
                    }
                    if keys[index].1.is_none() {
                        let uid =
                            unescape_gpg_colon_text(fields.get(9).copied().unwrap_or_default());
                        let trimmed = uid.trim();
                        if !trimmed.is_empty() {
                            keys[index].1 = Some(trimmed.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    keys.into_iter()
        .map(|(key_id, uid)| {
            let label = match uid {
                Some(uid) => format!("{key_id} · {uid}"),
                None => key_id.clone(),
            };
            GitSigningKeyCandidate {
                format: "openpgp".into(),
                key_id,
                label,
            }
        })
        .collect()
}

fn discover_gpg_signing_keys(root: &str) -> Vec<GitSigningKeyCandidate> {
    if lithe_workspace::is_remote() || !crate::execution_policy::current().project_code_allowed {
        return Vec::new();
    }
    // Never read `gpg.program` from repository-local `.git/config`, which is controlled by
    // untrusted repository contents (#2208). Only user-global configuration may override `gpg`.
    let program = config_value(root, Some(GitIdentityScope::Global), "gpg.program")
        .ok()
        .flatten()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "gpg".into());
    let mut command = Command::new(program);
    command.args([
        "--batch",
        "--no-tty",
        "--list-secret-keys",
        "--keyid-format=long",
        "--with-colons",
    ]);
    command.env("LC_ALL", "C");
    let deadline = Instant::now() + GPG_LIST_TIMEOUT;
    let outcome = lithe_git_host::run(
        &mut command,
        None,
        || lithe_protocol::cancellation::check().is_err() || Instant::now() >= deadline,
        || {},
        |_, _| {},
    );
    if outcome.failure.is_some() || !outcome.status.is_some_and(|status| status.success()) {
        return Vec::new();
    }
    parse_gpg_secret_keys_colons(&String::from_utf8_lossy(&outcome.stdout))
}

/// Scans only `.pub` files inside `dir` (never private keys) for SSH signing candidates.
fn discover_ssh_public_keys_in(dir: &Path) -> Vec<GitSigningKeyCandidate> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<std::path::PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pub"))
        })
        .collect();
    paths.sort();

    let mut candidates = Vec::new();
    for path in paths {
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        let mut buf = Vec::new();
        if file
            .take(MAX_SSH_PUBKEY_PREVIEW_BYTES as u64)
            .read_to_end(&mut buf)
            .is_err()
        {
            continue;
        }
        let Ok(content) = std::str::from_utf8(&buf) else {
            continue;
        };
        let Some(first_line) = content.lines().find(|line| !line.trim().is_empty()) else {
            continue;
        };
        let mut parts = first_line.split_whitespace();
        let Some(algorithm) = parts.next() else {
            continue;
        };
        if !(algorithm.starts_with("ssh-")
            || algorithm.starts_with("ecdsa-sha2-")
            || algorithm.starts_with("sk-ssh-")
            || algorithm.starts_with("sk-ecdsa-"))
        {
            continue;
        }
        // Require a key body token after the algorithm prefix.
        if parts.next().is_none() {
            continue;
        }
        let comment = parts.collect::<Vec<_>>().join(" ");
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let label = if comment.is_empty() {
            format!("{file_name} · {algorithm}")
        } else {
            format!("{file_name} · {comment}")
        };
        candidates.push(GitSigningKeyCandidate {
            format: "ssh".into(),
            key_id: path.to_string_lossy().into_owned(),
            label,
        });
    }
    candidates
}

fn discover_signing_keys(root: &str) -> Vec<GitSigningKeyCandidate> {
    let mut candidates = discover_gpg_signing_keys(root);
    if !lithe_workspace::is_remote() {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            candidates.extend(discover_ssh_public_keys_in(
                &std::path::PathBuf::from(home).join(".ssh"),
            ));
        }
    }
    candidates
}

fn validate_and_normalize_value(key: GitIdentityKey, raw: &str) -> Result<String, CoreError> {
    match key {
        GitIdentityKey::Name | GitIdentityKey::Email => {
            if raw.trim().is_empty()
                || raw.len() > MAX_IDENTITY_BYTES
                || raw.chars().any(|c| c.is_control() || c == '<' || c == '>')
            {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Enter a nonempty Git identity without control characters or angle brackets",
                ));
            }
            Ok(raw.to_string())
        }
        GitIdentityKey::GpgSign => match raw.trim().to_ascii_lowercase().as_str() {
            "true" => Ok("true".into()),
            "false" => Ok("false".into()),
            _ => Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Commit signing must be true or false",
            )),
        },
        GitIdentityKey::GpgFormat => match raw.trim().to_ascii_lowercase().as_str() {
            "openpgp" => Ok("openpgp".into()),
            "ssh" => Ok("ssh".into()),
            "x509" => Ok("x509".into()),
            _ => Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Signing format must be openpgp, ssh, or x509",
            )),
        },
        GitIdentityKey::SigningKey => {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || trimmed.len() > MAX_SIGNING_KEY_BYTES
                || trimmed.chars().any(char::is_control)
                || trimmed.to_ascii_uppercase().contains("PRIVATE KEY")
            {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Enter a valid GPG key ID or SSH public key path; private keys are not allowed",
                ));
            }
            Ok(trimmed.to_string())
        }
    }
}

/// Inspect empty repositories without treating an unborn HEAD as a Git failure.
pub fn inspect(request: GitSetupRequest) -> Result<GitSetupResponse, CoreError> {
    let root = validate_root(&request.root)?;
    let is_repository = is_repository(&root)?;
    let (has_commits, branch) = if is_repository {
        let head = git(&root, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
        if head.exit_code != 0 && head.exit_code != 1 {
            return Err(failed(&head));
        }
        let branch = git(&root, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
        if branch.exit_code != 0 && branch.exit_code != 1 {
            return Err(failed(&branch));
        }
        (
            head.exit_code == 0,
            (branch.exit_code == 0)
                .then(|| text(&branch.stdout))
                .transpose()?
                .map(|s| s.trim_end().to_string()),
        )
    } else {
        (false, None)
    };
    let can_read_scope = is_repository || request.scope == GitIdentityScope::Global;
    let (effective_name, effective_name_origin) = config_value_with_origin(&root, "user.name")?;
    let (effective_email, effective_email_origin) = config_value_with_origin(&root, "user.email")?;
    let (effective_gpg_sign, effective_gpg_sign_origin) =
        config_bool_with_origin(&root, "commit.gpgsign")?;
    let (effective_gpg_format, effective_gpg_format_origin) =
        config_value_with_origin(&root, "gpg.format")?;
    let effective_gpg_format = effective_gpg_format.map(|value| value.trim().to_ascii_lowercase());
    let (effective_signing_key, effective_signing_key_origin) =
        config_value_with_origin(&root, "user.signingkey")?;
    let target_file = target_config_file(
        &root,
        request.scope,
        is_repository,
        &[
            effective_name_origin.as_ref(),
            effective_email_origin.as_ref(),
            effective_gpg_sign_origin.as_ref(),
            effective_gpg_format_origin.as_ref(),
            effective_signing_key_origin.as_ref(),
        ],
    );
    let available_signing_keys = if request.include_signing_keys {
        discover_signing_keys(&root)
    } else {
        Vec::new()
    };
    Ok(GitSetupResponse {
        is_repository,
        has_commits,
        branch,
        scope: request.scope,
        configured_name: if can_read_scope {
            config_value(&root, Some(request.scope), "user.name")?
        } else {
            None
        },
        configured_email: if can_read_scope {
            config_value(&root, Some(request.scope), "user.email")?
        } else {
            None
        },
        effective_name,
        effective_email,
        effective_name_origin,
        effective_email_origin,
        configured_gpg_sign: if can_read_scope {
            config_bool_value(&root, request.scope, "commit.gpgsign")?
        } else {
            None
        },
        effective_gpg_sign,
        effective_gpg_sign_origin,
        configured_gpg_format: if can_read_scope {
            config_value(&root, Some(request.scope), "gpg.format")?
        } else {
            None
        },
        effective_gpg_format,
        effective_gpg_format_origin,
        configured_signing_key: if can_read_scope {
            config_value(&root, Some(request.scope), "user.signingkey")?
        } else {
            None
        },
        effective_signing_key,
        effective_signing_key_origin,
        available_signing_keys,
        target_file,
    })
}

/// Initialize only an existing directory outside any repository. Git chooses its
/// initial branch from normal configuration; no files are staged or committed.
pub fn initialize(request: GitSetupRequest) -> Result<GitSetupResponse, CoreError> {
    let root = validate_root(&request.root)?;
    let _writer = SETUP_WRITER
        .lock()
        .map_err(|_| CoreError::new(ErrorCode::ProcessFailed, "Git setup is unavailable"))?;
    if is_repository(&root)? {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "This folder already belongs to a Git repository",
        ));
    }
    let result = git(&root, &["init"])?;
    if result.exit_code != 0 {
        return Err(failed(&result));
    }
    inspect(request)
}

/// Save one identity or commit-signing field through Git's atomic config writer.
/// Each field has a separate UI action, so a second field cannot silently fail after a partial save.
pub fn configure_identity(
    request: GitConfigureIdentityRequest,
) -> Result<GitSetupResponse, CoreError> {
    let root = validate_root(&request.root)?;
    let normalized_value = request
        .value
        .as_deref()
        .map(|value| validate_and_normalize_value(request.key, value))
        .transpose()?;
    let _writer = SETUP_WRITER
        .lock()
        .map_err(|_| CoreError::new(ErrorCode::ProcessFailed, "Git setup is unavailable"))?;
    let repository = is_repository(&root)?;
    if request.scope == GitIdentityScope::Local && !repository {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Initialize a repository before saving repository-specific identity",
        ));
    }
    let _lease = if repository {
        Some(super::operation_lease::OperationLease::acquire(
            &root,
            "configureIdentity",
            &[match request.scope {
                GitIdentityScope::Local => super::operation_lease::Claim::Config,
                GitIdentityScope::Global => super::operation_lease::Claim::UserConfig,
            }],
        )?)
    } else {
        None
    };
    if let Some(expected) = &request.expected {
        let current = if matches!(request.key, GitIdentityKey::GpgSign) {
            config_bool_value(&root, request.scope, request.key.config_key())?
        } else {
            config_value(&root, Some(request.scope), request.key.config_key())?
        };
        if current != expected.value {
            return Err(CoreError::new(
                ErrorCode::GitIdentityChanged,
                "Git identity configuration changed externally; reload before saving",
            ));
        }
    }
    let mut arguments = vec!["config", request.scope.flag()];
    arguments.push(if normalized_value.is_some() {
        "--replace-all"
    } else {
        "--unset-all"
    });
    arguments.extend(["--", request.key.config_key()]);
    if let Some(value) = &normalized_value {
        arguments.push(value);
    }
    let output = git(&root, &arguments)?;
    if output.exit_code != 0 && !(normalized_value.is_none() && output.exit_code == 5) {
        return Err(failed(&output));
    }
    inspect(GitSetupRequest {
        root,
        scope: request.scope,
        include_signing_keys: request.include_signing_keys,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    struct TempRepo(std::path::PathBuf);
    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn init_repo() -> TempRepo {
        let path = std::env::temp_dir().join(format!(
            "lithe-git-setup-{}-{}",
            std::process::id(),
            crate::TEMPORARY_INDEX_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        let root = path.to_string_lossy().into_owned();
        let out = crate::command(crate::GitCommandRequest {
            root,
            arguments: vec!["init".into(), "-q".into()],
            input: None,
        })
        .unwrap();
        assert_eq!(out.exit_code, 0, "git init failed: {}", out.output);
        TempRepo(path)
    }

    #[test]
    fn inspect_reports_origin_target_file_and_detects_external_conflict() {
        let repo = init_repo();
        let root = repo.0.to_string_lossy().into_owned();
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));

        // Save an initial local identity from an unset baseline.
        let saved = configure_identity(GitConfigureIdentityRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::Name,
            value: Some("Alice".into()),
            expected: Some(GitExpectedIdentityValue { value: None }),
            include_signing_keys: false,
        })
        .unwrap();
        assert_eq!(saved.configured_name.as_deref(), Some("Alice"));
        assert_eq!(saved.effective_name.as_deref(), Some("Alice"));
        let origin = saved
            .effective_name_origin
            .as_ref()
            .expect("effective_name_origin should be populated");
        assert_eq!(origin.scope, "local");
        assert!(origin
            .file
            .as_deref()
            .is_some_and(|p| p.ends_with("config")));
        assert!(saved
            .target_file
            .as_deref()
            .is_some_and(|p| p.ends_with("config")));

        // Simulate an external writer changing user.name in .git/config.
        let external = crate::command(crate::GitCommandRequest {
            root: root.clone(),
            arguments: vec![
                "config".into(),
                "--local".into(),
                "user.name".into(),
                "External Bob".into(),
            ],
            input: None,
        })
        .unwrap();
        assert_eq!(external.exit_code, 0);

        // Saving with the stale "Alice" baseline must fail with GitIdentityChanged
        // and preserve "External Bob".
        let conflict = configure_identity(GitConfigureIdentityRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::Name,
            value: Some("Stale Charlie".into()),
            expected: Some(GitExpectedIdentityValue {
                value: Some("Alice".into()),
            }),
            include_signing_keys: false,
        })
        .unwrap_err();
        assert!(
            matches!(conflict.code, ErrorCode::GitIdentityChanged),
            "expected GitIdentityChanged, got {conflict:?}"
        );

        let reloaded = inspect(GitSetupRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            include_signing_keys: false,
        })
        .unwrap();
        assert_eq!(reloaded.configured_name.as_deref(), Some("External Bob"));

        // Clearing with the updated baseline removes the local override.
        let reset = configure_identity(GitConfigureIdentityRequest {
            root,
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::Name,
            value: None,
            expected: Some(GitExpectedIdentityValue {
                value: Some("External Bob".into()),
            }),
            include_signing_keys: false,
        })
        .unwrap();
        assert_eq!(reset.configured_name, None);
    }

    #[test]
    fn configure_signing_validates_writes_and_resets_gpg_and_ssh_fields() {
        let repo = init_repo();
        let root = repo.0.to_string_lossy().into_owned();
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));

        // Reject invalid signing values and private keys before touching Git config.
        let bad_bool = configure_identity(GitConfigureIdentityRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::GpgSign,
            value: Some("maybe".into()),
            expected: None,
            include_signing_keys: false,
        })
        .unwrap_err();
        assert!(matches!(bad_bool.code, ErrorCode::InvalidRequest));

        let bad_format = configure_identity(GitConfigureIdentityRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::GpgFormat,
            value: Some("pgp2".into()),
            expected: None,
            include_signing_keys: false,
        })
        .unwrap_err();
        assert!(matches!(bad_format.code, ErrorCode::InvalidRequest));

        let private_key = configure_identity(GitConfigureIdentityRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::SigningKey,
            value: Some("-----BEGIN OPENSSH PRIVATE KEY-----".into()),
            expected: None,
            include_signing_keys: false,
        })
        .unwrap_err();
        assert!(matches!(private_key.code, ErrorCode::InvalidRequest));

        // Configure commit.gpgsign, gpg.format, and user.signingkey in local scope.
        let s1 = configure_identity(GitConfigureIdentityRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::GpgSign,
            value: Some("TRUE".into()),
            expected: Some(GitExpectedIdentityValue { value: None }),
            include_signing_keys: false,
        })
        .unwrap();
        assert_eq!(s1.configured_gpg_sign.as_deref(), Some("true"));
        assert_eq!(s1.effective_gpg_sign.as_deref(), Some("true"));
        assert_eq!(
            s1.effective_gpg_sign_origin
                .as_ref()
                .map(|o| o.scope.as_str()),
            Some("local")
        );

        let s2 = configure_identity(GitConfigureIdentityRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::GpgFormat,
            value: Some("SSH".into()),
            expected: Some(GitExpectedIdentityValue { value: None }),
            include_signing_keys: false,
        })
        .unwrap();
        assert_eq!(s2.configured_gpg_format.as_deref(), Some("ssh"));
        assert_eq!(s2.effective_gpg_format.as_deref(), Some("ssh"));

        let s3 = configure_identity(GitConfigureIdentityRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::SigningKey,
            value: Some("~/.ssh/id_ed25519.pub".into()),
            expected: Some(GitExpectedIdentityValue { value: None }),
            include_signing_keys: false,
        })
        .unwrap();
        assert_eq!(
            s3.configured_signing_key.as_deref(),
            Some("~/.ssh/id_ed25519.pub")
        );
        assert_eq!(
            s3.effective_signing_key.as_deref(),
            Some("~/.ssh/id_ed25519.pub")
        );

        // Reset signing key with optimistic concurrency check.
        let reset = configure_identity(GitConfigureIdentityRequest {
            root,
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::SigningKey,
            value: None,
            expected: Some(GitExpectedIdentityValue {
                value: Some("~/.ssh/id_ed25519.pub".into()),
            }),
            include_signing_keys: false,
        })
        .unwrap();
        assert_eq!(reset.configured_signing_key, None);
    }

    #[test]
    fn parse_gpg_colons_skips_revoked_and_unescapes_uids() {
        let sample = "\
sec:u:4096:1:AAAABBBBCCCCDDDD:1700000000:::u:::scESC::::::23::0:
fpr:::::::::111122223333444455556666AAAABBBBCCCCDDDD:
uid:u::::1700000000::HASH::Alice \\x3a Dev <alice@example.com>::::::::::0:
sec:e:2048:1:EXPIREDKEY123456:1500000000:1600000000::e:::sc::::::23::0:
uid:e::::1500000000::HASH::Old Alice <old@example.com>::::::::::0:
sec:u:255:22:1234567890ABCDEF:1700000000:::u:::scESC::::::23::0:
uid:r::::1700000000::HASH::Revoked UID <revoked@example.com>::::::::::0:
uid:u::::1700000000::HASH::Bob <bob@example.com>::::::::::0:
";
        let keys = parse_gpg_secret_keys_colons(sample);
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].format, "openpgp");
        assert_eq!(keys[0].key_id, "AAAABBBBCCCCDDDD");
        assert_eq!(
            keys[0].label,
            "AAAABBBBCCCCDDDD · Alice : Dev <alice@example.com>"
        );
        assert_eq!(keys[1].key_id, "1234567890ABCDEF");
        assert_eq!(keys[1].label, "1234567890ABCDEF · Bob <bob@example.com>");
    }

    #[test]
    fn discover_ssh_public_keys_ignores_private_keys_and_sorts_deterministically() {
        let dir = TempRepo(std::env::temp_dir().join(format!(
            "lithe-ssh-keys-{}-{}",
            std::process::id(),
            crate::TEMPORARY_INDEX_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )));
        std::fs::create_dir_all(&dir.0).unwrap();
        // Private key without .pub extension must never be included.
        std::fs::write(
            dir.0.join("id_ed25519"),
            "-----BEGIN OPENSSH PRIVATE KEY-----\nsecret\n",
        )
        .unwrap();
        // Invalid .pub file must be skipped.
        std::fs::write(dir.0.join("notes.pub"), "not an ssh key\n").unwrap();
        // Valid .pub files in reverse alphabetical order.
        std::fs::write(
            dir.0.join("z_work.pub"),
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKey work@example.com\n",
        )
        .unwrap();
        std::fs::write(
            dir.0.join("a_personal.pub"),
            "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQTest\n",
        )
        .unwrap();

        let keys = discover_ssh_public_keys_in(&dir.0);
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].format, "ssh");
        assert!(keys[0].key_id.ends_with("a_personal.pub"));
        assert_eq!(keys[0].label, "a_personal.pub · ssh-rsa");
        assert!(keys[1].key_id.ends_with("z_work.pub"));
        assert_eq!(keys[1].label, "z_work.pub · work@example.com");
    }

    #[test]
    fn configured_gpg_sign_normalizes_git_booleans_across_inspect_and_expected() {
        let repo = init_repo();
        let root = repo.0.to_string_lossy().into_owned();
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));

        let set_yes = crate::command(crate::GitCommandRequest {
            root: root.clone(),
            arguments: vec![
                "config".into(),
                "--local".into(),
                "commit.gpgsign".into(),
                "yes".into(),
            ],
            input: None,
        })
        .unwrap();
        assert_eq!(set_yes.exit_code, 0);

        let inspected = inspect(GitSetupRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            include_signing_keys: false,
        })
        .unwrap();
        assert_eq!(inspected.configured_gpg_sign.as_deref(), Some("true"));
        assert_eq!(inspected.effective_gpg_sign.as_deref(), Some("true"));

        // Stale false expectation must be rejected with GitIdentityChanged.
        let conflict = configure_identity(GitConfigureIdentityRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::GpgSign,
            value: Some("false".into()),
            expected: Some(GitExpectedIdentityValue {
                value: Some("false".into()),
            }),
            include_signing_keys: false,
        })
        .unwrap_err();
        assert!(matches!(conflict.code, ErrorCode::GitIdentityChanged));

        // Normalized baseline ("true") matches "yes" in .git/config and succeeds.
        let updated = configure_identity(GitConfigureIdentityRequest {
            root,
            scope: GitIdentityScope::Local,
            key: GitIdentityKey::GpgSign,
            value: Some("false".into()),
            expected: Some(GitExpectedIdentityValue {
                value: Some("true".into()),
            }),
            include_signing_keys: false,
        })
        .unwrap();
        assert_eq!(updated.configured_gpg_sign.as_deref(), Some("false"));
        assert_eq!(updated.effective_gpg_sign.as_deref(), Some("false"));
    }

    #[test]
    fn untrusted_workspace_blocks_setup_inspect_and_gpg_discovery() {
        let repo = init_repo();
        let root = repo.0.to_string_lossy().into_owned();
        // Even if a malicious repository configures local gpg.program, untrusted discovery skips it.
        let _ = crate::command(crate::GitCommandRequest {
            root: root.clone(),
            arguments: vec![
                "config".into(),
                "--local".into(),
                "gpg.program".into(),
                "/nonexistent/evil-gpg".into(),
            ],
            input: None,
        });
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let _policy = crate::execution_policy::Scope::begin(Some(
            crate::execution_policy::GitExecutionOptions {
                project_code_allowed: false,
                ..Default::default()
            },
        ))
        .unwrap();

        let err = inspect(GitSetupRequest {
            root: root.clone(),
            scope: GitIdentityScope::Local,
            include_signing_keys: true,
        })
        .unwrap_err();
        assert!(matches!(err.code, ErrorCode::GitUntrustedWorkspace));
        assert!(discover_gpg_signing_keys(&root).is_empty());
    }

    #[test]
    fn repository_setup_fixture_matches_contract_types() {
        let raw = include_str!("../../../fixtures/git/repository-setup-v1.json");
        let fixture: serde_json::Value = serde_json::from_str(raw).unwrap();
        let identity_req: GitConfigureIdentityRequest =
            serde_json::from_value(fixture["configureIdentityRequests"]["setSigningKey"].clone())
                .unwrap();
        assert!(matches!(identity_req.key, GitIdentityKey::SigningKey));
        assert_eq!(
            identity_req.expected,
            Some(GitExpectedIdentityValue { value: None })
        );
        let setup_req: GitSetupRequest =
            serde_json::from_value(fixture["setupRequest"].clone()).unwrap();
        assert!(setup_req.include_signing_keys);
        assert_eq!(
            fixture["errorCodes"]["identityChanged"].as_str(),
            Some("git_identity_changed")
        );
    }
}
