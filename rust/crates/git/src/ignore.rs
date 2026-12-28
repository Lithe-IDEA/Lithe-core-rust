//! Appending patterns to `.gitignore` and `.git/info/exclude`.

mod case;

use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use gix_ignore::glob::{pattern::Case, wildmatch::Mode};
use lithe_platform::paths::{invalid_entry_path, slash_separated};
use lithe_platform::Platform;

/// Chooses whether ignore patterns belong to the shared repository file or the
/// current checkout's local Git metadata.
pub(crate) enum GitIgnoreTarget {
    Repository,
    LocalExclude,
}

pub(crate) fn append_git_ignore_patterns(
    root: &str,
    paths: &[String],
    target: GitIgnoreTarget,
) -> Result<GitCommandResponse, CoreError> {
    let patterns = git_ignore_patterns(paths)?;
    let target_path = match target {
        GitIgnoreTarget::Repository => repository_root(root)?.join(".gitignore"),
        GitIgnoreTarget::LocalExclude => git_path(root, "info/exclude")?,
    };
    let existing = read_git_ignore_bytes(&target_path)?;
    let appended = plan_addition(
        &existing,
        patterns
            .into_iter()
            .filter(|pattern| last_exact_rule(&existing, pattern, None).is_none()),
    );
    if appended.is_empty() {
        return Ok(successful_git_result());
    }

    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|error| git_ignore_io_error("create", error))?;
    }
    fs::append(&target_path, appended.as_bytes())
        .map_err(|error| git_ignore_io_error("write", error))?;
    Ok(successful_git_result())
}

fn read_git_ignore_bytes(path: &Path) -> Result<Vec<u8>, CoreError> {
    match fs::read(path) {
        Ok(content) => Ok(content),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(git_ignore_io_error("read", error)),
    }
}

fn git_ignore_patterns(paths: &[String]) -> Result<Vec<String>, CoreError> {
    let mut patterns = Vec::with_capacity(paths.len());
    for path in paths {
        if path.contains(['\0', '\n', '\r']) {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Git ignore operation contains an invalid path",
            ));
        }
        let normalized = slash_separated(path, Platform::HOST);
        let is_directory = normalized.ends_with('/');
        let normalized = normalized.trim_end_matches('/');
        if !is_safe_pathspec(normalized) {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Git ignore operation contains an invalid path",
            ));
        }

        patterns.push(escape_pattern(normalized, is_directory, false));
    }
    patterns.sort();
    patterns.dedup();
    if patterns.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git ignore operation contains an invalid path",
        ));
    }
    Ok(patterns)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalExcludePlanRequest {
    path: String,
    #[serde(default)]
    existing_base64: String,
    #[serde(default)]
    ignore_case: bool,
}

/// Plans the bytes to append to a host's checkout-local exclude file without
/// resolving a repository or accessing the host.
pub fn local_exclude_plan_command(
    payload: serde_json::Value,
) -> Result<serde_json::Value, CoreError> {
    let invalid = || {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git local exclude request",
        )
    };
    let request: LocalExcludePlanRequest = serde_json::from_value(payload)
        .map_err(|error| invalid().with_details(error.to_string()))?;
    let existing = STANDARD
        .decode(request.existing_base64)
        .map_err(|_| invalid())?;
    let path = &request.path;
    let directory = path.ends_with('/');
    let body = path.strip_suffix('/').unwrap_or(path);
    // Git paths already use slash separators, even for a remote Unix
    // repository viewed from Windows. Backslash remains a filename byte.
    if path.contains(['\0', '\n', '\r']) || invalid_entry_path(body, Platform::Unix) {
        return Err(invalid());
    }
    let pattern = escape_pattern(body, directory, false);
    // Git trims unescaped trailing spaces on a file rule. Such a legacy rule
    // may ignore a different file, so it cannot stand in for the new rule.
    let legacy = (directory || !body.ends_with(' ')).then(|| escape_pattern(body, directory, true));
    let needs_append = last_exact_rule(&existing, &pattern, legacy.as_deref())
        .is_none_or(|line| is_overridden(&existing, line, body, directory, request.ignore_case));
    let addition = plan_addition(&existing, needs_append.then_some(pattern));
    Ok(serde_json::json!({ "addition": addition }))
}

fn escape_pattern(path: &str, directory: bool, legacy: bool) -> String {
    let mut pattern = String::with_capacity(path.len() + 2);
    pattern.push('/');
    for (index, character) in path.chars().enumerate() {
        let escape = matches!(character, '*' | '?' | '[' | '\\')
            || if legacy {
                index == 0 && matches!(character, '#' | '!')
            } else {
                matches!(character, ']' | '#' | '!' | ' ')
            };
        if escape {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    if directory {
        pattern.push('/');
    }
    pattern
}

/// Returns the one-based line number of the latest exact rule spelling.
fn last_exact_rule(existing: &[u8], pattern: &str, legacy: Option<&str>) -> Option<usize> {
    existing
        .split(|&byte| byte == b'\n')
        .enumerate()
        .filter_map(|(index, line)| {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            (line == pattern.as_bytes() || legacy.is_some_and(|legacy| line == legacy.as_bytes()))
                .then_some(index + 1)
        })
        .last()
}

/// Git gives the last matching line in one exclude file precedence.
fn is_overridden(
    existing: &[u8],
    exact_line: usize,
    path: &str,
    directory: bool,
    ignore_case: bool,
) -> bool {
    let basename = path.rfind('/').map(|index| index + 1);
    let folded_path = ignore_case.then(|| path.as_bytes().to_ascii_lowercase());
    let path = folded_path.as_deref().unwrap_or(path.as_bytes());
    gix_ignore::parse(existing, false)
        .filter(|(_, line, _)| *line > exact_line)
        .filter_map(|(mut pattern, _, _)| {
            if ignore_case {
                pattern.text = case::fold_pattern(pattern.text.as_ref())?.into();
            }
            pattern
                .matches_repo_relative_path(
                    path.into(),
                    basename,
                    Some(directory),
                    Case::Sensitive,
                    Mode::NO_MATCH_SLASH_LITERAL,
                )
                .then(|| pattern.is_negative())
        })
        .last()
        .unwrap_or(false)
}

fn plan_addition(existing: &[u8], patterns: impl IntoIterator<Item = String>) -> String {
    let mut addition = String::new();
    for pattern in patterns {
        if addition.is_empty() && !existing.is_empty() && !existing.ends_with(b"\n") {
            addition.push('\n');
        }
        addition.push_str(&pattern);
        addition.push('\n');
    }
    addition
}

fn git_ignore_io_error(action: &str, error: std::io::Error) -> CoreError {
    let code = if error.kind() == std::io::ErrorKind::PermissionDenied {
        ErrorCode::PermissionDenied
    } else {
        ErrorCode::Unknown
    };
    CoreError::new(code, format!("Could not {action} Git ignore file"))
        .with_details(error.to_string())
}
