//! Checks a commit before it runs (`git.commitChecks`) and reads the messages a
//! commit can start from (`git.commitMessageSources`).
//!
//! The checks are the ones IntelliJ IDEA runs before a commit that need no
//! language server: the message rules (the subject's length, the blank line
//! after it and the body's line length) and the TODO and FIXME comments the
//! staged changes add. The sources are the configured `commit.template` and the
//! messages of the user's recent commits, newest first.

use super::*;
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::OnceLock;

/// The default limits of the subject and of a body line, in characters, as in
/// IntelliJ IDEA's commit message inspections.
const DEFAULT_LINE_LIMIT: usize = 72;
/// The most TODO findings one check returns; the response says when more were left out.
const MAX_TODO_FINDINGS: usize = 100;
/// The most body-line findings one check returns.
const MAX_BODY_FINDINGS: usize = 20;
/// The most characters of an added line a TODO finding quotes.
const MAX_TODO_TEXT: usize = 200;
/// The most paths a check may be held to.
const MAX_PATHS: usize = 10_000;
/// The default and the most recent messages `git.commitMessageSources` returns.
const DEFAULT_RECENT: usize = 20;
const MAX_RECENT: usize = 100;
/// The most bytes of a commit template that are read.
const MAX_TEMPLATE_BYTES: u64 = 64 * 1024;

fn invalid(details: impl Into<String>) -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        "Invalid Git commit check request",
    )
    .with_details(details.into())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MessageRules {
    /// The longest subject in characters; 0 turns the rule off.
    #[serde(default = "default_limit")]
    subject_limit: usize,
    /// The longest body line in characters; 0 turns the rule off.
    #[serde(default = "default_limit")]
    body_limit: usize,
    /// Whether a body must be separated from the subject by a blank line.
    #[serde(default = "default_true")]
    blank_line: bool,
}

fn default_limit() -> usize {
    DEFAULT_LINE_LIMIT
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CommitChecksRequest {
    root: String,
    /// The message to check; absent leaves the message rules out.
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    rules: Option<MessageRules>,
    /// Whether the staged changes are searched for added TODO and FIXME comments.
    #[serde(default)]
    todo: bool,
    /// The repository-relative paths the TODO search is held to; empty searches every staged change.
    #[serde(default)]
    paths: Vec<String>,
}

/// Runs the checks the request asks for and returns what they found, in the
/// order: message findings, then TODO findings by path and line.
pub fn commit_checks_command(payload: Value) -> Result<Value, CoreError> {
    let request: CommitChecksRequest =
        serde_json::from_value(payload).map_err(|error| invalid(error.to_string()))?;
    if request.paths.len() > MAX_PATHS {
        return Err(invalid("too many paths"));
    }
    if request
        .paths
        .iter()
        .any(|path| path.is_empty() || path.contains(['\0', '\n', '\r']))
    {
        return Err(invalid("invalid path"));
    }
    let mut findings = Vec::new();
    if let Some(message) = &request.message {
        let rules = request.rules.unwrap_or(MessageRules {
            subject_limit: DEFAULT_LINE_LIMIT,
            body_limit: DEFAULT_LINE_LIMIT,
            blank_line: true,
        });
        findings.extend(message_findings(message, &rules));
    }
    let mut truncated = false;
    if request.todo {
        let root = validate_root(&request.root)?;
        let (todos, more) = staged_todos(&root, &request.paths)?;
        findings.extend(todos);
        truncated = more;
    }
    Ok(json!({ "findings": findings, "truncated": truncated }))
}

/// The message rule findings of message. Lines are counted from 1; comment lines
/// Git strips (starting with `#`) are skipped, and so are lines that hold no space,
/// such as a long URL, which cannot be wrapped.
fn message_findings(message: &str, rules: &MessageRules) -> Vec<Value> {
    let lines: Vec<&str> = message
        .trim_matches(['\n', '\r'])
        .lines()
        .map(|line| line.trim_end())
        .collect();
    let mut findings = Vec::new();
    let Some(subject) = lines.first() else {
        return findings;
    };
    let length = subject.chars().count();
    if rules.subject_limit > 0 && length > rules.subject_limit {
        findings.push(json!({
            "kind": "subjectTooLong", "line": 1, "length": length, "limit": rules.subject_limit
        }));
    }
    if rules.blank_line && lines.len() > 1 && !lines[1].is_empty() {
        findings.push(json!({ "kind": "missingBlankLine", "line": 2 }));
    }
    if rules.body_limit > 0 {
        let long = lines
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, line)| !line.starts_with('#') && line.contains(' '))
            .map(|(index, line)| (index, line.chars().count()))
            .filter(|(_, length)| *length > rules.body_limit)
            .take(MAX_BODY_FINDINGS);
        for (index, length) in long {
            findings.push(json!({
                "kind": "bodyLineTooLong", "line": index + 1, "length": length, "limit": rules.body_limit
            }));
        }
    }
    findings
}

