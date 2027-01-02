//! Parsers for Git's machine-readable reference, commit, name-status and stash output.

use super::*;

/// The `for-each-ref` columns [`parse_reference`] reads. `%(refname:short)` is left out:
/// Git checks each name for ambiguity, which costs several file lookups per ref.
pub(crate) const REFERENCE_FORMAT: &str = "%(refname)\t%(HEAD)\t%(upstream:short)\t\
%(upstream:track,nobracket)\t%(objecttype)\t%(*objecttype)\t%(symref)";

pub(crate) fn parse_reference(line: &str) -> Option<GitReferenceResponse> {
    let columns = line.split('\t').collect::<Vec<_>>();
    if columns.len() < 7 {
        return None;
    }
    // A remote's HEAD is an alias of its default branch, not a branch of its own.
    let is_remote_name = columns[0].starts_with("refs/remotes/");
    if is_remote_name && columns[0].ends_with("/HEAD") && !columns[6].is_empty() {
        return None;
    }
    let kind = if columns[0].starts_with("refs/heads/") {
        "local"
    } else if is_remote_name {
        "remote"
    } else {
        "tag"
    };
    let short_name = match kind {
        "local" => columns[0].strip_prefix("refs/heads/"),
        "remote" => columns[0].strip_prefix("refs/remotes/"),
        "tag" => columns[0].strip_prefix("refs/tags/"),
        _ => None,
    }?;
    let upstream_short_name = (!columns[2].is_empty()).then(|| columns[2].to_string());
    let (ahead, behind) = if kind == "local" && upstream_short_name.is_some() {
        parse_tracking_counts(columns[3])
    } else {
        (0, 0)
    };
    Some(GitReferenceResponse {
        full_name: columns[0].to_string(),
        // The typed contract keeps identity in `fullName` and always exposes
        // the namespace-relative short name, even when namespaces collide.
        short_name: short_name.to_string(),
        kind: kind.to_string(),
        peels_to_commit: kind != "tag" || columns[4] == "commit" || columns[5] == "commit",
        is_current: columns[1].trim() == "*",
        upstream_short_name,
        ahead,
        behind,
    })
}

fn parse_tracking_counts(value: &str) -> (usize, usize) {
    let mut ahead = 0;
    let mut behind = 0;
    for component in value.split(',').map(str::trim) {
        if let Some(value) = component.strip_prefix("ahead ") {
            ahead = value.parse().unwrap_or(0);
        } else if let Some(value) = component.strip_prefix("behind ") {
            behind = value.parse().unwrap_or(0);
        }
    }
    (ahead, behind)
}

pub(crate) fn parse_commit(line: &str) -> Option<GitCommitResponse> {
    let columns = line.split('\u{1f}').collect::<Vec<_>>();
    if columns.len() < 8 {
        return None;
    }
    let (date, date_utc_offset_minutes) = split_commit_date_offset(columns[5]);
    Some(GitCommitResponse {
        hash: columns[0].to_string(),
        short_hash: columns[1].to_string(),
        parent_hashes: columns[2].split_whitespace().map(String::from).collect(),
        author_name: columns[3].to_string(),
        author_email: columns[4].to_string(),
        date: date.to_string(),
        date_utc_offset_minutes,
        date_unix_seconds: history_query::commit_timestamp(date, date_utc_offset_minutes),
        subject: columns[6].to_string(),
        decorations: columns[7].to_string(),
    })
}

/// Splits a `GIT_COMMIT_DATE_ARGUMENT` value into the displayed local date and
/// the author's UTC offset in minutes. Values without a valid `±HHMM` suffix are
/// kept whole with no offset so unexpected Git output stays visible.
fn split_commit_date_offset(value: &str) -> (&str, Option<i32>) {
    let Some((date, zone)) = value.rsplit_once(' ') else {
        return (value, None);
    };
    let bytes = zone.as_bytes();
    if bytes.len() != 5
        || !matches!(bytes[0], b'+' | b'-')
        || !zone[1..].bytes().all(|b| b.is_ascii_digit())
    {
        return (value, None);
    }
    let hours: i32 = zone[1..3].parse().unwrap_or(0);
    let minutes: i32 = zone[3..5].parse().unwrap_or(0);
    if hours > 23 || minutes > 59 {
        return (value, None);
    }
    let sign = if bytes[0] == b'-' { -1 } else { 1 };
    (date, Some(sign * (hours * 60 + minutes)))
}

