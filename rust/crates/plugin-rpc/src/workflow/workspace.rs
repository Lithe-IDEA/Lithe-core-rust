//! Project bounded snapshots of live workspace resources. The native owner
//! takes immutable windows and waits for events outside the window thread.

use super::{core_invalid, cut_tail};
use lithe_protocol::CoreError;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const PAGE_BYTES: usize = 32 * 1024;
const MAX_RESERVE_BYTES: usize = PAGE_BYTES / 2;
const MAX_LINES: usize = super::OUTPUT_LINES;
const MAX_CONSOLE_BYTES: usize = 4 << 20;
const MAX_BUILD_ROWS: usize = 128;
const MAX_QUERY_ITEMS: usize = 1000;
const SEVERITIES: [&str; 5] = ["all", "error", "warning", "information", "hint"];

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
    #[serde(rename = "workspaceQueryProject")]
    QueryProject {
        kind: String,
        path: Option<String>,
        severity: Option<String>,
        limit: Option<usize>,
        #[serde(default)]
        available: bool,
        #[serde(default)]
        building: bool,
        #[serde(default)]
        language_server: bool,
        #[serde(default)]
        truncated: bool,
        #[serde(default)]
        reserve_bytes: usize,
        items: Vec<QueryItem>,
    },
    #[serde(rename = "workspaceDocumentCheck")]
    DocumentCheck {
        path: String,
        limit: Option<usize>,
        #[serde(default)]
        available: bool,
        #[serde(default)]
        pending: bool,
        #[serde(default)]
        building: bool,
        #[serde(default)]
        disk_matches: bool,
        #[serde(default)]
        document_version: i64,
        #[serde(default)]
        diagnostic_version: i64,
        #[serde(default)]
        truncated: bool,
        items: Vec<QueryItem>,
    },
}

struct QueryProjection {
    kind: String,
    path: Option<String>,
    severity: Option<String>,
    limit: Option<usize>,
    available: bool,
    building: bool,
    language_server: bool,
    truncated: bool,
    reserve_bytes: usize,
    items: Vec<QueryItem>,
}

