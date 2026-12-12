//! Decoding and shared ranking for plugin-contributed Search Everywhere results
//! (`plugins.searchProviders.decode`, plan API-08).
//!
//! A plugin backend registers a search provider for a workspace context and answers
//! queries through a regular plugin function. Core validates the reply shape, rejects
//! unsafe paths and oversized payloads, deduplicates by item ID, and computes the
//! matching degree and UTF-16 highlight ranges with the same Search Everywhere matcher
//! so every host displays consistent, bounded results without framework-specific logic.

use super::name_matching::match_name;
use crate::contracts::SearchNameRange;
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;

/// Default maximum number of normalized items returned when `limit` is omitted.
pub const DEFAULT_SEARCH_PROVIDER_LIMIT: usize = 50;
/// Hard ceiling on raw items accepted from one provider answer and returned to the host.
pub const MAX_SEARCH_PROVIDER_ITEMS: usize = 100;
/// Maximum UTF-8 byte length of an item's opaque `id` or `title`.
const MAX_ITEM_TEXT_BYTES: usize = 256;
/// Maximum UTF-8 byte length of an item's optional `subtitle`.
const MAX_ITEM_SUBTITLE_BYTES: usize = 512;
/// Maximum UTF-8 byte length of an item's optional `badge`.
const MAX_ITEM_BADGE_BYTES: usize = 24;
/// Maximum UTF-8 byte length of a file target's workspace-relative `path`.
const MAX_TARGET_PATH_BYTES: usize = 1024;
/// Maximum UTF-8 byte length of a function target's function ID.
const MAX_TARGET_FUNCTION_BYTES: usize = 128;
/// Maximum serialized UTF-8 byte length of a function target's opaque `data`.
const MAX_TARGET_DATA_BYTES: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecodeRequest {
    query: String,
    #[serde(default)]
    limit: Option<usize>,
    result: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderReply {
    items: Vec<RawSearchItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawSearchItem {
    id: String,
    title: String,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    badge: Option<String>,
    target: RawSearchTarget,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum RawSearchTarget {
    File {
        path: String,
        #[serde(default)]
        line: Option<u32>,
        #[serde(default)]
        column: Option<u32>,
    },
    Function {
        function: String,
        #[serde(default)]
        data: Option<Value>,
    },
}

/// Validated, ranked target of a plugin search item.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DecodedSearchTarget {
    /// Opens a workspace-relative file at an optional 1-based line and column.
    File {
        /// `/`-separated workspace-relative path without traversal segments.
        path: String,
        /// Optional 1-based line number.
        #[serde(skip_serializing_if = "Option::is_none")]
        line: Option<u32>,
        /// Optional 1-based column number (only present when `line` is set).
        #[serde(skip_serializing_if = "Option::is_none")]
        column: Option<u32>,
    },
    /// Invokes a function registered on the same plugin backend session.
    Function {
        /// Plugin function ID on the owning session.
        function: String,
        /// Opaque plugin data passed back to the function on activation.
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
    },
}

/// Validated, ranked search item returned by `plugins.searchProviders.decode`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedSearchItem {
    /// Opaque provider-unique identifier of the item.
    pub id: String,
    /// Primary display label of the item.
    pub title: String,
    /// Optional secondary context (such as enclosing handler, class, or schema).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Optional short prefix badge (such as an HTTP method or entity kind).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    /// Action taken when the user selects or previews this item.
    pub target: DecodedSearchTarget,
    /// Deterministic Search Everywhere matching score for ordering across sources.
    pub matching_degree: i32,
    /// UTF-16 highlight ranges within `title` matching the user's query.
    pub name_match_ranges: Vec<SearchNameRange>,
}

/// Validates and ranks one search provider's raw reply (`plugins.searchProviders.decode`).
///
/// Rejects malformed shapes, control characters, unsafe file paths, oversized payloads,
/// and limits outside `1..=100` with `ErrorCode::InvalidRequest`. Deduplicates items by
/// `id` (keeping the first occurrence), scores lexical matches against `query` with the
/// shared Search Everywhere matcher while preserving plugin semantic hits at baseline
/// degree `1`, and stable-sorts highest degree first.
pub fn decode_search_provider_results_command(payload: Value) -> Result<Value, CoreError> {
    let request: DecodeRequest = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid plugin search provider decode request.",
        )
        .with_details(error.to_string())
    })?;
    let limit = request.limit.unwrap_or(DEFAULT_SEARCH_PROVIDER_LIMIT);
    if limit == 0 || limit > MAX_SEARCH_PROVIDER_ITEMS {
        return Err(refused("`limit` must be between 1 and 100."));
    }
    let reply: ProviderReply = serde_json::from_value(request.result).map_err(|error| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "A search provider must answer an object with only `items`.",
        )
        .with_details(error.to_string())
    })?;
    if reply.items.len() > MAX_SEARCH_PROVIDER_ITEMS {
        return Err(refused("A search provider may answer at most 100 items."));
    }

    let query = request.query.trim();
    let mut seen = HashSet::with_capacity(reply.items.len());
    let mut decoded = Vec::with_capacity(reply.items.len());

    for raw in reply.items {
        let id = validate_required_text(&raw.id, MAX_ITEM_TEXT_BYTES, "item.id")?;
        let title = validate_required_text(&raw.title, MAX_ITEM_TEXT_BYTES, "item.title")?;
        let subtitle = validate_optional_text(
            raw.subtitle.as_deref(),
            MAX_ITEM_SUBTITLE_BYTES,
            "item.subtitle",
        )?;
        let badge =
            validate_optional_text(raw.badge.as_deref(), MAX_ITEM_BADGE_BYTES, "item.badge")?;
        let target = validate_target(raw.target)?;

        if !seen.insert(id.clone()) {
            continue;
        }
        let (matching_degree, name_match_ranges) =
            score_item(query, &title, subtitle.as_deref(), badge.as_deref());
        decoded.push(DecodedSearchItem {
            id,
            title,
            subtitle,
            badge,
            target,
            matching_degree,
            name_match_ranges,
        });
    }

    // Stable sort preserves the provider's own ordering when matching degrees tie.
    decoded.sort_by_key(|item| std::cmp::Reverse(item.matching_degree));
    decoded.truncate(limit);
    Ok(json!({ "items": decoded }))
}