/// Reads NUL name-status fields without decoding path bytes before their boundaries are known.
pub(crate) fn parse_commit_name_status(
    output: &[u8],
    scope: GitRepositoryScope,
    exact: Option<&str>,
) -> Vec<GitCommitFileResponse> {
    let mut files = Vec::new();
    let mut fields = output.split_inclusive(|&byte| byte == 0);
    while let Some(field) = fields.next() {
        let Some(status) = field.strip_suffix(b"\0").and_then(name_status_code) else {
            // Git can write line-oriented text before a diff (for example an
            // annotated tag message). Preserve any old display rows without
            // treating text outside the NUL records as a path identity.
            if exact.is_none() {
                let text = String::from_utf8_lossy(field.strip_suffix(b"\0").unwrap_or(field));
                files.extend(text.lines().filter_map(legacy_name_status_row));
            }
            continue;
        };
        // A scored rename or copy carries two paths. A combined merge status
        // is one letter per parent and has only one path, even if it starts R or C.
        let has_source = matches!(
            status.as_bytes(),
            [b'R' | b'C'] | [b'R' | b'C', b'0'..=b'9', ..]
        );
        let source = if has_source {
            let Some(source) = fields.next().and_then(|field| field.strip_suffix(b"\0")) else {
                break;
            };
            Some(source)
        } else {
            None
        };
        let Some(path) = fields.next().and_then(|path| path.strip_suffix(b"\0")) else {
            break;
        };
        if path.is_empty() {
            continue;
        }
        let trusted_scope = scope == GitRepositoryScope::RepositoryRoot;
        let literal_path = trusted_scope.then(|| trusted_commit_path(path)).flatten();
        if let Some(exact) = exact {
            // A copy leaves the source in place. Only single-record renames
            // make a commit part of both source and destination histories.
            let rename_source = if trusted_scope && status.starts_with('R') {
                source.and_then(trusted_commit_path)
            } else {
                None
            };
            if literal_path != Some(exact) && rename_source != Some(exact) {
                continue;
            }
        }
        files.push(GitCommitFileResponse {
            status: status.to_string(),
            path: commit_path_display(path),
            literal_path: literal_path.map(str::to_owned),
        });
    }
    files
}

/// Reads a complete repository-relative path without normalizing its spelling.
pub(super) fn trusted_commit_path(bytes: &[u8]) -> Option<&str> {
    let path = std::str::from_utf8(bytes).ok()?;
    (!path.contains('\0')
        && !path
            .split('/')
            .any(|component| matches!(component, "" | "." | "..")))
    .then_some(path)
}

fn name_status_code(field: &[u8]) -> Option<&str> {
    let status = std::str::from_utf8(field).ok()?;
    let letters = status.trim_end_matches(|character: char| character.is_ascii_digit());
    let score = &status[letters.len()..];
    if letters.is_empty()
        || !letters.bytes().all(|byte| {
            matches!(
                byte,
                b'A' | b'C' | b'D' | b'M' | b'R' | b'T' | b'U' | b'X' | b'B'
            )
        })
        || !(score.is_empty() || (matches!(letters, "C" | "M" | "R") && score.len() == 3))
    {
        return None;
    }
    Some(status)
}

fn legacy_name_status_row(line: &str) -> Option<GitCommitFileResponse> {
    let (status, paths) = line.split_once('\t')?;
    let path = paths.rsplit('\t').next()?;
    (!path.is_empty()).then(|| GitCommitFileResponse {
        status: status.to_owned(),
        path: path.to_owned(),
        literal_path: None,
    })
}

