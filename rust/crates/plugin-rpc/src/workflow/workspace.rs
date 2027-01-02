//! Project bounded snapshots of live workspace resources. The native owner
//! takes immutable windows and waits for events outside the window thread.

use super::{core_invalid, cut_tail};
use lithe_protocol::CoreError;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const PAGE_BYTES: usize = 32 * 1024;
const MAX_LINES: usize = super::OUTPUT_LINES;
const MAX_CONSOLE_BYTES: usize = 4 << 20;
const MAX_BUILD_ROWS: usize = 128;

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Projection {
    #[serde(rename = "workspaceExecutionWait")]
    ExecutionWait {
        kind: String,
        wait_milliseconds: Option<u64>,
    },
    #[serde(rename = "workspaceOutputWindow")]
    OutputWindow {
        #[serde(rename = "operationID")]
        id: String,
        first: u64,
        length: usize,
        cursor: Option<String>,
    },
    #[serde(rename = "workspaceOutputPage")]
    OutputPage {
        #[serde(rename = "operationID")]
        id: String,
        first: u64,
        length: usize,
        offset: usize,
        text: String,
    },
    #[serde(rename = "workspaceOutputFilter")]
    OutputFilter {
        lines: Vec<String>,
        level: Option<String>,
        contains: Option<String>,
        tail_lines: Option<usize>,
        #[serde(default)]
        newer: String,
        #[serde(default)]
        evicted: bool,
    },
    #[serde(rename = "workspaceBuildPage")]
    BuildPage {
        section: Option<String>,
        #[serde(rename = "projectID")]
        project: Option<String>,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
        selected: Value,
        status: Option<BuildStatus>,
        rows: Vec<Value>,
        #[serde(default)]
        more: bool,
        previous: Option<BuildProgress>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildStatus {
    loaded: bool,
    loading: bool,
    failed: String,
    running: bool,
}

/// Carries only matching rows for the requested page between source windows.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildProgress {
    skipped: usize,
    items: Vec<Value>,
}

pub(super) fn project(payload: Value) -> Result<Value, CoreError> {
    let projection = serde_json::from_value(payload).map_err(|_| core_invalid())?;
    match projection {
        Projection::ExecutionWait {
            kind,
            wait_milliseconds,
        } => {
            if !matches!(kind.as_str(), "build" | "run") {
                return Err(core_invalid());
            }
            match wait_milliseconds {
                Some(ms @ 0..=5000) => Ok(json!({"until":"finished","milliseconds":ms})),
                Some(_) => Err(core_invalid()),
                None if kind == "run" => Ok(json!({"until":"launched","milliseconds":5000})),
                None => Ok(json!({"until":"reserved","milliseconds":0})),
            }
        }
        Projection::OutputWindow {
            id,
            first,
            length,
            cursor,
        } => {
            if id.is_empty() || length > MAX_CONSOLE_BYTES {
                return Err(core_invalid());
            }
            let cursor = cursor.as_deref().unwrap_or_default();
            let position = cursor
                .split_once(':')
                .and_then(|(n, _)| n.parse::<usize>().ok())
                .filter(|&n| n <= length && cursor == output_cursor(&id, first, n));
            let offset = position.unwrap_or_default();
            // Include up to three lookahead bytes to finish a scalar at the cut.
            Ok(json!({
                "offset": offset,
                "size": (length - offset).min(PAGE_BYTES + 3),
                "reset": !cursor.is_empty() && position.is_none(),
            }))
        }
        Projection::OutputPage {
            id,
            first,
            length,
            offset,
            text,
        } => {
            let remaining = length.checked_sub(offset).ok_or_else(core_invalid)?;
            let window = remaining.min(PAGE_BYTES)..=remaining.min(PAGE_BYTES + 3);
            if id.is_empty() || length > MAX_CONSOLE_BYTES || !window.contains(&text.len()) {
                return Err(core_invalid());
            }
            let page = &text[..text.floor_char_boundary(PAGE_BYTES)];
            let end = offset + page.len();
            Ok(
                json!({"output":page,"nextCursor":output_cursor(&id,first,end),"hasMore":end<length}),
            )
        }
        Projection::OutputFilter {
            lines,
            level,
            contains,
            tail_lines,
            newer,
            evicted,
        } => filter_output(
            lines,
            level.as_deref(),
            contains.as_deref(),
            tail_lines.unwrap_or(MAX_LINES),
            newer,
            evicted,
        ),
        Projection::BuildPage {
            section,
            project,
            offset,
            limit,
            selected,
            status,
            rows,
            more,
            previous,
        } => {
            let page = BuildPage {
                section: section.as_deref().unwrap_or("summary"),
                project: project.as_deref(),
                offset,
                limit: limit.unwrap_or(20),
                selected,
                status,
            };
            page.project(rows, more, previous.unwrap_or_default())
        }
    }
}

// A console only appends immutable completed lines. Its first sequence changes
// on every eviction or clear, even if the replacement bytes are identical.
fn output_cursor(id: &str, first: u64, offset: usize) -> String {
    let mut hash = Sha256::new();
    hash.update(id.as_bytes());
    hash.update(first.to_be_bytes());
    hash.update((offset as u64).to_be_bytes());
    format!("{offset}:{:x}", hash.finalize())
}

fn filter_output(
    lines: Vec<String>,
    level: Option<&str>,
    contains: Option<&str>,
    tail: usize,
    newer: String,
    evicted: bool,
) -> Result<Value, CoreError> {
    if lines.len() > MAX_LINES
        || lines.iter().map(|s| s.len() + 1).sum::<usize>() > MAX_CONSOLE_BYTES
        || newer.len() > PAGE_BYTES
        || !(1..=MAX_LINES).contains(&tail)
        || !matches!(level, None | Some("error" | "warning" | "errorOrWarning"))
        || contains.is_some_and(|s| s.trim().is_empty() || s.chars().count() > 256)
    {
        return Err(core_invalid());
    }
    let needle = contains.unwrap_or_default().to_lowercase();
    let mut remaining = PAGE_BYTES - newer.len();
    let mut count = newer.lines().count();
    let mut matches = Vec::new();
    let mut truncated = evicted;
    for line in lines.iter().rev() {
        if level.is_some() || !needle.is_empty() {
            let text = line.to_lowercase();
            if !text.contains(&needle) {
                continue;
            }
            let error = text.contains("error") || text.contains("错误");
            let warning = text.contains("warn") || text.contains("警告");
            let include = match level {
                Some("error") => error,
                Some("warning") => warning,
                Some("errorOrWarning") => error || warning,
                _ => true,
            };
            if !include {
                continue;
            }
        }
        if count >= tail || remaining == 0 {
            truncated = true;
            break;
        }
        let suffix = cut_tail(line, remaining - 1);
        matches.push(suffix);
        if suffix.len() != line.len() {
            truncated = true;
            break;
        }
        remaining -= line.len() + 1;
        count += 1;
    }
    let mut output = String::new();
    for line in matches.into_iter().rev() {
        output.push_str(line);
        output.push('\n');
    }
    output.push_str(&newer);
    Ok(json!({"output":output,"truncated":truncated}))
}

struct BuildPage<'a> {
    section: &'a str,
    project: Option<&'a str>,
    offset: usize,
    limit: usize,
    selected: Value,
    status: Option<BuildStatus>,
}

