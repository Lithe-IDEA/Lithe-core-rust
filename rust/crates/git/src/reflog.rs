//! `git.reflog`: where a reference has pointed, newest first, so commits lost to a
//! reset, an amend, a rebase or a deleted branch can be found again.
//!
//! One `log --walk-reflogs` reads the entries; one `rev-list` over their commits
//! tells which of them no branch, tag or remote-tracking branch still reaches.

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Entries returned when the request does not ask for a number.
const DEFAULT_LIMIT: usize = 200;
/// Most entries one request may ask for.
const MAX_LIMIT: usize = 1000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    root: String,
    /// Reference whose reflog is read; `HEAD` when absent.
    #[serde(default)]
    reference: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReflogEntry {
    /// `<reference>@{<n>}`, which names this entry to Git.
    selector: String,
    oid: String,
    short_oid: String,
    /// What moved the reference, as Git wrote it before the colon: `commit`,
    /// `commit (amend)`, `checkout`, `reset`, `rebase (pick)`, `merge feature`…
    action: String,
    /// What Git wrote after the colon, such as `moving from main to topic`.
    description: String,
    /// Subject of the commit the entry points at.
    subject: String,
    /// When the reference moved, in seconds since the Unix epoch.
    time: i64,
    /// Whether a branch, tag or remote-tracking branch still reaches the commit.
    /// An entry that is not referenced holds a commit only the reflog keeps.
    referenced: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Reflog {
    reference: String,
    entries: Vec<ReflogEntry>,
    /// Whether the reflog has more entries than were returned.
    truncated: bool,
}

/// Returns the reflog of the request's reference, newest first. A reference
/// without a reflog, such as `HEAD` of a repository with no commits, has none.
pub fn command(payload: serde_json::Value) -> Result<serde_json::Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid Git reflog request")
            .with_details(error.to_string())
    })?;
    let root = super::validate_root(&request.root)?;
    let reference = match request.reference.as_deref() {
        None => "HEAD".to_owned(),
        Some(value) => super::references::validated_reference(Some(value))?,
    };
    let limit = request.limit.unwrap_or(DEFAULT_LIMIT);
    if limit == 0 || limit > MAX_LIMIT {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            format!("Git reflog limit must be between 1 and {MAX_LIMIT}"),
        ));
    }
    let reflog = read(&root, &reference, limit)?;
    Ok(serde_json::to_value(reflog).expect("Git reflog should encode"))
}

fn read(root: &str, reference: &str, limit: usize) -> Result<Reflog, CoreError> {
    let empty = |reference: &str| Reflog {
        reference: reference.to_owned(),
        entries: Vec::new(),
        truncated: false,
    };
    // `reflog exists` takes a full name: `main` is `refs/heads/main` to it. A
    // reference that does not resolve, such as an unborn `HEAD`, has no reflog.
    let (full, resolved) = output(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--symbolic-full-name",
            "--end-of-options",
            reference,
        ],
        None,
        &[0, 1, 128],
    )?;
    let full = full.trim();
    if resolved != 0
        || full.is_empty()
        || output(root, &["reflog", "exists", full], None, &[0, 1])?.1 != 0
    {
        return Ok(empty(reference));
    }
    // One more than asked tells whether the reflog goes on. `--date=raw` makes
    // `%gd` carry the time the reference moved, which `%ct` (the commit's) is not.
    let count = (limit + 1).to_string();
    let (text, _) = output(
        root,
        &[
            "log",
            "--walk-reflogs",
            "--date=raw",
            "-n",
            &count,
            "--format=%H%x1f%h%x1f%gd%x1f%gs%x1f%s%x1e",
            "--end-of-options",
            reference,
            "--",
        ],
        None,
        &[0],
    )?;
    let mut entries = parse(&text, reference)?;
    let truncated = entries.len() > limit;
    entries.truncate(limit);
    let unreferenced = unreferenced(root, &entries)?;
    for entry in &mut entries {
        entry.referenced = !unreferenced.contains(&entry.oid);
    }
    Ok(Reflog {
        reference: reference.to_owned(),
        entries,
        truncated,
    })
}

