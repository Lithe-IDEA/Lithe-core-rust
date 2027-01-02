//! Checks the contract fixtures in `shared/plugins/contract/v1/` against the
//! JSON Schemas beside them, so a schema that drifts from Core's manifest
//! validation fails here rather than in a plugin author's editor.
//!
//! Every `*.plugin.json` fixture must pass `plugin-manifest.schema.json` and
//! `plugins.declarative.validate`. Every case in
//! `fixtures/manifest/invalid-manifests.json` must be rejected by Core and by
//! the schema, except the cases marked `coreOnly`, whose rule JSON Schema
//! leaves to Core: the schema must accept those, so the marker is removed as
//! soon as the schema learns the rule. Documents the other fixtures accept
//! must pass their own schema.

use jsonschema::Validator;
use lithe_plugin_manifest::validate_command;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The `coreOnly` values `invalid-manifests.json` defines in its description.
const CORE_ONLY_KINDS: &[&str] = &[
    "unique",
    "reference",
    "requires",
    "permission",
    "activation",
    "template",
    "comparison",
    "regex",
    "host",
];

/// `shared/plugins/contract/v1` of this checkout, found from the crate
/// directory so the test runs from any working directory on every host.
fn contract_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("the crate lives at rust/crates/<name>")
        .join("shared")
        .join("plugins")
        .join("contract")
        .join("v1")
}

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is not JSON: {error}", path.display()))
}

/// Compiles one schema of the contract directory as draft 2020-12, the
/// dialect every schema declares.
fn schema(name: &str) -> Validator {
    let document = read_json(&contract_dir().join(name));
    assert_eq!(
        document["$schema"], "https://json-schema.org/draft/2020-12/schema",
        "{name} must declare draft 2020-12"
    );
    jsonschema::draft202012::new(&document)
        .unwrap_or_else(|error| panic!("{name} does not compile: {error}"))
}

#[test]
fn release_consent_is_a_close_acknowledgement_only() {
    let file = "plugin-ui.schema.json";
    let draw = schema(file);
    let hint = json!({"releaseBackend": true});
    assert!(!draw.is_valid(&hint));
    let doc = read_json(&contract_dir().join(file));
    let close = jsonschema::draft202012::new(&doc["$defs"]["closeResult"]).expect("close schema");
    assert!(close.is_valid(&hint) && close.is_valid(&json!({})));
    for invalid in [
        json!({"releaseBackend":false}),
        json!({"releaseBackend":true,"view":[]}),
        json!({"patches":[]}),
    ] {
        assert!(!close.is_valid(&invalid), "{invalid}");
    }
}

// Start from the same versioned edit the host forwards. Legacy edits must
// remain valid, but the endpoints must travel together with a nonempty batch.
fn check_selection_variants(schema: &Validator, params: &Value) {
    for field in ["selectionBefore", "selectionAfter"] {
        let mut unpaired = params.clone();
        unpaired.as_object_mut().unwrap().remove(field);
        assert!(
            !schema.is_valid(&unpaired),
            "accepted a batch without {field}"
        );
        let mut invalid = params.clone();
        invalid[field]["active"]["column"] = json!(0);
        assert!(
            !schema.is_valid(&invalid),
            "accepted a zero column for {field}"
        );
    }
    let mut empty = params.clone();
    empty["edits"] = json!([]);
    assert!(
        !schema.is_valid(&empty),
        "accepted an empty batch with selections"
    );
    let mut legacy = params.clone();
    let object = legacy.as_object_mut().unwrap();
    object.remove("selectionBefore");
    object.remove("selectionAfter");
    assert!(schema.is_valid(&legacy), "rejected an ordinary edit");
}

/// The schema's complaints about `instance`, empty when it is valid.
fn schema_errors(validator: &Validator, instance: &Value) -> Vec<String> {
    validator
        .iter_errors(instance)
        .map(|error| format!("{} at {}", error, error.instance_path()))
        .collect()
}

/// Files below `dir` whose name ends with `suffix`, in a stable order.
fn files_ending_with(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("cannot list {}: {error}", directory.display()));
        for entry in entries {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(suffix))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Every fixture manifest by file name; case files name their base this way,
/// so the names are unique across the fixture folders.
fn manifest_fixtures() -> BTreeMap<String, Value> {
    let mut manifests = BTreeMap::new();
    for path in files_ending_with(&contract_dir().join("fixtures"), ".plugin.json") {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let previous = manifests.insert(name.clone(), read_json(&path));
        assert!(previous.is_none(), "two fixtures are named {name}");
    }
    assert!(!manifests.is_empty(), "no *.plugin.json fixtures found");
    manifests
}

