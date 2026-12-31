//! One capability catalog and validation boundary for plugins and MCP clients.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Native workflow implementations select which known tools they actually serve.
/// A restricted argument list can only narrow the canonical input schema.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolExposure {
    /// The catalog tool name.
    pub name: String,
    /// The arguments the host serves; absent keeps the full input schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Vec<String>>,
}

/// Resolves a bounded host declaration without accepting caller-supplied schemas.
/// Catalog order, permission hints, value types and required fields stay canonical.
pub fn exposed_tools(exposure: &[ToolExposure]) -> Result<Vec<Value>, String> {
    let catalog = tools();
    if exposure.len() > catalog.len() {
        return Err("Too many exposed IDE capabilities".into());
    }
    let mut selected = BTreeMap::new();
    for item in exposure {
        let known = catalog.iter().any(|tool| tool["name"] == item.name);
        if !known
            || selected
                .insert(item.name.as_str(), item.arguments.as_ref())
                .is_some()
        {
            return Err("Unknown or duplicate exposed IDE capability".into());
        }
    }
    let mut result = Vec::new();
    for mut tool in catalog {
        let name = tool["name"].as_str().unwrap();
        let Some(arguments) = selected.get(name) else {
            continue;
        };
        if let Some(arguments) = arguments {
            let properties = tool["inputSchema"]["properties"].as_object().unwrap();
            let names: BTreeSet<_> = arguments.iter().map(String::as_str).collect();
            if names.len() != arguments.len()
                || !names.iter().all(|name| properties.contains_key(*name))
                || !tool["inputSchema"]["required"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|name| names.contains(name.as_str().unwrap()))
            {
                return Err("Invalid exposed IDE argument selection".into());
            }
            tool["inputSchema"]["properties"]
                .as_object_mut()
                .unwrap()
                .retain(|name, _| names.contains(name.as_str()));
        }
        result.push(tool);
    }
    Ok(result)
}

/// Only clients that implement these workflows can opt in. Old hosts that omit
/// an inventory must not advertise session data or any of the new code queries.
pub const DECLARED_ONLY: [&str; 5] = [
    "lithe_sessions_search",
    "lithe_sessions_read",
    crate::queries::TOOLS[0],
    crate::queries::TOOLS[1],
    crate::queries::TOOLS[2],
];

/// The tools a host serves. A host that declares no selection serves the whole
/// catalog except [`DECLARED_ONLY`], so a platform keeps its workflow tools until it
/// declares what it implements.
pub fn served_tools(exposure: Option<&[ToolExposure]>) -> Result<Vec<Value>, String> {
    match exposure {
        Some(exposure) => exposed_tools(exposure),
        None => Ok(tools()
            .into_iter()
            .filter(|tool| !DECLARED_ONLY.iter().any(|name| tool["name"] == *name))
            .collect()),
    }
}

/// Authorization is granted by the IDE settings UI, never by tool arguments.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Permissions {
    /// Allows tools that change project or build configuration.
    #[serde(default)]
    pub configure: bool,
    /// Allows tools that start, restart or stop builds and run configurations.
    #[serde(default)]
    pub execute: bool,
}

/// A stable application failure, also returned as an MCP tool error.
pub fn failure(code: &str, message: &str) -> Value {
    json!({"ok": false, "error": {"code": code, "message": message}})
}

fn string() -> Value {
    json!({"type":"string", "maxLength":4096})
}
fn option_value() -> Value {
    json!({"anyOf":[string(), {"type":"boolean"}, {"type":"null"},
        {"type":"array","items":string(),"maxItems":64}]})
}
fn schema(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object", "properties":properties, "required":required, "additionalProperties":false})
}