/// Parses records of `%H %h %gd %gs %s`, each field ended by `\x1f` and each
/// record by `\x1e`. Entries are numbered by position: the walk skips none.
fn parse(text: &str, reference: &str) -> Result<Vec<ReflogEntry>, CoreError> {
    text.split('\x1e')
        .map(|record| record.trim_start_matches('\n'))
        .filter(|record| !record.is_empty())
        .enumerate()
        .map(|(index, record)| {
            let fields: Vec<&str> = record.split('\x1f').collect();
            let [oid, short_oid, selector, message, subject] = fields[..] else {
                return Err(invalid_output());
            };
            // `%gd` with `--date=raw` is `<ref>@{<seconds> <zone>}`.
            let time = selector
                .rsplit_once("@{")
                .and_then(|(_, rest)| rest.split_whitespace().next())
                .and_then(|seconds| seconds.parse().ok())
                .ok_or_else(invalid_output)?;
            let (action, description) = match message.split_once(": ") {
                Some((action, description)) => (action, description),
                None => (message.trim_end_matches(':'), ""),
            };
            Ok(ReflogEntry {
                selector: format!("{reference}@{{{index}}}"),
                oid: oid.to_owned(),
                short_oid: short_oid.to_owned(),
                action: action.to_owned(),
                description: description.to_owned(),
                subject: subject.to_owned(),
                time,
                referenced: true,
            })
        })
        .collect()
}

/// Commits of entries that no branch, tag or remote-tracking branch reaches.
/// The commits go through standard input, so a long reflog fits any command
/// line; one an expired reflog no longer keeps is skipped.
fn unreferenced(root: &str, entries: &[ReflogEntry]) -> Result<BTreeSet<String>, CoreError> {
    let commits: BTreeSet<&str> = entries.iter().map(|entry| entry.oid.as_str()).collect();
    if commits.is_empty() {
        return Ok(BTreeSet::new());
    }
    let input = commits.iter().map(|oid| format!("{oid}\n")).collect();
    let (text, _) = output(
        root,
        &[
            "rev-list",
            "--ignore-missing",
            "--stdin",
            "--not",
            "--branches",
            "--tags",
            "--remotes",
        ],
        Some(input),
        &[0],
    )?;
    Ok(text
        .lines()
        .filter(|oid| commits.contains(oid))
        .map(str::to_owned)
        .collect())
}

fn output(
    root: &str,
    arguments: &[&str],
    input: Option<String>,
    accepted: &[i32],
) -> Result<(String, i32), CoreError> {
    let arguments: Vec<String> = arguments
        .iter()
        .map(|argument| (*argument).to_owned())
        .collect();
    let output = super::capture_git_with_options(root, &arguments, input, true)?;
    if !accepted.contains(&output.exit_code) {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Could not read the Git reflog")
                .with_details(String::from_utf8_lossy(&output.stderr).to_string()),
        );
    }
    let text = String::from_utf8(output.stdout).map_err(|_| invalid_output())?;
    Ok((text, output.exit_code))
}

fn invalid_output() -> CoreError {
    CoreError::new(ErrorCode::ParseFailed, "Invalid Git reflog output")
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn parses_entries_numbered_by_position() {
        let text = "a\x1fa1\x1fHEAD@{1700000002 +0800}\x1fcommit (amend): fix\x1ffix\x1e\n\
                    b\x1fb1\x1fHEAD@{1700000001 -0100}\x1freset: moving to HEAD~1\x1fbase\x1e\n\
                    c\x1fc1\x1fHEAD@{1700000000 +0000}\x1fpull:\x1fsubject: with colon\x1e\n";
        let entries = parse(text, "HEAD").expect("entries parse");
        let summary: Vec<_> = entries
            .iter()
            .map(|entry| {
                (
                    entry.selector.as_str(),
                    entry.action.as_str(),
                    entry.description.as_str(),
                    entry.subject.as_str(),
                    entry.time,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("HEAD@{0}", "commit (amend)", "fix", "fix", 1700000002),
                ("HEAD@{1}", "reset", "moving to HEAD~1", "base", 1700000001),
                ("HEAD@{2}", "pull", "", "subject: with colon", 1700000000),
            ]
        );
        assert!(parse("a\x1fb\x1e", "HEAD").is_err());
    }
}