fn validate_required_text(value: &str, max_bytes: usize, field: &str) -> Result<String, CoreError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || value.len() > max_bytes || value.chars().any(char::is_control) {
        return Err(refused(&format!(
            "`{field}` must be a non-empty string of at most {max_bytes} UTF-8 bytes without control characters."
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_optional_text(
    value: Option<&str>,
    max_bytes: usize,
    field: &str,
) -> Result<Option<String>, CoreError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.len() > max_bytes || value.chars().any(char::is_control) {
        return Err(refused(&format!(
            "`{field}` must be at most {max_bytes} UTF-8 bytes without control characters."
        )));
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(Some(trimmed.to_string()))
}

fn validate_target(target: RawSearchTarget) -> Result<DecodedSearchTarget, CoreError> {
    match target {
        RawSearchTarget::File { path, line, column } => {
            if !is_safe_workspace_relative_path(&path) {
                return Err(refused(
                    "`target.path` must be a '/'-separated workspace-relative path of at most 1024 bytes without empty, '.' or '..' segments.",
                ));
            }
            if let Some(line_num) = line {
                if line_num == 0 {
                    return Err(refused("`target.line` must be a 1-based positive integer."));
                }
            }
            if let Some(col_num) = column {
                if col_num == 0 {
                    return Err(refused(
                        "`target.column` must be a 1-based positive integer.",
                    ));
                }
                if line.is_none() {
                    return Err(refused("`target.column` requires `target.line`."));
                }
            }
            Ok(DecodedSearchTarget::File { path, line, column })
        }
        RawSearchTarget::Function { function, data } => {
            if !is_valid_function_id(&function) {
                return Err(refused(
                    "`target.function` must be a valid plugin function ID.",
                ));
            }
            if let Some(ref value) = data {
                let encoded = serde_json::to_vec(value).map_err(|error| {
                    CoreError::new(ErrorCode::InvalidRequest, "Invalid `target.data` payload.")
                        .with_details(error.to_string())
                })?;
                if encoded.len() > MAX_TARGET_DATA_BYTES {
                    return Err(refused(
                        "`target.data` must be at most 16 KiB when serialized.",
                    ));
                }
            }
            Ok(DecodedSearchTarget::Function { function, data })
        }
    }
}

fn is_safe_workspace_relative_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_TARGET_PATH_BYTES
        && !path.starts_with('/')
        && !path.ends_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn is_valid_function_id(value: &str) -> bool {
    // Matches `lithe_plugin_model::is_function_id`: dot-separated lowerCamelCase segments.
    !value.is_empty()
        && value.len() <= MAX_TARGET_FUNCTION_BYTES
        && value.split('.').all(|segment| {
            let mut characters = segment.chars();
            characters
                .next()
                .is_some_and(|first| first.is_ascii_lowercase())
                && characters.all(|character| character.is_ascii_alphanumeric())
        })
}

fn score_item(
    query: &str,
    title: &str,
    subtitle: Option<&str>,
    badge: Option<&str>,
) -> (i32, Vec<SearchNameRange>) {
    if query.is_empty() {
        return (1, Vec::new());
    }
    if let Some(hit) = match_name(query, title) {
        return (hit.degree.max(2), hit.ranges);
    }
    if let Some(sub) = subtitle {
        if let Some(hit) = match_name(query, sub) {
            return ((hit.degree / 2).max(2), Vec::new());
        }
    }
    if let Some(tag) = badge {
        if let Some(hit) = match_name(query, tag) {
            return ((hit.degree / 4).max(2), Vec::new());
        }
    }
    // Preserve provider-supplied semantic matches below lexical hits so aliases or
    // non-textual matches returned by a backend still appear deterministically.
    (1, Vec::new())
}

fn refused(message: &str) -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_ranks_file_and_function_items_with_highlights() {
        let response = decode_search_provider_results_command(json!({
            "query": "/system/client/list",
            "limit": 10,
            "result": {
                "items": [
                    {
                        "id": "semantic-only",
                        "title": "/admin/accounts",
                        "subtitle": "AdminController#list",
                        "badge": "GET",
                        "target": {
                            "kind": "file",
                            "path": "src/main/java/AdminController.java",
                            "line": 12
                        }
                    },
                    {
                        "id": "exact-route",
                        "title": "/system/client/list",
                        "subtitle": "SystemClientController#list",
                        "badge": "GET",
                        "target": {
                            "kind": "file",
                            "path": "src/main/java/SystemClientController.java",
                            "line": 42,
                            "column": 5
                        }
                    },
                    {
                        "id": "exact-route",
                        "title": "/duplicate/ignored",
                        "target": {
                            "kind": "function",
                            "function": "search.open"
                        }
                    },
                    {
                        "id": "fn-target",
                        "title": "/system/client/list/export",
                        "badge": "POST",
                        "target": {
                            "kind": "function",
                            "function": "endpoints.openPreview",
                            "data": { "method": "POST" }
                        }
                    }
                ]
            }
        }))
        .expect("valid provider reply should decode");

        let items = response["items"].as_array().expect("items array");
        assert_eq!(items.len(), 3, "duplicate id must be dropped");
        assert_eq!(items[0]["id"], "exact-route");
        assert_eq!(items[0]["target"]["kind"], "file");
        assert_eq!(items[0]["target"]["line"], 42);
        assert_eq!(items[0]["target"]["column"], 5);
        assert!(
            !items[0]["nameMatchRanges"].as_array().unwrap().is_empty(),
            "exact title match must carry UTF-16 highlight ranges"
        );
        assert_eq!(items[1]["id"], "fn-target");
        assert_eq!(items[1]["target"]["kind"], "function");
        assert_eq!(items[1]["target"]["function"], "endpoints.openPreview");
        assert_eq!(items[2]["id"], "semantic-only");
        assert_eq!(items[2]["matchingDegree"], 1);
    }

    #[test]
    fn truncates_after_ranking_and_normalizes_blank_optionals() {
        let response = decode_search_provider_results_command(json!({
            "query": "users",
            "limit": 1,
            "result": {
                "items": [
                    {
                        "id": "other",
                        "title": "orders",
                        "subtitle": "   ",
                        "badge": "",
                        "target": { "kind": "function", "function": "db.openTable" }
                    },
                    {
                        "id": "users",
                        "title": "users",
                        "subtitle": "  public.users  ",
                        "badge": " TABLE ",
                        "target": { "kind": "function", "function": "db.openTable", "data": { "table": "users" } }
                    }
                ]
            }
        }))
        .expect("decode should succeed");

        let items = response["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], "users");
        assert_eq!(items[0]["subtitle"], "public.users");
        assert_eq!(items[0]["badge"], "TABLE");
    }

    #[test]
    fn rejects_invalid_shapes_paths_and_limits() {
        for bad in [
            json!({ "query": "x", "limit": 0, "result": { "items": [] } }),
            json!({ "query": "x", "limit": 101, "result": { "items": [] } }),
            json!({ "query": "x", "result": [] }),
            json!({ "query": "x", "result": { "items": [], "extra": true } }),
            json!({
                "query": "x",
                "result": {
                    "items": [{
                        "id": "a",
                        "title": "a",
                        "target": { "kind": "file", "path": "../secret.txt" }
                    }]
                }
            }),
            json!({
                "query": "x",
                "result": {
                    "items": [{
                        "id": "a",
                        "title": "a",
                        "target": { "kind": "file", "path": "/abs/path.java" }
                    }]
                }
            }),
            json!({
                "query": "x",
                "result": {
                    "items": [{
                        "id": "a",
                        "title": "a",
                        "target": { "kind": "file", "path": "src\\Main.java" }
                    }]
                }
            }),
            json!({
                "query": "x",
                "result": {
                    "items": [{
                        "id": "a",
                        "title": "a",
                        "target": { "kind": "file", "path": "src/Main.java", "line": 0 }
                    }]
                }
            }),
            json!({
                "query": "x",
                "result": {
                    "items": [{
                        "id": "a",
                        "title": "a",
                        "target": { "kind": "file", "path": "src/Main.java", "column": 3 }
                    }]
                }
            }),
            json!({
                "query": "x",
                "result": {
                    "items": [{
                        "id": "a",
                        "title": "a",
                        "target": { "kind": "function", "function": "bad func" }
                    }]
                }
            }),
            json!({
                "query": "x",
                "result": {
                    "items": [{
                        "id": "a",
                        "title": "a",
                        "target": { "kind": "function", "function": "bad_func" }
                    }]
                }
            }),
            json!({
                "query": "x",
                "result": {
                    "items": [{
                        "id": "a",
                        "title": "a",
                        "target": { "kind": "function", "function": "Bad.func" }
                    }]
                }
            }),
            json!({
                "query": "x",
                "result": {
                    "items": [{
                        "id": "a",
                        "title": "a",
                        "target": { "kind": "function", "function": "ok.fn", "data": "z".repeat(MAX_TARGET_DATA_BYTES + 1) }
                    }]
                }
            }),
        ] {
            let err = decode_search_provider_results_command(bad.clone())
                .expect_err("invalid input must fail");
            assert!(matches!(err.code, ErrorCode::InvalidRequest), "{bad}");
        }

        let too_many: Vec<Value> = (0..=MAX_SEARCH_PROVIDER_ITEMS)
            .map(|i| {
                json!({
                    "id": format!("id-{i}"),
                    "title": format!("item-{i}"),
                    "target": { "kind": "file", "path": "src/A.java" }
                })
            })
            .collect();
        let err = decode_search_provider_results_command(json!({
            "query": "item",
            "result": { "items": too_many }
        }))
        .expect_err("more than 100 items must fail");
        assert!(matches!(err.code, ErrorCode::InvalidRequest));
    }
}