fn todo_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    // IntelliJ IDEA's default TODO patterns: the words todo and fixme in any case.
    PATTERN.get_or_init(|| Regex::new(r"(?i)\b(todo|fixme)\b").expect("TODO pattern is valid"))
}

/// The TODO and FIXME comments the staged changes add, and whether more were found
/// than are returned. Deleted files and binary changes are skipped.
fn staged_todos(root: &str, paths: &[String]) -> Result<(Vec<Value>, bool), CoreError> {
    // A destination-only pathspec hides the rename source from Git. Filter
    // after matching the full index, before counting findings against the cap.
    let output = run_git(
        Path::new(root),
        &[
            "diff",
            "--cached",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--diff-filter=d",
            "--numstat",
            "-z",
            "--patch",
            "-U0",
            "--inter-hunk-context=0",
            "--submodule=short",
            "--",
        ],
    )?;
    if output.exit_code != 0 {
        return Err(CoreError::new(ErrorCode::ProcessFailed, "Git diff failed")
            .with_details(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    parse_added_todos(&output.stdout, paths)
}

/// Pair the NUL-delimited identities and patch sections in Git's output order.
fn parse_added_todos(output: &[u8], paths: &[String]) -> Result<(Vec<Value>, bool), CoreError> {
    if output.is_empty() {
        return Ok((Vec::new(), false));
    }
    let mismatch = || CoreError::new(ErrorCode::ParseFailed, "Git patch and paths disagree");
    let separator = output
        .windows(2)
        .position(|pair| pair == [0, 0])
        .ok_or_else(mismatch)?;
    // A path that is not UTF-8 cannot be reported or opened, so only that
    // file is skipped; its record still holds its place in the pairing.
    let files = patch_exchange::parse_diff_statistics_keeping_unreadable(&output[..=separator])?;
    let patch = String::from_utf8_lossy(&output[separator + 2..]);
    let mut starts = patch_exchange::file_section_starts(&patch);
    if starts.first() != Some(&0) || starts.len() != files.len() {
        return Err(mismatch());
    }
    starts.push(patch.len());
    let selected: HashSet<_> = paths.iter().map(String::as_str).collect();
    let mut findings = Vec::new();
    for (file, range) in files.iter().zip(starts.windows(2)) {
        let Some(file) = file else { continue };
        if file.additions.is_none()
            || !(selected.is_empty() || selected.contains(file.path.as_str()))
        {
            continue;
        }
        let mut line = 0usize;
        for text in patch[range[0]..range[1]].lines() {
            // A type change's second header starts the new object's lines.
            if text.starts_with("diff --git ") {
                line = 0;
                continue;
            }
            if let Some(header) = text.strip_prefix("@@ ") {
                line = new_start(header).ok_or_else(mismatch)?;
                continue;
            }
            if line == 0 {
                continue;
            }
            if text.starts_with(' ') || text.is_empty() {
                line += 1;
                continue;
            }
            let Some(added) = text.strip_prefix('+') else {
                continue;
            };
            if todo_pattern().is_match(added) {
                if findings.len() == MAX_TODO_FINDINGS {
                    return Ok((findings, true));
                }
                let quoted: String = added.trim().chars().take(MAX_TODO_TEXT).collect();
                findings.push(
                    json!({ "kind": "todo", "path": file.path, "line": line, "text": quoted }),
                );
            }
            line += 1;
        }
    }
    Ok((findings, false))
}

/// The first new line of a hunk header's `+start[,count]` range.
fn new_start(header: &str) -> Option<usize> {
    let range = header.split(' ').find_map(|part| part.strip_prefix('+'))?;
    range.split(',').next()?.parse().ok()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MessageSourcesRequest {
    root: String,
    /// The most recent messages to return; 0 is the default of 20.
    #[serde(default)]
    limit: usize,
}

/// Reads the configured commit template and the messages of the user's recent
/// commits on the current branch, newest first and without repeats.
pub fn commit_message_sources_command(payload: Value) -> Result<Value, CoreError> {
    let request: MessageSourcesRequest =
        serde_json::from_value(payload).map_err(|error| invalid(error.to_string()))?;
    let limit = match request.limit {
        0 => DEFAULT_RECENT,
        limit => limit.min(MAX_RECENT),
    };
    let root = validate_root(&request.root)?;
    Ok(json!({
        "template": commit_template(&root)?,
        "recent": recent_messages(&root, limit)?,
    }))
}

/// The text of `commit.template` without the comment lines Git strips, or None
/// when no template is configured, it cannot be read or it holds nothing else.
fn commit_template(root: &str) -> Result<Option<String>, CoreError> {
    let arguments = ["config", "--path", "--get", "commit.template"].map(String::from);
    let output = execute_git_readonly(root, &arguments, None)?;
    let configured = output.stdout.trim();
    if output.exit_code != 0 || configured.is_empty() {
        return Ok(None);
    }
    // Git reads a relative template path from the directory it runs in.
    let path = Path::new(root).join(configured);
    let bytes = match fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_TEMPLATE_BYTES => {
            match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) if fs::is_transport_failure(&error) => {
                    return Err(CoreError::from(error))
                }
                Err(_) => return Ok(None),
            }
        }
        Err(error) if fs::is_transport_failure(&error) => return Err(CoreError::from(error)),
        _ => return Ok(None),
    };
    Ok(template_text(&String::from_utf8_lossy(&bytes)))
}

/// A template's text without comment lines and the blank space around it.
fn template_text(template: &str) -> Option<String> {
    let kept: Vec<&str> = template
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(str::trim_end)
        .collect();
    let text = kept.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The messages of the latest commits by the configured user.email on HEAD,
/// newest first and without repeats; every author's when no email is configured,
/// and none when HEAD has no commit yet.
fn recent_messages(root: &str, limit: usize) -> Result<Vec<String>, CoreError> {
    let email = execute_git_readonly(
        root,
        &["config", "--get", "user.email"].map(String::from),
        None,
    )?;
    let email = email.stdout.trim();
    // Repeated messages are read past, so a few more commits than the limit are read.
    let mut arguments = vec![
        "log".to_string(),
        "--no-merges".to_string(),
        format!("--max-count={}", limit * 3),
        "--format=%B%x00".to_string(),
    ];
    if !email.is_empty() {
        arguments.push("--fixed-strings".to_string());
        arguments.push(format!("--author=<{email}>"));
    }
    arguments.push("HEAD".to_string());
    arguments.push("--".to_string());
    let output = execute_git_readonly(root, &arguments, None)?;
    if output.exit_code != 0 {
        return Ok(Vec::new());
    }
    Ok(distinct_messages(&output.stdout, limit))
}

/// The NUL-separated messages of `git log --format=%B%x00`, trimmed, without
/// empty ones and repeats, at most limit of them.
fn distinct_messages(log: &str, limit: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    log.split('\0')
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .filter(|message| seen.insert(message.to_string()))
        .take(limit)
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> MessageRules {
        MessageRules {
            subject_limit: 10,
            body_limit: 12,
            blank_line: true,
        }
    }

    #[test]
    fn message_rules_report_subject_blank_line_and_body_lines() {
        let findings = message_findings(
            "A subject that is long\nno blank line here\n# a comment line that is very long\nhttps://example.com/a/very/long/url",
            &rules(),
        );
        assert_eq!(
            findings,
            vec![
                json!({"kind":"subjectTooLong","line":1,"length":22,"limit":10}),
                json!({"kind":"missingBlankLine","line":2}),
                json!({"kind":"bodyLineTooLong","line":2,"length":18,"limit":12}),
            ]
        );
    }

    #[test]
    fn message_rules_accept_a_well_formed_message_and_count_characters() {
        assert!(message_findings("修复：中文标题\n\n正文一行", &rules()).is_empty());
        let off = MessageRules {
            subject_limit: 0,
            body_limit: 0,
            blank_line: false,
        };
        assert!(message_findings("a very long subject\nbody right after it", &off).is_empty());
    }

    #[test]
    fn added_todos_carry_their_new_line_numbers() {
        let diff = "diff --git a/src/a.go b/src/a.go\n--- a/src/a.go\n+++ b/src/a.go\n@@ -3,0 +4,2 @@ func\n+x := 1\n+// TODO: tidy\n@@ -9 +11 @@\n-// todo old\n+// FixMe later\ndiff --git a/b.txt b/b.txt\n--- /dev/null\n+++ b/b.txt\n@@ -0,0 +1 @@\n+mastodon is not a todo word\n";
        let output = format!("3\t1\tsrc/a.go\x001\t0\tb.txt\x00\x00{diff}");
        let (findings, truncated) = parse_added_todos(output.as_bytes(), &[]).unwrap();
        assert!(!truncated);
        assert_eq!(
            findings,
            vec![
                json!({"kind":"todo","path":"src/a.go","line":5,"text":"// TODO: tidy"}),
                json!({"kind":"todo","path":"src/a.go","line":11,"text":"// FixMe later"}),
                json!({"kind":"todo","path":"b.txt","line":1,"text":"mastodon is not a todo word"}),
            ]
        );
    }

    #[test]
    fn quoted_headers_and_increment_lines_preserve_paths_and_context_offsets() {
        let path = "say\"hi\tthere.txt";
        let output = format!(
            "3\t1\t{path}\0\0diff --git a/file b/file\n\
             --- a/file\n+++ \"b/say\\\"hi\\tthere.txt\"\n@@ -3,3 +3,5 @@\n\
             -old\n+++ counter; // TODO first\n unchanged\n TODO existing\n+++ counter;\n+// FIXME last\n"
        );
        let (findings, truncated) = parse_added_todos(output.as_bytes(), &[path.into()]).unwrap();
        assert!(!truncated);
        assert_eq!(
            findings,
            vec![
                json!({"kind":"todo","path":path,"line":3,"text":"++ counter; // TODO first"}),
                json!({"kind":"todo","path":path,"line":7,"text":"// FIXME last"}),
            ]
        );
    }

    #[test]
    fn added_todos_stop_at_the_limit() {
        let mut diff =
            String::from("diff --git a/a b/a\n--- /dev/null\n+++ b/a\n@@ -0,0 +1,200 @@\n");
        for _ in 0..200 {
            diff.push_str("+TODO\n");
        }
        let output = format!("200\t0\ta\x00\x00{diff}");
        let (findings, truncated) = parse_added_todos(output.as_bytes(), &[]).unwrap();
        assert_eq!(findings.len(), MAX_TODO_FINDINGS);
        assert!(truncated);
    }

    #[test]
    fn templates_drop_comment_lines_and_recent_messages_drop_repeats() {
        assert_eq!(
            template_text("# describe\nfeat: \n\n# why\n").as_deref(),
            Some("feat:")
        );
        assert_eq!(template_text("# only comments\n"), None);
        assert_eq!(
            distinct_messages("second\n\0\nfirst\n\0\nsecond\n\0\n", 5),
            vec!["second".to_string(), "first".to_string()]
        );
    }
}