struct DocumentCheckInput {
    path: String,
    limit: Option<usize>,
    available: bool,
    pending: bool,
    building: bool,
    disk_matches: bool,
    document_version: i64,
    diagnostic_version: i64,
    truncated: bool,
    items: Vec<QueryItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QueryItem {
    path: String,
    line: i64,
    column: i64,
    #[serde(default)]
    severity: i64,
    #[serde(default)]
    message: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: u32,
    #[serde(default)]
    depth: i64,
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
        Projection::QueryProject {
            kind,
            path,
            severity,
            limit,
            available,
            building,
            language_server,
            truncated,
            reserve_bytes,
            items,
        } => QueryProjection {
            kind,
            path,
            severity,
            limit,
            available,
            building,
            language_server,
            truncated,
            reserve_bytes,
            items,
        }
        .project(),
        Projection::DocumentCheck {
            path,
            limit,
            available,
            pending,
            building,
            disk_matches,
            document_version,
            diagnostic_version,
            truncated,
            items,
        } => DocumentCheckInput {
            path,
            limit,
            available,
            pending,
            building,
            disk_matches,
            document_version,
            diagnostic_version,
            truncated,
            items,
        }
        .check(),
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

fn valid_workspace_file(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.contains(['\\', ':', '\0'])
        && !path.chars().any(char::is_control)
        && !lithe_platform::paths::invalid_entry_path(path, lithe_platform::Platform::Unix)
}

fn diagnostic_row(item: &QueryItem, line: i64, column: i64) -> Value {
    let mut row = Map::new();
    row.insert("path".to_owned(), json!(item.path));
    row.insert("line".to_owned(), json!(line));
    row.insert("column".to_owned(), json!(column));
    row.insert(
        "severity".to_owned(),
        json!(SEVERITIES[item.severity as usize]),
    );
    if !item.message.is_empty() {
        row.insert("message".to_owned(), json!(item.message));
    }
    if !item.code.is_empty() {
        row.insert("code".to_owned(), json!(item.code));
    }
    if !item.source.is_empty() {
        row.insert("source".to_owned(), json!(item.source));
    }
    Value::Object(row)
}

impl QueryProjection {
    fn project(self) -> Result<Value, CoreError> {
        let diagnostics = matches!(self.kind.as_str(), "diagnostics" | "operationDiagnostics");
        let symbols = matches!(self.kind.as_str(), "document" | "workspace");
        let locations = matches!(self.kind.as_str(), "definition" | "references");
        if !(diagnostics || symbols || locations) || self.items.len() > MAX_QUERY_ITEMS {
            return Err(core_invalid());
        }
        let limit = self.limit.unwrap_or(20);
        if !(1..=100).contains(&limit) {
            return Err(core_invalid());
        }
        if self.kind == "operationDiagnostics" {
            if self.reserve_bytes > MAX_RESERVE_BYTES {
                return Err(core_invalid());
            }
        } else if self.reserve_bytes != 0 {
            return Err(core_invalid());
        }
        let path_filter = self.path.as_deref().filter(|p| !p.is_empty());
        if path_filter.is_some_and(|p| !diagnostics || !valid_workspace_file(p)) {
            return Err(core_invalid());
        }
        let severity_code = if diagnostics {
            let name = self.severity.as_deref().unwrap_or("error");
            SEVERITIES
                .iter()
                .position(|&candidate| candidate == name)
                .ok_or_else(core_invalid)? as i64
        } else {
            if self.severity.is_some() {
                return Err(core_invalid());
            }
            0
        };

        let origin = if symbols || self.language_server {
            "languageServer"
        } else {
            "fileLocal"
        };
        let envelope = match self.kind.as_str() {
            "diagnostics" => {
                json!({"diagnostics":[],"state":"unavailable","verified":false,"truncated":false})
            }
            "operationDiagnostics" => json!({"diagnostics":[],"truncated":false}),
            "document" | "workspace" => {
                json!({"symbols":[],"origin":"languageServer","truncated":false})
            }
            _ => json!({"locations":[],"origin":origin,"truncated":false}),
        };
        let mut size = wire_size(&envelope)? + self.reserve_bytes;
        if size > PAGE_BYTES {
            return Err(core_invalid());
        }

        let mut rows = Vec::with_capacity(self.items.len().min(limit));
        let mut truncated = self.truncated;
        let mut seen = HashSet::new();
        for item in self.items {
            let (Some(line), Some(column)) = (item.line.checked_add(1), item.column.checked_add(1))
            else {
                truncated = true;
                continue;
            };
            if !valid_workspace_file(&item.path) || item.line < 0 || item.column < 0 {
                truncated = true;
                continue;
            }
            let row = if diagnostics {
                if !(1..=4).contains(&item.severity) {
                    truncated = true;
                    continue;
                }
                if path_filter.is_some_and(|p| item.path != p) {
                    continue;
                }
                if severity_code != 0 && item.severity != severity_code {
                    continue;
                }
                diagnostic_row(&item, line, column)
            } else {
                if symbols && item.depth < 0 {
                    truncated = true;
                    continue;
                }
                let dedupe_name = if symbols {
                    item.name.clone()
                } else {
                    String::new()
                };
                if !seen.insert((item.path.clone(), dedupe_name, item.line, item.column)) {
                    continue;
                }
                if symbols {
                    json!({
                        "path": item.path,
                        "line": line,
                        "column": column,
                        "name": item.name,
                        "kind": item.kind,
                        "depth": item.depth,
                    })
                } else {
                    json!({"path": item.path, "line": line, "column": column})
                }
            };
            if rows.len() >= limit {
                truncated = true;
                break;
            }
            size += wire_size(&row)? + 1;
            if size > PAGE_BYTES {
                truncated = true;
                break;
            }
            rows.push(row);
        }

        match self.kind.as_str() {
            "diagnostics" => {
                let state = if self.building {
                    "building"
                } else if !self.available && rows.is_empty() {
                    "unavailable"
                } else {
                    "snapshot"
                };
                Ok(json!({
                    "diagnostics": rows,
                    "state": state,
                    "verified": false,
                    "truncated": truncated,
                }))
            }
            "operationDiagnostics" => Ok(json!({
                "diagnostics": rows,
                "truncated": truncated,
            })),
            "document" | "workspace" => Ok(json!({
                "symbols": rows,
                "origin": "languageServer",
                "truncated": truncated,
            })),
            _ => Ok(json!({
                "locations": rows,
                "origin": origin,
                "truncated": truncated,
            })),
        }
    }
}

impl DocumentCheckInput {
    // Only complete, untruncated error evidence for the matched disk text and
    // synchronized editor version can verify a clean document.
    fn check(self) -> Result<Value, CoreError> {
        let limit = self.limit.unwrap_or(20);
        if !valid_workspace_file(&self.path)
            || !(1..=100).contains(&limit)
            || self.items.len() > MAX_QUERY_ITEMS
            || self.document_version < 0
            || self.diagnostic_version < 0
        {
            return Err(core_invalid());
        }
        let envelope = json!({
            "scope": "document",
            "state": "unavailable",
            "verified": true,
            "documentVersion": self.document_version,
            "diagnostics": [],
            "truncated": false,
        });
        let mut size = wire_size(&envelope)?;
        let mut rows = Vec::with_capacity(self.items.len().min(limit));
        let mut truncated = self.truncated;
        for item in self.items {
            let (Some(line), Some(column)) = (item.line.checked_add(1), item.column.checked_add(1))
            else {
                truncated = true;
                continue;
            };
            if !valid_workspace_file(&item.path)
                || item.line < 0
                || item.column < 0
                || !(1..=4).contains(&item.severity)
            {
                truncated = true;
                continue;
            }
            if item.path != self.path || item.severity != 1 {
                continue;
            }
            let row = diagnostic_row(&item, line, column);
            if rows.len() >= limit {
                truncated = true;
                break;
            }
            size += wire_size(&row)? + 1;
            if size > PAGE_BYTES {
                truncated = true;
                break;
            }
            rows.push(row);
        }

        let state = if self.pending || self.building {
            "checking"
        } else if !self.available || self.document_version <= 0 || self.diagnostic_version <= 0 {
            "unavailable"
        } else if !self.disk_matches || self.document_version != self.diagnostic_version {
            "checking"
        } else if !rows.is_empty() {
            "errors"
        } else if !truncated {
            "clean"
        } else {
            "unavailable"
        };
        let verified = matches!(state, "clean" | "errors");
        let mut result = json!({
            "scope": "document",
            "state": state,
            "verified": verified,
            "diagnostics": if verified { rows } else { Vec::new() },
            "truncated": truncated,
        });
        if verified {
            result["documentVersion"] = json!(self.document_version);
        }
        Ok(result)
    }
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

    #[test]
    fn query_projection_converts_coordinates_dedupes_and_bounds_escaped_bytes() {
        let diag = project(json!({
            "operation": "workspaceQueryProject",
            "kind": "diagnostics",
            "path": "src/App.java",
            "severity": "error",
            "available": true,
            "items": [
                {"path": "src/Other.java", "line": 0, "column": 0, "severity": 1, "message": "ignored"},
                {"path": "src/App.java", "line": 2, "column": 4, "severity": 2, "message": "warn"},
                {"path": "src/App.java", "line": 9, "column": 3, "severity": 1, "message": "missing ;", "code": "E1", "source": "javac"}
            ]
        }))
        .unwrap();
        assert_eq!(diag["state"], "snapshot");
        assert_eq!(diag["verified"], false);
        assert_eq!(diag["truncated"], false);
        assert_eq!(
            diag["diagnostics"],
            json!([{"path":"src/App.java","line":10,"column":4,"severity":"error","message":"missing ;","code":"E1","source":"javac"}])
        );

        let locations = project(json!({
            "operation": "workspaceQueryProject",
            "kind": "references",
            "languageServer": false,
            "items": [
                {"path": "../escape.java", "line": 0, "column": 0},
                {"path": "src/App.java", "line": 1, "column": 2, "name": "a"},
                {"path": "src/App.java", "line": 1, "column": 2, "name": "b"}
            ]
        }))
        .unwrap();
        assert_eq!(locations["origin"], "fileLocal");
        assert_eq!(locations["truncated"], true);
        assert_eq!(
            locations["locations"],
            json!([{"path":"src/App.java","line":2,"column":3}])
        );

        let oversized = project(json!({
            "operation": "workspaceQueryProject",
            "kind": "operationDiagnostics",
            "reserveBytes": 512,
            "items": [
                {"path": "src/App.java", "line": 0, "column": 0, "severity": 1, "message": "<".repeat(6000)}
            ]
        }))
        .unwrap();
        assert_eq!(oversized["diagnostics"], json!([]));
        assert_eq!(oversized["truncated"], true);
    }

    #[test]
    fn document_check_never_verifies_clean_without_complete_matching_evidence() {
        let base = |extra: Value| {
            let mut req = json!({
                "operation": "workspaceDocumentCheck",
                "path": "src/App.java",
                "available": true,
                "diskMatches": true,
                "documentVersion": 7,
                "diagnosticVersion": 7,
                "items": []
            });
            for (k, v) in extra.as_object().unwrap() {
                req[k] = v.clone();
            }
            project(req).unwrap()
        };

        // Warnings alone do not invalidate clean error verification.
        let clean_with_warning = base(json!({
            "items": [{"path": "src/App.java", "line": 0, "column": 0, "severity": 2, "message": "unused"}]
        }));
        assert_eq!(clean_with_warning["state"], "clean");
        assert_eq!(clean_with_warning["verified"], true);
        assert_eq!(clean_with_warning["documentVersion"], 7);

        // Pending, building, disk mismatch, or version mismatch report checking without stale rows.
        for extra in [
            json!({"pending": true, "items": [{"path": "src/App.java", "line": 0, "column": 0, "severity": 1}]}),
            json!({"building": true}),
            json!({"diskMatches": false}),
            json!({"diagnosticVersion": 6}),
        ] {
            let res = base(extra);
            assert_eq!(res["state"], "checking");
            assert_eq!(res["verified"], false);
            assert_eq!(res["diagnostics"], json!([]));
            assert!(res.get("documentVersion").is_none());
        }

        // Missing availability, zero versions, host truncation, or oversized/invalid items never report clean.
        for extra in [
            json!({"available": false}),
            json!({"documentVersion": 0}),
            json!({"diagnosticVersion": 0}),
            json!({"truncated": true}),
            json!({"items": [{"path": "../outside.java", "line": 0, "column": 0, "severity": 1}]}),
            json!({"items": [{"path": "src/App.java", "line": 0, "column": 0, "severity": 1, "message": "<".repeat(6000)}]}),
        ] {
            let res = base(extra);
            assert_eq!(res["state"], "unavailable");
            assert_eq!(res["verified"], false);
            assert_eq!(res["diagnostics"], json!([]));
            assert!(res.get("documentVersion").is_none());
        }

        let errors = base(json!({
            "limit": 1,
            "items": [
                {"path": "src/App.java", "line": 4, "column": 1, "severity": 1, "message": "bad type"},
                {"path": "src/App.java", "line": 8, "column": 0, "severity": 1, "message": "second"}
            ]
        }));
        assert_eq!(errors["state"], "errors");
        assert_eq!(errors["verified"], true);
        assert_eq!(errors["documentVersion"], 7);
        assert_eq!(errors["truncated"], true);
        assert_eq!(errors["diagnostics"].as_array().unwrap().len(), 1);
    }
}
