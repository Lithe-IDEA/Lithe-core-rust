//! Read-only code queries use the authorized project's published observations.
//! A diagnostic snapshot is never proof that a compilation ran or passed.
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(crate) const TOOLS: [&str; 3] = ["lithe_diagnostics", "lithe_definition", "lithe_references"];
const SEVERITIES: [&str; 5] = ["all", "error", "warning", "information", "hint"];
const DEFAULT_LIMIT: u64 = 20;
const MAX_LIMIT: u64 = 100;
const MAX_RESULT_BYTES: usize = 32 * 1024;

/// A query can address one portable file identity, never a URI or a client-supplied root.
pub(crate) fn valid_path(path: &str) -> bool {
    !path.chars().any(char::is_control)
        && !lithe_platform::paths::invalid_portable_relative_path(path)
        && !lithe_platform::paths::invalid_entry_path(path, lithe_platform::Platform::HOST)
}

pub(crate) fn schema(navigation: bool) -> Value {
    let mut properties = json!({
        "path":{"type":"string","minLength":1,"maxLength":4096,
            "description":"Workspace-relative file path using / separators."},
        "limit":{"type":"integer","minimum":1,"maximum":MAX_LIMIT,"default":DEFAULT_LIMIT}
    });
    let required = if navigation {
        for field in ["line", "column"] {
            properties[field] = json!({"type":"integer","minimum":1,"maximum":i32::MAX});
        }
        json!(["path", "line", "column"])
    } else {
        properties["severity"] = json!({"type":"string","enum":SEVERITIES,"default":"error"});
        json!([])
    };
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

/// Convert validated one-based inputs to the native document and storage conventions.
pub(crate) fn plan(name: &str, args: &Value) -> Option<Value> {
    if !TOOLS.contains(&name) {
        return None;
    }
    let limit = args["limit"].as_u64().unwrap_or(DEFAULT_LIMIT);
    let mut plan = json!({"path":args["path"].as_str().unwrap_or_default(),"limit":limit});
    if name == "lithe_diagnostics" {
        let severity = args["severity"].as_str().unwrap_or("error");
        plan["severity"] = json!(SEVERITIES.iter().position(|s| *s == severity)?);
    } else {
        // Servers may publish the same reference from several indexes. Read
        // a bounded candidate window before charging distinct locations.
        plan["candidateLimit"] = json!(limit * 4);
        plan["line"] = json!(args["line"].as_u64()?.checked_sub(1)?);
        plan["column"] = json!(args["column"].as_u64()?.checked_sub(1)?);
    }
    Some(plan)
}

/// Project only portable locations. Raw URIs, absolute file keys and unrelated
/// server fields must never escape through the native response.
pub(crate) fn project(plan: &Value, result: Value) -> Value {
    let Some(rows) = result["items"].as_array() else {
        return crate::catalog::failure("OPERATION_FAILED", "Missing code query result");
    };
    let mut truncated = result["truncated"] == true;
    let mut budget = MAX_RESULT_BYTES - 512; // envelope, array delimiters and flags
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    let limit = plan["limit"].as_u64().unwrap_or(DEFAULT_LIMIT) as usize;
    let diagnostics = plan.get("severity").is_some();
    for row in rows {
        let Some(mut item) = location(row) else {
            truncated = true;
            continue;
        };
        if diagnostics {
            let requested = plan["path"].as_str().unwrap_or_default();
            if !requested.is_empty()
                && !lithe_platform::names::same_path(
                    requested,
                    item["path"].as_str().unwrap_or_default(),
                    lithe_platform::Platform::HOST,
                )
            {
                continue;
            }
            if plan["severity"] != 0 && row["severity"] != plan["severity"] {
                continue;
            }
            let Some(severity) = row["severity"]
                .as_u64()
                .filter(|n| (1..=4).contains(n))
                .and_then(|n| SEVERITIES.get(n as usize))
            else {
                truncated = true;
                continue;
            };
            item["severity"] = json!(severity);
            for key in ["message", "source", "code"] {
                if let Some(text) = row[key].as_str() {
                    item[key] = json!(text);
                }
            }
        } else {
            // location() already checked these fields. Keep the first occurrence
            // and preserve the server's ranking rather than returning set order.
            let key = (
                row["path"].as_str(),
                row["line"].as_u64(),
                row["column"].as_u64(),
            );
            if !seen.insert(key) {
                continue;
            }
        }
        let Ok(encoded) = serde_json::to_vec(&item) else {
            return crate::catalog::failure(
                "OPERATION_FAILED",
                "Could not encode a code query result",
            );
        };
        if items.len() == limit || encoded.len() + 1 > budget {
            truncated = true;
            break;
        }
        budget -= encoded.len() + 1;
        items.push(item);
    }
    if diagnostics {
        let state = if result["building"] == true {
            "building"
        } else if items.is_empty() && result["available"] != true {
            "unavailable"
        } else {
            "snapshot"
        };
        json!({"diagnostics":items,"state":state,"verified":false,"truncated":truncated})
    } else {
        let origin = if result["languageServer"] == true {
            "languageServer"
        } else {
            "fileLocal"
        };
        json!({"locations":items,"origin":origin,"truncated":truncated})
    }
}

fn location(row: &Value) -> Option<Value> {
    let path = row["path"].as_str()?;
    if !valid_path(path) || path.len() > 4096 {
        return None;
    }
    let line = row["line"].as_u64()?.checked_add(1)?;
    let column = row["column"].as_u64()?.checked_add(1)?;
    Some(json!({"path":path,"line":line,"column":column}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{validate_served, Permissions, ToolExposure};

    #[test]
    fn code_queries_are_declared_read_only_and_strict() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/ide-api/code-queries.json"))
                .unwrap();
        let exposure: Vec<ToolExposure> =
            serde_json::from_value(fixture["exposure"].clone()).unwrap();
        let permissions = Permissions::default();
        for category in ["accepted", "rejected"] {
            for call in fixture[category].as_array().unwrap() {
                let name = call["name"].as_str().unwrap();
                let args = &call["arguments"];
                assert!(validate_served(name, args, &permissions, None).is_err());
                let checked = validate_served(name, args, &permissions, Some(&exposure));
                assert_eq!(checked.is_ok(), category == "accepted", "{call}");
                if category == "accepted" {
                    let input = json!({
                        "name": name, "arguments": args, "permissions": {}, "toolExposure": exposure
                    });
                    let verified = crate::execute("validate", input).unwrap();
                    assert_eq!(verified["mutation"], false);
                    assert_eq!(verified["query"], plan(name, args).unwrap());
                }
            }
        }
        let nav = plan("lithe_references", &json!({"path":"a","line":4,"column":7})).unwrap();
        assert_eq!(
            nav,
            json!({"line":3,"column":6,"limit":20,"candidateLimit":80,"path":"a"})
        );
    }

    #[test]
    fn diagnostic_projection_rechecks_scope_and_severity() {
        let request = plan("lithe_diagnostics", &json!({"path":"src/a.c"})).unwrap();
        let result = project(
            &request,
            json!({"items":[
                {"path":"src/b.c","line":1,"column":0,"severity":1},
                {"path":"src/a.c","line":1,"column":0,"severity":2},
                {"path":"src/a.c","line":1,"column":0,"severity":1,"message":"unknown name"}
            ]}),
        );
        assert_eq!(
            result["diagnostics"],
            json!([{
                "path":"src/a.c","line":2,"column":1,"severity":"error","message":"unknown name"
            }])
        );
        assert_eq!(result["state"], "snapshot");
        assert_eq!(result["verified"], false);
    }

    #[test]
    fn repeated_reference_locations_do_not_use_page_slots() {
        let first = json!({"path":"src/a.c","line":1,"column":21});
        let second = json!({"path":"src/a.c","line":2,"column":21});
        let result = project(
            &json!({"limit":2}),
            json!({
                "items":[first,first,second,second],"languageServer":true
            }),
        );
        assert_eq!(result["locations"][1]["line"], 3);
        assert_eq!(result["truncated"], false);
    }

    #[test]
    fn result_limits_do_not_imply_complete_or_clean() {
        let request = plan("lithe_diagnostics", &json!({})).unwrap();
        assert_eq!(request["severity"], 1);
        let empty = project(&request, json!({"items":[]}));
        assert_eq!(empty["state"], "unavailable");
        assert_eq!(empty["verified"], false);
        let row = json!({"path":"src/甲","line":1,"column":0,"severity":1,"message":"错".repeat(1000),"secret":1});
        let response = project(&request, json!({"items":vec![row;20],"building":true}));
        assert!(response.to_string().len() <= MAX_RESULT_BYTES);
        assert_eq!(response["truncated"], true);
        assert_eq!(response["state"], "building");
        assert!(response["diagnostics"][0].get("secret").is_none());
        assert_eq!(response["diagnostics"][0]["line"], 2);
        let response = project(
            &json!({"limit":1}),
            json!({"languageServer":true,"items":[
            {"path":"../out","line":0,"column":0},{"path":"in","line":0,"column":3},
            {"path":"in","line":2,"column":4}]}),
        );
        assert_eq!(
            response,
            json!({"locations":[{"path":"in","line":1,"column":4}],"origin":"languageServer","truncated":true})
        );
    }
}
