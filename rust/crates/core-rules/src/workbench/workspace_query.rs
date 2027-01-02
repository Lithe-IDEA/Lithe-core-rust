//! Pure projection, document-verification and output-paging rules for workspace queries.
//!
//! Hosts collect live editor, language-server, build and console observations and pass bounded
//! snapshots here. This module performs no file-system, process or clock access and guarantees
//! that incomplete or mismatched evidence never produces a verified `clean` verdict.

use crate::{RuleError, RuleErrorCode};
use lithe_platform::Platform;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt::Write as _;

/// Core command that projects workspace diagnostics, symbols or navigation locations.
pub const PROJECT_WORKSPACE_QUERY: &str = "workbench.workspaceQuery.project";

/// Core command that evaluates verified document check status against disk and versioned errors.
pub const CHECK_WORKSPACE_DOCUMENT: &str = "workbench.workspaceQuery.checkDocument";

/// Core command that filters recent operation console lines within a 32 KiB UTF-8 budget.
pub const FILTER_OPERATION_OUTPUT: &str = "workbench.workspaceQuery.filterOutput";

/// Core command that pages operation output with a SHA-256 prefix-bound cursor.
pub const PAGE_OPERATION_OUTPUT: &str = "workbench.workspaceQuery.pageOutput";

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 100;
const MAX_QUERY_ITEMS: usize = 4096;
const MAX_PATH_BYTES: usize = 4096;
const QUERY_JSON_BUDGET: usize = 32 * 1024 - 256;
const MAX_OUTPUT_BYTES: usize = 32 * 1024;
const MAX_TAIL_LINES: usize = 4000;
const MAX_FILTER_LINES: usize = 65_536;
const MAX_CONTAINS_CHARS: usize = 256;
const MAX_PAGE_INPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_CURSOR_BYTES: usize = 128;

const SEVERITY_NAMES: [&str; 5] = ["all", "error", "warning", "information", "hint"];

/// Kind of workspace query being projected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceQueryKind {
    /// Workspace diagnostics snapshot.
    Diagnostics,
    /// Single-document verification errors.
    CheckDocument,
    /// Workspace symbol search.
    Symbols,
    /// Single-document outline symbols.
    Outline,
    /// Definition navigation locations.
    Definition,
    /// Reference navigation locations.
    References,
}

/// Severity filter accepted for diagnostic queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SeverityFilter {
    /// Include every valid diagnostic severity.
    All,
    /// Include only errors (severity 1).
    Error,
    /// Include only warnings (severity 2).
    Warning,
    /// Include only informational messages (severity 3).
    Information,
    /// Include only hints (severity 4).
    Hint,
}

impl SeverityFilter {
    fn code(self) -> u8 {
        match self {
            Self::All => 0,
            Self::Error => 1,
            Self::Warning => 2,
            Self::Information => 3,
            Self::Hint => 4,
        }
    }
}

/// Console line severity filter used by `operations/readOutput`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputLevel {
    /// Lines mentioning error markers.
    Error,
    /// Lines mentioning warning markers.
    Warning,
    /// Lines mentioning either error or warning markers.
    ErrorOrWarning,
}

/// One raw diagnostic, symbol or navigation candidate captured by the host.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceQueryItem {
    /// Workspace-relative slash path.
    pub path: String,
    /// Zero-based line number from internal editor/LSP state.
    pub line: i32,
    /// Zero-based UTF-16 column from internal editor/LSP state.
    pub column: i32,
    /// Diagnostic severity code (`1=error`, `2=warning`, `3=information`, `4=hint`).
    #[serde(default)]
    pub severity: u8,
    /// Optional diagnostic message.
    #[serde(default)]
    pub message: String,
    /// Optional diagnostic code.
    #[serde(default)]
    pub code: String,
    /// Optional diagnostic source.
    #[serde(default)]
    pub source: String,
    /// Optional symbol name.
    #[serde(default)]
    pub name: String,
    /// Optional LSP `SymbolKind` integer (`1..=26`).
    #[serde(default)]
    pub kind: u32,
    /// Optional outline nesting depth.
    #[serde(default)]
    pub depth: u32,
}