impl BuildPage<'_> {
    fn project(
        self,
        rows: Vec<Value>,
        more: bool,
        mut progress: BuildProgress,
    ) -> Result<Value, CoreError> {
        if !matches!(
            self.section,
            "summary" | "projects" | "targets" | "modelTasks" | "declaredTasks" | "options"
        ) || self.project.is_some()
            && !matches!(self.section, "projects" | "targets" | "modelTasks")
            || !self.selected.is_object()
            || rows.len() > MAX_BUILD_ROWS
            || !(1..=100).contains(&self.limit)
            || self.offset > i32::MAX as usize
            || progress.skipped > self.offset
            || progress.items.len() > self.limit
        {
            return Err(core_invalid());
        }
        let key = if self.section == "summary" {
            "instances"
        } else {
            "items"
        };
        let mut result = json!({
            "section": self.section,
            "selected": self.selected,
            "offset": self.offset,
            key: [],
            "truncated": false,
            "hasMore": true,
            "nextOffset": self.offset + self.limit,
        });
        if let Some(status) = self.status {
            result["loaded"] = json!(status.loaded);
            result["loading"] = json!(status.loading);
            result["failed"] = json!(status.failed);
            result["running"] = json!(status.running);
        }
        // Reserve the largest possible continuation before accepting a row.
        let mut size = wire_size(&result)?;
        for row in &progress.items {
            size += wire_size(row)? + 1;
        }
        if size > PAGE_BYTES {
            return Err(core_invalid());
        }
        let mut has_more = false;
        let mut truncated = false;
        for row in rows {
            if !row.is_object() {
                return Err(core_invalid());
            }
            if self.project.is_some_and(|id| row["projectID"] != id) {
                continue;
            }
            if progress.skipped < self.offset {
                progress.skipped += 1;
                continue;
            }
            if progress.items.len() == self.limit {
                has_more = true;
                break;
            }
            size += wire_size(&row)? + 1;
            if size > PAGE_BYTES {
                truncated = true;
                has_more = true;
                break;
            }
            progress.items.push(row);
        }
        if !has_more && more {
            return Ok(json!({"previous":{"skipped":progress.skipped,"items":progress.items}}));
        }
        if has_more {
            // Skip a single unrepresentable row only on an otherwise empty page.
            result["nextOffset"] = json!(self.offset + progress.items.len().max(1));
        } else {
            result.as_object_mut().unwrap().remove("nextOffset");
        }
        result["truncated"] = json!(truncated);
        result["hasMore"] = json!(has_more);
        result[key] = Value::Array(progress.items);
        Ok(result)
    }
}