/// Public tools deliberately expose product workflows rather than shell/file primitives.
pub fn tools() -> Vec<Value> {
    let definitions = vec![
        ("lithe_project_inspect", "Inspect the connected IDE project, readiness and available permissions.", "read", schema(json!({}), &[])),
        ("lithe_build_inspect", "List detected build plugin instances, current project/target/model task identities and declared tasks. No tooling is executed.", "read", schema(json!({}), &[])),
        ("lithe_build_reload", "Ask a detected build plugin to load or reload its project model. May execute project tooling and access the network. Inspect the model state before selecting projects. Requires execute permission.", "execute", schema(json!({"instanceID":string()}), &["instanceID"])),
        ("lithe_build_configure", "Set one declared build option using the same instance editor and persistent store as the IDE. Read option IDs, kinds and effective values from build inspect. Null resets that option. Invalid values are refused. Native files use the explicit native configuration save workflow. Requires configure permission.", "configure", schema(json!({"instanceID":string(),"optionID":string(),"value":option_value()}), &["instanceID","optionID","value"])),
        ("lithe_build_execute", "Execute a declared plugin build task through the same Build workflow as the IDE. Use identities from build inspect. Arguments are separate tokens interpreted by the plugin. Returns operationID for output/status/stop. May execute project code and access the network. Requires execute permission.", "execute", schema(json!({"instanceID":string(),"taskID":string(),"projectID":string(),"targetID":string(),"modelTaskID":string(),"userArguments":{"type":"array","items":string(),"maxItems":256}}), &["instanceID","taskID"])),
        ("lithe_run_list", "List saved runnable configurations and readiness. Environment variable values and launch arguments are not disclosed.", "read", schema(json!({}), &[])),
        ("lithe_run_start", "Start an existing IDE run configuration through the normal preparation/build workflow. Returns operationID; pending UI decisions remain in the IDE. Requires execute permission.", "execute", schema(json!({"configurationID":string()}), &["configurationID"])),
        ("lithe_run_restart", "Restart the exact named operation using its existing run configuration. An expired or replaced operation is rejected. Requires execute permission.", "execute", schema(json!({"operationID":string()}), &["operationID"])),
        ("lithe_operations_list", "List retained IDE executions with their operationID, state and exit code.", "read", schema(json!({}), &[])),
        ("lithe_operation_output", "Read bounded output and state for one exact execution. Pass nextCursor to read incrementally. reset=true means output was cleared or truncated; never treats another execution as the same operation.", "read", schema(json!({"operationID":string(),"cursor":string()}), &["operationID"])),
        ("lithe_operation_stop", "Stop one exact execution. Never stops a newer execution occupying the same UI output slot. Requires execute permission.", "execute", schema(json!({"operationID":string()}), &["operationID"])),
        ("lithe_diagnostics", "Read published build and language diagnostics for this project, optionally by path. One-based lines and UTF-16 columns. A snapshot never proves compilation passed. No build is started.", "read", crate::queries::schema(false)),
        ("lithe_definition", "Find definitions at a one-based line and UTF-16 column. Uses the synchronized editor language session, otherwise reports a file-local approximation. Only project locations are returned.", "read", crate::queries::schema(true)),
        ("lithe_references", "Find references at a one-based line and UTF-16 column. Uses the synchronized editor language session, otherwise reports a file-local approximation. Only project locations are returned.", "read", crate::queries::schema(true)),
        ("lithe_sessions_search", "Search the local session records of the coding agents whose sessions the user lets Lithe read. Every word of the query must appear. Returns at most 20 hits, each with the agent, session ID, time and a bounded excerpt, never a file path. Searches what Lithe has already indexed. Pass agent to search one agent's sessions. Served only while the user allows MCP clients to search local sessions.", "read", schema(json!({"query":string(),"agent":string()}), &["query"])),
        ("lithe_sessions_read", "Read the recorded messages of one local agent session, a bounded page at a time, from its start. Pass nextCursor to continue; it is valid only on this connection, so after a reconnect read from the start. hasMore=false ends the session. changed=true means the session file no longer holds what Lithe recorded. Pass agent when two agents have the session ID. Served only while the user allows MCP clients to search local sessions.", "read", schema(json!({"sessionID":string(),"agent":string(),"cursor":string()}), &["sessionID"])),
    ];
    definitions.into_iter().map(|(name, description, permission, input)| json!({
        "name":name,"description":description,"inputSchema":input,
        "annotations":{"readOnlyHint":permission == "read", "destructiveHint":permission != "read", "openWorldHint":permission != "read"},
        "_meta":{"lithe/permission":permission}
    })).collect()
}

/// Validates even calls made by in-process plugins; MCP schemas are not authorization.
pub fn validate(name: &str, args: &Value, permissions: &Permissions) -> Result<(), Value> {
    validate_catalog(name, args, permissions, &tools())
}