/// Request payload for [`PROJECT_WORKSPACE_QUERY`].
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectQueryRequest {
    /// Target query kind.
    pub kind: WorkspaceQueryKind,
    /// Optional workspace-relative path filter for diagnostic queries.
    #[serde(default)]
    pub path: String,
    /// Optional severity filter; defaults to `error` for diagnostic queries.
    #[serde(default)]
    pub severity: Option<SeverityFilter>,
    /// Maximum projected rows (`1..=100`, defaults to 20).
    #[serde(default = "default_limit")]
    pub limit: usize,
    /// Whether upstream collection already truncated candidates.
    #[serde(default)]
    pub truncated: bool,
    /// Whether a provider was available to answer the query.
    #[serde(default)]
    pub available: bool,
    /// Whether a workspace build is currently in flight.
    #[serde(default)]
    pub building: bool,
    /// Whether navigation results came from a language server rather than a file-local fallback.
    #[serde(default)]
    pub language_server: bool,
    /// Candidate items in provider order.
    #[serde(default)]
    pub items: Vec<WorkspaceQueryItem>,
}

/// Request payload for [`CHECK_WORKSPACE_DOCUMENT`].
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckDocumentRequest {
    /// Workspace-relative path of the checked document.
    pub path: String,
    /// Maximum projected error rows (`1..=100`, defaults to 20).
    #[serde(default = "default_limit")]
    pub limit: usize,
    /// Whether upstream error collection already truncated candidates.
    #[serde(default)]
    pub truncated: bool,
    /// Whether document diagnostics evidence is available.
    #[serde(default)]
    pub available: bool,
    /// Whether a workspace build is in flight.
    #[serde(default)]
    pub building: bool,
    /// Whether the language server or document synchronization is still pending.
    #[serde(default)]
    pub pending: bool,
    /// Current open editor document version.
    #[serde(default)]
    pub document_version: i64,
    /// Version reported on the published diagnostic set.
    #[serde(default)]
    pub diagnostic_version: i64,
    /// Whether the confirmed on-disk text matched the open document text.
    #[serde(default)]
    pub disk_matches: bool,
    /// Candidate error items in provider order.
    #[serde(default)]
    pub items: Vec<WorkspaceQueryItem>,
}

/// Request payload for [`FILTER_OPERATION_OUTPUT`].
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FilterOutputRequest {
    /// Retained console lines in chronological order.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Optional cap on returned trailing matching lines (`0` means unbounded by line count).
    #[serde(default)]
    pub tail_lines: usize,
    /// Optional severity text filter.
    #[serde(default)]
    pub level: Option<OutputLevel>,
    /// Optional case-insensitive substring filter (at most 256 Unicode scalar values).
    #[serde(default)]
    pub contains: String,
}

/// Result of [`FILTER_OPERATION_OUTPUT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterOutputResult {
    /// Selected trailing lines joined with `\n` (empty when no line matched).
    pub output: String,
    /// Whether the line cap or 32 KiB byte budget omitted earlier matching text.
    pub truncated: bool,
}

/// Request payload for [`PAGE_OPERATION_OUTPUT`].
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageOutputRequest {
    /// Opaque retained execution identifier bound into the cursor digest.
    #[serde(rename = "operationID")]
    pub operation_id: String,
    /// Full retained console text for this execution.
    #[serde(default)]
    pub output: String,
    /// Optional cursor returned by an earlier page.
    #[serde(default)]
    pub cursor: String,
}

/// Result of [`PAGE_OPERATION_OUTPUT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageOutputResult {
    /// UTF-8 slice for this page (at most 32 KiB).
    pub output: String,
    /// Prefix-bound cursor at the end of this page.
    pub next_cursor: String,
    /// True when a non-empty cursor did not match this execution or retained prefix.
    pub reset: bool,
    /// True when additional bytes remain after this page.
    pub has_more: bool,
}

fn default_limit() -> usize {
    DEFAULT_LIMIT
}