// The host's JSON encoder escapes HTML delimiters and JS line separators.
fn wire_size(value: &Value) -> Result<usize, CoreError> {
    let text = serde_json::to_string(value).map_err(|_| core_invalid())?;
    Ok(text.len()
        + 5 * text.matches(['<', '>', '&']).count()
        + 3 * text.matches(['\u{2028}', '\u{2029}']).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_query_fixtures() {
        let examples: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/plugins/workspace-queries.json"
        ))
        .unwrap();
        for example in examples.as_array().unwrap() {
            assert_eq!(
                crate::workflow::command(example["request"].clone()).unwrap(),
                example["result"]
            );
        }
    }

    #[test]
    fn output_pages_bind_execution_and_first_line_across_appends() {
        let text = "x".repeat(PAGE_BYTES - 1) + "界!";
        let page = project(json!({
            "operation": "workspaceOutputPage", "operationID": "a",
            "first": 3, "offset": 0, "text": text, "length": text.len(),
        }))
        .unwrap();
        assert_eq!(page["output"].as_str().unwrap().len(), PAGE_BYTES - 1);
        assert_eq!(page["hasMore"], true);
        let window = |id: &str, first: u64, cursor: &Value| {
            project(json!({
                "operation": "workspaceOutputWindow", "operationID": id,
                "first": first, "length": text.len() + 20, "cursor": cursor,
            }))
            .unwrap()
        };
        let cursor = &page["nextCursor"];
        assert_eq!(window("a", 3, cursor)["offset"], PAGE_BYTES - 1);
        for invalid in [
            window("b", 3, cursor),
            window("a", 4, cursor),
            window("a", 3, &json!("bad")),
        ] {
            assert_eq!(invalid["offset"], 0);
            assert_eq!(invalid["reset"], true);
        }
    }

    #[test]
    fn filtered_output_keeps_the_latest_utf8_suffix_and_joins_windows() {
        let line = "警告".to_owned() + &"界".repeat(PAGE_BYTES);
        let result = project(json!({
            "operation": "workspaceOutputFilter", "level": "warning",
            "lines": [line], "newer": "WARN\n",
        }))
        .unwrap();
        assert_eq!(result["truncated"], true);
        let output = result["output"].as_str().unwrap();
        assert!(output.ends_with("界\nWARN\n"));
        assert!((PAGE_BYTES - 2..=PAGE_BYTES).contains(&output.len()));
    }

    #[test]
    fn build_pages_bound_escaped_bytes_and_advance_past_oversized_rows() {
        let result = project(json!({
            "operation": "workspaceBuildPage", "selected": {},
            "rows": [{"name": "<".repeat(6000)}],
        }))
        .unwrap();
        assert_eq!(result["instances"], json!([]));
        assert_eq!(result["truncated"], true);
        assert_eq!(result["nextOffset"], 1);
        let part = project(json!({
            "operation": "workspaceBuildPage", "selected": {},
            "rows": [{"instanceID": "first"}], "more": true,
        }))
        .unwrap();
        let last = project(json!({
            "operation": "workspaceBuildPage", "selected": {},
            "previous": part["previous"], "rows": [{"instanceID": "second"}],
        }))
        .unwrap();
        assert_eq!(last["instances"][1]["instanceID"], "second");
        assert_eq!(last["hasMore"], false);
    }

    #[test]
    fn waits_preserve_default_launch_and_reservation_behavior() {
        for (kind, until, ms) in [("run", "launched", 5000), ("build", "reserved", 0)] {
            assert_eq!(
                project(json!({"operation":"workspaceExecutionWait","kind":kind})).unwrap(),
                json!({"until":until,"milliseconds":ms})
            );
            assert!(project(
                json!({"operation":"workspaceExecutionWait","kind":kind,"waitMilliseconds":5001})
            )
            .is_err());
        }
    }
}