/// Enforces the same native capability selection used by MCP discovery.
pub fn validate_exposed(
    name: &str,
    args: &Value,
    permissions: &Permissions,
    exposure: &[ToolExposure],
) -> Result<(), Value> {
    validate_served(name, args, permissions, Some(exposure))
}

/// Validates against what the host serves; see [`served_tools`].
pub fn validate_served(
    name: &str,
    args: &Value,
    permissions: &Permissions,
    exposure: Option<&[ToolExposure]>,
) -> Result<(), Value> {
    let tools = served_tools(exposure)
        .map_err(|_| failure("NOT_SUPPORTED", "Invalid IDE capability declaration"))?;
    validate_catalog(name, args, permissions, &tools)
}

fn validate_catalog(
    name: &str,
    args: &Value,
    permissions: &Permissions,
    tools: &[Value],
) -> Result<(), Value> {
    let tool = tools
        .iter()
        .find(|v| v["name"] == name)
        .ok_or_else(|| failure("NOT_SUPPORTED", "Unknown IDE capability"))?;
    let permission = tool["_meta"]["lithe/permission"].as_str().unwrap_or("read");
    if (permission == "configure" && !permissions.configure)
        || (permission == "execute" && !permissions.execute)
    {
        return Err(failure(
            "PERMISSION_DENIED",
            "Enable this permission in the project's MCP settings",
        ));
    }
    let invalid = || {
        failure(
            "INVALID_ARGUMENTS",
            "Arguments do not match the IDE capability schema",
        )
    };
    let values = args.as_object().ok_or_else(invalid)?;
    let properties = tool["inputSchema"]["properties"].as_object().unwrap();
    for required in tool["inputSchema"]["required"].as_array().unwrap() {
        if !values.contains_key(required.as_str().unwrap()) {
            return Err(invalid());
        }
    }
    for (key, value) in values {
        let spec = properties.get(key).ok_or_else(invalid)?;
        if !valid_value(spec, value)
            || (key == "path" && !value.as_str().is_some_and(crate::queries::valid_path))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Validate the catalog's bounded scalar/list union before native dispatch.
/// No object, executable expression or arbitrary JSON enters build options.
fn valid_value(spec: &Value, value: &Value) -> bool {
    if let Some(variants) = spec["anyOf"].as_array() {
        return variants.iter().any(|variant| valid_value(variant, value));
    }
    if let Some(choices) = spec["enum"].as_array() {
        return choices.contains(value);
    }
    match spec["type"].as_str() {
        Some("integer") => value.as_u64().is_some_and(|n| {
            n >= spec["minimum"].as_u64().unwrap_or(0)
                && n <= spec["maximum"].as_u64().unwrap_or(u64::MAX)
        }),
        Some("string") => value
            .as_str()
            .is_some_and(|s| s.len() <= 4096 && !s.contains('\0')),
        Some("boolean") => value.is_boolean(),
        Some("null") => value.is_null(),
        Some("array") => value.as_array().is_some_and(|a| {
            a.len() <= spec["maxItems"].as_u64().unwrap_or(64) as usize
                && a.len() >= spec["minItems"].as_u64().unwrap_or(0) as usize
                && a.iter().all(|v| {
                    v.as_str().is_some_and(|s| {
                        !s.is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control)
                    })
                })
        }),
        _ => false,
    }
}

/// Pages UTF-8 output with a prefix fingerprint so a trimmed/replaced buffer resets explicitly.
pub fn output_page(mut snapshot: Value, cursor: Option<&str>) -> Value {
    let output = snapshot["output"].as_str().unwrap_or("").to_owned();
    let parsed = cursor
        .and_then(|s| s.split_once(':'))
        .and_then(|(offset, hash)| offset.parse::<usize>().ok().map(|o| (o, hash)));
    let valid = parsed.filter(|(o, h)| {
        *o <= output.len()
            && output.is_char_boundary(*o)
            && format!("{:x}", Sha256::digest(&output.as_bytes()[..*o])) == *h
    });
    let mut start = valid.map(|(o, _)| o).unwrap_or(0);
    let reset = cursor.is_some() && valid.is_none();
    let mut end = (start + 32_768).min(output.len());
    while !output.is_char_boundary(end) {
        end -= 1;
    }
    if start > end {
        start = end;
    }
    snapshot["output"] = json!(&output[start..end]);
    snapshot["nextCursor"] = json!(format!(
        "{}:{:x}",
        end,
        Sha256::digest(&output.as_bytes()[..end])
    ));
    snapshot["reset"] = json!(reset);
    snapshot["hasMore"] = json!(end < output.len());
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_inventory_can_only_narrow_known_tools_and_their_argument_fields() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../fixtures/ide-api/host-tool-exposure.json"
        ))
        .unwrap();
        let permissions = Permissions {
            configure: true,
            execute: true,
        };
        for platform in ["macos", "windows"] {
            let exposure: Vec<ToolExposure> =
                serde_json::from_value(fixture[platform].clone()).unwrap();
            assert_eq!(
                exposed_tools(&exposure).unwrap().len(),
                fixture[platform].as_array().unwrap().len()
            );
        }
        let windows: Vec<ToolExposure> =
            serde_json::from_value(fixture["windows"].clone()).unwrap();
        assert!(validate_exposed(
            "lithe_build_execute",
            &json!({"instanceID":"example:.","taskID":"compile"}),
            &permissions,
            &windows
        )
        .is_ok());
        assert!(validate_exposed(
            "lithe_build_configure",
            &json!({"instanceID":"example:.","optionID":"offline","value":true}),
            &permissions,
            &windows
        )
        .is_ok());
        assert!(validate_exposed(
            "lithe_build_configure",
            &json!({"instanceID":"example:.","optionID":"offline","value":false}),
            &Permissions::default(),
            &windows
        )
        .is_err());
        // macOS serves only generic workflows; tool-specific environment and
        // build-system tools come from plugin tool exposure instead.
        let exposure: Vec<ToolExposure> = serde_json::from_value(fixture["macos"].clone()).unwrap();
        assert!(validate_exposed(
            "lithe_build_configure",
            &json!({"instanceID":"example:.","optionID":"offline","value":true}),
            &permissions,
            &exposure
        )
        .is_ok());
        assert_eq!(
            validate_exposed(
                "lithe_build_configure",
                &json!({"instanceID":"example:.","optionID":"offline","value":true,"settingsPath":"/fixture/settings.xml"}),
                &permissions,
                &exposure
            )
            .unwrap_err()["error"]["code"],
            "INVALID_ARGUMENTS"
        );
        assert_eq!(
            validate_exposed(
                "lithe_unknown_capability",
                &json!({}),
                &permissions,
                &exposure
            )
            .unwrap_err()["error"]["code"],
            "NOT_SUPPORTED"
        );
        assert!(validate_exposed(
            "lithe_build_execute",
            &json!({"instanceID":"example:.","taskID":"compile"}),
            &Permissions::default(),
            &exposure
        )
        .is_err());
        for invalid in [
            json!([{"name":"unknown"}]),
            json!([{"name":"lithe_project_inspect"},{"name":"lithe_project_inspect"}]),
            json!([{"name":"lithe_project_inspect","arguments":["shell"]}]),
            json!([{"name":"lithe_build_execute","arguments":["instanceID"]}]),
            json!([{"name":"lithe_build_configure","arguments":["optionID","optionID"]}]),
        ] {
            let exposure: Vec<ToolExposure> = serde_json::from_value(invalid).unwrap();
            assert!(exposed_tools(&exposure).is_err());
        }
    }

    #[test]
    fn shared_fixture_protects_the_plugin_and_mcp_contract() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/ide-api/calls.json")).unwrap();
        let permissions = Permissions {
            configure: true,
            execute: true,
        };
        for call in fixture["accepted"].as_array().unwrap() {
            assert!(
                validate(
                    call["name"].as_str().unwrap(),
                    &call["arguments"],
                    &permissions
                )
                .is_ok(),
                "{call}"
            );
        }
        for call in fixture["rejected"].as_array().unwrap() {
            assert!(
                validate(
                    call["name"].as_str().unwrap(),
                    &call["arguments"],
                    &permissions
                )
                .is_err(),
                "{call}"
            );
        }
    }
    #[test]
    fn build_authorization_and_argument_validation_cannot_be_bypassed() {
        assert!(validate(
            "lithe_build_execute",
            &json!({"instanceID":"fixture@.","taskID":"verify"}),
            &Permissions::default()
        )
        .is_err());
        let permissions = Permissions {
            execute: true,
            configure: true,
        };
        for args in [
            json!({"instanceID":"fixture@."}),
            json!({"instanceID":"fixture@.","taskID":"verify","command":"fixture-tool"}),
            json!({"instanceID":"fixture@.","taskID":"verify","userArguments":["bad\u{0000}argument"]}),
            json!({"instanceID":"fixture@.","taskID":"verify","confirmed":true}),
        ] {
            assert!(validate("lithe_build_execute", &args, &permissions).is_err());
        }
        assert!(validate("lithe_build_execute", &json!({"instanceID":"fixture@.","taskID":"custom","projectID":"api","userArguments":["clean","verify"]}), &permissions).is_ok());
    }
    #[test]
    fn build_options_require_configure_and_accept_only_bounded_declared_value_shapes() {
        let permission = Permissions {
            configure: true,
            execute: false,
        };
        for value in [
            Value::Null,
            json!(true),
            json!("/path with spaces/settings.xml"),
            json!(["ci", "local"]),
            json!([]),
        ] {
            let args = json!({"instanceID":"fixture@.","optionID":"profiles","value":value});
            assert!(validate("lithe_build_configure", &args, &permission).is_ok());
            assert!(validate("lithe_build_configure", &args, &Permissions::default()).is_err());
        }
        for value in [
            json!({"path":"anything"}),
            json!(42),
            json!([true]),
            json!(["bad\nvalue"]),
            json!(vec!["v"; 65]),
            json!("x".repeat(4097)),
        ] {
            assert!(validate(
                "lithe_build_configure",
                &json!({"instanceID":"fixture@.","optionID":"profiles","value":value}),
                &permission
            )
            .is_err());
        }
        assert!(validate(
            "lithe_build_configure",
            &json!({"instanceID":"fixture@.","optionID":"profiles"}),
            &permission
        )
        .is_err());
    }
    #[test]
    fn session_tools_are_read_only_served_only_when_declared_and_take_no_path() {
        let catalog = tools();
        for name in ["lithe_sessions_search", "lithe_sessions_read"] {
            let tool = catalog.iter().find(|tool| tool["name"] == name).unwrap();
            assert_eq!(tool["_meta"]["lithe/permission"], "read");
            assert_eq!(tool["annotations"]["readOnlyHint"], true);
            let properties = tool["inputSchema"]["properties"].as_object().unwrap();
            assert!(properties.keys().all(|key| !key.contains("path")), "{name}");
        }
        let declared = DECLARED_ONLY.map(|name| ToolExposure {
            name: name.into(),
            arguments: None,
        });
        let none = Permissions::default();
        assert!(validate_exposed(
            "lithe_sessions_search",
            &json!({"query":"retry"}),
            &none,
            &declared
        )
        .is_ok());
        assert!(validate_exposed(
            "lithe_sessions_read",
            &json!({"sessionID":"fixture-session","agent":"fixture.plugin/agent","cursor":"0"}),
            &none,
            &declared
        )
        .is_ok());
        // A host that withdraws the declaration, as when the user turns the switch off,
        // refuses the call even from a client that listed the tool earlier.
        let workflow = [ToolExposure {
            name: "lithe_run_list".into(),
            arguments: None,
        }];
        assert_eq!(
            validate_exposed(
                "lithe_sessions_search",
                &json!({"query":"retry"}),
                &none,
                &workflow
            )
            .unwrap_err()["error"]["code"],
            "NOT_SUPPORTED"
        );
        for arguments in [
            json!({"query":"retry","limit":500}),
            json!({"query":["retry"]}),
            json!({"query":"x".repeat(4097)}),
        ] {
            assert!(
                validate_exposed("lithe_sessions_search", &arguments, &none, &declared).is_err()
            );
        }
    }
    #[test]
    fn output_cursor_detects_clear_and_truncation_and_preserves_unicode() {
        let first = output_page(json!({"output":"你好\n"}), None);
        let cursor = first["nextCursor"].as_str().unwrap();
        assert_eq!(
            output_page(json!({"output":"你好\nnext"}), Some(cursor))["output"],
            "next"
        );
        let reset = output_page(json!({"output":"replacement"}), Some(cursor));
        assert_eq!(reset["reset"], true);
        assert_eq!(reset["output"], "replacement");
        let page = output_page(json!({"output":"你".repeat(20_000)}), None);
        assert!(page["output"].as_str().unwrap().len() <= 32_768);
        assert_eq!(page["hasMore"], true);
    }
}