fn invalid(message: &'static str) -> RuleError {
    RuleError::new(RuleErrorCode::InvalidRequest, message)
}

fn plain_token(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= MAX_PATH_BYTES
        && !value.chars().any(char::is_control)
}

fn valid_workspace_file(path: &str) -> bool {
    !path.is_empty()
        && path != "."
        && path.len() <= MAX_PATH_BYTES
        && !path.contains([':', '\\', '\0'])
        && !path.chars().any(char::is_control)
        && !lithe_platform::paths::invalid_entry_path(path, Platform::Unix)
}

struct ProjectedRows {
    rows: Vec<Value>,
    truncated: bool,
}

fn project_rows(
    kind: WorkspaceQueryKind,
    path_filter: &str,
    severity_filter: SeverityFilter,
    limit: usize,
    initial_truncated: bool,
    items: &[WorkspaceQueryItem],
) -> ProjectedRows {
    let is_diagnostics = matches!(
        kind,
        WorkspaceQueryKind::Diagnostics | WorkspaceQueryKind::CheckDocument
    );
    let is_symbols = matches!(
        kind,
        WorkspaceQueryKind::Symbols | WorkspaceQueryKind::Outline
    );
    let mut rows = Vec::with_capacity(items.len().min(limit));
    let mut truncated = initial_truncated;
    let mut budget = QUERY_JSON_BUDGET;
    let mut seen: HashSet<(&str, &str, i32, i32)> = HashSet::new();

    for item in items {
        if !valid_workspace_file(&item.path)
            || item.line < 0
            || item.column < 0
            || (is_diagnostics && !path_filter.is_empty() && item.path != path_filter)
        {
            truncated = true;
            continue;
        }
        let mut row = Map::new();
        row.insert("path".to_owned(), Value::String(item.path.clone()));
        row.insert("line".to_owned(), json!(i64::from(item.line) + 1));
        row.insert("column".to_owned(), json!(i64::from(item.column) + 1));
        if is_diagnostics {
            let sev = usize::from(item.severity);
            if sev == 0
                || sev >= SEVERITY_NAMES.len()
                || (severity_filter != SeverityFilter::All
                    && severity_filter.code() != item.severity)
            {
                truncated = true;
                continue;
            }
            row.insert(
                "severity".to_owned(),
                Value::String(SEVERITY_NAMES[sev].to_owned()),
            );
            if !item.message.is_empty() {
                row.insert("message".to_owned(), Value::String(item.message.clone()));
            }
            if !item.code.is_empty() {
                row.insert("code".to_owned(), Value::String(item.code.clone()));
            }
            if !item.source.is_empty() {
                row.insert("source".to_owned(), Value::String(item.source.clone()));
            }
        } else {
            let key = (
                item.path.as_str(),
                item.name.as_str(),
                item.line,
                item.column,
            );
            if !seen.insert(key) {
                continue;
            }
            if is_symbols {
                row.insert("name".to_owned(), Value::String(item.name.clone()));
                row.insert("kind".to_owned(), json!(item.kind));
                row.insert("depth".to_owned(), json!(item.depth));
            }
        }
        let value = Value::Object(row);
        let encoded_len = serde_json::to_string(&value)
            .map(|encoded| encoded.len())
            .unwrap_or(usize::MAX);
        if rows.len() >= limit || encoded_len.saturating_add(1) > budget {
            truncated = true;
            break;
        }
        budget -= encoded_len + 1;
        rows.push(value);
    }

    ProjectedRows { rows, truncated }
}

