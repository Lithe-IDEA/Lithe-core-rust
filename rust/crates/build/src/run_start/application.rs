//! Decode data returned by an application picker or planner. The plugin
//! supplies only field suggestions or an argument prefix and temporary files.
//! The host keeps ownership of the runtime, cwd, environment and debugger.
use super::{decode_start, invalid, DecodeStartPayload};
use crate::{BackendRunType, BuildManifest};
use lithe_plugin_model::{decode_payload, outcome, Validation};
use lithe_protocol::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MAX_TARGETS: usize = 4096;
const MAX_TEXT_BYTES: usize = 2048;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    manifest: Value,
    workspace_root: String,
    #[serde(default)]
    temporary_directory: Option<String>,
    #[serde(rename = "type")]
    type_id: String,
    operation: Operation,
    result: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Operation {
    Targets,
    Launch,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Targets {
    targets: Vec<Target>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Target {
    title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    detail: String,
    values: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Launch {
    arguments: Vec<String>,
    #[serde(default)]
    temporary_files: Vec<Value>,
}

/// Normalize plugin suggestions for a saved editor or validate the prefix
/// for its application process using the same rules as run/start.
pub fn run_decode_application_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    let request: Request = decode_payload(payload, "run.decodeApplication")?;
    Ok(outcome(M::validate(request.manifest).and_then(|manifest|{
        let kind=manifest.backend_run_types().iter().find(|kind|kind.id==request.type_id)
            .ok_or_else(|| invalid("type","The plugin has no such application type."))?;
        match request.operation {
            Operation::Targets=>targets(kind,request.result).map(|list|("targets",list)),
            Operation::Launch=>{
                let launch:Launch=serde_json::from_value(request.result)
                    .map_err(|_|invalid("result","Invalid application arguments or temporary files."))?;
                let start=DecodeStartPayload{
                    manifest:Value::Null,
                    workspace_root:request.workspace_root,
                    temporary_directory:request.temporary_directory,
                    params:json!({
                        "label":kind.id,
                        "process":{"executable":{"kind":"tool","tool":kind.tool()},"workingDirectory":".","environment":{},"arguments":launch.arguments},
                        "temporaryFiles":launch.temporary_files,
                    }),
                };
                decode_start(&start,manifest.required_tools()).map(|s|("start",s))
            }
        }
    })))
}

fn targets(kind: &BackendRunType, value: Value) -> Validation<Value> {
    let field = kind
        .target_field()
        .ok_or_else(|| invalid("type", "No target picker is declared."))?;
    let response: Targets = serde_json::from_value(value)
        .map_err(|_| invalid("result", "Invalid application targets."))?;
    if response.targets.len() > MAX_TARGETS {
        return Err(invalid("targets", "Too many application targets."));
    }
    let valid = |s: &str| s.len() <= MAX_TEXT_BYTES && !s.chars().any(char::is_control);
    for (i, item) in response.targets.iter().enumerate() {
        if !valid(&item.title)
            || item.title.trim().is_empty()
            || !valid(&item.detail)
            || item.values.get(field).is_none_or(|s| s.trim().is_empty())
            || item
                .values
                .iter()
                .any(|(id, value)| !kind.suggestible(id) || !valid(value))
        {
            return Err(invalid(&format!("targets[{i}]"),"Choose a printable title and values for visible text fields, including the target field."));
        }
    }
    Ok(json!(response.targets))
}