/// Applies one fixture edit: `set` replaces or adds the value at a JSON
/// Pointer, `remove` deletes an object member.
fn apply_edit(manifest: &mut Value, edit: &Value) {
    let path = edit["path"].as_str().expect("edit path");
    let (parent_path, key) = path.rsplit_once('/').expect("edit path has a parent");
    let key = key.replace("~1", "/").replace("~0", "~");
    let parent = manifest
        .pointer_mut(parent_path)
        .unwrap_or_else(|| panic!("missing edit parent {parent_path}"));
    match (edit["op"].as_str(), parent) {
        (Some("set"), Value::Object(object)) => {
            object.insert(key, edit["value"].clone());
        }
        (Some("set"), Value::Array(array)) => {
            let index: usize = key.parse().expect("array index");
            array[index] = edit["value"].clone();
        }
        (Some("remove"), Value::Object(object)) => {
            object.remove(&key);
        }
        (op, _) => panic!("unsupported edit {op:?} at {path}"),
    }
}

#[test]
fn manifest_fixtures_pass_the_schema_and_core() {
    let validator = schema("plugin-manifest.schema.json");
    let mut failures = Vec::new();
    for (name, manifest) in manifest_fixtures() {
        let errors = schema_errors(&validator, &manifest);
        if !errors.is_empty() {
            failures.push(format!("{name}: schema rejects it: {errors:#?}"));
        }
        let outcome = validate_command(json!({ "manifest": manifest })).expect("payload");
        if outcome["status"] != "ok" {
            failures.push(format!("{name}: Core rejects it: {}", outcome["error"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A case the schema accepts is a schema gap unless its rule is one JSON
/// Schema cannot state; a marked case the schema rejects is a stale marker.
/// Both directions are reported together so one run lists every mismatch.
#[test]
fn rejection_cases_are_refused_by_the_schema_unless_marked_core_only() {
    let validator = schema("plugin-manifest.schema.json");
    let manifests = manifest_fixtures();
    let cases = read_json(
        &contract_dir()
            .join("fixtures")
            .join("manifest")
            .join("invalid-manifests.json"),
    );
    let cases = cases["cases"].as_array().expect("cases");
    assert!(!cases.is_empty(), "invalid-manifests.json has no cases");
    let mut failures = Vec::new();
    for case in cases {
        let name = case["name"].as_str().expect("case name");
        let base = case["base"].as_str().expect("case base");
        let mut manifest = manifests
            .get(base)
            .unwrap_or_else(|| panic!("{name}: unknown base {base}"))
            .clone();
        for edit in case["edits"].as_array().expect("edits") {
            apply_edit(&mut manifest, edit);
        }
        let outcome = validate_command(json!({ "manifest": manifest })).expect("payload");
        if outcome["status"] != "rejected" {
            failures.push(format!("{name}: Core accepts it"));
        }
        let schema_accepts = validator.is_valid(&manifest);
        match case.get("coreOnly").map(|kind| kind.as_str()) {
            None if schema_accepts => failures.push(format!(
                "{name}: the schema accepts it; state the rule in plugin-manifest.schema.json, \
                 or mark the case coreOnly if JSON Schema cannot express it"
            )),
            None => {}
            Some(Some(kind)) if !CORE_ONLY_KINDS.contains(&kind) => {
                failures.push(format!("{name}: unknown coreOnly kind {kind}"))
            }
            Some(Some(_)) if !schema_accepts => failures.push(format!(
                "{name}: marked coreOnly, but the schema rejects it; remove the marker: {:#?}",
                schema_errors(&validator, &manifest)
            )),
            Some(Some(_)) => {}
            Some(None) => failures.push(format!("{name}: coreOnly is not a string")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn accepted_documents_of_the_other_contracts_pass_their_schemas() {
    let fixtures = contract_dir().join("fixtures");
    let marketplace = fixtures.join("marketplace");
    let mut documents: Vec<(&str, String, Value)> = vec![
        (
            "plugin-index.schema.json",
            "marketplace/index.json".into(),
            read_json(&marketplace.join("index.json")),
        ),
        (
            "plugin-delta-index.schema.json",
            "marketplace/delta-index.json".into(),
            read_json(&marketplace.join("delta-index.json")),
        ),
        (
            "plugin-dependency-index.schema.json",
            "marketplace/dependencies.json".into(),
            read_json(&marketplace.join("dependencies.json")),
        ),
        (
            "plugin-recommendations.schema.json",
            "marketplace/recommendations.json".into(),
            read_json(&marketplace.join("recommendations.json")),
        ),
    ];

    let translations: Vec<PathBuf> = files_ending_with(&fixtures, ".json")
        .into_iter()
        .filter(|path| {
            path.parent()
                .and_then(Path::file_name)
                .is_some_and(|folder| folder == "l10n")
        })
        .collect();
    assert!(!translations.is_empty(), "no l10n fixtures found");
    for path in translations {
        let label = path.strip_prefix(&fixtures).unwrap().display().to_string();
        documents.push(("plugin-l10n.schema.json", label, read_json(&path)));
    }

    // A view function's results the host applies, and the views it draws
    // before a patch; the rejected cases test Core's own rules.
    let views = read_json(&fixtures.join("ui").join("view-results.json"));
    for case in views["cases"].as_array().expect("view cases") {
        let name = case["name"].as_str().expect("case name");
        if let Some(view) = case.get("view") {
            let label = format!("ui/view-results.json drawn view of {name}");
            documents.push(("plugin-ui.schema.json", label, json!({ "view": view })));
        }
        if case["expected"]["status"] == "ok" {
            let label = format!("ui/view-results.json result of {name}");
            documents.push(("plugin-ui.schema.json", label, case["result"].clone()));
        }
    }

    // Check the selection pair on the parameters the host forwards to the editor.
    let selections = schema("editor-edit-selections.schema.json");
    let protocol = read_json(&fixtures.join("backend").join("function-protocol.json"));
    for case in protocol["hostRequests"].as_array().expect("host requests") {
        let params = &case["params"];
        if case["method"] == "lithe/host/editor/applyEdits"
            && case["expected"]["forward"] == "editor"
            && (params.get("selectionBefore").is_some() || params.get("selectionAfter").is_some())
        {
            check_selection_variants(&selections, params);
            documents.push((
                "editor-edit-selections.schema.json",
                format!("backend/function-protocol.json request {}", case["name"]),
                params.clone(),
            ));
        }
    }

    // Decoration registration options and results Core accepts; the rejected
    // ones break rules the schemas leave to Core.
    let editor = read_json(&fixtures.join("editor").join("editor-providers.json"));
    for (kind, schema_name) in [
        ("colorDecorations", "editor-color-decorations.schema.json"),
        ("lineDecorations", "editor-line-decorations.schema.json"),
    ] {
        for case in editor["registrations"].as_array().expect("registrations") {
            let options = &case["params"]["providers"][kind];
            if !options.is_null() && case["expected"]["status"] == "accepted" {
                let label = format!("editor/editor-providers.json registration {}", case["name"]);
                documents.push((schema_name, label, options.clone()));
            }
        }
        for case in editor["results"].as_array().expect("results") {
            if case["type"] == kind && case["expected"]["status"] == "accepted" {
                let label = format!("editor/editor-providers.json result {}", case["name"]);
                documents.push((schema_name, label, case["value"].clone()));
            }
        }
    }

    // The SDKs' native-session fixture carries both a populated replacement
    // and an empty clear, checked against the same schema plugins consume.
    let agents = read_json(&fixtures.join("agents").join("native-session.json"));
    for (index, report) in agents["composer"]["reports"]
        .as_array()
        .expect("composer reports")
        .iter()
        .enumerate()
    {
        for event in report["events"].as_array().expect("composer events") {
            documents.push((
                "agent-composer.schema.json",
                format!("agents/native-session.json composer report {index}"),
                event.clone(),
            ));
        }
    }

    let mut validators: BTreeMap<&str, Validator> = BTreeMap::new();
    let mut failures = Vec::new();
    for (schema_name, label, document) in &documents {
        let validator = validators
            .entry(schema_name)
            .or_insert_with(|| schema(schema_name));
        let errors = schema_errors(validator, document);
        if !errors.is_empty() {
            failures.push(format!("{label} fails {schema_name}: {errors:#?}"));
        }
    }
    // Every schema in the directory is compiled and used at least once.
    for path in files_ending_with(&contract_dir(), ".schema.json") {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name != "plugin-manifest.schema.json" && !validators.contains_key(name.as_str()) {
            failures.push(format!("no fixture document checks {name}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn composer_schema_checks_references_and_capability() {
    let document = read_json(&contract_dir().join("agent-composer.schema.json"));
    let definition = |name: &str| {
        let mut document = document.clone();
        document["$ref"] = json!(format!("#/$defs/{name}"));
        jsonschema::draft202012::new(&document).expect("composer definition compiles")
    };
    let fixture = read_json(&contract_dir().join("fixtures/agents/native-session.json"));
    let did_start = definition("didStart");
    let references = definition("references");
    for notification in fixture["composer"]["notifications"].as_array().unwrap() {
        match notification["method"].as_str().unwrap() {
            "lithe/host/agents/didStart" => {
                assert!(did_start.is_valid(&notification["params"]));
            }
            "lithe/host/agents/didPrompt" => {
                assert!(references.is_valid(&notification["params"]["references"]));
            }
            _ => {}
        }
    }
    let report = schema("agent-composer.schema.json");
    for invalid in [
        json!({"kind":"composerItems","turn":0,"items":[]}),
        json!({"kind":"composerItems","items":[{"kind":"file","id":"x","name":"x"}]}),
        json!({"kind":"composerItems","items":[{"kind":"skill","id":"x","name":"/x"}]}),
        json!({"kind":"composerItems","items":[{"kind":"skill","id":"x","name":"x","source":null}]}),
        json!({"kind":"composerItems","items":vec![json!({"kind":"skill","id":"x","name":"x"});513]}),
    ] {
        assert!(!report.is_valid(&invalid), "{invalid}");
    }
    assert!(!references.is_valid(&json!(vec![
        json!({"kind":"skill","id":"x","name":"x"});
        65
    ])));
    let suggest = definition("suggestRequest");
    assert!(suggest.is_valid(&json!({"text":"¥review","cursor":8,"limit":50})));
    assert!(!suggest.is_valid(&json!({"text":"/","cursor":1,"limit":51})));
    assert!(!suggest.is_valid(&json!({"text":"/","cursor":1,"session":null})));
}