/// Projects workspace diagnostics, symbols or locations with 1-based UTF-16 positions and a 32 KiB budget.
pub fn project_workspace_query(request: ProjectQueryRequest) -> Result<Value, RuleError> {
    if request.limit == 0 || request.limit > MAX_LIMIT || request.items.len() > MAX_QUERY_ITEMS {
        return Err(invalid("Invalid workspace query bounds"));
    }
    if !request.path.is_empty() && !valid_workspace_file(&request.path) {
        return Err(invalid("Invalid workspace query path"));
    }
    let severity = request.severity.unwrap_or(SeverityFilter::Error);
    let projected = project_rows(
        request.kind,
        &request.path,
        severity,
        request.limit,
        request.truncated,
        &request.items,
    );
    match request.kind {
        WorkspaceQueryKind::Diagnostics | WorkspaceQueryKind::CheckDocument => {
            let state = if request.building {
                "building"
            } else if !request.available && projected.rows.is_empty() {
                "unavailable"
            } else {
                "snapshot"
            };
            Ok(json!({
                "diagnostics": projected.rows,
                "state": state,
                "verified": false,
                "truncated": projected.truncated,
            }))
        }
        WorkspaceQueryKind::Symbols | WorkspaceQueryKind::Outline => Ok(json!({
            "symbols": projected.rows,
            "origin": "languageServer",
            "truncated": projected.truncated,
        })),
        WorkspaceQueryKind::Definition | WorkspaceQueryKind::References => Ok(json!({
            "locations": projected.rows,
            "origin": if request.language_server { "languageServer" } else { "fileLocal" },
            "truncated": projected.truncated,
        })),
    }
}

/// Evaluates verified single-document check status without ever reporting `clean` on missing proof.
pub fn check_workspace_document(request: CheckDocumentRequest) -> Result<Value, RuleError> {
    if !valid_workspace_file(&request.path)
        || request.limit == 0
        || request.limit > MAX_LIMIT
        || request.items.len() > MAX_QUERY_ITEMS
    {
        return Err(invalid("Invalid document check request"));
    }
    let projected = project_rows(
        WorkspaceQueryKind::CheckDocument,
        &request.path,
        SeverityFilter::Error,
        request.limit,
        request.truncated,
        &request.items,
    );
    let state = if !request.available && !request.pending && !request.building {
        "unavailable"
    } else if request.pending
        || request.building
        || !request.disk_matches
        || request.document_version <= 0
        || request.document_version != request.diagnostic_version
    {
        "checking"
    } else if !projected.rows.is_empty() {
        "errors"
    } else if request.items.is_empty() && !projected.truncated {
        "clean"
    } else {
        "unavailable"
    };
    let verified = matches!(state, "clean" | "errors");
    let mut out = Map::new();
    out.insert("scope".to_owned(), Value::String("document".to_owned()));
    out.insert("state".to_owned(), Value::String(state.to_owned()));
    out.insert("verified".to_owned(), Value::Bool(verified));
    if verified {
        out.insert(
            "documentVersion".to_owned(),
            json!(request.document_version),
        );
        out.insert("diagnostics".to_owned(), Value::Array(projected.rows));
    } else {
        out.insert("diagnostics".to_owned(), Value::Array(Vec::new()));
    }
    out.insert("truncated".to_owned(), Value::Bool(projected.truncated));
    Ok(Value::Object(out))
}

/// Selects matching trailing console lines within a 32 KiB UTF-8 budget.
pub fn filter_operation_output(
    request: FilterOutputRequest,
) -> Result<FilterOutputResult, RuleError> {
    if request.tail_lines > MAX_TAIL_LINES
        || request.lines.len() > MAX_FILTER_LINES
        || request.contains.chars().count() > MAX_CONTAINS_CHARS
    {
        return Err(invalid("Invalid output filter request"));
    }
    let needle = request.contains.to_lowercase();
    let mut selected: Vec<&str> = Vec::new();
    let mut remaining = MAX_OUTPUT_BYTES;
    let mut truncated = false;

    for raw in request.lines.iter().rev() {
        let mut line = raw.as_str();
        if request.level.is_some() || !needle.is_empty() {
            let lowered = line.to_lowercase();
            if !lowered.contains(&needle) {
                continue;
            }
            let err_line = lowered.contains("error") || lowered.contains("错误");
            let warn_line = lowered.contains("warn") || lowered.contains("警告");
            let matches_level = match request.level {
                None => true,
                Some(OutputLevel::Error) => err_line,
                Some(OutputLevel::Warning) => warn_line,
                Some(OutputLevel::ErrorOrWarning) => err_line || warn_line,
            };
            if !matches_level {
                continue;
            }
        }
        if remaining <= 1 || (request.tail_lines > 0 && selected.len() == request.tail_lines) {
            truncated = true;
            break;
        }
        if line.len() + 1 > remaining {
            let mut start = line.len() + 1 - remaining;
            while start < line.len() && !line.is_char_boundary(start) {
                start += 1;
            }
            line = &line[start..];
            truncated = true;
        }
        selected.push(line);
        remaining = remaining.saturating_sub(line.len() + 1);
        if truncated {
            break;
        }
    }

    if selected.is_empty() {
        return Ok(FilterOutputResult {
            output: String::new(),
            truncated,
        });
    }
    selected.reverse();
    let mut output = selected.join("\n");
    output.push('\n');
    Ok(FilterOutputResult { output, truncated })
}

