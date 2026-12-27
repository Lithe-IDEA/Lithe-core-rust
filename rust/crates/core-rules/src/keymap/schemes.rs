//! Named shortcut schemes with independent overrides and protected built-ins.

use super::bindings::{parse_binding, BindingPlatform};
use super::{
    presets::{defaults, PRESETS},
    workbench::Platform,
};
use crate::{RuleError, RuleErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Bindings = BTreeMap<String, Vec<String>>;

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Scheme {
    id: String,
    /// An empty default name is localized by the host; user names are never translated.
    #[serde(default)]
    name: String,
    #[serde(default)]
    bindings: Bindings,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct State {
    #[serde(default)]
    active: String,
    #[serde(default)]
    schemes: Vec<Scheme>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    platform: Option<Platform>,
    #[serde(default)]
    state: State,
    /// Existing single-scheme overrides migrate only when no schemes have been stored.
    #[serde(default)]
    current: Bindings,
    #[serde(default)]
    operation: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    bindings: Bindings,
}

fn rejected(reason: &str) -> RuleError {
    RuleError::new(
        RuleErrorCode::InvalidRequest,
        "Shortcut scheme operation was rejected",
    )
    .with_details(reason)
}

fn fixed(id: &str) -> bool {
    id == "default" || PRESETS.iter().any(|(key, _)| id == *key)
}

fn effective(scheme: &Scheme, platform: Option<&Platform>) -> (Bindings, Bindings) {
    let mut keys = platform
        .map(|p| defaults(&scheme.id, p))
        .unwrap_or_default();
    let preset = keys.clone();
    keys.extend(scheme.bindings.clone());
    (preset, keys)
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate_bindings(bindings: &Bindings) -> Result<(), RuleError> {
    if bindings.len() > 4096 {
        return Err(rejected("too_many_bindings"));
    }
    for (command, keys) in bindings {
        if command.is_empty() || command.len() > 128 || keys.len() > 8 {
            return Err(rejected("invalid_binding"));
        }
        for key in keys {
            // The native catalog already uses explicit meta/ctrl names. Platform aliases
            // have no role in a portable saved scheme; parsing still uses the shared grammar.
            if parse_binding(key, BindingPlatform::Macos).is_err() {
                return Err(rejected("invalid_binding"));
            }
        }
    }
    Ok(())
}

/// Command name of [`reduce_schemes_json`].
pub const REDUCE_SCHEMES: &str = "keymap.schemes.reduce";

/// Applies one scheme operation (`update`, `select`, `saveAs`, `rename` or `delete`; empty only
/// normalizes) to the saved schemes, creating the undeletable default from the current bindings
/// on first use.
pub fn reduce_schemes_json(payload: Value) -> Result<Value, RuleError> {
    if payload.to_string().len() > 1024 * 1024 {
        return Err(rejected("too_large"));
    }
    let mut request: Request =
        serde_json::from_value(payload).map_err(|_| rejected("invalid_request"))?;
    let state = &mut request.state;
    if state.schemes.is_empty() {
        validate_bindings(&request.current)?;
        state.schemes.push(Scheme {
            id: "default".into(),
            name: String::new(),
            bindings: request.current,
        });
        state.active = "default".into();
    }
    // The colon is outside the legacy user ID grammar. Never take ownership of
    // a user scheme named IDEA or VS Code, even when all 16 old slots are full.
    let platform = request.platform.as_ref();
    if platform.is_some() {
        let base = state
            .schemes
            .iter()
            .position(|s| s.id == "default")
            .map_or(0, |i| i + 1);
        for (index, (id, name)) in PRESETS.iter().enumerate() {
            if let Some(scheme) = state.schemes.iter_mut().find(|s| s.id == *id) {
                scheme.name = (*name).into();
            } else {
                state.schemes.insert(
                    (base + index).min(state.schemes.len()),
                    Scheme {
                        id: (*id).into(),
                        name: (*name).into(),
                        bindings: Bindings::new(),
                    },
                );
            }
        }
    }
    let custom_count = state.schemes.iter().filter(|s| !fixed(&s.id)).count();
    if custom_count > 15 {
        return Err(rejected("too_many_schemes"));
    }
    let mut ids = BTreeSet::new();
    for scheme in &state.schemes {
        if !(valid_id(&scheme.id) || (platform.is_some() && fixed(&scheme.id)))
            || !ids.insert(scheme.id.clone())
            || scheme.name.len() > 256
        {
            return Err(rejected("invalid_scheme"));
        }
        validate_bindings(&scheme.bindings)?;
    }
    if !ids.contains("default") {
        return Err(rejected("missing_default"));
    }
    if !ids.contains(&state.active) {
        state.active = "default".into();
    }
    let name = request.name.trim();
    if matches!(request.operation.as_str(), "saveAs" | "rename") {
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(rejected("invalid_name"));
        }
        if state
            .schemes
            .iter()
            .any(|s| s.id != request.id && s.name.to_lowercase() == name.to_lowercase())
        {
            return Err(rejected("duplicate_name"));
        }
    }
    match request.operation.as_str() {
        "" => {}
        "update" => {
            validate_bindings(&request.bindings)?;
            state
                .schemes
                .iter_mut()
                .find(|s| s.id == state.active)
                .expect("active scheme was validated")
                .bindings = request.bindings;
        }
        "select" => {
            if !ids.contains(&request.id) {
                return Err(rejected("missing_scheme"));
            }
            state.active = request.id;
        }
        "saveAs" => {
            if custom_count == 15 {
                return Err(rejected("too_many_schemes"));
            }
            if !valid_id(&request.id) || ids.contains(&request.id) {
                return Err(rejected("invalid_id"));
            }
            let active = state
                .schemes
                .iter()
                .find(|s| s.id == state.active)
                .expect("active scheme was validated");
            let bindings = effective(active, platform).1;
            validate_bindings(&bindings)?;
            state.schemes.push(Scheme {
                id: request.id.clone(),
                name: name.into(),
                bindings,
            });
            state.active = request.id;
        }
        "rename" => {
            if fixed(&request.id) {
                return Err(rejected("default_is_fixed"));
            }
            state
                .schemes
                .iter_mut()
                .find(|s| s.id == request.id)
                .ok_or_else(|| rejected("missing_scheme"))?
                .name = name.to_string();
        }
        "delete" => {
            if fixed(&request.id) {
                return Err(rejected("default_is_fixed"));
            }
            if !ids.contains(&request.id) {
                return Err(rejected("missing_scheme"));
            }
            state.schemes.retain(|s| s.id != request.id);
            if state.active == request.id {
                state.active = "default".into();
            }
        }
        _ => return Err(rejected("unknown_operation")),
    }
    let active = state
        .schemes
        .iter()
        .find(|s| s.id == state.active)
        .expect("active scheme still exists");
    let (preset, bindings) = effective(active, platform);
    let mut result = json!({"state":state,"bindings":bindings});
    if platform.is_some() {
        result["fixed"] = json!(fixed(&active.id));
        result["defaults"] = json!(preset);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migration_copy_switch_and_delete_preserve_independent_overrides() {
        let default = reduce_schemes_json(json!({"current":{"search.files":["meta+f"]}})).unwrap();
        let copied = reduce_schemes_json(
            json!({"state":default["state"],"operation":"saveAs","id":"mine","name":"My keys"}),
        )
        .unwrap();
        let edited = reduce_schemes_json(json!({"state":copied["state"],"operation":"update","bindings":{"search.files":["meta+g"]}})).unwrap();
        let switched = reduce_schemes_json(
            json!({"state":edited["state"],"operation":"select","id":"default"}),
        )
        .unwrap();
        assert_eq!(switched["bindings"]["search.files"], json!(["meta+f"]));
        let deleted =
            reduce_schemes_json(json!({"state":edited["state"],"operation":"delete","id":"mine"}))
                .unwrap();
        assert_eq!(deleted["state"]["active"], "default");
        assert_eq!(deleted["bindings"], default["bindings"]);
    }
    #[test]
    fn invalid_names_duplicate_names_and_default_deletion_are_rejected() {
        assert!(reduce_schemes_json(json!({"operation":"saveAs","id":"a","name":" \n"})).is_err());
        assert!(reduce_schemes_json(json!({"operation":"delete","id":"default"})).is_err());
        let state = reduce_schemes_json(json!({"operation":"saveAs","id":"a","name":"Mine"}))
            .unwrap()["state"]
            .clone();
        assert_eq!(
            reduce_schemes_json(json!({"state":state,"operation":"saveAs","id":"b","name":"mine"}))
                .unwrap_err()
                .details
                .as_deref(),
            Some("duplicate_name")
        );
    }

    #[test]
    fn builtins_are_protected_and_copies_snapshot_the_effective_keys() {
        for (platform, quick_open, back) in [
            ("macos", "meta+p", "ctrl+-"),
            ("windows", "ctrl+p", "alt+left"),
            ("linux", "ctrl+p", "ctrl+alt+-"),
        ] {
            for (id, _) in PRESETS {
                for op in ["rename", "delete"] {
                    let error = reduce_schemes_json(
                        json!({"platform":platform, "operation":op,"id":id,"name":"Other"}),
                    )
                    .unwrap_err();
                    assert_eq!(error.details.as_deref(), Some("default_is_fixed"));
                }
            }
            let vs = reduce_schemes_json(
                json!({"platform":platform,"operation":"select","id":"builtin:vscode"}),
            )
            .unwrap();
            assert_eq!(vs["bindings"]["search.everywhere"][0], quick_open);
            assert_eq!(vs["bindings"]["navigate.back"][0], back);
            assert_eq!(vs["fixed"], true);
            let edit = reduce_schemes_json(json!({
                "platform": platform, "state": vs["state"],
                "operation": "update", "bindings": {"editor.rename": []}
            }))
            .unwrap();
            let copy = reduce_schemes_json(json!({
                "platform": platform, "state": edit["state"],
                "operation": "saveAs", "id": "my", "name": "Mine"
            }))
            .unwrap();
            assert_eq!(copy["bindings"], edit["bindings"]);
            assert_eq!(copy["bindings"]["editor.rename"], json!([]));
            assert_eq!(copy["fixed"], false);
            let idea = reduce_schemes_json(json!({
                "platform": platform, "state": copy["state"],
                "operation": "select", "id": "builtin:idea"
            }))
            .unwrap();
            assert_eq!(idea["bindings"]["editor.rename"][0], "shift+f6");
            assert_eq!(idea["state"]["schemes"].as_array().unwrap().len(), 4);
        }
    }

    #[test]
    fn migration_retains_full_legacy_state_and_same_named_user_schemes() {
        let mut schemes = vec![
            json!({"id":"default"}),
            json!({"id":"idea","name":"IDEA","bindings":{"editor.rename":["f4"]}}),
        ];
        schemes
            .extend((1..15).map(|i| json!({"id":format!("user{i}"),"name":format!("User {i}")})));
        let migrated = reduce_schemes_json(
            json!({"platform":"windows","state":{"active":"idea","schemes":schemes}}),
        )
        .unwrap();
        assert_eq!(migrated["state"]["schemes"].as_array().unwrap().len(), 18);
        assert_eq!(migrated["bindings"]["editor.rename"][0], "f4");
        assert_eq!(migrated["fixed"], false);
        let error = reduce_schemes_json(json!({
            "platform": "windows", "state": migrated["state"],
            "operation": "saveAs", "id": "extra", "name": "Extra"
        }))
        .unwrap_err();
        assert_eq!(error.details.as_deref(), Some("too_many_schemes"));
    }

    #[test]
    fn presets_validate_store_only_overrides_and_enforce_copy_and_legacy_bounds() {
        for platform in [Platform::Macos, Platform::Windows, Platform::Linux] {
            for (id, _) in PRESETS {
                let preset = defaults(id, &platform);
                validate_bindings(&preset).expect("preset defaults must be valid bindings");
                let mut chords = BTreeSet::new();
                for list in preset.values() {
                    for chord in list {
                        assert!(
                            chords.insert(chord.clone()),
                            "duplicate chord {chord} in {id}"
                        );
                    }
                }
            }
        }

        // Built-in selection populates `defaults`, `update` persists only overrides,
        // and clearing overrides restores the preset defaults.
        let vs = reduce_schemes_json(
            json!({"platform":"macos","operation":"select","id":"builtin:vscode"}),
        )
        .unwrap();
        assert_eq!(vs["defaults"]["editor.rename"], json!(["f2"]));
        let edited = reduce_schemes_json(json!({
            "platform": "macos", "state": vs["state"],
            "operation": "update", "bindings": {"editor.rename": ["f4"]}
        }))
        .unwrap();
        let stored_vs = edited["state"]["schemes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "builtin:vscode")
            .unwrap();
        assert_eq!(stored_vs["bindings"], json!({"editor.rename": ["f4"]}));
        assert_eq!(edited["defaults"]["editor.rename"], json!(["f2"]));
        assert_eq!(edited["bindings"]["editor.rename"], json!(["f4"]));
        let reset = reduce_schemes_json(json!({
            "platform": "macos", "state": edited["state"],
            "operation": "update", "bindings": {}
        }))
        .unwrap();
        assert_eq!(reset["bindings"]["editor.rename"], json!(["f2"]));

        // Built-in names cannot be claimed by `saveAs` or `rename`, and built-ins insert
        // right after `default` even when `default` is not at index 0.
        let reordered = reduce_schemes_json(json!({
            "platform": "linux",
            "state": {
                "active": "default",
                "schemes": [
                    {"id": "custom1", "name": "Custom 1"},
                    {"id": "default"}
                ]
            }
        }))
        .unwrap();
        let order: Vec<&str> = reordered["state"]["schemes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            order,
            vec!["custom1", "default", "builtin:idea", "builtin:vscode"]
        );
        for (op, id, clash) in [
            ("saveAs", "copy1", "IDEA"),
            ("rename", "custom1", "vs code"),
        ] {
            let err = reduce_schemes_json(json!({
                "platform": "linux", "state": reordered["state"],
                "operation": op, "id": id, "name": clash
            }))
            .unwrap_err();
            assert_eq!(err.details.as_deref(), Some("duplicate_name"));
        }

        // Omitting `platform` rejects states containing built-in IDs and built-in selects.
        assert_eq!(
            reduce_schemes_json(json!({"state": vs["state"]}))
                .unwrap_err()
                .details
                .as_deref(),
            Some("invalid_scheme")
        );
        assert_eq!(
            reduce_schemes_json(json!({"operation": "select", "id": "builtin:idea"}))
                .unwrap_err()
                .details
                .as_deref(),
            Some("missing_scheme")
        );

        // `saveAs` validates the merged snapshot so it cannot persist > 4096 bindings.
        let mut full = serde_json::Map::new();
        for i in 0..4096 {
            full.insert(format!("custom.action.{i}"), json!(["ctrl+alt+a"]));
        }
        let filled = reduce_schemes_json(json!({
            "platform": "macos", "state": vs["state"],
            "operation": "update", "bindings": full
        }))
        .unwrap();
        let overflow = reduce_schemes_json(json!({
            "platform": "macos", "state": filled["state"],
            "operation": "saveAs", "id": "overflow", "name": "Overflow"
        }))
        .unwrap_err();
        assert_eq!(overflow.details.as_deref(), Some("too_many_bindings"));
    }
}