fn commit_path_display(path: &[u8]) -> String {
    // Match Git's C-style quoting with core.quotepath=false. Quote on bytes
    // before lossily decoding the display value, since Git leaves high bytes
    // alone even when it must quote an ASCII control, quote or backslash.
    let Some(first) = path
        .iter()
        .position(|byte| byte.is_ascii_control() || matches!(byte, b'"' | b'\\'))
    else {
        return String::from_utf8_lossy(path).into_owned();
    };
    let mut quoted = Vec::with_capacity(path.len() + 2);
    quoted.push(b'"');
    quoted.extend_from_slice(&path[..first]);
    for &byte in &path[first..] {
        let escape = match byte {
            b'"' | b'\\' => byte,
            0x07 => b'a',
            0x08 => b'b',
            b'\t' => b't',
            b'\n' => b'n',
            0x0b => b'v',
            0x0c => b'f',
            b'\r' => b'r',
            _ if byte.is_ascii_control() => {
                quoted.extend_from_slice(&[
                    b'\\',
                    b'0' + (byte >> 6),
                    b'0' + ((byte >> 3) & 7),
                    b'0' + (byte & 7),
                ]);
                continue;
            }
            _ => {
                quoted.push(byte);
                continue;
            }
        };
        quoted.extend_from_slice(&[b'\\', escape]);
    }
    quoted.push(b'"');
    String::from_utf8_lossy(&quoted).into_owned()
}

pub(crate) fn parse_stash(line: &str) -> Option<GitStashResponse> {
    let columns = line.split('\u{1f}').collect::<Vec<_>>();
    if columns.len() < 3 {
        return None;
    }
    let reference = columns[0].trim();
    if reference.is_empty() {
        return None;
    }
    let subject = columns[1].trim();
    let lower = subject.to_ascii_lowercase();
    let marker = lower.find("on ").or_else(|| lower.find(" on "));
    let branch = marker.and_then(|index| {
        let raw = &subject[index + 3..];
        raw.split_once(':')
            .or_else(|| raw.split_once(','))
            .map(|(branch, _)| branch.trim().to_string())
            .filter(|branch| !branch.is_empty())
    });
    let message = marker
        .and_then(|index| {
            subject[index + 3..]
                .split_once(':')
                .map(|(_, message)| message)
        })
        .or_else(|| subject.split_once(':').map(|(_, message)| message))
        .unwrap_or(subject)
        .trim()
        .to_string();
    Some(GitStashResponse {
        reference: reference.to_string(),
        oid: columns
            .get(3)
            .copied()
            .unwrap_or_default()
            .trim()
            .to_string(),
        message,
        branch,
        date: columns[2].trim().to_string(),
    })
}

#[cfg(test)]
mod commit_name_status_tests {
    use super::*;

    #[test]
    fn copies_and_combined_statuses_take_the_destination_path() {
        let files = parse_commit_name_status(
            b"C100\0source\0copy\\\0RM\0merge\0",
            GitRepositoryScope::RepositoryRoot,
            None,
        );
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].status, "C100");
        assert_eq!(files[0].path, "\"copy\\\\\"");
        assert_eq!(files[0].literal_path.as_deref(), Some("copy\\"));
        assert_eq!(files[1].status, "RM");
        assert_eq!(files[1].literal_path.as_deref(), Some("merge"));
    }

    #[test]
    fn exact_commit_name_status_uses_independently_valid_rename_fields() {
        let data = b"C100\0copy-source\0copy\0RM\0merge\0R100\0from\0invalid-\xff\0R100\0invalid-\xff\0to\0";
        let paths =
            |path| parse_commit_name_status(data, GitRepositoryScope::RepositoryRoot, Some(path));
        assert!(paths("copy-source").is_empty());
        assert_eq!(paths("copy")[0].status, "C100");
        assert_eq!(paths("merge")[0].status, "RM");
        assert_eq!(paths("from")[0].literal_path, None);
        assert_eq!(paths("to")[0].literal_path.as_deref(), Some("to"));
        assert!(paths("invalid-�").is_empty());
    }
}