fn cursor_at(operation_id: &str, output: &str, offset: usize) -> String {
    let mut hasher = Sha256::new();
    hasher.update(operation_id.as_bytes());
    hasher.update([0u8]);
    hasher.update(&output.as_bytes()[..offset]);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    format!("{offset}:{hex}")
}

/// Pages execution output using a SHA-256 prefix-bound cursor and 32 KiB UTF-8 slices.
pub fn page_operation_output(request: PageOutputRequest) -> Result<PageOutputResult, RuleError> {
    if !plain_token(&request.operation_id)
        || request.output.len() > MAX_PAGE_INPUT_BYTES
        || request.cursor.len() > MAX_CURSOR_BYTES
    {
        return Err(invalid("Invalid output page request"));
    }
    let valid_start = request
        .cursor
        .split_once(':')
        .and_then(|(offset, _)| offset.parse::<usize>().ok())
        .filter(|&start| {
            start <= request.output.len()
                && request.output.is_char_boundary(start)
                && request.cursor == cursor_at(&request.operation_id, &request.output, start)
        });
    let (start, reset) = match valid_start {
        Some(offset) => (offset, false),
        None => (0, !request.cursor.is_empty()),
    };
    let mut end = request.output.len().min(start + MAX_OUTPUT_BYTES);
    while end > start && !request.output.is_char_boundary(end) {
        end -= 1;
    }
    Ok(PageOutputResult {
        output: request.output[start..end].to_owned(),
        next_cursor: cursor_at(&request.operation_id, &request.output, end),
        reset,
        has_more: end < request.output.len(),
    })
}

/// Decodes and runs [`PROJECT_WORKSPACE_QUERY`].
pub fn project_workspace_query_json(payload: Value) -> Result<Value, RuleError> {
    let request: ProjectQueryRequest = serde_json::from_value(payload)
        .map_err(|_| invalid("Invalid workspace query projection request"))?;
    project_workspace_query(request)
}

/// Decodes and runs [`CHECK_WORKSPACE_DOCUMENT`].
pub fn check_workspace_document_json(payload: Value) -> Result<Value, RuleError> {
    let request: CheckDocumentRequest =
        serde_json::from_value(payload).map_err(|_| invalid("Invalid document check request"))?;
    check_workspace_document(request)
}

/// Decodes and runs [`FILTER_OPERATION_OUTPUT`].
pub fn filter_operation_output_json(payload: Value) -> Result<Value, RuleError> {
    let request: FilterOutputRequest =
        serde_json::from_value(payload).map_err(|_| invalid("Invalid output filter request"))?;
    serde_json::to_value(filter_operation_output(request)?)
        .map_err(|_| invalid("Output filter result could not be encoded"))
}

/// Decodes and runs [`PAGE_OPERATION_OUTPUT`].
pub fn page_operation_output_json(payload: Value) -> Result<Value, RuleError> {
    let request: PageOutputRequest =
        serde_json::from_value(payload).map_err(|_| invalid("Invalid output page request"))?;
    serde_json::to_value(page_operation_output(request)?)
        .map_err(|_| invalid("Output page result could not be encoded"))
}
