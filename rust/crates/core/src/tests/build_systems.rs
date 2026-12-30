//! Build systems declared by plugins: manifest validation, plan expansion,
//! output decoding, and detection over real workspace files.

use super::support::temporary_root;
use crate::build::{
    build_check_tool_version_command, build_decode_dependencies_command,
    build_decode_diagnostics_command, build_decode_model_command,
    build_decode_run_entrypoints_command, build_decode_run_preparation_command,
    build_decode_test_discovery_command, build_decode_test_results_command,
    build_dependency_plan_command, build_detect_command, build_invocation_plan_command,
    build_model_plan_command, build_prepare_run_plan_command, build_resolve_options_command,
    build_run_entrypoint_candidates_command, build_run_entrypoints_plan_command,
    build_sync_fingerprint_command, build_task_plan_command, build_test_discovery_plan_command,
    build_test_plan_command,
};
use crate::protocol::ErrorCode;
use lithe_plugin_manifest::DeclarativePluginManifest as Manifest;
use lithe_plugin_manifest::{language_server_launch_plan_command, validate_command};
use lithe_plugin_marketplace::install_review_command;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

macro_rules! contract_file {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../shared/plugins/contract/v1/",
            $path
        ))
    };
}

const CARGO_FIXTURE: &str = contract_file!("fixtures/build-systems/build-static-file.plugin.json");
const GO_FIXTURE: &str = contract_file!("fixtures/build-systems/build-command-stdout.plugin.json");
const GRADLE_FIXTURE: &str =
    contract_file!("fixtures/build-systems/build-command-output-file.plugin.json");
const GRADLE_PROVIDER_FIXTURE: &str =
    contract_file!("fixtures/build-providers/build-provider.plugin.json");
const MIX_PROVIDER_FIXTURE: &str =
    contract_file!("fixtures/build-providers/build-provider-language-server.plugin.json");
const BUILD_PLANS: &str = contract_file!("fixtures/build-systems/build-plans.json");

fn fixture(name: &str) -> Value {
    let source = match name {
        "build-static-file.plugin.json" => CARGO_FIXTURE,
        "build-instance-options.plugin.json" => {
            contract_file!("fixtures/build-systems/build-instance-options.plugin.json")
        }
        "build-provider-selectors.plugin.json" => {
            contract_file!("fixtures/build-providers/build-provider-selectors.plugin.json")
        }
        "build-provider-reports.plugin.json" => {
            contract_file!("fixtures/build-providers/build-provider-reports.plugin.json")
        }
        "build-toolchains.plugin.json" => {
            contract_file!("fixtures/build-systems/build-toolchains.plugin.json")
        }
        "build-command-stdout.plugin.json" => GO_FIXTURE,
        "build-command-output-file.plugin.json" => GRADLE_FIXTURE,
        "build-provider.plugin.json" => GRADLE_PROVIDER_FIXTURE,
        "build-provider-language-server.plugin.json" => MIX_PROVIDER_FIXTURE,
        other => panic!("unknown fixture {other}"),
    };
    serde_json::from_str(source).expect("fixture manifest is JSON")
}

/// Removes its directory when dropped, so a failed assertion cleans up too.
struct TemporaryWorkspace(PathBuf);

impl TemporaryWorkspace {
    fn new(label: &str) -> Self {
        let root = temporary_root(label);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn write(&self, relative: &str, contents: &str) -> &Self {
        let path = self.0.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
        self
    }

    fn root(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TemporaryWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Command = fn(Value) -> Result<Value, crate::protocol::CoreError>;

fn operation(name: &str) -> Command {
    match name {
        "invocationPlan" => build_invocation_plan_command::<Manifest>,
        "checkToolVersion" => build_check_tool_version_command::<Manifest>,
        "resolveOptions" => build_resolve_options_command::<Manifest>,
        "modelPlan" => build_model_plan_command::<Manifest>,
        "taskPlan" => build_task_plan_command::<Manifest>,
        "testPlan" => build_test_plan_command::<Manifest>,
        "dependencyPlan" => build_dependency_plan_command::<Manifest>,
        "decodeModel" => build_decode_model_command::<Manifest>,
        "decodeTestResults" => build_decode_test_results_command::<Manifest>,
        "decodeDiagnostics" => build_decode_diagnostics_command::<Manifest>,
        "decodeDependencies" => build_decode_dependencies_command::<Manifest>,
        "syncFingerprint" => build_sync_fingerprint_command::<Manifest>,
        other => panic!("unknown operation {other}"),
    }
}

fn call(name: &str, manifest: Value, build_system: &str, request: Value) -> Value {
    operation(name)(json!({
        "manifest": manifest,
        "buildSystemID": build_system,
        // Only the plans that run something read workspace trust.
        "request": match name {
            "modelPlan" | "taskPlan" | "testPlan" | "dependencyPlan" => {
                super::support::trusted(request)
            }
            _ => request,
        },
    }))
    .expect("payload is well formed")
}

fn validate(manifest: Value) -> Value {
    validate_command(json!({ "manifest": manifest })).expect("payload is well formed")
}

/// Replaces `${workspace}` in every string, so golden requests can name the
/// absolute workspace root without a machine path.
fn substitute(value: &mut Value, workspace: &str) {
    match value {
        Value::String(text) => *text = text.replace("${workspace}", workspace),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| substitute(item, workspace)),
        Value::Object(map) => map
            .values_mut()
            .for_each(|item| substitute(item, workspace)),
        _ => {}
    }
}

#[test]
fn build_fixtures_validate() {
    for name in [
        "build-static-file.plugin.json",
        "build-command-stdout.plugin.json",
        "build-command-output-file.plugin.json",
        "build-provider.plugin.json",
        "build-provider-language-server.plugin.json",
    ] {
        let outcome = validate(fixture(name));
        assert_eq!(outcome["status"], "ok", "{name}: {outcome}");
    }
}

#[test]
fn build_plans_match_the_contract_goldens() {
    let workspace = TemporaryWorkspace::new("build-plans");
    // Goldens spell paths with `/`; Windows accepts them as absolute.
    let root = workspace.root().replace('\\', "/");
    let fixtures: Value = serde_json::from_str(BUILD_PLANS).unwrap();
    for case in fixtures["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut request = case["request"].clone();
        let mut expected = case["expected"].clone();
        substitute(&mut request, &root);
        substitute(&mut expected, &root);
        let outcome = call(
            case["operation"].as_str().unwrap(),
            fixture(case["plugin"].as_str().unwrap()),
            case["buildSystemID"].as_str().unwrap(),
            request,
        );
        assert_eq!(outcome, expected, "{name}");
    }
}

fn detect(workspace: &TemporaryWorkspace, manifests: Vec<Value>, options: Value) -> Value {
    let plugins: Vec<Value> = manifests
        .into_iter()
        .map(|manifest| json!({ "manifest": manifest }))
        .collect();
    let outcome = build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace.root(),
        "plugins": plugins,
        "options": options,
    }))
    .expect("payload is well formed");
    assert_eq!(outcome["status"], "ok", "{outcome}");
    outcome["detection"].clone()
}

fn instance<'a>(detection: &'a Value, id: &str) -> &'a Value {
    detection["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|instance| instance["id"] == id)
        .unwrap_or_else(|| panic!("no instance {id}: {detection}"))
}

fn instance_ids(detection: &Value) -> Vec<String> {
    detection["instances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|instance| instance["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn instance_option_scope_requires_a_host_offering_build_systems_and_a_valid_declaration() {
    let mut manifest = fixture("build-instance-options.plugin.json");
    let rejected =
        validate_command(json!({"manifest": manifest, "hostCapabilities": {"settings": [0]}}))
            .unwrap();
    assert_eq!(rejected["status"], "rejected", "{rejected}");
    assert_eq!(rejected["error"]["field"], "requires.buildSystems");
    let accepted =
        validate_command(json!({"manifest": manifest, "hostCapabilities": {"buildSystems": [0]}}))
            .unwrap();
    assert_eq!(accepted["status"], "ok", "{accepted}");
    manifest["buildSystems"][0]["options"][0]["scope"] = json!("project");
    let rejected = validate_command(json!({"manifest": manifest})).unwrap();
    assert_eq!(rejected["status"], "rejected", "{rejected}");
}

#[test]
fn canonical_toolchain_candidates_keep_instance_identity() {
    let mut manifest = fixture("build-toolchains.plugin.json");
    let plan = call(
        "invocationPlan",
        manifest.clone(),
        "cargo",
        json!({"root":"services/a","platform":"windows"}),
    );
    assert_eq!(
        plan["invocation"]["executables"],
        json!([{"kind":"toolchain","toolchainID":"dev.lithe.fixture.build-toolchains:compiler","root":"services/a"}])
    );
    assert_eq!(
        plan["invocation"]["runtimeDependencies"][0]["executables"],
        json!([{"kind":"toolchain","toolchainID":"dev.lithe.fixture.build-toolchains:vm","root":"services/a"}])
    );
    assert_eq!(
        plan["invocation"]["runtimeDependencies"][0]["version"]["arguments"],
        json!(["--version"])
    );
    manifest["buildSystems"][0]["invocation"]["runtimeDependencies"][0]["executables"][0]
        ["toolchainID"] = json!("../invalid");
    let rejected = validate_command(json!({"manifest":manifest})).unwrap();
    assert_eq!(rejected["status"], "rejected", "{rejected}");
}

#[test]
fn resolved_tool_environment_reaches_providers_with_option_precedence_and_bounded_inputs() {
    let mut manifest = fixture("build-provider.plugin.json");
    manifest["buildSystems"][0]["options"] = json!([{"id":"mode","displayName":"Mode","kind":"boolean","environment":{"JAVA_HOME":"/fixture/option-jdk"}}]);
    let executable = if cfg!(windows) {
        "C:/fixture/mvn.cmd"
    } else {
        "/fixture/mvn"
    };
    let request = json!({"root":".","options":{"mode":true},"tool":{"executable":executable, "environment":{"JAVA_HOME":"/fixture/selected-jdk","PATH":"/fixture/bin"}}});
    let plan = call("modelPlan", manifest.clone(), "gradle", request.clone());
    assert_eq!(
        plan["plan"]["provider"]["params"]["environment"],
        json!({"JAVA_HOME":"/fixture/option-jdk","PATH":"/fixture/bin"})
    );
    for (key, value) in [("invalid-name", "value"), ("PATH", "bad\0path")] {
        let mut request = request.clone();
        request["tool"]["environment"] = json!({key:value});
        let rejected = call("modelPlan", manifest.clone(), "gradle", request);
        assert_eq!(rejected["status"], "rejected", "{rejected}");
    }
}

#[test]
fn detection_names_saved_options_the_build_system_no_longer_declares() {
    let workspace = TemporaryWorkspace::new("build-dropped-options");
    workspace
        .write(
            "a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"1.0.0\"\n",
        )
        .write("a/src/main.rs", "fn main() {}\n");
    let manifest = fixture("build-instance-options.plugin.json");
    let detect = |options: Value, instances: Value, defaults: Value| {
        let result = build_detect_command::<Manifest>(json!({
            "workspaceRoot": workspace.root(), "plugins": [{"manifest": manifest.clone()}],
            "options": {"cargo": options},
            "instanceOptions": {"cargo": {"a": instances}},
            "instanceDefaults": {"cargo": defaults}
        }))
        .unwrap();
        assert_eq!(result["status"], "ok", "{result}");
        instance(&result["detection"], "cargo:a").clone()
    };
    let kept = detect(
        json!({"offline": true}),
        json!({"settingsFile": "/fixture/a.xml"}),
        json!({}),
    );
    let dropped = detect(
        json!({"offline": true, "javaHome": "/jdk/21"}),
        json!({"settingsFile": "/fixture/a.xml", "oldInstance": "x"}),
        json!({"oldDefault": ["y"]}),
    );
    assert_eq!(kept["droppedOptions"], json!([]));
    assert_eq!(
        dropped["droppedOptions"],
        json!(["javaHome", "oldDefault", "oldInstance"])
    );
    // The values are named, never applied: options, model and fingerprint
    // are those of the instance without them.
    assert_eq!(dropped["options"], kept["options"]);
    assert_eq!(dropped["model"], kept["model"]);
    assert_eq!(dropped["optionFingerprint"], kept["optionFingerprint"]);
}

#[test]
fn instance_options_drive_static_run_entries_without_crossing_roots_or_scopes() {
    let workspace = TemporaryWorkspace::new("build-instance-options");
    for root in ["a", "b", "c"] {
        workspace.write(&format!("{root}/Cargo.toml"), &format!("[package]\nname = \"{root}\"\nversion = \"1.0.0\"\n[features]\ncli = []\ngui = []\n"))
            .write(&format!("{root}/src/main.rs"), "fn main() {}\n");
    }
    let manifest = fixture("build-instance-options.plugin.json");
    let result = build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace.root(), "plugins": [{"manifest":manifest}],
        "options":{"cargo":{"offline":true,"features":["gui"],"settingsFile":"/fixture/shared.xml"}},
        "instanceOptions":{"cargo":{
            "a":{"features":[],"settingsFile":"/fixture/a settings.xml","offline":false,"release":true},
            "b":{"features":["gui"],"settingsFile":"/fixture/b.xml"},
            "../a":{"features":["cli"]}
        }},
        "instanceDefaults":{"cargo":{"features":["cli"],"settingsFile":"/fixture/team.xml","offline":false}}
    })).unwrap();
    assert_eq!(result["status"], "ok", "{result}");
    let detection = &result["detection"];
    let a = instance(detection, "cargo:a");
    let b = instance(detection, "cargo:b");
    assert_eq!(a["options"]["features"], json!([]));
    assert_eq!(a["options"]["offline"], true);
    assert_eq!(a["options"]["settingsFile"], "/fixture/a settings.xml");
    assert_eq!(b["options"]["features"], json!(["gui"]));
    assert_ne!(a["optionFingerprint"], b["optionFingerprint"]);
    assert_eq!(
        a["model"]["run"][0]["args"],
        json!([
            "run",
            "--bin",
            "a",
            "--release",
            "--offline",
            "--config",
            "/fixture/a settings.xml"
        ])
    );
    assert_eq!(
        b["model"]["run"][0]["args"],
        json!([
            "run",
            "--bin",
            "b",
            "--features",
            "gui",
            "--offline",
            "--config",
            "/fixture/b.xml"
        ])
    );
    let c = instance(detection, "cargo:c");
    assert_eq!(
        c["model"]["run"][0]["args"],
        json!([
            "run",
            "--bin",
            "c",
            "--features",
            "cli",
            "--offline",
            "--config",
            "/fixture/team.xml"
        ])
    );
    let options = call(
        "resolveOptions",
        manifest,
        "cargo",
        json!({"options":{"features":[]}}),
    );
    assert_eq!(options["options"]["options"][0]["scope"], "instance");
}

#[test]
fn provider_test_reports_are_inline_bounded_and_keep_project_identity() {
    let workspace = TemporaryWorkspace::new("provider-test-reports");
    workspace
        .write("nested/a/source.java", "class A {}")
        .write("nested/b/source.java", "class B {}");
    let manifest = fixture("build-provider-reports.plugin.json");
    let plan = call(
        "testPlan",
        manifest.clone(),
        "gradle",
        json!({"root":"nested","userArguments":[]}),
    );
    assert_eq!(plan["plan"]["results"], json!({"decoder":"provider"}));
    assert_eq!(plan["plan"]["provider"]["params"]["testResults"], true);
    let report = json!({"format":"litheTestResults","version":0,"tests":[
        {"project":"nested/a","suite":"demo.Same","case":"checks","status":"passed","path":"nested/a/source.java","line":1},
        {"project":"nested/b","suite":"demo.Same","case":"checks","status":"failed","message":"assertion failed"}
    ]});
    let request = json!({"workspaceRoot":workspace.root(),"root":"nested","result":report});
    let decoded = call(
        "decodeTestResults",
        manifest.clone(),
        "gradle",
        request.clone(),
    );
    assert_eq!(decoded["results"]["summary"]["total"], 2);
    assert_eq!(decoded["results"]["summary"]["failed"], 1);
    assert_eq!(decoded["results"]["tests"][0]["project"], "nested/a");
    assert_eq!(decoded["results"]["tests"][1]["project"], "nested/b");
    for invalid in [
        json!(null),
        json!({"format":"wrong","version":0,"tests":[]}),
        json!({"format":"litheTestResults","version":0,"tests":[{"suite":"s","case":"c","status":"unknown"}]}),
        json!({"format":"litheTestResults","version":0,"tests":[{"suite":"s","case":"c","status":"passed","project":"../escape"}]}),
        json!({"format":"litheTestResults","version":0,"tests":[{"suite":"s","case":"c","status":"passed","path":"outside.java"}]}),
        json!({"format":"litheTestResults","version":0,"tests":[{"suite":"s","case":"c","status":"passed","line":0}]}),
        json!({"format":"litheTestResults","version":0,"tests":[{"suite":"s","case":"c","status":"passed","invocations":0}]}),
    ] {
        let mut input = request.clone();
        input["result"] = invalid;
        assert_ne!(
            call("decodeTestResults", manifest.clone(), "gradle", input)["status"],
            "ok"
        );
    }
    let mut absent = request;
    absent.as_object_mut().unwrap().remove("result");
    assert_ne!(
        call("decodeTestResults", manifest.clone(), "gradle", absent)["status"],
        "ok"
    );
    let mut command = manifest;
    command["buildSystems"][0]["test"]["source"] = json!("command");
    assert_ne!(
        validate_command(json!({"manifest":command})).unwrap()["status"],
        "ok"
    );
}

#[test]
fn provider_test_coverage_is_bounded_canonical_and_absent_unless_reported() {
    let workspace = TemporaryWorkspace::new("canonical-coverage");
    let decode = |coverage: Option<Value>| {
        let mut result = json!({"format":"litheTestResults","version":0,"tests":[]});
        if let Some(coverage) = coverage {
            result["coverage"] = coverage;
        }
        call(
            "decodeTestResults",
            fixture("build-provider-reports.plugin.json"),
            "gradle",
            json!({"workspaceRoot":workspace.root(),"root":"nested","result":result}),
        )
    };
    assert!(decode(None)["results"].get("coverage").is_none());
    let scopes = json!([{"project":"nested/b","suite":"Same","case":"one"},
        {"project":"nested/a","suite":"Same"}, {"project":"nested/a","suite":"Same"}]);
    assert_eq!(
        decode(Some(scopes))["results"]["coverage"],
        json!([
        {"project":"nested/a","suite":"Same"}, {"project":"nested/b","suite":"Same","case":"one"}])
    );
    for scopes in [
        json!([{"project":"../escape"}]),
        json!([{"project":"outside"}]),
        json!([{"project":"nested/./a"}]),
        json!([{"project":"nested/a","case":"one"}]),
        json!([{"project":"nested/a","suite":""}]),
        json!([{"project":"nested/a","suite":"bad\nname"}]),
        json!(vec![json!({"project":"nested/a"}); 10_001]),
    ] {
        assert_ne!(decode(Some(scopes))["status"], "ok");
    }
}

#[test]
fn canonical_repeated_cases_sum_only_complete_safe_durations() {
    let workspace = TemporaryWorkspace::new("canonical-case-duration");
    let manifest = fixture("build-provider-reports.plugin.json");
    let fixture: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-test-durations.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let left = &case["values"][0];
        let right = &case["values"][1];
        let expected = &case["durationMillis"];
        let result = json!({"format":"litheTestResults","version":0,"tests":[
            {"project":".","suite":"Suite","case":"checks","status":"passed","durationMillis":left},
            {"project":".","suite":"Suite","case":"checks","status":"failed","durationMillis":right}
        ]});
        let decoded = call(
            "decodeTestResults",
            manifest.clone(),
            "gradle",
            json!({
                "workspaceRoot":workspace.root(),"root":".","result":result
            }),
        );
        assert_eq!(decoded["status"], "ok");
        assert_eq!(decoded["results"]["tests"][0]["invocations"], 2);
        assert_eq!(decoded["results"]["tests"][0]["status"], "failed");
        assert_eq!(&decoded["results"]["tests"][0]["durationMillis"], expected);
    }
}

#[test]
fn opaque_test_selectors_require_a_declared_namespace_and_never_become_host_filters() {
    let manifest = fixture("build-provider-selectors.plugin.json");
    assert_eq!(validate(manifest.clone())["status"], "ok");
    let request = json!({"root":"nested","selectorKind":"org.example.semantic",
        "selectors":["opaque # [case] () 中文"],"userArguments":[]});
    let plan = call("testPlan", manifest.clone(), "gradle", request.clone());
    assert_eq!(plan["status"], "ok");
    assert_eq!(
        plan["plan"]["provider"]["params"]["selectors"],
        request["selectors"]
    );
    assert_eq!(
        plan["plan"]["provider"]["params"]["selectorKind"],
        "org.example.semantic"
    );
    assert!(plan["plan"]["provider"]["params"].get("suite").is_none());
    for (key, value) in [
        ("selectorKind", json!("unclaimed")),
        ("suite", json!("Suite")),
        ("case", json!("method")),
        ("selectors", json!([""])),
        ("selectors", json!(["bad\nvalue"])),
        ("selectors", json!(vec!["test"; 65])),
    ] {
        let mut invalid = request.clone();
        invalid[key] = value;
        assert_ne!(
            call("testPlan", manifest.clone(), "gradle", invalid)["status"],
            "ok"
        );
    }
    let mut missing = request;
    missing.as_object_mut().unwrap().remove("selectorKind");
    assert_ne!(
        call("testPlan", manifest, "gradle", missing)["status"],
        "ok"
    );
}

/// A static-file provider plans one run entry per binary target, carrying the
/// root, command and source each entry needs, beside the rest of the model.
#[test]
fn static_cargo_model_plans_a_run_entry_per_binary_target() {
    let workspace = TemporaryWorkspace::new("build-cargo-run-entries");
    workspace
        .write(
            "rust/Cargo.toml",
            "[package]\nname = \"rust-app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\ncli = []\nserde = []\n",
        )
        .write("rust/src/main.rs", "fn main() {}\n")
        .write(
            "tools/Cargo.toml",
            "[package]\nname = \"tools\"\nversion = \"0.1.0\"\n\n[[bin]]\nname = \"gen\"\n\n[[bin]]\nname = \"lint\"\n",
        );
    let detection = detect(
        &workspace,
        vec![fixture("build-static-file.plugin.json")],
        json!({}),
    );
    let mut planned: Vec<Value> = detection["instances"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|instance| instance["model"]["run"].as_array().unwrap().clone())
        .collect();
    planned.sort_by_key(|entry| entry["id"].to_string());
    let expected = [
        ("rust", "rust-app", "cargo:rust/rust-app"),
        ("tools", "gen", "cargo:tools/tools"),
        ("tools", "lint", "cargo:tools/tools"),
    ];
    assert_eq!(planned.len(), expected.len(), "{planned:?}");
    for (entry, (root, bin, project)) in planned.iter().zip(expected) {
        assert_eq!(entry["id"], format!("cargo.binary:{root}/{bin}"), "{entry}");
        assert_eq!(entry["name"], bin, "{entry}");
        assert_eq!(entry["provider"], "cargo.binary", "{entry}");
        assert_eq!(entry["execution"], "application", "{entry}");
        assert_eq!(entry["command"], "cargo", "{entry}");
        assert_eq!(entry["args"], json!(["run", "--bin", bin]), "{entry}");
        assert_eq!(entry["cwd"], root, "{entry}");
        assert_eq!(entry["env"], json!({}), "{entry}");
        assert_eq!(entry["source"], format!("{root}/Cargo.toml"), "{entry}");
        assert_eq!(
            entry["extensions"],
            json!({"cargo": {"bin": bin}}),
            "{entry}"
        );
        assert_eq!(entry["buildSystem"]["root"], root, "{entry}");
        assert_eq!(entry["buildSystem"]["projectID"], project, "{entry}");
        assert_eq!(
            entry["buildSystem"]["targetID"],
            format!("cargo.application:{root}/{bin}"),
            "{entry}"
        );
    }

    let rust = instance(&detection, "cargo:rust");
    assert_eq!(
        rust["model"]["optionValues"]["features"],
        json!(["cli", "serde"])
    );
    assert_eq!(
        rust["model"]["projects"][0]["properties"]["edition"],
        "2021"
    );
    let roots: Vec<(&str, &str)> = rust["model"]["contentRoots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|root| {
            (
                root["path"].as_str().unwrap(),
                root["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        roots,
        [
            ("rust/src", "source"),
            ("rust/target", "excluded"),
            ("rust/tests", "testSource")
        ]
    );
}

/// Cargo's implicit `src/main.rs` target is suppressed by an explicit binary,
/// but not by explicit test or example targets.
#[test]
fn cargo_implicit_main_survives_test_and_example_targets() {
    let workspace = TemporaryWorkspace::new("build-cargo-targets");
    workspace
        .write(
            "demo/Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[[test]]\nname = \"checks\"\npath = \"tests/checks.rs\"\n\n[[example]]\nname = \"sample\"\npath = \"examples/sample.rs\"\n",
        )
        .write("demo/src/main.rs", "fn main() {}\n")
        .write("demo/tests/checks.rs", "\n")
        .write("demo/examples/sample.rs", "fn main() {}\n")
        .write(
            "cli/Cargo.toml",
            "[package]\nname = \"cli\"\nversion = \"0.1.0\"\n\n[[bin]]\nname = \"cli-bin\"\npath = \"src/bin/cli-bin.rs\"\n",
        )
        .write("cli/src/main.rs", "fn main() {}\n")
        .write("cli/src/bin/cli-bin.rs", "fn main() {}\n");
    let detection = detect(
        &workspace,
        vec![fixture("build-static-file.plugin.json")],
        json!({}),
    );
    let targets = |id: &str| -> Vec<(String, String)> {
        instance(&detection, id)["model"]["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|target| {
                (
                    target["name"].as_str().unwrap().to_string(),
                    target["tags"][0].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let demo = targets("cargo:demo");
    assert!(
        demo.contains(&("demo".to_string(), "application".to_string())),
        "{demo:?}"
    );
    assert!(
        demo.contains(&("checks".to_string(), "test".to_string())),
        "{demo:?}"
    );
    assert!(
        demo.contains(&("sample".to_string(), "example".to_string())),
        "{demo:?}"
    );
    // An explicit binary suppresses the implicit main target.
    let applications: Vec<String> = targets("cargo:cli")
        .into_iter()
        .filter(|(_, tag)| tag == "application")
        .map(|(name, _)| name)
        .collect();
    assert_eq!(applications, ["cli-bin"]);
}

/// Each declaration's nesting rule decides how marker directories become
/// instances, and the higher-priority plugin answers for a shared ID.
#[test]
fn detection_applies_nesting_priority_and_rejections() {
    let workspace = TemporaryWorkspace::new("build-detect");
    workspace
        .write("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n")
        .write(
            "crates/a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\n",
        )
        .write(
            "crates/b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\n",
        )
        .write("android/settings.gradle.kts", "include(\":app\")\n")
        .write(
            "android/app/build.gradle.kts",
            "plugins { id(\"application\") }\n",
        )
        .write(
            ".worktrees/feature/Cargo.toml",
            "[package]\nname = \"ignored\"\n",
        );

    let mut preferred = fixture("build-static-file.plugin.json");
    preferred["id"] = json!("dev.lithe.fixture.cargo-preferred");
    preferred["buildSystems"][0]["detection"]["priority"] = json!(80);
    let mut broken = fixture("build-command-stdout.plugin.json");
    broken["permissions"] = json!([]);

    let detection = detect(
        &workspace,
        vec![
            fixture("build-static-file.plugin.json"),
            broken,
            fixture("build-command-output-file.plugin.json"),
            preferred,
        ],
        json!({}),
    );
    assert_eq!(
        instance_ids(&detection),
        [
            "cargo:.",
            "cargo:crates/a",
            "cargo:crates/b",
            "gradle:android"
        ]
    );
    assert_eq!(
        instance(&detection, "cargo:crates/a")["pluginID"],
        "dev.lithe.fixture.cargo-preferred"
    );
    assert_eq!(
        detection["shadowed"],
        json!([{
            "pluginID": "dev.lithe.fixture.build-static-file",
            "buildSystemID": "cargo",
            "by": "dev.lithe.fixture.cargo-preferred",
        }])
    );
    assert_eq!(detection["rejected"][0]["index"], 1);
    assert_eq!(
        detection["rejected"][0]["error"]["code"],
        "plugin.permission.undeclared"
    );

    // A workspace root without a package has no project of its own.
    assert_eq!(
        instance(&detection, "cargo:.")["model"]["projects"],
        json!([])
    );
    let gradle = instance(&detection, "gradle:android");
    assert_eq!(gradle["modelSource"], "command");
    assert!(gradle.get("model").is_none(), "{gradle}");
    assert_eq!(gradle["markers"], json!(["android/settings.gradle.kts"]));
}

/// A directory Git ignores is no candidate root: agent worktrees and local copies
/// repeat the project's own manifests, and would list every module twice.
#[test]
fn detection_skips_directories_git_ignores() {
    let package = |name: &str| format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
    let workspace = TemporaryWorkspace::new("build-detect-ignored");
    workspace
        .write(".git/HEAD", "ref: refs/heads/main\n")
        .write(".git/info/exclude", ".claude/worktrees/\n")
        .write(".gitignore", "/scratch/\n")
        .write("Cargo.toml", &package("app"))
        .write("tools/Cargo.toml", &package("tools"))
        .write("scratch/Cargo.toml", &package("scratch"))
        .write(".claude/worktrees/copy/Cargo.toml", &package("app"));

    let detection = detect(
        &workspace,
        vec![fixture("build-static-file.plugin.json")],
        json!({}),
    );
    assert_eq!(instance_ids(&detection), ["cargo:.", "cargo:tools"]);
}

/// Dot-named directories hold tool state and copies of the workspace, so
/// detection skips them unless the workspace's ignored paths say otherwise;
/// those paths decide before Git, so `!` brings back a directory Git ignores.
#[test]
fn detection_skips_the_ignored_paths_and_by_default_every_dot_directory() {
    let package = |name: &str| format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
    let workspace = TemporaryWorkspace::new("build-detect-ignored-paths");
    workspace
        .write(".git/HEAD", "ref: refs/heads/main\n")
        .write(".gitignore", "/generated/\n")
        .write("Cargo.toml", &package("app"))
        .write("tools/Cargo.toml", &package("tools"))
        .write("generated/Cargo.toml", &package("generated"))
        .write(".cache/copy/Cargo.toml", &package("app"))
        .write(".config/plugin/Cargo.toml", &package("plugin"));
    let detect_ignoring = |patterns: Value| {
        build_detect_command::<Manifest>(json!({
            "workspaceRoot": workspace.root(),
            "plugins": [{"manifest": fixture("build-static-file.plugin.json")}],
            "ignoredPaths": patterns,
        }))
        .expect("payload is well formed")
    };

    let omitted = detect(
        &workspace,
        vec![fixture("build-static-file.plugin.json")],
        json!({}),
    );
    assert_eq!(instance_ids(&omitted), ["cargo:.", "cargo:tools"]);
    assert_eq!(detect_ignoring(Value::Null)["detection"], omitted);
    assert_eq!(
        instance_ids(&detect_ignoring(json!([]))["detection"]),
        [
            "cargo:.",
            "cargo:.cache/copy",
            "cargo:.config/plugin",
            "cargo:tools"
        ]
    );
    assert_eq!(
        instance_ids(
            &detect_ignoring(json!([".*", "!.config", "!generated", "/tools"]))["detection"]
        ),
        ["cargo:.", "cargo:.config/plugin", "cargo:generated"]
    );

    let rejected = detect_ignoring(json!([".*", "# comment"]));
    assert_eq!(rejected["status"], "rejected", "{rejected}");
    assert_eq!(rejected["error"]["code"], "plugin.build.invalidIgnoredPath");
    assert_eq!(rejected["error"]["field"], "ignoredPaths[1]");
}

/// A plugin's rules filter only its own build system's candidates. An ignored
/// directory also hides the markers below it, so `outermost` nesting does not
/// promote them, and a plugin `!` keeps one directory its broader rule names.
/// The workspace restores a directory a plugin ignores without editing the
/// declaration. The fixture is the shared golden for these results.
#[test]
fn detection_follows_the_plugin_ignored_paths_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/build/detect-plugin-ignored-paths-v1.json"
    ))
    .unwrap();
    let workspace = TemporaryWorkspace::new("build-plugin-ignore");
    for file in fixture["files"].as_array().unwrap() {
        workspace.write(file.as_str().unwrap(), "");
    }
    let detect = |manifest: &Value, paths: &Value| {
        let outcome = build_detect_command::<Manifest>(json!({
            "workspaceRoot": workspace.root(),
            "plugins": [{"manifest": manifest}],
            "ignoredPaths": paths,
        }))
        .expect("payload is well formed");
        assert_eq!(outcome["status"], "ok", "{outcome}");
        outcome["detection"].clone()
    };
    for case in fixture["cases"].as_array().unwrap() {
        let detection = detect(&fixture["manifest"], &case["ignoredPaths"]);
        assert_eq!(
            json!(instance_ids(&detection)),
            case["expectedInstances"],
            "{}",
            case["name"]
        );
        assert_eq!(
            detection["pluginIgnoredPaths"], fixture["expectedPluginIgnoredPaths"],
            "{}",
            case["name"]
        );
        assert_eq!(detection["rejected"], json!([]), "{}", case["name"]);
    }

    let mut manifest = fixture["manifest"].clone();
    manifest["buildSystems"][0]["detection"]["ignoredPaths"] = json!(["ok", "# comment"]);
    let rejected = detect(&manifest, &Value::Null);
    assert_eq!(
        rejected["rejected"][0]["error"]["code"],
        "plugin.manifest.invalid"
    );
    assert_eq!(
        rejected["rejected"][0]["error"]["field"],
        "buildSystems[0].detection.ignoredPaths[1]"
    );
    assert_eq!(rejected["instances"], json!([]));
    assert_eq!(rejected["pluginIgnoredPaths"], json!([]));
}

/// Only the declaration that answers for a build-system ID filters with its
/// rules; the rules of the one it shadows neither apply nor appear.
#[test]
fn detection_applies_only_the_winning_declaration_rules() {
    let workspace = TemporaryWorkspace::new("build-plugin-ignore-shadowed");
    workspace
        .write("snapshots/a/Cargo.toml", "")
        .write("vendor/b/Cargo.toml", "");
    let shadowed = fixture("build-static-file.plugin.json");
    let mut preferred = shadowed.clone();
    preferred["id"] = json!("dev.lithe.fixture.cargo-preferred");
    preferred["buildSystems"][0]["detection"]["priority"] = json!(80);
    preferred["buildSystems"][0]["detection"]["ignoredPaths"] = json!(["vendor/"]);

    let detection = detect(
        &workspace,
        vec![shadowed.clone(), preferred.clone()],
        json!({}),
    );
    assert_eq!(instance_ids(&detection), ["cargo:snapshots/a"]);
    assert_eq!(
        detection["pluginIgnoredPaths"],
        json!([{
            "pluginID": "dev.lithe.fixture.cargo-preferred", "buildSystemID": "cargo",
            "displayName": "Cargo", "patterns": ["vendor/"]
        }])
    );

    preferred["buildSystems"][0]["detection"]
        .as_object_mut()
        .unwrap()
        .remove("ignoredPaths");
    let detection = detect(&workspace, vec![shadowed, preferred], json!({}));
    assert_eq!(
        instance_ids(&detection),
        ["cargo:snapshots/a", "cargo:vendor/b"]
    );
    assert_eq!(detection["pluginIgnoredPaths"], json!([]));
}

/// Plugin rules are relative to the workspace root, so the root's own name
/// never matches them: a workspace opened at a `snapshots` folder is detected.
#[test]
fn detection_never_matches_plugin_rules_against_the_workspace_root() {
    let workspace = TemporaryWorkspace::new("build-plugin-ignore-root");
    workspace
        .write("snapshots/Cargo.toml", "")
        .write("snapshots/crates/a/Cargo.toml", "")
        .write("snapshots/snapshots/b/Cargo.toml", "");
    let outcome = build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace.0.join("snapshots").to_string_lossy(),
        "plugins": [{"manifest": fixture("build-static-file.plugin.json")}],
    }))
    .expect("payload is well formed");
    assert_eq!(outcome["status"], "ok", "{outcome}");
    assert_eq!(
        instance_ids(&outcome["detection"]),
        ["cargo:.", "cargo:crates/a"]
    );
}

/// The manifest preflight counts the encoded bytes of a rule, including negation.
#[test]
fn detection_ignore_rule_preflight_validates_syntax_and_utf8_size() {
    let mut manifest = fixture("build-static-file.plugin.json");
    let limit = "é".repeat(512);
    for (rule, valid) in [
        ("# comment", false),
        ("!", false),
        ("! spaced", false),
        ("!snapshots/", true),
        (&limit, true),
        (&format!("!{limit}"), false),
    ] {
        manifest["buildSystems"][0]["detection"]["ignoredPaths"] = json!([rule]);
        let result = validate_command(json!({"manifest": manifest})).unwrap();
        if valid {
            assert_eq!(result["status"], "ok", "{result}");
        } else {
            assert_eq!(
                result["error"]["field"], "buildSystems[0].detection.ignoredPaths[0]",
                "{result}"
            );
        }
    }
}

#[test]
fn detection_returns_empty_for_non_directory_and_missing_workspace_roots() {
    let workspace = TemporaryWorkspace::new("build-detect-non-directory");
    workspace.write(
        "Cargo.toml",
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    );
    for root in [
        workspace.0.join("Cargo.toml"),
        workspace.0.join("missing"),
        workspace.0.join("Cargo.toml/missing"),
    ] {
        let outcome = build_detect_command::<Manifest>(json!({
            "workspaceRoot": root.to_string_lossy(),
            "plugins": [{"manifest": fixture("build-static-file.plugin.json")}],
        }))
        .expect("the absolute detection request is well formed");
        assert_eq!(outcome["status"], "ok", "{}: {outcome}", root.display());
        assert_eq!(
            outcome["detection"],
            json!({
                "instances": [],
                "systems": [{
                    "pluginID": "dev.lithe.fixture.build-static-file",
                    "buildSystemID": "cargo",
                    "displayName": "Cargo",
                    "markers": ["Cargo.toml"],
                }],
                "rejected": [],
                "shadowed": [],
                "pluginIgnoredPaths": [{
                    "pluginID": "dev.lithe.fixture.build-static-file", "buildSystemID": "cargo",
                    "displayName": "Cargo", "patterns": ["snapshots/"]
                }],
                "backendActivations": []
            }),
            "{}",
            root.display(),
        );
    }
}

/// A model command that writes the canonical format to the host's output
/// file needs no map, and model tasks become run entries through their
/// template task.
#[test]
fn gradle_canonical_outputs_are_read_from_the_output_file() {
    let workspace = TemporaryWorkspace::new("build-gradle-canonical");
    let root = workspace.root().replace('\\', "/");
    workspace
        .write(
            "state/model.json",
            &json!({
                "format": "litheBuildModel",
                "version": 0,
                "projects": [
                    { "path": root.to_string(), "name": "shop", "properties": { "taskPrefix": ":" } },
                    { "path": "app", "name": "app", "properties": { "taskPrefix": ":app:" } }
                ],
                "tasks": [
                    { "project": "app", "name": "bootRun", "template": "gradle-task", "execution": "service", "properties": { "path": ":app:bootRun" } },
                    { "project": "app", "name": "jar", "template": "gradle-task", "properties": { "path": ":app:jar" } }
                ],
                "contentRoots": [{ "project": "app", "path": "app/src/main/java", "kind": "source" }],
                "futureField": true
            })
            .to_string(),
        )
        .write(
            "state/deps.json",
            &json!({
                "format": "litheDependencies",
                "version": 0,
                "dependencies": [{
                    "name": "spring-web",
                    "group": "org.springframework",
                    "version": "6.1.0",
                    "scope": "runtimeClasspath",
                    "children": [{ "name": "spring-core", "group": "org.springframework", "version": "6.1.0", "children": [] }]
                }]
            })
            .to_string(),
        );

    let model = call(
        "decodeModel",
        fixture("build-command-output-file.plugin.json"),
        "gradle",
        json!({
            "workspaceRoot": workspace.root(),
            "root": ".",
            "outputFile": workspace.0.join("state/model.json").to_string_lossy(),
        }),
    );
    assert_eq!(model["status"], "ok", "{model}");
    let model = &model["model"];
    let projects: Vec<&str> = model["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|project| project["path"].as_str().unwrap())
        .collect();
    assert_eq!(projects, [".", "app"]);
    // Content roots are root-relative like every canonical path; resolving
    // them against their project would produce `app/app/src/main/java`.
    let sources: Vec<&Value> = model["contentRoots"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|root| root["kind"] != "excluded")
        .collect();
    assert_eq!(
        sources,
        [&json!({ "projectID": "gradle:app/app", "path": "app/src/main/java", "kind": "source" })],
        "{model}"
    );
    let run = model["run"].as_array().unwrap();
    assert_eq!(
        run.len(),
        1,
        "only the service task becomes a run entry: {run:?}"
    );
    assert_eq!(run[0]["name"], "bootRun");
    assert_eq!(run[0]["execution"], "service");
    assert_eq!(run[0]["args"], json!(["--console=plain", ":app:bootRun"]));
    assert_eq!(run[0]["cwd"], ".");

    let dependencies = call(
        "decodeDependencies",
        fixture("build-command-output-file.plugin.json"),
        "gradle",
        json!({
            "workspaceRoot": workspace.root(),
            "root": ".",
            "project": "app",
            "outputFile": workspace.0.join("state/deps.json").to_string_lossy(),
        }),
    );
    assert_eq!(dependencies["status"], "ok", "{dependencies}");
    let tree = &dependencies["dependencies"];
    assert_eq!(tree["project"], "app");
    assert_eq!(tree["dependencies"][0]["name"], "spring-web");
    assert_eq!(
        tree["dependencies"][0]["children"][0]["name"],
        "spring-core"
    );

    let missing = call(
        "decodeModel",
        fixture("build-command-output-file.plugin.json"),
        "gradle",
        json!({ "workspaceRoot": workspace.root(), "root": "." }),
    );
    assert_eq!(missing["status"], "rejected", "{missing}");
}

/// JUnit reports under the declared globs become per-case results; reports
/// older than the run are ignored.
#[test]
fn junit_reports_become_case_results() {
    let workspace = TemporaryWorkspace::new("build-junit");
    workspace
        .write(
            "app/build/test-results/test/TEST-com.example.OrderTest.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="com.example.OrderTest" tests="3" failures="1" errors="0" skipped="1">
  <testcase name="refunds" classname="com.example.OrderTest" time="0.012"/>
  <testcase name="charges" classname="com.example.OrderTest" time="0.004">
    <failure message="expected 2 but was 3">trace</failure>
  </testcase>
  <testcase name="ships" classname="com.example.OrderTest"><skipped/></testcase>
</testsuite>
"#,
        )
        .write(
            "app/build/test-results/other/TEST-Ignored.xml",
            "<testsuite/>",
        );
    let outcome = call(
        "decodeTestResults",
        fixture("build-command-output-file.plugin.json"),
        "gradle",
        json!({
            "workspaceRoot": workspace.root(),
            "root": ".",
            "project": "app",
            "output": "",
        }),
    );
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let cases: Vec<(String, String)> = outcome["results"]["tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| {
            (
                case["case"].as_str().unwrap().to_string(),
                case["status"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        cases,
        [
            ("charges".to_string(), "failed".to_string()),
            ("refunds".to_string(), "passed".to_string()),
            ("ships".to_string(), "skipped".to_string()),
        ]
    );
    assert_eq!(
        outcome["results"]["summary"],
        json!({ "total": 3, "passed": 1, "failed": 1, "errors": 0, "skipped": 1 })
    );
    assert_eq!(outcome["results"]["success"], false);
    assert_eq!(
        outcome["results"]["tests"][1]["suite"],
        "com.example.OrderTest"
    );
    assert_eq!(
        outcome["results"]["tests"][0]["message"],
        "expected 2 but was 3"
    );

    let later = call(
        "decodeTestResults",
        fixture("build-command-output-file.plugin.json"),
        "gradle",
        json!({
            "workspaceRoot": workspace.root(),
            "root": ".",
            "project": "app",
            "output": "",
            "notBeforeMillis": u64::MAX / 2,
        }),
    );
    assert_eq!(later["results"]["tests"], json!([]), "{later}");
}

/// A workspace run has no selected project, so the reports its subprojects
/// wrote must still count; otherwise a failing subproject decodes as zero
/// tests and `success: true`.
#[test]
fn workspace_test_results_cover_every_model_project() {
    let workspace = TemporaryWorkspace::new("build-junit-workspace");
    workspace
        .write(
            "app/build/test-results/test/TEST-com.example.OrderTest.xml",
            r#"<testsuite name="com.example.OrderTest">
  <testcase name="charges" classname="com.example.OrderTest"><failure message="boom"/></testcase>
</testsuite>"#,
        )
        .write(
            "build/test-results/test/TEST-com.example.RootTest.xml",
            r#"<testsuite name="com.example.RootTest"><testcase name="boots" classname="com.example.RootTest"/></testsuite>"#,
        );
    let decode = |request: Value| {
        call(
            "decodeTestResults",
            fixture("build-command-output-file.plugin.json"),
            "gradle",
            request,
        )
    };

    let outcome = decode(json!({
        "workspaceRoot": workspace.root(), "root": ".", "projects": [".", "app"], "output": "",
    }));
    assert_eq!(outcome["status"], "ok", "{outcome}");
    assert_eq!(
        outcome["results"]["summary"],
        json!({ "total": 2, "passed": 1, "failed": 1, "errors": 0, "skipped": 0 }),
        "{outcome}"
    );
    assert_eq!(outcome["results"]["success"], false);

    // A selected project still reads only its own reports.
    let project = decode(json!({
        "workspaceRoot": workspace.root(), "root": ".", "project": ".", "projects": ["app"], "output": "",
    }));
    assert_eq!(project["results"]["summary"]["total"], 1, "{project}");

    let escaping = decode(json!({
        "workspaceRoot": workspace.root(), "root": ".", "projects": ["../outside"], "output": "",
    }));
    assert_eq!(escaping["status"], "rejected", "{escaping}");
    assert_eq!(escaping["error"]["code"], "plugin.build.invalidSelection");
}

#[test]
fn canonical_model_paths_stay_inside_the_instance_root() {
    let workspace = TemporaryWorkspace::new("canonical-model-boundary");
    for root in [".", "services", "services/api"] {
        let prefix = if root == "." {
            String::new()
        } else {
            format!("{root}/")
        };
        let absolute_inside = workspace.0.join(format!("{prefix}app/src"));
        let absolute_outside = if root == "." {
            workspace.0.with_extension("outside")
        } else {
            workspace.0.join(format!("{root}-sibling/src"))
        };
        let paths = [
            ".".to_string(),
            "app/../shared".to_string(),
            absolute_inside.to_string_lossy().into_owned(),
            "../outside".to_string(),
            "..".to_string(),
            absolute_outside.to_string_lossy().into_owned(),
        ];
        // An explicit valid owner must not admit a child outside this instance.
        let entries: Vec<Value> = paths
            .iter()
            .enumerate()
            .map(|(index, path)| {
                json!({
                    "project": "app", "path": path, "name": format!("entry-{index}"),
                    "tags": ["application"], "template": "gradle-task", "kind": "source"
                })
            })
            .collect();
        let mut document = json!({
            "format": "litheBuildModel", "version": 0,
            "projects": [{ "path": "app", "name": "app" }],
            "targets": entries, "tasks": entries, "contentRoots": entries
        });
        // Omitted target/task paths still inherit the selected project's path.
        for field in ["targets", "tasks"] {
            document[field].as_array_mut().unwrap().push(json!({
                "project": "app", "name": "inherited", "template": "gradle-task"
            }));
        }
        workspace.write("model.json", &document.to_string());
        let result = call(
            "decodeModel",
            fixture("build-command-output-file.plugin.json"),
            "gradle",
            json!({
                "workspaceRoot": workspace.root(), "root": root, "outputFile": workspace.0.join("model.json")
            }),
        );
        assert_eq!(result["status"], "ok", "{root}: {result}");
        for field in ["targets", "tasks", "contentRoots"] {
            let mut actual: Vec<&str> = result["model"][field]
                .as_array()
                .unwrap()
                .iter()
                .filter(|entry| entry["kind"] != "excluded")
                .map(|entry| entry["path"].as_str().unwrap())
                .collect();
            let mut expected = vec![
                root.to_string(),
                format!("{prefix}shared"),
                format!("{prefix}app/src"),
            ];
            if field != "contentRoots" {
                expected.push(format!("{prefix}app"));
            }
            actual.sort_unstable();
            expected.sort_unstable();
            assert_eq!(actual, expected, "{root}: {field}");
        }
    }
}

#[test]
fn selector_model_paths_stay_inside_the_instance_root() {
    let workspace = TemporaryWorkspace::new("selector-model-boundary");
    let mut manifest = fixture("build-command-output-file.plugin.json");
    manifest["buildSystems"][0]["model"] = json!({
        "source": "command", "arguments": ["model"], "output": "stdout", "decoder": "jsonStream",
        "executesProjectCode": false, "mayUseNetwork": false,
        "map": { "projects": [{
            "each": "/*", "name": { "value": "app" }, "path": { "value": "app" },
            "targets": [{ "each": "/paths/*", "name": "", "path": "", "tags": ["application"] }],
            "contentRoots": [{ "each": "/paths/*", "path": "", "kind": "source" }]
        }] }
    });
    let validation = validate(manifest.clone());
    assert_eq!(validation["status"], "ok", "{validation}");
    for root in [".", "services", "services/api"] {
        let prefix = if root == "." {
            String::new()
        } else {
            format!("{root}/")
        };
        let absolute_inside = workspace.0.join(format!("{prefix}absolute"));
        let absolute_outside = if root == "." {
            workspace.0.with_extension("outside")
        } else {
            workspace.0.join(format!("{root}-sibling/src"))
        };
        let document = json!({ "paths": [
            ".", "../shared", "src/../generated", absolute_inside,
            "../../outside", "../..", absolute_outside
        ] });
        let result = call(
            "decodeModel",
            manifest.clone(),
            "gradle",
            json!({
                "workspaceRoot": workspace.root(), "root": root, "output": document.to_string()
            }),
        );
        assert_eq!(result["status"], "ok", "{root}: {result}");
        let mut expected = vec![
            format!("{prefix}app"),
            format!("{prefix}shared"),
            format!("{prefix}app/generated"),
            format!("{prefix}absolute"),
        ];
        expected.sort_unstable();
        for field in ["targets", "contentRoots"] {
            let mut actual: Vec<&str> = result["model"][field]
                .as_array()
                .unwrap()
                .iter()
                .filter(|entry| entry["kind"] != "excluded")
                .map(|entry| entry["path"].as_str().unwrap())
                .collect();
            actual.sort_unstable();
            assert_eq!(actual, expected, "{root}: {field}");
        }
    }
}

#[test]
fn rejected_selector_paths_do_not_suppress_valid_fallbacks() {
    let workspace = TemporaryWorkspace::new("selector-model-boundary-fallback");
    let mut manifest = fixture("build-command-output-file.plugin.json");
    manifest["buildSystems"][0]["model"] = json!({
        "source": "command", "arguments": ["model"], "output": "stdout", "decoder": "jsonStream",
        "executesProjectCode": false, "mayUseNetwork": false,
        "map": { "projects": [{ "each": "/*", "name": { "value": "app" },
            "targets": [
                { "name": { "value": "escape" }, "path": { "value": "../outside" }, "tags": ["application"] },
                { "name": { "value": "valid" }, "fallback": true, "tags": ["application"] }
            ],
            "contentRoots": [
                { "path": { "value": "../outside" }, "kind": "source" },
                { "path": { "value": "src" }, "kind": "source", "fallback": true }
            ]
        }] }
    });
    let result = call(
        "decodeModel",
        manifest,
        "gradle",
        json!({
            "workspaceRoot": workspace.root(), "root": "services/api", "output": "{}"
        }),
    );
    assert_eq!(result["status"], "ok", "{result}");
    assert_eq!(result["model"]["targets"].as_array().unwrap().len(), 1);
    assert_eq!(result["model"]["targets"][0]["path"], "services/api");
    assert_eq!(result["model"]["targets"][0]["name"], "valid");
    let roots: Vec<&Value> = result["model"]["contentRoots"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "source")
        .collect();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0]["path"], "services/api/src");
}

/// Canonical content roots resolve against a nested instance root too.
#[test]
fn canonical_content_roots_are_relative_to_the_instance_root() {
    let workspace = TemporaryWorkspace::new("build-canonical-nested-root");
    workspace.write(
        "state/model.json",
        &json!({
            "format": "litheBuildModel",
            "version": 0,
            "projects": [
                { "name": "shop" },
                { "path": "app", "name": "app" }
            ],
            "contentRoots": [
                { "project": "app", "path": "app/src/main/java", "kind": "source" },
                { "path": "buildSrc/src/main/kotlin", "kind": "source" }
            ]
        })
        .to_string(),
    );
    let outcome = call(
        "decodeModel",
        fixture("build-command-output-file.plugin.json"),
        "gradle",
        json!({
            "workspaceRoot": workspace.root(),
            "root": "services",
            "outputFile": workspace.0.join("state/model.json").to_string_lossy(),
        }),
    );
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let roots: Vec<(&str, &str)> = outcome["model"]["contentRoots"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|root| root["kind"] != "excluded")
        .map(|root| {
            (
                root["projectID"].as_str().unwrap(),
                root["path"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        roots,
        [
            ("gradle:services/app/app", "services/app/src/main/java"),
            ("gradle:services/shop", "services/buildSrc/src/main/kotlin"),
        ],
        "{outcome}"
    );
}

/// The sync fingerprint changes with the watched files and nothing else.
#[test]
fn sync_fingerprint_follows_watched_files() {
    let workspace = TemporaryWorkspace::new("build-sync");
    workspace
        .write("Cargo.toml", "[package]\nname = \"app\"\n")
        .write("src/main.rs", "fn main() {}\n");
    let fingerprint = || {
        let outcome = call(
            "syncFingerprint",
            fixture("build-static-file.plugin.json"),
            "cargo",
            json!({ "workspaceRoot": workspace.root(), "root": ".", "projects": ["."] }),
        );
        assert_eq!(outcome["status"], "ok", "{outcome}");
        outcome["sync"].clone()
    };
    let first = fingerprint();
    assert_eq!(
        first["watch"],
        json!(["Cargo.lock", "Cargo.toml"]),
        "{first}"
    );
    assert_eq!(fingerprint(), first);
    workspace.write("src/main.rs", "fn main() { println!(); }\n");
    assert_eq!(fingerprint()["fingerprint"], first["fingerprint"]);
    workspace.write("Cargo.lock", "version = 3\n");
    assert_ne!(fingerprint()["fingerprint"], first["fingerprint"]);
}

/// Repeating option arguments is allowed only when the references can never
/// meet on one command line.
/// An explicit empty value is a user choice, not "no value": describing it
/// as unset would make the host drop it and a non-empty default would return.
#[test]
fn resolve_options_describe_explicit_empty_text_values() {
    let outcome = call(
        "resolveOptions",
        fixture("build-command-stdout.plugin.json"),
        "go",
        json!({ "options": { "tags": "" } }),
    );
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let tags = outcome["options"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|option| option["id"] == "tags")
        .expect("the tags option is described");
    assert_eq!(tags["value"], "");
    assert_eq!(tags["source"], "user");
}

#[test]
fn option_arguments_may_repeat_under_opposite_conditions() {
    let mut manifest = fixture("build-static-file.plugin.json");
    manifest["buildSystems"][0]["test"]["arguments"] = json!([
        "test",
        { "value": "${optionArguments}", "when": "targetSelected" },
        { "value": "--test", "when": "targetSelected" },
        { "value": "${target.name}", "when": "targetSelected" },
        { "value": "${optionArguments}", "when": "noTargetSelected" }
    ]);
    let validated = validate(manifest.clone());
    assert_eq!(validated["status"], "ok", "{validated}");

    manifest["buildSystems"][0]["test"]["arguments"][4] =
        json!({ "value": "${optionArguments:release}", "when": "caseSelected" });
    let outcome = validate(manifest);
    assert_eq!(
        outcome["error"]["code"], "plugin.template.invalid",
        "{outcome}"
    );
}

/// A provider is reviewed like a language server: a process of its own is a
/// program entry with the runtime it needs, and a shared one is part of the
/// build system's entry, so routing build requests to a language server is
/// approved again.
#[test]
fn provider_processes_are_install_review_programs() {
    let programs = |name: &str| {
        let outcome = install_review_command(json!({ "manifest": fixture(name) })).unwrap();
        assert_eq!(outcome["status"], "ok", "{outcome}");
        outcome["review"]["programs"].as_array().unwrap().clone()
    };
    let own = programs("build-provider.plugin.json");
    let provider = own
        .iter()
        .find(|program| program["kind"] == "runtimeBuildProvider")
        .unwrap_or_else(|| panic!("no provider program: {own:?}"));
    assert_eq!(provider["buildSystemID"], "gradle");
    assert_eq!(provider["entry"], "provider/gradle-tooling-provider.jar");
    assert_eq!(
        provider["arguments"],
        json!(["--stdio", "--cache", "${workspaceStateDir}/tooling"])
    );
    assert_eq!(provider["executesProjectCode"], true);
    assert!(own.contains(&json!({ "kind": "runtime", "tool": "java", "minimumVersion": "17" })));

    let shared = programs("build-provider-language-server.plugin.json");
    let build_system = shared
        .iter()
        .find(|program| program["kind"] == "buildSystem")
        .unwrap();
    assert_eq!(
        build_system["provider"],
        json!({ "languageServer": "elixir", "executesProjectCode": true, "mayUseNetwork": false })
    );
    assert!(
        !shared
            .iter()
            .any(|program| program["kind"].as_str().unwrap().ends_with("BuildProvider")),
        "a shared provider starts no process of its own: {shared:?}"
    );
}

/// Saved feature values must be checked against the model used for run entries.
#[test]
fn cargo_run_entries_drop_features_removed_from_the_model() {
    let workspace = TemporaryWorkspace::new("build-cargo-stale-features");
    workspace
        .write(
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[features]\ncli = []\n",
        )
        .write("src/main.rs", "fn main() {}\n");
    let manifest = fixture("build-static-file.plugin.json");
    let options = json!({ "features": ["cli", "removed"] });
    let detection = detect(
        &workspace,
        vec![manifest.clone()],
        json!({ "cargo": options }),
    );
    let detected = instance(&detection, "cargo:.");
    let decoded = call(
        "decodeModel",
        manifest,
        "cargo",
        json!({
            "workspaceRoot": workspace.root(), "root": ".", "options": options,
        }),
    );
    assert_eq!(decoded["status"], "ok", "{decoded}");
    for model in [&detected["model"], &decoded["model"]] {
        let entries = model["run"].as_array().unwrap();
        assert_eq!(entries.len(), 1, "{model}");
        assert_eq!(
            entries[0]["args"],
            json!(["run", "--bin", "app", "--features", "cli"])
        );
        assert_eq!(
            entries[0]["buildSystem"]["optionFingerprint"],
            detected["optionFingerprint"]
        );
    }
}

/// A changed default can select a different script without changing its argv template.
#[test]
fn build_option_defaults_require_install_review_again() {
    let mut manifest = fixture("build-command-output-file.plugin.json");
    manifest["buildSystems"][0]["options"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": "initScript", "displayName": "Init script", "kind": "text",
            "default": "safe.gradle", "arguments": ["--init-script", "${value}"],
        }));
    let first = install_review_command(json!({ "manifest": manifest })).unwrap();
    assert_eq!(first["status"], "ok", "{first}");
    let approved = first["review"]["programs"].clone();
    manifest["version"] = json!("1.0.1");
    let option = manifest["buildSystems"][0]["options"]
        .as_array()
        .unwrap()
        .len()
        - 1;
    manifest["buildSystems"][0]["options"][option]["displayName"] = json!("Renamed label");
    let renamed = install_review_command(json!({
        "manifest": manifest, "approvedPrograms": approved,
    }))
    .unwrap();
    assert_eq!(renamed["status"], "ok", "{renamed}");
    assert_eq!(renamed["review"]["newPrograms"], json!([]), "{renamed}");
    manifest["buildSystems"][0]["options"][option]["default"] = json!("replacement.gradle");
    let upgraded = install_review_command(json!({
        "manifest": manifest, "approvedPrograms": approved,
    }))
    .unwrap();
    assert_eq!(upgraded["status"], "ok", "{upgraded}");
    assert_eq!(
        upgraded["review"]["newPrograms"].as_array().unwrap().len(),
        1,
        "{upgraded}"
    );
}

/// Workspace reads may follow aliases inside the workspace, but cannot reveal external files.
#[cfg(unix)]
#[test]
fn static_models_and_sync_fingerprints_reject_escaping_symlinks() {
    use std::os::unix::fs::symlink;
    let workspace = TemporaryWorkspace::new("build-confined-files");
    let outside = TemporaryWorkspace::new("build-external-files");
    outside.write("Cargo.toml", "[package]\nname = \"private\"\n");
    symlink(outside.0.join("Cargo.toml"), workspace.0.join("Cargo.toml")).unwrap();
    let manifest = fixture("build-static-file.plugin.json");
    let decoded = call(
        "decodeModel",
        manifest.clone(),
        "cargo",
        json!({
            "workspaceRoot": workspace.root(), "root": ".",
        }),
    );
    assert_eq!(decoded["status"], "rejected", "{decoded}");
    let fingerprint = || {
        let outcome = call(
            "syncFingerprint",
            manifest.clone(),
            "cargo",
            json!({
                "workspaceRoot": workspace.root(), "root": ".", "projects": ["."],
            }),
        );
        assert_eq!(outcome["status"], "ok", "{outcome}");
        outcome["sync"]["fingerprint"].clone()
    };
    let first = fingerprint();
    assert!(first.is_string(), "{first}");
    outside.write(
        "Cargo.toml",
        "[package]\nname = \"another-private-project\"\n",
    );
    assert_eq!(
        fingerprint(),
        first,
        "external file contents must not affect workspace fingerprints"
    );
    workspace.write("data/Cargo.toml", "[package]\nname = \"local\"\n");
    fs::create_dir_all(workspace.0.join("alias")).unwrap();
    symlink(
        workspace.0.join("data/Cargo.toml"),
        workspace.0.join("alias/Cargo.toml"),
    )
    .unwrap();
    let local = call(
        "decodeModel",
        manifest,
        "cargo",
        json!({
            "workspaceRoot": workspace.root(), "root": "alias",
        }),
    );
    assert_eq!(local["status"], "ok", "{local}");
    assert_eq!(local["model"]["projects"][0]["name"], "local");
}

/// A selected report directory can itself be an alias outside the workspace.
#[cfg(unix)]
#[test]
fn junit_reports_do_not_follow_escaping_project_directories() {
    use std::os::unix::fs::symlink;
    let workspace = TemporaryWorkspace::new("build-confined-reports");
    let outside = TemporaryWorkspace::new("build-external-reports");
    outside.write(
        "app/build/test-results/test/TEST-private.xml",
        "<testsuite><testcase classname=\"Private\" name=\"secret\"/></testsuite>",
    );
    symlink(outside.0.join("app"), workspace.0.join("app")).unwrap();
    let outcome = call(
        "decodeTestResults",
        fixture("build-command-output-file.plugin.json"),
        "gradle",
        json!({
            "workspaceRoot": workspace.root(), "root": ".", "project": "app", "output": "",
        }),
    );
    assert_eq!(outcome["status"], "ok", "{outcome}");
    assert_eq!(outcome["results"]["tests"], json!([]), "{outcome}");
}

/// Diagnostics and test results carry paths the Build Output opens, so a link
/// that resolves outside the workspace must not survive decoding. A link that
/// stays inside keeps its workspace-relative form instead of its target.
#[cfg(unix)]
#[test]
fn reported_output_paths_reject_escaping_symlinks() {
    use std::os::unix::fs::symlink;
    let workspace = TemporaryWorkspace::new("build-confined-output-paths");
    let outside = TemporaryWorkspace::new("build-external-output-paths");
    outside.write("Secret.java", "package private1;");
    workspace
        .write("src/Inside.java", "package demo;")
        .write("app/build.gradle", "");
    symlink(&outside.0, workspace.0.join("linked")).unwrap();
    symlink(&outside.0, workspace.0.join("app/linked")).unwrap();
    symlink(workspace.0.join("src"), workspace.0.join("alias")).unwrap();
    symlink(workspace.0.join("src"), workspace.0.join("app/alias")).unwrap();

    let manifest = fixture("build-command-output-file.plugin.json");
    let diagnostics = |manifest: &Value, output: &str| {
        call(
            "decodeDiagnostics",
            manifest.clone(),
            "gradle",
            json!({
                "workspaceRoot": workspace.root(), "root": ".", "output": output,
            }),
        )
    };
    let escaping = diagnostics(&manifest, "linked/Secret.java:1: error: external");
    assert_eq!(escaping["status"], "ok", "{escaping}");
    assert_eq!(escaping["diagnostics"], json!([]), "{escaping}");
    let local = diagnostics(&manifest, "alias/Inside.java:1: warning: local");
    assert_eq!(
        local["diagnostics"][0]["path"], "alias/Inside.java",
        "{local}"
    );

    let mut canonical_manifest = manifest.clone();
    canonical_manifest["buildSystems"][0]["diagnostics"] = json!({
        "decoder": "litheDiagnostics",
    });
    let canonical = |path: &str| {
        let line = json!({
            "lithe": "diagnostic", "path": path, "line": 1, "message": "canonical",
        });
        diagnostics(&canonical_manifest, &line.to_string())
    };
    let escaping = canonical("linked/Secret.java");
    assert_eq!(escaping["status"], "ok", "{escaping}");
    assert_eq!(escaping["diagnostics"], json!([]), "{escaping}");
    let local = canonical("alias/Inside.java");
    assert_eq!(
        local["diagnostics"][0]["path"], "alias/Inside.java",
        "{local}"
    );

    workspace.write(
        "app/build/test-results/test/TEST-Report.xml",
        r#"<testsuite name="Report">
  <testcase classname="Report" name="external" file="linked/Secret.java"/>
  <testcase classname="Report" name="local" file="alias/Inside.java"/>
</testsuite>"#,
    );
    workspace.write(
        "app/build/test-results/test/report.json",
        r#"{"format": "litheTestResults", "version": 0, "tests": [
  {"suite": "Report", "case": "external", "status": "failed", "path": "linked/Secret.java", "line": 1},
  {"suite": "Report", "case": "local", "status": "failed", "path": "alias/Inside.java", "line": 1}
]}"#,
    );
    let test_results = |manifest: &Value| {
        call(
            "decodeTestResults",
            manifest.clone(),
            "gradle",
            json!({
                "workspaceRoot": workspace.root(), "root": ".", "project": "app", "output": "",
            }),
        )
    };
    let junit = test_results(&manifest);
    assert_eq!(junit["status"], "ok", "{junit}");
    let tests = junit["results"]["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 2, "{junit}");
    assert_eq!(tests[0]["case"], "external");
    assert!(tests[0].get("path").is_none(), "{junit}");
    assert_eq!(tests[1]["path"], "app/alias/Inside.java", "{junit}");

    let mut canonical_results = manifest.clone();
    canonical_results["buildSystems"][0]["test"]["results"] = json!({
        "decoder": "litheTestResults",
        "reports": ["build/test-results/test/*.json"],
    });
    let decoded = test_results(&canonical_results);
    assert_eq!(decoded["status"], "ok", "{decoded}");
    let tests = decoded["results"]["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 2, "{decoded}");
    assert_eq!(tests[0]["case"], "external");
    assert!(tests[0].get("path").is_none(), "{decoded}");
    assert_eq!(tests[1]["path"], "app/alias/Inside.java", "{decoded}");
}

/// A launch plan names one process, by language or by build system; naming
/// neither or both is a malformed payload rather than a rejected plugin.
#[test]
fn launch_plans_name_exactly_one_process() {
    let request = json!({
        "pluginDirectory": "/plugins/mix",
        "stateDirectory": "/state/mix",
        "workspaceStateDirectory": "/state/mix/workspace",
        "architecture": "arm64"
    });
    for selection in [
        json!({}),
        json!({ "languageID": "elixir", "buildSystemID": "mix" }),
    ] {
        let mut payload = json!({ "manifest": fixture("build-provider-language-server.plugin.json"), "request": request });
        payload
            .as_object_mut()
            .unwrap()
            .extend(selection.as_object().unwrap().clone());
        let error = language_server_launch_plan_command(payload).unwrap_err();
        assert!(
            matches!(error.code, ErrorCode::InvalidRequest),
            "{selection}: {error:?}"
        );
    }
}

/// Detection never starts a provider: the instance only says where its model
/// comes from, and the host asks the provider once the workspace allows it.
#[test]
fn provider_models_are_not_read_during_detection() {
    let workspace = TemporaryWorkspace::new("build-provider-detect");
    workspace.write("mix.exs", "").write("apps/web/mix.exs", "");
    let detection = detect(
        &workspace,
        vec![fixture("build-provider-language-server.plugin.json")],
        json!({}),
    );
    assert_eq!(instance_ids(&detection), ["mix:."]);
    let mix = instance(&detection, "mix:.");
    assert_eq!(mix["modelSource"], "provider");
    assert!(mix.get("model").is_none(), "{mix}");
}

/// Categories and option placements only tell the host where to show an
/// entry: a model task takes its own category when it is well formed and its
/// template's otherwise, and neither changes what runs.
#[test]
fn task_categories_and_option_placements_are_display_only() {
    let workspace = TemporaryWorkspace::new("build-task-category");
    let mut gradle = fixture("build-command-output-file.plugin.json");
    let build_system = &mut gradle["buildSystems"][0];
    build_system["icon"] = json!({ "path": "icons/gradle.svg" });
    build_system["tasks"][0]["category"] = json!(["Tasks", "other"]);
    let offline = build_system["options"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|option| option["id"] == "offline")
        .unwrap();
    offline["presentation"] = json!("toolbar");
    offline["icon"] = json!({ "path": "icons/offline.svg" });
    let validated = validate(gradle.clone());
    assert_eq!(validated["status"], "ok", "{validated}");
    let normalized = &validated["plugin"]["buildSystems"][0];
    assert_eq!(normalized["icon"]["path"], "icons/gradle.svg");
    let offline = normalized["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|option| option["id"] == "offline")
        .unwrap();
    assert_eq!(offline["presentation"], "toolbar");

    // A malformed category falls back to the template rather than dropping
    // the task.
    workspace.write("settings.gradle", "").write(
        "state/model.json",
        &json!({
            "format": "litheBuildModel",
            "version": 0,
            "projects": [{ "name": "root" }],
            "tasks": [
                { "name": "run", "template": "gradle-task", "category": ["Tasks", "application"], "properties": { "path": ":run" } },
                { "name": "jar", "template": "gradle-task", "properties": { "path": ":jar" } },
                { "name": "deep", "template": "gradle-task", "category": ["a", "b", "c", "d", "e"], "properties": { "path": ":deep" } },
                { "name": "blank", "template": "gradle-task", "category": ["Tasks", " "], "properties": { "path": ":blank" } }
            ]
        })
        .to_string(),
    );
    let model = call(
        "decodeModel",
        gradle.clone(),
        "gradle",
        json!({
            "workspaceRoot": workspace.root(),
            "root": ".",
            "outputFile": workspace.0.join("state/model.json").to_string_lossy(),
        }),
    );
    assert_eq!(model["status"], "ok", "{model}");
    let categories: Vec<(String, Value)> = model["model"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| {
            (
                task["name"].as_str().unwrap().to_string(),
                task["category"].clone(),
            )
        })
        .collect();
    assert_eq!(
        categories,
        [
            ("blank".to_string(), json!(["Tasks", "other"])),
            ("deep".to_string(), json!(["Tasks", "other"])),
            ("jar".to_string(), json!(["Tasks", "other"])),
            ("run".to_string(), json!(["Tasks", "application"])),
        ],
        "{model}"
    );
    let plan = call(
        "taskPlan",
        gradle,
        "gradle",
        json!({
            "workspaceRoot": workspace.root(),
            "root": ".",
            "task": "gradle-task",
            "project": { "path": ".", "name": "root" },
            "modelTask": { "name": "run", "properties": { "path": ":run" } },
        }),
    );
    assert_eq!(plan["status"], "ok", "{plan}");
    assert!(plan.to_string().contains("\":run\""), "{plan}");
}

/// A global executable selection is validated by the same settings rules as
/// launch settings. No filesystem access or per-tool branch belongs in Core.
#[test]
fn explicit_build_tool_path_requires_supported_global_file_setting() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-systems/build-tool-path.plugin.json"
    ))
    .unwrap();
    let validated = validate(manifest.clone());
    assert_eq!(validated["status"], "ok", "{validated}");
    let invoke = |settings: Value| {
        call(
            "invocationPlan",
            manifest.clone(),
            "fixture",
            json!({
                "root": ".", "platform": "macos", "settings": settings
            }),
        )
    };
    assert_eq!(
        invoke(json!({}))["invocation"]["executables"][0]["path"],
        Value::Null
    );
    assert_eq!(
        invoke(json!({"toolPath": ""}))["invocation"]["executables"][0]["path"],
        Value::Null
    );
    assert_eq!(
        invoke(json!({"toolPath": "/opt/custom tools/build-tool"}))["invocation"]["executables"][0]
            ["path"],
        "/opt/custom tools/build-tool"
    );
    for value in [
        json!("relative"),
        json!(42),
        json!(null),
        json!([]),
        json!(" /bad"),
        json!("/bad\npath"),
        json!("/".repeat(1025)),
    ] {
        assert_eq!(
            invoke(json!({"toolPath": value}))["status"],
            "rejected",
            "{value}"
        );
    }
    assert_eq!(
        invoke(json!({"toolPath": "C:\\Tools\\build.exe"}))["status"],
        "ok"
    );
    for (field, value) in [
        ("scope", json!("project")),
        ("type", json!("directory")),
        ("effect", json!("restart")),
    ] {
        let mut invalid = manifest.clone();
        invalid["settings"][0][field] = value;
        assert_eq!(validate(invalid)["status"], "rejected", "{field}");
    }
    let mut missing = manifest;
    missing["buildSystems"][0]["invocation"]["executables"][0]["settingID"] = json!("missing");
    assert_eq!(validate(missing)["status"], "rejected");
}

#[test]
fn executable_candidates_order_and_constraints_are_shared_and_deterministic() {
    let base: Value = serde_json::from_str(contract_file!(
        "fixtures/build-systems/build-tool-path.plugin.json"
    ))
    .unwrap();
    let invoke = |candidates: Value| {
        let mut manifest = base.clone();
        manifest["buildSystems"][0]["invocation"]["executables"] = candidates;
        call(
            "invocationPlan",
            manifest,
            "fixture",
            json!({"root":".","platform":"macos"}),
        )
    };
    let result = invoke(json!([
        {"id":"a","kind":"command","command":"a"},
        {"id":"b","kind":"command","command":"b","priority":10},
        {"kind":"command","command":"c","insertBefore":"b"},
        {"kind":"command","command":"d","insertAfter":"a"}
    ]));
    assert_eq!(result["status"], "ok", "{result}");
    let commands: Vec<_> = result["invocation"]["executables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["command"].as_str().unwrap())
        .collect();
    // Relative constraints are edges, not adjacency: ready-node ties retain
    // array order, so a precedes c; c unlocks the higher-priority b.
    assert_eq!(commands, ["a", "c", "b", "d"]);
    for candidates in [
        json!([{"id":"a","kind":"command","command":"a"},{"id":"a","kind":"command","command":"b"}]),
        json!([{"kind":"command","command":"a","insertBefore":"missing"}]),
        json!([{"id":"a","kind":"command","command":"a","insertBefore":"a"}]),
        json!([{"id":"a","kind":"command","command":"a","insertBefore":"b"},{"id":"b","kind":"command","command":"b","insertBefore":"a"}]),
        json!([{"id":"a","kind":"command","command":"a","priority":2,"insertAfter":"a"}]),
        json!([{"id":"a","kind":"command","command":"a","insertBefore":"a","insertAfter":"a"}]),
    ] {
        assert_eq!(
            invoke(candidates.clone())["status"],
            "rejected",
            "{candidates}"
        );
    }
    let result = invoke(json!([
        {"kind":"command","command":"a","priority":1},
        {"kind":"command","command":"b","priority":9},
        {"kind":"command","command":"c","priority":9}
    ]));
    assert_eq!(result["invocation"]["executables"][0]["command"], "b");
    assert_eq!(result["invocation"]["executables"][1]["command"], "c");
}

#[test]
fn invalid_tool_path_values_reject_plans_while_the_settings_display_stays_tolerant() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-systems/build-tool-path.plugin.json"
    ))
    .unwrap();
    let result = call(
        "invocationPlan",
        manifest.clone(),
        "fixture",
        json!({"root":".","platform":"macos","settings":{"toolPath":false}}),
    );
    assert_eq!(result["status"], "rejected", "{result}");
    let displayed = lithe_plugin_manifest::resolve_settings_command(
        json!({"manifest":manifest,"settings":{"toolPath":false}}),
    )
    .unwrap();
    assert_eq!(displayed["status"], "ok", "{displayed}");
    assert_eq!(displayed["settings"][0]["value"], "", "{displayed}");
}

#[test]
fn custom_runtimes_share_the_candidate_plan() {
    let mut manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-systems/build-tool-path.plugin.json"
    ))
    .unwrap();
    manifest["buildSystems"][0]["invocation"]["runtimeDependencies"] = json!([{
        "id":"custom", "executables":[
            {"id":"selected","kind":"setting","settingID":"toolPath"},
            {"kind":"command","command":"custom"}
        ]
    }]);
    let result = call(
        "invocationPlan",
        manifest.clone(),
        "fixture",
        json!({"root":".","platform":"macos","settings":{"toolPath":"/custom runtime/tool"}}),
    );
    assert_eq!(result["status"], "ok", "{result}");
    assert_eq!(
        result["invocation"]["runtimeDependencies"][0]["executables"][0]["path"],
        "/custom runtime/tool"
    );
    // Anchors never escape into a different candidate collection.
    manifest["buildSystems"][0]["invocation"]["executables"][1]["insertBefore"] =
        json!("runtime-only");
    manifest["buildSystems"][0]["invocation"]["runtimeDependencies"][0]["executables"][0]["id"] =
        json!("runtime-only");
    assert_eq!(validate(manifest)["status"], "rejected");
}

/// A provider-only task is admitted only by a host that offers the provider
/// capability and never becomes argv. Selection boundaries and effectful
/// admission remain shared.
#[test]
fn provider_execution_tasks_are_typed_and_need_a_provider_host() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-execution.plugin.json"
    ))
    .unwrap();
    let validated = validate(manifest.clone());
    assert_eq!(validated["status"], "ok", "{validated}");
    let mut command = manifest.clone();
    command["buildSystems"][0]["tasks"][0]["arguments"] = json!(["build"]);
    assert_eq!(validate(command)["status"], "rejected");
    // A host without the provider capability must refuse admission, not try a
    // command fallback.
    let refused = validate_command(json!({
        "manifest": manifest, "hostCapabilities": {"buildSystems":[0], "settings":[0]}
    }))
    .unwrap();
    assert_eq!(refused["status"], "rejected");
    assert_eq!(refused["error"]["field"], "requires.buildProviders");

    let mut run = manifest.clone();
    run["buildSystems"][0]["tasks"][0]["fromModel"] = json!(true);
    run["buildSystems"][0]["tasks"][0]
        .as_object_mut()
        .unwrap()
        .remove("scopes");
    run["buildSystems"][0]["run"] = json!([{"id":"run", "fromTasks":{"templates":["build"]}}]);
    assert_eq!(validate(run)["status"], "rejected");
    let escape = build_task_plan_command::<Manifest>(super::support::trusted_payload(json!({
        "manifest":manifest, "buildSystemID":"gradle",
        "request":{"root":"app","task":"build","project":{"name":"escape","path":"../escape"}}
    })))
    .unwrap();
    assert_eq!(escape["status"], "rejected");
    let oversized = build_task_plan_command::<Manifest>(super::support::trusted_payload(json!({
        "manifest":manifest, "buildSystemID":"gradle",
        "request":{"root":".","task":"custom","userArguments":vec!["arg";65]}
    })))
    .unwrap();
    assert_eq!(oversized["status"], "rejected");
    let result = build_task_plan_command::<Manifest>(super::support::trusted_payload(json!({
        "manifest": manifest, "buildSystemID":"gradle", "request": {"root":".", "task":"build",
        "project": {"name":"app","path":"app"}, "options":{"offline":true}}
    })))
    .unwrap();
    assert_eq!(result["status"], "ok", "{result}");
    assert!(result["plan"].get("arguments").is_none(), "{result}");
    assert_eq!(result["plan"]["provider"]["method"], "lithe/build/execute");
    assert_eq!(
        result["plan"]["provider"]["params"]["project"]["path"],
        "app"
    );
    assert_eq!(
        result["plan"]["provider"]["params"]["options"]["offline"],
        true
    );
}

// A provider that only reads the project may answer in an untrusted workspace
// when it declares it runs no project code, but an execution runs the project
// whatever the provider declares; a provider that runs project code needs trust
// even to read the model.
#[test]
fn provider_requests_that_run_project_code_need_a_trusted_workspace() {
    let mut manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-execution.plugin.json"
    ))
    .unwrap();
    let request = |manifest: &Value, command: Command, request: Value| {
        command(json!({"manifest": manifest, "buildSystemID": "gradle", "request": request}))
            .unwrap()
    };
    let untrusted = json!({"root": ".", "projectCodeAllowed": false});
    let task = json!({"root": ".", "task": "build", "project": {"name": "app", "path": "app"}});

    let model = request(&manifest, operation("modelPlan"), untrusted.clone());
    assert_eq!(
        model["error"]["code"], "plugin.build.untrustedWorkspace",
        "{model}"
    );
    let dependencies = request(&manifest, operation("dependencyPlan"), untrusted.clone());
    assert_eq!(
        dependencies["error"]["code"], "plugin.build.untrustedWorkspace",
        "{dependencies}"
    );

    manifest["buildSystems"][0]["provider"]["executesProjectCode"] = json!(false);
    let model = request(&manifest, operation("modelPlan"), untrusted);
    assert_eq!(model["status"], "ok", "{model}");
    assert_eq!(model["plan"]["executesProjectCode"], false, "{model}");
    let execution = request(&manifest, operation("taskPlan"), task.clone());
    assert_eq!(
        execution["error"]["code"], "plugin.build.untrustedWorkspace",
        "{execution}"
    );
    let mut trusted = task;
    trusted["projectCodeAllowed"] = json!(true);
    let execution = request(&manifest, operation("taskPlan"), trusted);
    assert_eq!(
        execution["plan"]["provider"]["method"], "lithe/build/execute",
        "{execution}"
    );
}

#[test]
fn preparation_tasks_are_declared_and_unambiguous() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-preparation.plugin.json"
    ))
    .unwrap();
    let validated = validate(manifest.clone());
    assert_eq!(validated["status"], "ok", "{validated}");
    assert_eq!(
        validated["plugin"]["buildSystems"][0]["tasks"][0]["preparation"],
        json!({"purpose":"run","sourceRoles":["generatedSource","source"]})
    );
    let review = install_review_command(json!({"manifest":manifest})).unwrap();
    let mut changed = manifest.clone();
    changed["buildSystems"][0]["tasks"][0]["preparation"]["purpose"] = json!("package");
    let updated = install_review_command(
        json!({"manifest":changed,"approvedPrograms":review["review"]["programs"]}),
    )
    .unwrap();
    assert_eq!(
        updated["review"]["newPrograms"].as_array().unwrap().len(),
        1,
        "Automatic invocation bindings are behavioral, not display-only metadata"
    );
    let provider_only_host = validate_command(json!({"manifest":manifest,
        "hostCapabilities":{"buildProviders":[0],"settings":[0]}}))
    .unwrap();
    assert_eq!(provider_only_host["status"], "rejected");
    assert_eq!(
        provider_only_host["error"]["field"],
        "requires.buildSystems"
    );

    for binding in [
        json!({"purpose":"run","sourceRoles":[]}),
        json!({"purpose":"run","sourceRoles":["testSource"]}),
        json!({"purpose":"run","sourceRoles":["source","source"]}),
        json!({"purpose":"run","sourceRoles":["excluded"]}),
        json!({"purpose":"run","sourceRoles":["java"]}),
        json!({"purpose":"","sourceRoles":["source"]}),
    ] {
        let mut invalid = manifest.clone();
        invalid["buildSystems"][0]["tasks"][0]["preparation"] = binding;
        assert_eq!(validate(invalid)["status"], "rejected");
    }
    for (field, value) in [
        ("scopes", json!(["workspace"])),
        ("requiresUserArguments", json!(true)),
        ("execution", json!("service")),
        ("fromModel", json!(true)),
    ] {
        let mut invalid = manifest.clone();
        invalid["buildSystems"][0]["tasks"][0][field] = value;
        assert_eq!(validate(invalid)["status"], "rejected");
    }
    // Task IDs remain provider-owned, and no new protocol method is involved.
    let plan = call(
        "taskPlan",
        manifest,
        "gradle",
        json!({
        "root":".", "task":"prepare-specs", "project":{"name":"app","path":"app"}}),
    );
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(plan["plan"]["provider"]["params"]["task"], "prepare-specs");
    assert_eq!(plan["plan"]["provider"]["method"], "lithe/build/execute");
}

/// Test selection remains typed and report paths reuse the existing decoder;
/// no test selector is interpolated into a host command.
#[test]
fn provider_tests_preserve_filters_and_report_ownership() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-tests.plugin.json"
    ))
    .unwrap();
    let fixture: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-test-protocol.json"
    ))
    .unwrap();
    assert_eq!(validate(manifest.clone())["status"], "ok");
    let plan = build_test_plan_command::<Manifest>(super::support::trusted_payload(
        json!({"manifest": manifest, "buildSystemID":"gradle", "request":fixture["request"]}),
    ))
    .unwrap();
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(plan["plan"]["provider"], fixture["provider"]);
    assert_eq!(plan["plan"]["results"], fixture["results"]);
    assert!(plan["plan"].get("arguments").is_none());
    let review = install_review_command(json!({"manifest":manifest})).unwrap();
    let program = review["review"]["programs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|program| program["kind"] == "buildSystem")
        .unwrap();
    assert_eq!(
        program["test"],
        json!({"source":"provider","arguments":[],"discovery":true})
    );

    // A case-only filter is a typed value, not a CLI expression needing a suite.
    let case_only = build_test_plan_command::<Manifest>(super::support::trusted_payload(
        json!({"manifest":manifest,"buildSystemID":"gradle",
        "request":{"root":".","case":"exact"}}),
    ))
    .unwrap();
    assert_eq!(case_only["status"], "ok", "{case_only}");
    for request in [
        json!({"root":"app","project":{"name":"escape","path":"../escape"}}),
        json!({"root":".","target":{"name":"orphan","path":"app"}}),
        json!({"root":".","suite":"bad\u{0}filter"}),
        json!({"root":".","userArguments":vec!["arg";65]}),
    ] {
        let rejected = build_test_plan_command::<Manifest>(super::support::trusted_payload(
            json!({"manifest":manifest,"buildSystemID":"gradle","request":request}),
        ))
        .unwrap();
        assert_eq!(rejected["status"], "rejected", "{rejected}");
    }
    let mut unsupported = manifest.clone();
    unsupported["buildSystems"][0]["test"]["filters"] = json!([]);
    assert_eq!(
        build_test_plan_command::<Manifest>(super::support::trusted_payload(
            json!({"manifest":unsupported,"buildSystemID":"gradle",
        "request":fixture["request"]})
        ))
        .unwrap()["status"],
        "rejected"
    );
}

/// Hosts without the provider capability, and manifests without an owned
/// process, must reject provider tests rather than silently run every test or
/// fall back to host-owned business logic.
#[test]
fn provider_tests_require_a_provider_host_and_an_owned_process() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-tests.plugin.json"
    ))
    .unwrap();
    let refused = validate_command(json!({"manifest":manifest,"hostCapabilities":{
        "buildSystems":[0],"settings":[0]}}))
    .unwrap();
    assert_eq!(refused["error"]["field"], "requires.buildProviders");
    for (field, value) in [("arguments", json!(["test"])), ("source", json!("command"))] {
        let mut invalid = manifest.clone();
        invalid["buildSystems"][0]["test"][field] = value;
        assert_eq!(validate(invalid)["status"], "rejected");
    }
    // A provider used only for tests is valid; removing it must be rejected.
    let mut only_tests = manifest.clone();
    for field in ["model", "dependencies", "tasks"] {
        only_tests["buildSystems"][0]
            .as_object_mut()
            .unwrap()
            .remove(field);
    }
    assert_eq!(validate(only_tests.clone())["status"], "ok");
    only_tests["buildSystems"][0]
        .as_object_mut()
        .unwrap()
        .remove("provider");
    assert_eq!(validate(only_tests)["status"], "rejected");
    let mut shared = manifest;
    shared["buildSystems"][0]["provider"] =
        json!({"languageServer":"java", "executesProjectCode":true,"mayUseNetwork":false});
    assert_eq!(validate(shared)["status"], "rejected");
}

/// Discovery produces only exactly runnable selectors, preserving module
/// identity and rejecting malformed lists instead of silently hiding tests.
#[test]
fn provider_test_discovery_is_bounded_deterministic_and_runnable() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-tests.plugin.json"
    ))
    .unwrap();
    let fixture: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-test-discovery.json"
    ))
    .unwrap();
    let plan = build_test_discovery_plan_command::<Manifest>(super::support::trusted_payload(
        json!({"manifest":manifest,"buildSystemID":"gradle",
        "request":{"root":".","refresh":true}}),
    ))
    .unwrap();
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(
        plan["plan"]["provider"]["method"],
        "lithe/build/discoverTests"
    );
    assert_eq!(plan["plan"]["provider"]["params"]["refresh"], true);
    let decode = |result: Value| {
        build_decode_test_discovery_command::<Manifest>(json!({"manifest":manifest,
        "buildSystemID":"gradle","request":{"root":".","result":result}}))
        .unwrap()
    };
    let original = decode(fixture["result"].clone());
    assert_eq!(original["status"], "ok", "{original}");
    let tests = original["discovery"]["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 2);
    assert_ne!(tests[0]["id"], tests[1]["id"]);
    let mut reordered = fixture["result"].clone();
    reordered["tests"].as_array_mut().unwrap().reverse();
    reordered["tests"]
        .as_array_mut()
        .unwrap()
        .push(fixture["result"]["tests"][0].clone());
    assert_eq!(decode(reordered), original);
    for test in tests {
        let mut request = test.clone();
        request.as_object_mut().unwrap().remove("id");
        request["root"] = json!(".");
        let runnable = build_test_plan_command::<Manifest>(super::support::trusted_payload(
            json!({"manifest":manifest,"buildSystemID":"gradle","request":request}),
        ))
        .unwrap();
        assert_eq!(runnable["status"], "ok", "{runnable}");
    }
    for invalid in [
        json!({"format":"litheTestDiscovery","version":1,"tests":[]}),
        json!({"format":"litheTestDiscovery","version":0,"tests":vec![json!({});10001]}),
        json!({"format":"litheTestDiscovery","version":0,"tests":[{"suite":"a"}]}),
        json!({"format":"litheTestDiscovery","version":0,"tests":[{"suite":"a","case":"b","project":{"name":"escape","path":"../escape"}}]}),
        json!({"format":"litheTestDiscovery","version":0,"tests":[{"suite":"a","case":"bad\u{0}"}]}),
    ] {
        let rejected = decode(invalid);
        assert_eq!(
            rejected["error"]["code"], "plugin.build.invalidOutput",
            "{rejected}"
        );
    }
    let mut missing_filter = manifest;
    missing_filter["buildSystems"][0]["test"]["filters"] = json!(["suite"]);
    assert_eq!(validate(missing_filter)["status"], "rejected");
}

const COMMAND_TEST_DISCOVERY_MANIFEST: &str =
    contract_file!("fixtures/build-systems/build-command-test-discovery.plugin.json");
const COMMAND_TEST_DISCOVERY_OUTPUT: &str =
    contract_file!("fixtures/build-systems/build-command-test-discovery.json");

#[test]
fn command_test_discovery_requires_host_support_and_reviews_the_command() {
    let manifest: Value = serde_json::from_str(COMMAND_TEST_DISCOVERY_MANIFEST).unwrap();
    for (versions, status) in [(json!([0]), "rejected"), (json!([0, 1]), "ok")] {
        let validated = validate_command(json!({
            "manifest": manifest, "hostCapabilities": {"buildSystems": versions},
        }))
        .unwrap();
        assert_eq!(validated["status"], status, "{validated}");
    }

    let review = install_review_command(json!({"manifest":manifest})).unwrap();
    let program = &review["review"]["programs"][0];
    assert_eq!(program["kind"], "buildSystem");
    assert_eq!(
        program["test"]["discoveryCommand"],
        manifest["buildSystems"][0]["test"]["discoveryCommand"],
    );

    let mut old = manifest.clone();
    old["requires"]["buildSystems"] = json!(0);
    let refused = validate(old);
    assert_eq!(refused["error"]["field"], "requires.buildSystems");

    for (field, value) in [
        ("/test/discovery", json!(true)),
        ("/test/filters", json!(["suite"])),
        ("/test/discoveryCommand/arguments", json!(["discover"])),
        (
            "/test/discoveryCommand/arguments",
            json!(["${test.suite}", "${outputFile}"]),
        ),
        (
            "/test/discoveryCommand/arguments",
            json!(["${optionArguments}", "${outputFile}"]),
        ),
    ] {
        let mut broken = manifest["buildSystems"][0].clone();
        if field == "/test/discovery" {
            broken["test"]["discovery"] = value;
        } else {
            *broken.pointer_mut(field).unwrap() = value;
        }
        let mut invalid = manifest.clone();
        invalid["buildSystems"][0] = broken;
        let rejected = validate(invalid);
        assert_eq!(rejected["status"], "rejected", "{field}: {rejected}");
    }
}

#[test]
fn command_test_discovery_plans_a_file_and_round_trips_exact_selectors() {
    let manifest: Value = serde_json::from_str(COMMAND_TEST_DISCOVERY_MANIFEST).unwrap();
    let workspace = TemporaryWorkspace::new("command-test-discovery");
    let output_file = workspace.0.join("output with spaces.json");
    let request = json!({
        "root": ".",
        "options": {"offline": true},
        "pluginDirectory": workspace.root(),
        "workspaceStateDirectory": workspace.root(),
        "outputFile": output_file,
    });
    let payload =
        |request: &Value| json!({"manifest":manifest, "buildSystemID":"sample", "request":request});

    let plan = build_test_discovery_plan_command::<Manifest>(super::support::trusted_payload(
        payload(&request),
    ))
    .unwrap();
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(plan["plan"]["output"], "outputFile");
    assert_eq!(plan["plan"]["decoder"], "litheTestDiscovery");
    assert_eq!(plan["plan"]["workingDirectory"], ".");
    assert_eq!(plan["plan"]["executesProjectCode"], true);
    assert_eq!(plan["plan"]["mayUseNetwork"], false);
    assert!(plan["plan"].get("provider").is_none());
    assert_eq!(
        plan["plan"]["arguments"],
        json!([
            "--plain",
            "--offline",
            "discover",
            format!("{}/discover.v1", workspace.root()),
            format!("--state={}", workspace.root()),
            output_file,
        ]),
    );
    for (field, value) in [
        ("outputFile", json!(null)),
        ("outputFile", json!("relative-output.json")),
        ("project", json!({"name":"app","path":"app"})),
    ] {
        let mut unsafe_request = request.clone();
        unsafe_request[field] = value;
        let rejected = build_test_discovery_plan_command::<Manifest>(
            super::support::trusted_payload(payload(&unsafe_request)),
        )
        .unwrap();
        assert_eq!(rejected["error"]["code"], "plugin.build.invalidSelection");
    }

    fs::write(&output_file, COMMAND_TEST_DISCOVERY_OUTPUT).unwrap();
    let discovered = build_decode_test_discovery_command::<Manifest>(payload(&request)).unwrap();
    assert_eq!(discovered["status"], "ok", "{discovered}");
    let tests = discovered["discovery"]["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 2);
    assert_ne!(tests[0]["id"], tests[1]["id"]);
    let app = tests
        .iter()
        .find(|item| item["project"]["path"] == "app")
        .unwrap();
    assert_eq!(app["target"]["path"], "app");
    for test in tests {
        let mut run = test.clone();
        run["root"] = json!(".");
        let plan =
            build_test_plan_command::<Manifest>(super::support::trusted_payload(payload(&run)))
                .unwrap();
        assert_eq!(plan["status"], "ok", "{plan}");
        let argv = plan["plan"]["arguments"].as_array().unwrap();
        assert!(argv.contains(&json!("--suite=ExampleSuite")), "{argv:?}");
        assert!(
            argv.contains(&json!("--case=checks spaces # [exact]")),
            "{argv:?}"
        );
    }

    let mut reordered: Value = serde_json::from_str(COMMAND_TEST_DISCOVERY_OUTPUT).unwrap();
    let tests = reordered["tests"].as_array_mut().unwrap();
    tests.reverse();
    tests.push(tests[0].clone());
    fs::write(&output_file, reordered.to_string()).unwrap();
    assert_eq!(
        build_decode_test_discovery_command::<Manifest>(payload(&request)).unwrap(),
        discovered,
    );

    let tree =
        crate::build::build_model_tree_command::<Manifest>(payload(&json!({"model":{}}))).unwrap();
    assert_eq!(tree["status"], "ok", "{tree}");
    let nodes = tree["tree"]["nodes"].as_array().unwrap();
    assert!(nodes.iter().any(|node| node["kind"] == "tests"), "{tree}");
}

#[test]
fn command_test_discovery_refuses_malformed_files_and_unrunnable_selectors() {
    let mut manifest: Value = serde_json::from_str(COMMAND_TEST_DISCOVERY_MANIFEST).unwrap();
    let workspace = TemporaryWorkspace::new("command-test-discovery-invalid");
    let output_file = workspace.0.join("output.json");
    let decode = |manifest: &Value| {
        build_decode_test_discovery_command::<Manifest>(json!({
            "manifest": manifest, "buildSystemID": "sample",
            "request": {"root": ".", "outputFile": output_file},
        }))
        .unwrap()
    };
    let cases = [
        b"\xff".as_slice(),
        br#"{"format":"litheTestDiscovery","version":0,"tests":[{"suite":"ok","case":"ok","project":{"name":"escape","path":"../escape"}}]}"#.as_slice(),
        br#"{"format":"litheTestDiscovery","version":1,"tests":[]}"#.as_slice(),
    ];
    let missing = decode(&manifest);
    assert_eq!(missing["error"]["code"], "plugin.build.invalidOutput");
    for bytes in cases {
        fs::write(&output_file, bytes).unwrap();
        let rejected = decode(&manifest);
        assert_eq!(
            rejected["error"]["code"], "plugin.build.invalidOutput",
            "{rejected}"
        );
    }

    // The declaration may permit suite reruns while lacking an exact case
    // command. A discovery result must not silently widen to the suite.
    manifest["buildSystems"][0]["test"]["arguments"]
        .as_array_mut()
        .unwrap()
        .pop();
    fs::write(&output_file, COMMAND_TEST_DISCOVERY_OUTPUT).unwrap();
    let rejected = decode(&manifest);
    assert_eq!(
        rejected["error"]["code"], "plugin.build.invalidOutput",
        "{rejected}"
    );
}

fn entrypoint_selection_fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../fixtures/build/run-entrypoint-selection-v1.json"
    ))
    .unwrap()
}

/// Input positions are stable even for duplicate, normalized and one-letter roots.
#[test]
fn run_entrypoint_candidates_follow_enclosing_roots_and_debug_capability() {
    let fixture = entrypoint_selection_fixture();
    let candidates = |file: &Value, instances: &Value, debug: bool| {
        build_run_entrypoint_candidates_command(json!({
            "file": file, "instances": instances, "debug": debug
        }))
        .unwrap()
    };
    for (action, debug) in [("run", false), ("debug", true)] {
        let result = candidates(&fixture["file"], &fixture["instances"], debug);
        assert_eq!(
            result["candidates"], fixture["candidates"][action],
            "{result}"
        );
    }
    for file in ["../Main.java", "/absolute", "a\\lib"] {
        assert_eq!(
            candidates(&json!(file), &fixture["instances"], false)["error"]["code"],
            "plugin.build.invalidSelection"
        );
    }
    let many = json!(vec![fixture["instances"][0].clone(); 4097]);
    assert_eq!(
        candidates(&fixture["file"], &many, false)["status"],
        "rejected"
    );
}

/// Matching never accepts a provider's index or hides a malformed trailing row.
#[test]
fn run_entrypoint_selection_matches_model_projects_after_full_validation() {
    let mut manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-entrypoints.plugin.json"
    ))
    .unwrap();
    manifest["requires"]["buildSystems"] = json!(2);
    let mut attach = manifest["buildSystems"][0]["run"][1].clone();
    attach["id"] = json!("debuggable");
    attach["debug"] = json!({"configurationType":"java"});
    manifest["buildSystems"][0]["run"]
        .as_array_mut()
        .unwrap()
        .push(attach);

    let fixture = entrypoint_selection_fixture();
    let decode = |result: &Value, paths: &Value, debug: bool| {
        build_decode_run_entrypoints_command::<Manifest>(json!({
            "manifest":manifest, "buildSystemID":"gradle",
            "request":{"root":fixture["root"],"result":result,
                "selection":{"projectPaths":paths,"debug":debug}}
        }))
        .unwrap()
    };
    for (action, debug) in [("run", false), ("debug", true)] {
        let decoded = decode(&fixture["result"], &fixture["projectPaths"], debug);
        let entries = &decoded["entrypoints"]["entrypoints"];
        assert_eq!(entries.as_array().map(Vec::len), Some(1), "{decoded}");
        assert_eq!(entries[0]["entrypoint"], fixture["selected"][action]);
        assert_eq!(
            entries[0]["projectIndex"],
            fixture["selected"]["projectIndex"]
        );
    }
    let none = decode(&fixture["result"], &json!([]), false);
    assert_eq!(none["entrypoints"]["entrypoints"], json!([]));
    for paths in [json!(["../lib"]), json!(vec!["a"; 2001])] {
        assert_eq!(
            decode(&fixture["result"], &paths, false)["error"]["code"],
            "plugin.build.invalidSelection"
        );
    }
    let mut invalid = fixture["result"].clone();
    invalid["entrypoints"][3]["project"]["path"] = json!("outside");
    assert_eq!(
        decode(&invalid, &fixture["projectPaths"], false)["error"]["code"],
        "plugin.build.invalidOutput"
    );
}

/// buildProviders 1: a provider names the entrypoints of a file, each of which an
/// entrypoint run starts in its project without a target. Malformed answers are
/// refused whole, and a manifest needs buildProviders 1 to declare such a run.
#[test]
fn provider_run_entrypoints_are_found_by_file_and_start_without_a_target() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-entrypoints.plugin.json"
    ))
    .unwrap();
    let fixture: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-run-entrypoints.json"
    ))
    .unwrap();
    assert_eq!(validate(manifest.clone())["status"], "ok");
    let mut old = manifest.clone();
    old["requires"]["buildProviders"] = json!(0);
    let refused = validate(old);
    assert_eq!(
        refused["error"]["field"], "requires.buildProviders",
        "{refused}"
    );
    for (field, value) in [
        ("fromTargets", json!({"tags":["application"]})),
        ("execution", json!("service")),
        ("source", json!("command")),
    ] {
        let mut invalid = manifest.clone();
        invalid["buildSystems"][0]["run"][1][field] = value;
        assert_eq!(validate(invalid)["status"], "rejected", "{field}");
    }

    let plan = |request: Value| {
        build_run_entrypoints_plan_command::<Manifest>(super::support::trusted_payload(
            json!({"manifest":manifest,"buildSystemID":"gradle","request":request}),
        ))
        .unwrap()
    };
    let planned = plan(fixture["plan"].clone());
    assert_eq!(planned["status"], "ok", "{planned}");
    let provider = &planned["plan"]["provider"];
    assert_eq!(provider["method"], "lithe/build/runEntrypoints");
    assert_eq!(provider["params"]["file"], fixture["plan"]["file"]);
    assert_eq!(planned["plan"]["decoder"], "litheRunEntrypoints");
    for file in ["../outside/Tool.java", "/abs/Tool.java", "."] {
        let mut request = fixture["plan"].clone();
        request["file"] = json!(file);
        assert_eq!(plan(request)["status"], "rejected", "{file}");
    }
    let mut by_project = fixture["plan"].clone();
    by_project["project"] = json!({"name":"app","path":"app"});
    assert_eq!(plan(by_project)["status"], "rejected");

    let decode = |result: Value| {
        build_decode_run_entrypoints_command::<Manifest>(json!({"manifest":manifest,
            "buildSystemID":"gradle","request":{"root":".","result":result}}))
        .unwrap()
    };
    let decoded = decode(fixture["result"].clone());
    assert_eq!(decoded["status"], "ok", "{decoded}");
    assert_eq!(
        decoded["entrypoints"]["entrypoints"],
        fixture["entrypoints"]
    );
    let mut repeated = fixture["result"].clone();
    repeated["entrypoints"]
        .as_array_mut()
        .unwrap()
        .push(fixture["result"]["entrypoints"][0].clone());
    assert_eq!(decode(repeated), decoded);
    let entry = |run: &str, name: &str, entrypoint: &str, path: &str| {
        json!({"format":"litheRunEntrypoints","version":0,"entrypoints":[
            {"run":run,"name":name,"entrypoint":entrypoint,"project":{"name":"app","path":path}}]})
    };
    for invalid in [
        json!({"format":"litheRunEntrypoints","version":1,"entrypoints":[]}),
        json!({"format":"litheRunEntrypoints","version":0,"entrypoints":vec![fixture["entrypoints"][0].clone();65]}),
        entry("application", "Tool", "example.Tool", "app"),
        entry("main", " ", "example.Tool", "app"),
        entry("main", "Tool", "", "app"),
        entry("main", "Tool", "bad\u{0}", "app"),
        entry("main", "Tool", "example.Tool", "../escape"),
    ] {
        let rejected = decode(invalid);
        assert_eq!(
            rejected["error"]["code"], "plugin.build.invalidOutput",
            "{rejected}"
        );
    }

    let prepare = |request: Value| {
        build_prepare_run_plan_command::<Manifest>(super::support::trusted_payload(
            json!({"manifest":manifest,"buildSystemID":"gradle","request":request}),
        ))
        .unwrap()
    };
    let prepared = prepare(fixture["prepareRun"].clone());
    assert_eq!(prepared["status"], "ok", "{prepared}");
    let params = &prepared["plan"]["provider"]["params"];
    assert_eq!(params["run"], "main");
    assert!(params.get("target").is_none(), "{params}");
    assert_eq!(params["launchOptions"]["entrypoint"], "example.Tool");
    let mut without_entrypoint = fixture["prepareRun"].clone();
    without_entrypoint["launchOptions"]
        .as_object_mut()
        .unwrap()
        .remove("entrypoint");
    assert_eq!(prepare(without_entrypoint)["status"], "rejected");
    let mut with_target = fixture["prepareRun"].clone();
    with_target["target"] = json!({"name":"Main","path":"app","tags":["application"]});
    assert_eq!(prepare(with_target)["status"], "rejected");
    let mut target_run = fixture["prepareRun"].clone();
    target_run["run"] = json!("application");
    target_run.as_object_mut().unwrap().remove("launchOptions");
    assert_eq!(prepare(target_run)["status"], "rejected");
}

/// Preparation is a typed provider request, never an empty argv configuration.
#[test]
fn provider_run_preparation_selects_targets_and_validates_launch_data() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-preparation.plugin.json"
    ))
    .unwrap();
    let fixture: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-run-preparation.json"
    ))
    .unwrap();
    assert_eq!(validate(manifest.clone())["status"], "ok");
    let plan = |request: Value| {
        build_prepare_run_plan_command::<Manifest>(super::support::trusted_payload(
            json!({"manifest":manifest,"buildSystemID":"gradle","request":request}),
        ))
        .unwrap()
    };
    let prepared = plan(fixture["request"].clone());
    assert_eq!(prepared["status"], "ok", "{prepared}");
    assert_eq!(
        prepared["plan"]["provider"]["method"],
        "lithe/build/prepareRun"
    );
    assert_eq!(
        prepared["plan"]["provider"]["params"]["userArguments"],
        json!(["a b"])
    );
    assert_eq!(
        prepared["plan"]["provider"]["params"]["target"]["tags"],
        json!(["application"])
    );
    assert!(prepared["plan"].get("arguments").is_none());
    let mut request = fixture["request"].clone();
    request["options"] = json!({"offline": true});
    request["optionOverrides"] = json!({"offline": false});
    let override_plan = plan(request);
    assert_eq!(
        override_plan["plan"]["provider"]["params"]["options"]["offline"],
        Value::Null,
        "{override_plan}"
    );

    for (field, value) in [
        (
            "target",
            json!({"name":"Other","path":"app","tags":["test"]}),
        ),
        ("project", json!({"name":"escape","path":"../escape"})),
        ("userArguments", json!(["bad\u{0}"])),
        ("outputFile", json!("out.json")),
    ] {
        let mut invalid = fixture["request"].clone();
        invalid[field] = value;
        assert_eq!(plan(invalid)["status"], "rejected");
    }
    for (field, value) in [
        ("fromTasks", json!({"templates":["run"]})),
        ("arguments", json!(["Main"])),
        ("extension", json!({"main":"Main"})),
    ] {
        let mut invalid = manifest.clone();
        invalid["buildSystems"][0]["run"][0][field] = value;
        assert_eq!(validate(invalid)["status"], "rejected");
    }
    let mut service = manifest.clone();
    service["buildSystems"][0]["run"][0]["execution"] = json!("service");
    assert_eq!(validate(service)["status"], "ok");
    let workspace = TemporaryWorkspace::new("provider-run-launch");
    workspace.write("app/Main.java", "class Main {}");
    let decode = |result: Value| {
        build_decode_run_preparation_command::<Manifest>(
            json!({"manifest":manifest,"buildSystemID":"gradle",
        "request":{"workspaceRoot":workspace.root(),"root":"app","result":result}}),
        )
        .unwrap()
    };
    let valid = decode(fixture["result"].clone());
    assert_eq!(valid["status"], "ok", "{valid}");
    assert_eq!(valid["launch"], fixture["result"]);
    // A declared output encoding reaches the host as its stable id.
    let mut declared = fixture["result"].clone();
    declared["outputEncoding"] = json!("Shift_JIS");
    let declared = decode(declared);
    assert_eq!(declared["status"], "ok", "{declared}");
    assert_eq!(declared["launch"]["outputEncoding"], "shift-jis");
    for (field, value) in [
        ("outputEncoding", json!("utf-16")),
        ("outputEncoding", json!(936)),
        ("executable", json!({"kind":"command","value":"/bin/java"})),
        ("executable", json!({"kind":"absolute","value":"java"})),
        ("arguments", json!(["bad\u{0}"])),
        ("arguments", json!(vec!["arg"; 1025])),
        ("workingDirectory", json!("../escape")),
        ("workingDirectory", json!(".")),
        ("workingDirectory", json!("app/missing")),
        ("environment", json!({"1INVALID":"x"})),
        ("environment", json!({"A":"bad\u{0}"})),
        ("environment", json!({"A":1})),
    ] {
        let mut invalid = fixture["result"].clone();
        invalid[field] = value;
        let result = decode(invalid);
        assert_eq!(
            result["error"]["code"], "plugin.build.invalidOutput",
            "{result}"
        );
    }
}

/// A workspace alias cannot make a launch execute from outside the workspace.
#[cfg(unix)]
#[test]
fn provider_run_working_directory_rejects_external_symlinks() {
    let workspace = TemporaryWorkspace::new("provider-run-symlink");
    let outside = TemporaryWorkspace::new("provider-run-outside");
    std::os::unix::fs::symlink(&outside.0, workspace.0.join("escape")).unwrap();
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-preparation.plugin.json"
    ))
    .unwrap();
    let result=build_decode_run_preparation_command::<Manifest>(json!({"manifest":manifest,"buildSystemID":"gradle",
        "request":{"workspaceRoot":workspace.root(),"root":".","result":{"executable":{"kind":"command","value":"java"},
            "arguments":[],"workingDirectory":"escape","environment":{}}}})).unwrap();
    assert_eq!(result["error"]["code"], "plugin.build.invalidOutput");
}

#[test]
fn provider_debug_preparation_validates_native_target_and_same_plugin_adapter() {
    use crate::build::{build_decode_debug_preparation_command, build_prepare_debug_plan_command};
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-debug-preparation.plugin.json"
    ))
    .unwrap();
    let fixture: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-debug-preparation.json"
    ))
    .unwrap();
    let run: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-run-preparation.json"
    ))
    .unwrap();
    assert_eq!(validate(manifest.clone())["status"], "ok");
    let planned = build_prepare_debug_plan_command::<Manifest>(super::support::trusted_payload(
        json!({"manifest":manifest,"buildSystemID":"gradle","request":run["request"]}),
    ))
    .unwrap();
    assert_eq!(
        planned["plan"]["provider"]["method"], "lithe/build/prepareDebug",
        "{planned}"
    );
    assert_eq!(planned["plan"]["decoder"], "litheDebugPreparation");
    let refused = validate_command(json!({"manifest":manifest,"hostCapabilities":{
        "buildProviders":[0],"buildSystems":[0],"settings":[0]}}))
    .unwrap();
    assert_eq!(refused["status"], "rejected");
    assert_eq!(refused["error"]["field"], "requires.debugAdapters");
    for adapter in ["other/native", "missing", ""] {
        let mut invalid = manifest.clone();
        invalid["buildSystems"][0]["run"][0]["debug"]["adapter"] = json!(adapter);
        assert_eq!(validate(invalid)["status"], "rejected");
    }
    let mut overridden = manifest.clone();
    overridden["debugAdapters"][0]["configurations"]["launch"]["arguments"] =
        json!({"program":"other"});
    assert_eq!(validate(overridden)["status"], "rejected");
    let workspace = TemporaryWorkspace::new("provider-native-debug");
    workspace.write("app/bin/sample", "sample");
    let decode = |result: Value| {
        build_decode_debug_preparation_command::<Manifest>(json!({"manifest":manifest,"buildSystemID":"gradle",
        "request":{"workspaceRoot":workspace.root(),"root":"app","run":run["request"]["run"],"result":result}})).unwrap()
    };
    let valid = decode(fixture["result"].clone());
    assert_eq!(valid["status"], "ok", "{valid}");
    assert_eq!(valid["preparation"]["adapter"], "native");
    assert_eq!(valid["preparation"]["arguments"], json!(["a b", "x#y"]));
    for invalid in fixture["invalidResults"].as_array().unwrap() {
        assert_eq!(decode(invalid.clone())["status"], "rejected");
    }
    for (field, value) in [
        ("program", json!("app/missing")),
        ("program", json!("app")),
        ("program", json!("/tmp/sample")),
        ("arguments", json!(["bad\u{0}"])),
        ("environment", json!({"1BAD":"x"})),
        ("workingDirectory", json!(".")),
    ] {
        let mut invalid = fixture["result"].clone();
        invalid[field] = value;
        assert_eq!(decode(invalid)["status"], "rejected");
    }
}

#[cfg(unix)]
#[test]
fn provider_debug_preparation_rejects_a_program_symlink_outside_the_instance() {
    use crate::build::build_decode_debug_preparation_command;
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-debug-preparation.plugin.json"
    ))
    .unwrap();
    let workspace = TemporaryWorkspace::new("debug-native-symlink");
    workspace.write("app/keep", "");
    workspace.write("other/program", "");
    std::os::unix::fs::symlink(
        workspace.0.join("other/program"),
        workspace.0.join("app/program"),
    )
    .unwrap();
    let result = build_decode_debug_preparation_command::<Manifest>(json!({"manifest":manifest,"buildSystemID":"gradle","request":{
        "workspaceRoot":workspace.root(),"root":"app","run":"application","result":{"program":"app/program","arguments":[],"workingDirectory":"app","environment":{}}}})).unwrap();
    assert_eq!(result["status"], "rejected");
}

#[test]
fn provider_debug_target_bindings_keep_exact_arguments_and_require_bounded_facts() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-debug-preparation.plugin.json"
    ))
    .unwrap();
    let target = json!({"kind":"executable","path":"/workspace/app/main","workingDirectory":"/workspace/app",
        "arguments":["a b","x#y"],"environment":{"MODE":"debug"}});
    let arguments = |target: Value| {
        lithe_plugin_manifest::debug_start_arguments_command(json!({"manifest":manifest,
        "adapterID":"native","request":"launch","facts":{"registration":{"generation":7,"currentGeneration":7},"target":target}})).unwrap()
    };
    let result = arguments(target.clone());
    assert_eq!(
        result["arguments"]["args"],
        json!(["a b", "x#y"]),
        "{result}"
    );
    assert_eq!(result["arguments"]["env"], json!({"MODE":"debug"}));
    for (field, value) in [
        ("arguments", Value::Null),
        ("arguments", json!(["bad\u{0}"])),
        ("arguments", json!(vec!["x"; 1025])),
        ("environment", Value::Null),
        ("environment", json!({"1BAD":"x"})),
    ] {
        let mut invalid = target.clone();
        invalid[field] = value;
        assert_eq!(arguments(invalid)["status"], "rejected");
    }
}

/// Only explicitly published normalized facts and selected options reach the exact consumer.
#[test]
fn model_inputs_project_public_facts_and_preserve_configuration_identity() {
    use crate::build::build_resolve_model_inputs_command;
    let producer: Value = serde_json::from_str(contract_file!(
        "fixtures/build-systems/build-model-producer.plugin.json"
    ))
    .unwrap();
    let consumer: Value = serde_json::from_str(contract_file!(
        "fixtures/build-systems/build-model-consumer.plugin.json"
    ))
    .unwrap();
    assert_eq!(
        validate(producer.clone())["status"],
        "ok",
        "{}",
        validate(producer.clone())
    );
    assert_eq!(
        validate(consumer.clone())["status"],
        "ok",
        "{}",
        validate(consumer.clone())
    );
    let request = json!({"revision":7,"sources":[{"manifest":producer,"instances":[{
        "buildSystemID":"source","root":"app","state":"ready","options":{"offline":true},
        "model":{"projects":[{"id":"source:app/demo","path":"app","name":"demo","properties":{"group":"org.example"}}],
            "targets":[{"id":"source:app/main","projectID":"source:app/demo","path":"app","name":"main","tags":["application"],"properties":{}}],
            "contentRoots":[{"projectID":"source:app/demo","path":"app/src","kind":"source"}],
            "tasks":[{"command":"private"}],"run":[{"command":"private"}],"optionValues":{},"settings":{"secret":"private"}}
    }]}]});
    let resolve = |request: Value| {
        build_resolve_model_inputs_command::<Manifest>(
            json!({"manifest":consumer,"buildSystemID":"gradle","request":request}),
        )
        .unwrap()
    };
    let result = resolve(request.clone());
    assert_eq!(result["status"], "ok", "{result}");
    let snapshot = &result["modelInputs"];
    let instance = &snapshot["inputs"][0]["instances"][0];
    assert_eq!(instance["options"], json!({"offline":true}));
    assert!(instance["model"].get("tasks").is_none());
    assert!(instance["model"].get("run").is_none());
    assert!(instance["model"].get("settings").is_none());
    assert!(instance["model"].get("optionValues").is_none());
    assert_eq!(
        instance["model"]["targets"][0]["tags"],
        json!(["application"])
    );
    let plan = build_task_plan_command::<Manifest>(super::support::trusted_payload(json!({"manifest":consumer,"buildSystemID":"gradle","request":{"root":"app","task":"build","modelInputs":snapshot}}))).unwrap();
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(plan["plan"]["provider"]["params"]["modelInputs"], *snapshot);
    let mut no_sharing = request.clone();
    no_sharing["sources"][0]["manifest"]["buildSystems"][0]["modelSharing"] = json!({});
    let stripped = resolve(no_sharing);
    assert_eq!(
        stripped["modelInputs"]["inputs"][0]["instances"][0]["options"],
        json!({})
    );
    let mut changed = request.clone();
    changed["sources"][0]["instances"][0]["options"]["offline"] = json!(false);
    assert_ne!(
        resolve(changed)["modelInputs"]["inputs"][0]["instances"][0]["configurationFingerprint"],
        instance["configurationFingerprint"]
    );
    for state in ["loading", "stale", "failed"] {
        let mut pending = request.clone();
        pending["sources"][0]["instances"][0]["state"] = json!(state);
        let value = resolve(pending);
        assert_eq!(value["status"], "ok");
        assert_eq!(
            value["modelInputs"]["inputs"][0]["instances"][0],
            json!({"root":"app","state":state})
        );
    }
    let missing = resolve(json!({"revision":8,"sources":[]}));
    assert_eq!(missing["modelInputs"]["inputs"][0]["state"], "unavailable");
    assert_eq!(missing["modelInputs"]["inputs"][0]["instances"], json!([]));
}

/// Capability admission and every later plan reject opaque or stale authority-shaped payloads.
#[test]
fn model_inputs_reject_invalid_manifests_models_and_snapshot_smuggling() {
    use crate::build::build_resolve_model_inputs_command;
    let producer: Value = serde_json::from_str(contract_file!(
        "fixtures/build-systems/build-model-producer.plugin.json"
    ))
    .unwrap();
    let consumer: Value = serde_json::from_str(contract_file!(
        "fixtures/build-systems/build-model-consumer.plugin.json"
    ))
    .unwrap();
    for change in ["noCapability", "reexport", "unknownOption"] {
        let mut manifest = consumer.clone();
        match change {
            "noCapability" => {
                manifest["requires"]
                    .as_object_mut()
                    .unwrap()
                    .remove("buildModelInputs");
            }
            "reexport" => manifest["buildSystems"][0]["modelSharing"] = json!({}),
            _ => {
                manifest = producer.clone();
                manifest["buildSystems"][0]["modelSharing"]["options"] = json!(["unknown"]);
            }
        }
        assert_eq!(validate(manifest)["status"], "rejected", "{change}");
    }
    let model = json!({"projects":[{"id":"p","path":"app","name":"demo","properties":{}}],"targets":[],"contentRoots":[]});
    let request = json!({"revision":1,"sources":[{"manifest":producer,"instances":[{"buildSystemID":"source","root":"app","state":"ready","model":model}]}]});
    for change in [
        "escape",
        "badName",
        "missingOwner",
        "parentCycle",
        "duplicate",
        "truncated",
    ] {
        let mut request = request.clone();
        let model = &mut request["sources"][0]["instances"][0]["model"];
        match change {
            "escape" => model["projects"][0]["path"] = json!("../private"),
            "badName" => model["projects"][0]["name"] = json!({"command":"run"}),
            "missingOwner" => {
                model["contentRoots"] =
                    json!([{"projectID":"elsewhere","path":"app/src","kind":"source"}])
            }
            "parentCycle" => model["projects"][0]["parentID"] = json!("p"),
            "duplicate" => {
                let row = model["projects"][0].clone();
                model["projects"].as_array_mut().unwrap().push(row);
            }
            _ => model["truncated"] = json!(true),
        }
        let value = build_resolve_model_inputs_command::<Manifest>(
            json!({"manifest":consumer,"buildSystemID":"gradle","request":request}),
        )
        .unwrap();
        if change == "truncated" {
            assert_eq!(
                value["modelInputs"]["inputs"][0]["instances"][0],
                json!({"root":"app","state":"stale"})
            );
        } else {
            assert_eq!(value["status"], "rejected", "{change}: {value}");
        }
    }
    let resolved = build_resolve_model_inputs_command::<Manifest>(
        json!({"manifest":consumer,"buildSystemID":"gradle","request":request}),
    )
    .unwrap();
    for change in [
        "private",
        "wrongPlugin",
        "optionsObject",
        "unavailablePayload",
        "wrongRevision",
    ] {
        let mut snapshot = resolved["modelInputs"].clone();
        match change {
            "private" => {
                snapshot["inputs"][0]["instances"][0]["model"]["run"] = json!([{"command":"run"}])
            }
            "wrongPlugin" => snapshot["inputs"][0]["pluginID"] = json!("dev.other"),
            "optionsObject" => {
                snapshot["inputs"][0]["instances"][0]["options"] =
                    json!({"private":{"command":"run"}})
            }
            "unavailablePayload" => snapshot["inputs"][0]["state"] = json!("unavailable"),
            _ => snapshot["revision"] = json!(9007199254740992_u64),
        }
        let plan = build_task_plan_command::<Manifest>(super::support::trusted_payload(json!({"manifest":consumer,"buildSystemID":"gradle","request":{"root":"app","task":"build","modelInputs":snapshot}}))).unwrap();
        assert_eq!(plan["status"], "rejected", "{change}: {plan}");
    }
}

#[test]
fn provider_run_editor_limits_presentation_to_declared_launch_fields() {
    use crate::build::build_localize_options_command;
    let mut manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-options.plugin.json"
    ))
    .unwrap();
    let editor: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-editor.json"
    ))
    .unwrap();
    manifest["buildSystems"][0]["options"]
        .as_array_mut().unwrap()
        .push(json!({"id":"port","displayName":"Port","kind":"text","environment":{"APP_PORT":"${value}"}}));
    manifest["buildSystems"][0]["run"][0]["editor"] = editor.clone();
    let accepted = validate(manifest.clone());
    assert_eq!(accepted["status"], "ok", "{accepted}");

    let localize = |record: Value| {
        let file = json!({"buildRunEditors":{"gradle":{"service":record}}});
        build_localize_options_command::<Manifest>(json!({"language":"fr","plugins":[{"manifest":manifest,"localizations":{"l10n/fr.json":file.to_string()}}]})).unwrap()
    };
    let translated = localize(
        json!({"displayName":"Serveur", "configurationTab":"Serveur local", "entrypointTitle":"Classe", "environmentFields":{"APP_PROFILES":"Profils actifs"}}),
    );
    let localized = &translated["manifests"][0]["buildSystems"][0]["run"][0]["editor"];
    assert_eq!(localized["displayName"], "Serveur", "{translated}");
    assert_eq!(localized["entrypointTitle"], "Classe");
    assert_eq!(localized["configurationTab"], "Serveur local");
    assert_eq!(localized["hideProgramArguments"], true);
    assert_eq!(localized["configurationOptions"], json!(["port"]));
    assert_eq!(
        localized["environmentFields"][0],
        json!({"variable":"APP_PROFILES","displayName":"Profils actifs"})
    );
    assert_eq!(localized["optionsTab"], "Deployment");
    assert_eq!(validate(translated["manifests"][0].clone())["status"], "ok");
    for invalid in [
        json!({"environmentFields":{"OTHER":"Profils"}}),
        json!({"environmentFields":{"APP_PROFILES":""}}),
        json!({"displayName":"Serveur","arguments":["-x"]}),
        json!({"displayName":"Service", "optionsTab":null}),
    ] {
        let result = localize(invalid);
        assert_eq!(result["manifests"][0], manifest, "{result}");
        assert!(result["localizations"][0]["applied"].is_null());
    }
    for invalid in [
        json!({"displayName":""}),
        json!({"displayName":"Run","icon":{"path":"../app.svg"}}),
        json!({"displayName":"Run","entrypointTitle":"a\nb"}),
        json!({"displayName":"Run","environmentFields":[{"variable":"A=B","displayName":"A"}]}),
        json!({"displayName":"Run","environmentFields":[{"variable":"A","displayName":"A"},{"variable":"a","displayName":"B"}]}),
        json!({"displayName":"Run","configurationTab":"Server"}),
        json!({"displayName":"Run","configurationOptions":["port"]}),
        json!({"displayName":"Run","optionsTab":"Tab","configurationTab":""}),
        json!({"displayName":"Run","optionsTab":"Tab","configurationOptions":["unknown"]}),
        json!({"displayName":"Run","optionsTab":"Tab","configurationOptions":["port","port"]}),
        json!({"displayName":"Run","optionsTab":"Tab","configurationOptions":["port","offline"]}),
        json!({"displayName":"Run","optionsTab":"Tab","command":"start"}),
    ] {
        let mut empty = manifest.clone();
        empty["buildSystems"][0]["run"][0]["editor"] = invalid;
        let result = validate(empty);
        assert_eq!(result["status"], "rejected", "{result}");
    }
}

/// Public typed choices survive planning; only an explicit workspace cwd widens containment.
#[test]
fn provider_run_options_preserve_argv_and_validate_declared_execution_and_cwd() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-options.plugin.json"
    ))
    .unwrap();
    let fixture: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-run-options.json"
    ))
    .unwrap();
    let workspace = TemporaryWorkspace::new("provider-run-options");
    workspace.write("app/Main.java", "class Main {}");
    workspace.write("tools/readme.txt", "working directory");
    let mut request: Value = serde_json::from_str::<Value>(contract_file!(
        "fixtures/build-providers/build-run-preparation.json"
    ))
    .unwrap()["request"]
        .clone();
    request["root"] = json!("app");
    request["run"] = json!("service");
    request["workspaceRoot"] = json!(workspace.root());
    request["launchOptions"] = fixture["launchOptions"].clone();
    let plan = |manifest: Value, request: Value| {
        build_prepare_run_plan_command::<Manifest>(super::support::trusted_payload(
            json!({"manifest":manifest,"buildSystemID":"gradle","request":request}),
        ))
    };
    let result = plan(manifest.clone(), request.clone()).unwrap();
    assert_eq!(result["status"], "ok", "{result}");
    assert_eq!(
        result["plan"]["provider"]["params"]["launchOptions"],
        fixture["launchOptions"]
    );
    for (field, value) in [
        ("execution", json!("application")),
        ("arguments", json!(["bad\u{0}"])),
        ("runtimeArguments", json!(vec!["x"; 1025])),
        ("environment", json!({"INVALID=NAME":"x"})),
        ("environment", json!({"X":"bad\u{0}"})),
        ("workingDirectory", json!("../outside")),
        ("workingDirectory", json!("tools/missing")),
        ("entrypoint", json!("")),
        ("privateGoal", json!("secret")),
    ] {
        let mut invalid = request.clone();
        invalid["launchOptions"][field] = value;
        let result = plan(manifest.clone(), invalid);
        assert!(
            result.is_err() || result.unwrap()["status"] == "rejected",
            "{field}"
        );
    }
    let mut absent = request.clone();
    absent.as_object_mut().unwrap().remove("launchOptions");
    assert_eq!(
        plan(manifest.clone(), absent).unwrap()["status"],
        "rejected"
    );
    let mut application_manifest = manifest.clone();
    application_manifest["buildSystems"][0]["run"][0]["execution"] = json!("application");
    let mut application = request.clone();
    application["launchOptions"]["execution"] = json!("application");
    assert_eq!(validate(application_manifest.clone())["status"], "ok");
    let planned = plan(application_manifest, application).unwrap();
    assert_eq!(planned["status"], "ok", "{planned}");
    let decode = |options: Value, result: Value| {
        build_decode_run_preparation_command::<Manifest>(json!({"manifest":manifest,"buildSystemID":"gradle",
        "request":{"workspaceRoot":workspace.root(),"root":"app","launchOptions":options,"result":result}})).unwrap()
    };
    let decoded = decode(fixture["launchOptions"].clone(), fixture["result"].clone());
    assert_eq!(decoded["status"], "ok", "{decoded}");
    assert_eq!(decoded["launch"], fixture["result"]);
    let mut wrong = fixture["result"].clone();
    wrong["workingDirectory"] = json!("app");
    assert_eq!(
        decode(fixture["launchOptions"].clone(), wrong)["status"],
        "rejected"
    );
    assert_eq!(
        decode(Value::Null, fixture["result"].clone())["status"],
        "rejected"
    );
    std::fs::remove_dir_all(workspace.0.join("tools")).unwrap();
    assert_eq!(
        decode(fixture["launchOptions"].clone(), fixture["result"].clone())["status"],
        "rejected"
    );
}

/// Runtime debugging requires an explicit process agreement and never a provider-selected host.
#[test]
fn provider_connection_debug_options_require_a_declared_registry_type() {
    let mut manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-options.plugin.json"
    ))
    .unwrap();
    let fixture: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-connection-debug-options.json"
    ))
    .unwrap();
    let workspace = TemporaryWorkspace::new("provider-connection-debug");
    workspace.write("app/Main.java", "class Main {}");
    workspace.write("tools/readme.txt", "cwd");
    let mut request: Value = serde_json::from_str::<Value>(contract_file!(
        "fixtures/build-providers/build-run-preparation.json"
    ))
    .unwrap()["request"]
        .clone();
    request["root"] = json!("app");
    request["run"] = json!("service");
    request["workspaceRoot"] = json!(workspace.root());
    request["launchOptions"] = fixture["launchOptions"].clone();
    let plan = |manifest: &Value, request: &Value| {
        build_prepare_run_plan_command::<Manifest>(super::support::trusted_payload(
            json!({"manifest":manifest,"buildSystemID":"gradle","request":request}),
        ))
    };
    assert_eq!(plan(&manifest, &request).unwrap()["status"], "rejected");
    let runs = manifest["buildSystems"][0]["run"].as_array_mut().unwrap();
    runs.iter_mut().find(|run| run["id"] == "service").unwrap()["debug"] =
        json!({"configurationType":"java"});
    let planned = plan(&manifest, &request).unwrap();
    assert_eq!(planned["status"], "ok", "{planned}");
    assert_eq!(
        planned["plan"]["provider"]["params"]["launchOptions"],
        fixture["launchOptions"]
    );
    let mut opaque_manifest = manifest.clone();
    let mut opaque_request = request.clone();
    let runs = opaque_manifest["buildSystems"][0]["run"]
        .as_array_mut()
        .unwrap();
    runs.iter_mut().find(|run| run["id"] == "service").unwrap()["debug"] =
        json!({"configurationType":"runtime / λ"});
    opaque_request["launchOptions"]["debug"]["configurationType"] = json!("runtime / λ");
    assert_eq!(
        plan(&opaque_manifest, &opaque_request).unwrap()["status"],
        "ok"
    );
    for debug in [
        Value::Null,
        json!({}),
        json!({"runtime":"native","port":51235}),
        json!({"runtime":"jvm","port":0}),
        json!({"runtime":"jvm","port":65536}),
        json!({"runtime":"jvm","port":1.5}),
        json!({"runtime":"jvm","port":51235,"host":"remote"}),
        json!({"adapterID":"java","configurationType":"java","target":{"kind":"connection","host":"127.0.0.1","port":51235}}),
        json!({"adapterID":"dev.example/adapter","configurationType":"other","target":{"kind":"connection","host":"127.0.0.1","port":51235}}),
        json!({"adapterID":"dev.example/adapter","configurationType":"java","target":{"kind":"connection","host":"remote","port":51235}}),
        json!({"adapterID":"dev.example/adapter","configurationType":"java","target":{"kind":"connection","host":"127.0.0.1","port":0}}),
    ] {
        let mut invalid = request.clone();
        invalid["launchOptions"]["debug"] = debug;
        let result = plan(&manifest, &invalid);
        assert!(result.is_err() || result.unwrap()["status"] == "rejected");
    }
}

/// Canonical containment must survive a user-selected directory's filesystem alias.
#[cfg(unix)]
#[test]
fn provider_run_options_refuse_explicit_cwd_symlinks_outside_workspace() {
    let workspace = TemporaryWorkspace::new("provider-options-symlink");
    let outside = TemporaryWorkspace::new("provider-options-outside");
    workspace.write("app/Main.java", "class Main {}");
    std::os::unix::fs::symlink(&outside.0, workspace.0.join("escape")).unwrap();
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-options.plugin.json"
    ))
    .unwrap();
    let mut fixture: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-run-options.json"
    ))
    .unwrap();
    fixture["launchOptions"]["workingDirectory"] = json!("escape");
    fixture["result"]["workingDirectory"] = json!("escape");
    let result = build_decode_run_preparation_command::<Manifest>(json!({"manifest":manifest,"buildSystemID":"gradle",
        "request":{"workspaceRoot":workspace.root(),"root":"app","launchOptions":fixture["launchOptions"],"result":fixture["result"]}})).unwrap();
    assert_eq!(result["error"]["code"], "plugin.build.invalidOutput");
}

/// Source entrypoints support registry attach without rewriting existing
/// application configurations or giving the provider a remote endpoint.
#[test]
fn provider_application_entrypoints_support_connection_debug_with_build_systems_v2() {
    let mut manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-entrypoints.plugin.json"
    ))
    .unwrap();
    let mut request = serde_json::from_str::<Value>(contract_file!(
        "fixtures/build-providers/build-run-entrypoints.json"
    ))
    .unwrap()["prepareRun"]
        .clone();
    let debug = serde_json::from_str::<Value>(contract_file!(
        "fixtures/build-providers/build-connection-debug-options.json"
    ))
    .unwrap()["launchOptions"]["debug"]
        .clone();
    let workspace = TemporaryWorkspace::new("entrypoint-attach");
    workspace.write("app/src/main/java/example/Tool.java", "class Tool {}");
    request["workspaceRoot"] = json!(workspace.root());
    let plan = |request: &Value, manifest: &Value| {
        build_prepare_run_plan_command::<Manifest>(super::support::trusted_payload(
            json!({"manifest":manifest,"buildSystemID":"gradle","request":request}),
        ))
        .unwrap()
    };
    assert_eq!(plan(&request, &manifest)["status"], "ok");
    request["launchOptions"]["debug"] = debug;
    assert_eq!(plan(&request, &manifest)["status"], "rejected");

    manifest["buildSystems"][0]["run"][1]["debug"] = json!({"configurationType":"java"});
    assert_eq!(
        validate(manifest.clone())["error"]["field"],
        "requires.buildSystems"
    );
    manifest["requires"]["buildSystems"] = json!(2);
    assert_eq!(validate(manifest.clone())["status"], "ok");
    let planned = plan(&request, &manifest);
    assert_eq!(planned["status"], "ok", "{planned}");
    let params = &planned["plan"]["provider"]["params"];
    assert!(params.get("target").is_none());
    assert_eq!(params["launchOptions"], request["launchOptions"]);

    request["launchOptions"]["debug"]["target"]["host"] = json!("remote.example");
    assert_eq!(plan(&request, &manifest)["status"], "rejected");
}

/// Model-supplied default choices and exclusion prefixes let a build tool's
/// profiles or features show default-active entries, deactivate them on CLI
/// even before the model reloads, and clear the local override once the user
/// returns to the defaults.
#[test]
fn model_option_defaults_and_exclusions_round_trip_through_storage_and_plans() {
    use crate::build::{build_edit_stored_option_command, build_model_plan_command};
    let workspace = TemporaryWorkspace::new("model-option-defaults");
    let fixture = option_edit_fixture();
    let manifest = &fixture["manifest"];
    let canonical = json!({
        "format": "litheBuildModel",
        "version": 0,
        "projects": [{"path": ".", "name": "demo"}],
        "targets": [{"path": ".", "name": "demo", "tags": ["launchable"]}],
        "optionValues": {"profiles": ["dev", "prod", "release"]},
        "optionDefaults": {"profiles": ["dev"]},
        "optionExcludePrefixes": {"profiles": "-"}
    });
    let decoded = build_decode_model_command::<Manifest>(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": {
            "workspaceRoot": workspace.root(),
            "root": ".",
            "output": canonical.to_string(),
        }
    }))
    .unwrap();
    assert_eq!(decoded["status"], "ok", "{decoded}");
    let model = &decoded["model"];
    assert_eq!(
        model["optionValues"]["profiles"],
        json!(["dev", "prod", "release"])
    );
    assert_eq!(model["optionDefaults"]["profiles"], json!(["dev"]));
    assert_eq!(model["optionExcludePrefixes"]["profiles"], json!("-"));

    let option_by_id = |options: &Value, id: &str| {
        options["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|opt| opt["id"] == id)
            .unwrap()
            .clone()
    };

    let resolved = build_resolve_options_command::<Manifest>(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": {
            "options": {},
            "modelValues": model["optionValues"],
            "modelDefaults": model["optionDefaults"],
            "modelExcludePrefixes": model["optionExcludePrefixes"]
        }
    }))
    .unwrap();
    let profiles = option_by_id(&resolved["options"], "profiles");
    assert_eq!(profiles["source"], "default", "{profiles}");
    assert_eq!(profiles["value"], json!([]));
    assert_eq!(profiles["selectedChoices"], json!(["dev"]));
    assert_eq!(profiles["choices"][0]["defaultActive"], json!(true));

    let empty_team = json!({"version": 1, "systems": {}});
    let empty_local = json!({"version": 1, "document": {"version": 1, "systems": {}}});

    // Unchecking the default-active `dev` profile stores `["-dev"]`, so even a
    // cold `build.modelPlan` before the model loads passes `--profiles -dev`.
    let unchecked = build_edit_stored_option_command::<Manifest>(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": {
            "document": empty_team,
            "local": empty_local,
            "root": ".",
            "optionID": "profiles",
            "selectedChoices": [],
            "modelValues": model["optionValues"],
            "modelDefaults": model["optionDefaults"],
            "modelExcludePrefixes": model["optionExcludePrefixes"]
        }
    }))
    .unwrap();
    assert_eq!(unchecked["status"], "ok", "{unchecked}");
    let after_uncheck = option_by_id(&unchecked["edit"]["options"], "profiles");
    assert_eq!(after_uncheck["value"], json!(["-dev"]));
    assert_eq!(after_uncheck["selectedChoices"], json!([]));

    let plan = build_model_plan_command::<Manifest>(super::support::trusted_payload(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": {
            "root": ".",
            "options": {"profiles": ["-dev"]}
        }
    })))
    .unwrap();
    let args: Vec<&str> = plan["plan"]["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        args.windows(2).any(|pair| pair == ["--profiles", "-dev"]),
        "expected --profiles -dev in {args:?}"
    );

    let decoded = build_decode_model_command::<Manifest>(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": {
            "workspaceRoot": workspace.root(),
            "root": ".",
            "output": canonical.to_string(),
            "options": {"profiles": ["-dev"]}
        }
    }))
    .unwrap();
    assert_eq!(
        decoded["model"]["run"][0]["args"],
        json!(["--profiles", "-dev", "launch"])
    );

    // Switching to `prod` while keeping `dev` unchecked passes `--profiles -dev,prod`.
    let switched = build_edit_stored_option_command::<Manifest>(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": {
            "document": empty_team,
            "local": unchecked["edit"]["local"],
            "root": ".",
            "optionID": "profiles",
            "selectedChoices": ["prod"],
            "modelValues": model["optionValues"],
            "modelDefaults": model["optionDefaults"],
            "modelExcludePrefixes": model["optionExcludePrefixes"]
        }
    }))
    .unwrap();
    let after_switch = option_by_id(&switched["edit"]["options"], "profiles");
    assert_eq!(after_switch["value"], json!(["-dev", "prod"]));
    assert_eq!(after_switch["selectedChoices"], json!(["prod"]));

    // Returning to `["dev"]` removes the local override altogether.
    let restored = build_edit_stored_option_command::<Manifest>(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": {
            "document": empty_team,
            "local": switched["edit"]["local"],
            "root": ".",
            "optionID": "profiles",
            "selectedChoices": ["dev"],
            "modelValues": model["optionValues"],
            "modelDefaults": model["optionDefaults"],
            "modelExcludePrefixes": model["optionExcludePrefixes"]
        }
    }))
    .unwrap();
    assert_eq!(restored["edit"]["local"]["document"]["systems"], json!({}));
    assert_eq!(restored["edit"]["local"]["emptySelections"], json!({}));
    let after_restore = option_by_id(&restored["edit"]["options"], "profiles");
    assert_eq!(after_restore["source"], "default");
}

/// A model reports what the tool uses for a text, file or directory option
/// the user left unset (Maven's user settings file and local repository), as
/// IDEA shows the effective path greyed out until the user overrides it. The
/// value is display only: it contributes no argument, it stays beside a user
/// value as what removing it returns to, and a declared default replaces it.
#[test]
fn model_reports_the_implicit_value_of_unset_path_options() {
    let workspace = TemporaryWorkspace::new("model-implicit-values");
    let mut manifest = option_edit_fixture()["manifest"].clone();
    manifest["buildSystems"][0]["options"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({"id": "settingsFile", "displayName": "User settings file", "kind": "file",
                "description": "The settings.xml passed with -s.",
                "arguments": ["-s", "${value}"]}),
            json!({"id": "localRepository", "displayName": "Local repository", "kind": "directory",
                "arguments": ["-Dmaven.repo.local=${value}"]}),
            json!({"id": "threads", "displayName": "Threads", "kind": "text", "default": "1",
                "arguments": ["-T", "${value}"]}),
            json!({"id": "offline", "displayName": "Offline", "kind": "boolean",
                "arguments": ["-o"]}),
        ]);
    let canonical = json!({
        "format": "litheBuildModel",
        "version": 0,
        "projects": [{"path": ".", "name": "demo"}],
        "optionValues": {"profiles": ["dev"]},
        "optionDefaults": {
            "settingsFile": ["/home/me/.m2/settings.xml", "/ignored/second.xml"],
            "localRepository": ["/home/me/.m2/repository"],
            "threads": ["4"],
            "offline": ["true"]
        }
    });
    let decoded = build_decode_model_command::<Manifest>(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": {"workspaceRoot": workspace.root(), "root": ".", "output": canonical.to_string()}
    }))
    .unwrap();
    assert_eq!(decoded["status"], "ok", "{decoded}");
    let defaults = &decoded["model"]["optionDefaults"];
    // The tool has one value: the first reported is kept. A boolean option has
    // no implicit value to report.
    assert_eq!(
        defaults["settingsFile"],
        json!(["/home/me/.m2/settings.xml"]),
        "{defaults}"
    );
    assert_eq!(
        defaults["localRepository"],
        json!(["/home/me/.m2/repository"])
    );
    assert!(defaults.get("offline").is_none(), "{defaults}");

    let resolve = |options: Value| {
        let resolved = build_resolve_options_command::<Manifest>(json!({
            "manifest": manifest,
            "buildSystemID": "fixture",
            "request": {"options": options, "modelValues": decoded["model"]["optionValues"],
                "modelDefaults": defaults}
        }))
        .unwrap();
        resolved["options"]["options"].as_array().unwrap().clone()
    };
    let by_id = |options: &[Value], id: &str| {
        options
            .iter()
            .find(|option| option["id"] == id)
            .unwrap()
            .clone()
    };
    let unset = resolve(json!({}));
    let settings = by_id(&unset, "settingsFile");
    assert_eq!(settings["source"], "unset", "{settings}");
    assert_eq!(settings["value"], Value::Null);
    assert_eq!(settings["implicitValue"], "/home/me/.m2/settings.xml");
    assert_eq!(settings["description"], "The settings.xml passed with -s.");
    assert_eq!(
        by_id(&unset, "localRepository")["implicitValue"],
        "/home/me/.m2/repository"
    );
    // A declared default is the effective value, so the model's is not shown.
    let threads = by_id(&unset, "threads");
    assert_eq!(threads["source"], "default");
    assert!(threads.get("implicitValue").is_none(), "{threads}");
    assert!(by_id(&unset, "offline").get("implicitValue").is_none());

    let overridden = resolve(json!({"settingsFile": "/work/settings.xml"}));
    let settings = by_id(&overridden, "settingsFile");
    assert_eq!(settings["source"], "user");
    assert_eq!(settings["value"], "/work/settings.xml");
    // What removing the override returns to stays shown beside it.
    assert_eq!(settings["implicitValue"], "/home/me/.m2/settings.xml");
}

/// A model map may fill `optionDefaults` for choicesFromModel, text, file and
/// directory options only: a boolean or a declared select has no value the
/// tool picks on its own.
#[test]
fn model_map_option_defaults_name_choice_or_text_options() {
    let mut manifest = fixture("build-static-file.plugin.json");
    let system = &mut manifest["buildSystems"][0];
    system["options"].as_array_mut().unwrap().extend([
        json!({"id": "settingsFile", "displayName": "Settings", "kind": "file", "arguments": ["-s", "${value}"]}),
        json!({"id": "goOffline", "displayName": "Offline", "kind": "boolean", "arguments": ["-o"]}),
    ]);
    system["model"]["map"]["optionDefaults"] =
        json!({"settingsFile": {"each": "/package", "value": "/settings"}});
    let accepted = validate(manifest.clone());
    assert_eq!(accepted["status"], "ok", "{accepted}");

    manifest["buildSystems"][0]["model"]["map"]["optionDefaults"] =
        json!({"goOffline": {"each": "/package", "value": "/offline"}});
    let refused = validate(manifest);
    assert_eq!(refused["status"], "rejected", "{refused}");
}

/// A plugin's translation file names its build options in the interface
/// language: Core names the files to read, then returns the manifest with
/// the option text replaced, so every surface that reads the manifest shows
/// it. A file that names an undeclared option or adds text the manifest
/// lacks is refused whole, and the manifest keeps its wording.
#[test]
fn build_option_text_is_translated_in_the_manifest() {
    use crate::build::build_localize_options_command;
    let mut manifest = option_edit_fixture()["manifest"].clone();
    manifest["buildSystems"][0]["options"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({"id": "settingsFile", "displayName": "Settings File", "kind": "file",
                "description": "The user settings file passed with -s.",
                "arguments": ["-s", "${value}"]}),
            json!({"id": "checksums", "displayName": "Checksums", "kind": "singleSelect",
                "choices": [{"value": "warn", "title": "Warn"}, {"value": "fail", "title": "Fail"}],
                "arguments": ["--checksums=${value}"]}),
        ]);
    let localize = |localizations: Option<Value>| {
        let mut plugin = json!({"manifest": manifest});
        if let Some(files) = localizations {
            plugin["localizations"] = files;
        }
        build_localize_options_command::<Manifest>(
            json!({"language": "zh-Hans", "plugins": [plugin]}),
        )
        .unwrap()
    };
    let option = |result: &Value, id: &str| {
        result["manifests"][0]["buildSystems"][0]["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|option| option["id"] == id)
            .unwrap()
            .clone()
    };

    let first = localize(None);
    let report = &first["localizations"][0];
    assert_eq!(
        report["pluginID"], "dev.lithe.test.build-option-edit",
        "{first}"
    );
    assert_eq!(report["readRequired"], true);
    assert_eq!(
        first["manifests"][0], manifest,
        "nothing is translated before the files are read"
    );
    let path = report["candidates"][0].as_str().unwrap().to_string();

    let file = json!({"buildOptions": {"fixture": {
        "settingsFile": {"displayName": "用户设置文件", "description": "用 -s 传入的用户设置文件。"},
        "checksums": {"displayName": "校验和", "choices": {"fail": "失败"}}
    }}});
    let translated = localize(Some(json!({ &path: file.to_string() })));
    assert_eq!(
        translated["localizations"][0]["applied"],
        json!(path),
        "{translated}"
    );
    let settings = option(&translated, "settingsFile");
    assert_eq!(settings["displayName"], "用户设置文件");
    assert_eq!(settings["description"], "用 -s 传入的用户设置文件。");
    let checksums = option(&translated, "checksums");
    assert_eq!(checksums["displayName"], "校验和");
    assert_eq!(
        checksums["choices"],
        json!([{"value": "warn", "title": "Warn"}, {"value": "fail", "title": "失败"}])
    );
    // The translated manifest is still a valid manifest with the same options.
    let validated = validate(translated["manifests"][0].clone());
    assert_eq!(validated["status"], "ok", "{validated}");

    for (broken, what) in [
        (
            json!({"buildOptions": {"fixture": {"unknown": {"displayName": "x"}}}}),
            "an undeclared option",
        ),
        (
            json!({"buildOptions": {"fixture": {"profiles": {"description": "x"}}}}),
            "text the manifest lacks",
        ),
        (
            json!({"buildOptions": {"fixture": {"checksums": {"choices": {"skip": "x"}}}}}),
            "an undeclared choice",
        ),
        (
            json!({"buildOptions": {"other": {"profiles": {"displayName": "x"}}}}),
            "an undeclared build system",
        ),
    ] {
        let refused = localize(Some(json!({ &path: broken.to_string() })));
        let report = &refused["localizations"][0];
        assert_eq!(report["applied"], Value::Null, "{what}: {refused}");
        assert_eq!(
            report["rejected"][0]["error"]["code"], "plugin.build.invalidLocalization",
            "{what}"
        );
        assert_eq!(
            refused["manifests"][0], manifest,
            "{what} changed the manifest"
        );
    }

    // Without a language the manifests come back as sent and nothing is read.
    let plain =
        build_localize_options_command::<Manifest>(json!({"plugins": [{"manifest": manifest}]}))
            .unwrap();
    assert_eq!(plain, json!({"manifests": [manifest], "localizations": []}));
}

#[test]
fn build_systems_localization_translates_names_runs_and_tasks_with_fallback_and_strict_rejection() {
    use crate::build::build_localize_options_command;
    let mut manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/build-providers/build-provider-run-options.plugin.json"
    ))
    .unwrap();
    manifest["buildSystems"][0]["run"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": "unnamed",
            "source": "provider",
            "fromTargets": { "tags": ["application"] },
            "arguments": [],
            "execution": "application"
        }));
    assert_eq!(validate(manifest.clone())["status"], "ok");

    let localize = |language: &str, files: Option<Value>| {
        let mut plugin = json!({ "manifest": manifest });
        if let Some(files) = files {
            plugin["localizations"] = files;
        }
        build_localize_options_command::<Manifest>(
            json!({ "language": language, "plugins": [plugin] }),
        )
        .unwrap()
    };

    // Pass 1: asks for zh-Hans-CN -> zh-Hans -> zh without mutating manifest.
    let plan = localize("zh-Hans-CN", None);
    assert_eq!(plan["manifests"][0], manifest);
    assert_eq!(plan["localizations"][0]["readRequired"], true);
    assert_eq!(
        plan["localizations"][0]["candidates"],
        json!(["l10n/zh-Hans-CN.json", "l10n/zh-Hans.json", "l10n/zh.json"])
    );

    // Pass 2: fixture translates buildSystem displayName, run name, both tasks, and option.
    let fixture = contract_file!("fixtures/build-providers/l10n/zh-Hans.json");
    let broken_regional = json!({
        "buildSystems": { "gradle": { "tasks": { "unknown": { "displayName": "无效" } } } }
    })
    .to_string();
    let translated = localize(
        "zh-Hans-CN",
        Some(json!({
            "l10n/zh-Hans-CN.json": broken_regional,
            "l10n/zh-Hans.json": fixture,
            "l10n/zh.json": json!({ "buildSystems": { "gradle": { "displayName": "中文兜底" } } }).to_string()
        })),
    );
    let report = &translated["localizations"][0];
    assert_eq!(report["applied"], "l10n/zh-Hans.json", "{translated}");
    assert_eq!(report["rejected"][0]["path"], "l10n/zh-Hans-CN.json");
    assert_eq!(
        report["rejected"][0]["error"]["code"],
        "plugin.build.invalidLocalization"
    );
    let system = &translated["manifests"][0]["buildSystems"][0];
    assert_eq!(system["displayName"], "Gradle 构建");
    assert_eq!(system["run"][0]["name"], "运行服务");
    assert_eq!(system["tasks"][0]["displayName"], "构建");
    assert_eq!(system["tasks"][1]["displayName"], "自定义任务");
    assert_eq!(system["options"][0]["displayName"], "离线模式");
    // IDs and ordering remain invariant.
    assert_eq!(system["id"], manifest["buildSystems"][0]["id"]);
    let orig_task_ids: Vec<_> = manifest["buildSystems"][0]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].clone())
        .collect();
    let loc_task_ids: Vec<_> = system["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].clone())
        .collect();
    assert_eq!(orig_task_ids, loc_task_ids);
    assert_eq!(validate(translated["manifests"][0].clone())["status"], "ok");

    // Partial translation falls back to manifest wording.
    let partial = localize(
        "zh",
        Some(json!({
            "l10n/zh.json": json!({
                "buildSystems": { "gradle": { "tasks": { "build": { "displayName": "编译" } } } }
            }).to_string()
        })),
    );
    assert_eq!(
        partial["manifests"][0]["buildSystems"][0]["displayName"],
        "Gradle"
    );
    assert_eq!(
        partial["manifests"][0]["buildSystems"][0]["run"][0]["name"],
        "Run Service"
    );
    assert_eq!(
        partial["manifests"][0]["buildSystems"][0]["tasks"][0]["displayName"],
        "编译"
    );
    assert_eq!(
        partial["manifests"][0]["buildSystems"][0]["tasks"][1]["displayName"],
        "Custom"
    );

    // Strict whole-file rejections.
    for (broken, what) in [
        (
            json!({ "buildSystems": { "unknown": { "displayName": "x" } } }),
            "undeclared build system",
        ),
        (
            json!({ "buildSystems": { "gradle": { "run": { "missing": { "name": "x" } } } } }),
            "undeclared run ID",
        ),
        (
            json!({ "buildSystems": { "gradle": { "run": { "unnamed": { "name": "x" } } } } }),
            "run entry without manifest name",
        ),
        (
            json!({ "buildSystems": { "gradle": { "run": { "service": { "name": "Run ${target}" } } } } }),
            "template variable in provider run name",
        ),
        (
            json!({ "buildSystems": { "gradle": { "tasks": { "missing": { "displayName": "x" } } } } }),
            "undeclared task ID",
        ),
        (
            json!({ "buildSystems": { "gradle": { "options": {} } } }),
            "unknown field options under buildSystems",
        ),
        (
            json!({ "buildSystems": { "gradle": { "displayName": 123 } } }),
            "non-string displayName",
        ),
        (
            json!({ "buildSystems": { "gradle": { "displayName": "" } } }),
            "empty displayName",
        ),
        (
            json!({ "buildSystems": { "gradle": { "displayName": "x".repeat(121) } } }),
            "overlength displayName",
        ),
        (
            json!({ "buildSystems": { "gradle": { "displayName": "好的" }, "unknown": {} } }),
            "mixed valid and invalid rejects whole file",
        ),
    ] {
        let refused = localize("zh", Some(json!({ "l10n/zh.json": broken.to_string() })));
        let report = &refused["localizations"][0];
        assert_eq!(report["applied"], Value::Null, "{what}: {refused}");
        assert_eq!(
            report["rejected"][0]["error"]["code"], "plugin.build.invalidLocalization",
            "{what}: {refused}"
        );
        assert_eq!(refused["manifests"][0], manifest, "{what}");
    }

    // Build systems with no options and no run editors still receive localization reports.
    let minimal = json!({
        "schemaVersion": 0,
        "id": "dev.lithe.test.minimal-build",
        "displayName": "Minimal Build",
        "version": "0.1.0",
        "pluginAPIVersion": 0,
        "requires": { "buildSystems": 0 },
        "vendor": { "id": "dev.lithe", "displayName": "Lithe", "signatureRequirement": "publisherPackage" },
        "permissions": ["process.build"],
        "activationEvents": ["onBuildSystem:simple"],
        "languages": [],
        "buildSystems": [{
            "id": "simple",
            "displayName": "Simple Tool",
            "detection": { "markers": ["simple.cfg"] },
            "invocation": { "executables": [{ "kind": "command", "command": "simple" }] },
            "tasks": [{
                "id": "check",
                "displayName": "Check",
                "group": "verification",
                "scopes": ["workspace"],
                "arguments": ["check"]
            }]
        }]
    });
    let minimal_localized = build_localize_options_command::<Manifest>(json!({
        "language": "zh-Hans",
        "plugins": [{
            "manifest": minimal,
            "localizations": {
                "l10n/zh-Hans.json": json!({
                    "buildSystems": {
                        "simple": {
                            "displayName": "简易工具",
                            "tasks": { "check": { "displayName": "检查" } }
                        }
                    }
                }).to_string()
            }
        }]
    }))
    .unwrap();
    assert_eq!(
        minimal_localized["localizations"][0]["applied"],
        "l10n/zh-Hans.json"
    );
    assert_eq!(
        minimal_localized["manifests"][0]["buildSystems"][0]["displayName"],
        "简易工具"
    );
    assert_eq!(
        minimal_localized["manifests"][0]["buildSystems"][0]["tasks"][0]["displayName"],
        "检查"
    );
}

/// A plugin update may drop an option the user had set; detection names it
/// in droppedOptions. Its stored value can be removed, so the host can clear
/// what no longer applies, but nothing else can be written for it.
#[test]
fn a_dropped_option_can_only_be_removed() {
    use crate::build::build_edit_stored_option_command;
    let fixture = option_edit_fixture();
    let local = json!({"version": 1, "document": {"version": 1, "systems": {"fixture": {
        "options": {"javaHome": "/jdks/21", "profiles": ["dev"]},
        "instances": {"a": {"javaHome": "/jdks/17"}}
    }}}});
    let edit = |value: Value| {
        build_edit_stored_option_command::<Manifest>(json!({
            "manifest": fixture["manifest"],
            "buildSystemID": "fixture",
            "request": {"document": {"version": 1, "systems": {}}, "local": local,
                "root": "a", "optionID": "javaHome", "value": value},
        }))
        .unwrap()
    };
    let removed = edit(Value::Null);
    assert_eq!(removed["status"], "ok", "{removed}");
    let system = &removed["edit"]["local"]["document"]["systems"]["fixture"];
    assert_eq!(system["options"], json!({"profiles": ["dev"]}), "{removed}");
    assert!(system["instances"].get("a").is_none(), "{removed}");

    let written = edit(json!("/jdks/21"));
    assert_eq!(written["status"], "rejected", "{written}");
    assert_eq!(written["error"]["code"], "plugin.build.invalidOption");
}

fn option_edit_fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../fixtures/build/option-edit-v1.json"
    ))
    .unwrap()
}

#[test]
fn selecting_model_defaults_preserves_sibling_and_inherited_options() {
    use crate::build::build_edit_stored_option_command;
    let fixture = option_edit_fixture();
    let case = &fixture["restoreDefault"];
    let outcome = build_edit_stored_option_command::<Manifest>(json!({
        "manifest": fixture["manifest"],
        "buildSystemID": "fixture",
        "request": case["request"],
    }))
    .unwrap();
    let edit = &outcome["edit"];
    assert_eq!(
        edit["local"]["document"]["systems"]["fixture"]["options"]["profiles"],
        case["expectedStoredChoices"],
        "{outcome}"
    );
    assert_eq!(
        edit["local"]["emptySelections"],
        case["expectedEmptySelections"]
    );
    assert_eq!(
        edit["options"]["options"][0]["selectedChoices"],
        case["expectedSelectedChoices"]
    );

    let mut manifest = fixture["manifest"].clone();
    manifest["buildSystems"][0]["options"][0]["scope"] = json!("instance");
    let mut request = case["request"].clone();
    request["local"] = json!({"version": 1, "document": {"version": 1, "systems": {
        "fixture": {"instanceDefaults": {"profiles": ["prod"]}}
    }}});
    let outcome = build_edit_stored_option_command::<Manifest>(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": request,
    }))
    .unwrap();
    let edit = &outcome["edit"];
    assert_eq!(
        edit["local"]["document"]["systems"]["fixture"]["instances"]["a"]["profiles"],
        json!(["dev"]),
        "{outcome}"
    );
    assert_eq!(
        edit["options"]["options"][0]["selectedChoices"],
        json!(["dev"])
    );
}

#[test]
fn observed_model_choices_apply_only_to_the_matching_build_options() {
    use crate::build::build_model_tree_command;
    let fixture = option_edit_fixture();
    let manifest = &fixture["manifest"];
    let workspace = TemporaryWorkspace::new("observed-build-option-choices");
    let stored = json!({"profiles": ["prod"]});
    let result = build_decode_model_command::<Manifest>(json!({
        "manifest": manifest,
        "buildSystemID": "fixture",
        "request": {
            "workspaceRoot": workspace.root(), "root": ".", "options": stored,
            "output": json!({
                "format": "litheBuildModel", "version": 0,
                "optionValues": {"profiles": ["dev", "prod"]},
                "optionDefaults": {"profiles": ["dev"]},
                "optionExcludePrefixes": {"profiles": "-"},
                "optionActiveChoices": {"profiles": ["prod", "dev", "-dev", "unknown"]}
            }).to_string()
        }
    }))
    .unwrap();
    let model = &result["model"];
    assert_eq!(
        model["optionSelection"]["invocationChoices"]["profiles"],
        json!(["prod"])
    );
    assert_eq!(
        model["optionSelection"]["activeChoices"]["profiles"],
        json!(["dev", "prod"]),
        "{result}"
    );
    let mut request = json!({
        "options": stored, "modelValues": model["optionValues"],
        "modelDefaults": model["optionDefaults"],
        "modelExcludePrefixes": model["optionExcludePrefixes"],
        "modelSelection": model["optionSelection"]
    });
    let resolve = |request: &Value| {
        let result = build_resolve_options_command::<Manifest>(json!({
            "manifest": manifest, "buildSystemID": "fixture", "request": request
        }))
        .unwrap();
        result["options"]["options"][0]["selectedChoices"].clone()
    };
    assert_eq!(resolve(&request), json!(["dev", "prod"]));
    let mut editor_request = request.clone();
    editor_request["inheritedOptions"] = stored.clone();
    editor_request["options"] = json!({});
    assert_eq!(resolve(&editor_request), json!(["dev", "prod"]));
    editor_request["selectedChoices"] = json!({"profiles": ["dev"]});
    assert_eq!(resolve(&editor_request), json!(["dev"]));

    request["options"]["profiles"] = json!(["-dev", "prod"]);
    assert_eq!(resolve(&request), json!(["prod"]));
    let tree = build_model_tree_command::<Manifest>(json!({
        "manifest": manifest, "buildSystemID": "fixture",
        "request": {"model": model, "options": stored}
    }))
    .unwrap();
    assert_eq!(
        tree["tree"]["nodes"][0]["children"][0]["checked"], true,
        "{tree}"
    );
    assert_eq!(
        tree["tree"]["nodes"][0]["children"][1]["checked"], true,
        "{tree}"
    );
}

#[test]
fn editing_observed_choices_keeps_implicit_activation_with_the_tool() {
    use crate::build::build_edit_stored_option_command;
    let fixture = option_edit_fixture();
    let manifest = &fixture["manifest"];
    let fingerprint = |profiles: Value| {
        build_resolve_options_command::<Manifest>(json!({
            "manifest":manifest,"buildSystemID":"fixture","request":{"options":profiles}
        }))
        .unwrap()["options"]["fingerprint"]
            .clone()
    };
    let blank = json!({"version":1,"systems":{}});
    let baseline = json!({
        "root":".", "optionID":"profiles", "document":blank, "local":{"version":1,"document":blank},
        "modelValues":{"profiles":["dev","local","nexus","prod"]},
        "modelDefaults":{"profiles":["local","nexus"]},"modelExcludePrefixes":{"profiles":"-"},
        "modelSelection":{"fingerprint":fingerprint(json!({})),"activeChoices":{"profiles":["local","nexus"]}}
    });
    let edit = |req: &mut Value, checked: Value| {
        req["selectedChoices"] = checked;
        let outcome = build_edit_stored_option_command::<Manifest>(json!({
            "manifest":manifest, "buildSystemID":"fixture","request":req
        }))
        .unwrap();
        assert_eq!(outcome["status"], "ok", "{outcome}");
        req["local"] = outcome["edit"]["local"].clone();
        req["local"]["document"]["systems"]["fixture"]["options"]["profiles"].clone()
    };
    let mut request = baseline.clone();
    assert_eq!(
        edit(&mut request, json!(["local", "nexus", "prod"])),
        json!(["prod"])
    );
    assert_eq!(
        edit(&mut request, json!(["nexus", "prod"])),
        json!(["-local", "prod"])
    );
    // A workspace with an older exclusion must preserve it on the next click.
    let mut request = baseline.clone();
    assert_eq!(edit(&mut request, json!(["nexus"])), json!(["-local"]));
    assert_eq!(
        edit(&mut request, json!(["nexus", "prod"])),
        json!(["-local", "prod"])
    );
    // A reloaded model can suppress a baseline default when prod is active.
    assert_eq!(
        edit(&mut request, json!(["local", "nexus", "prod"])),
        json!(["prod"])
    );
    // local was explicitly enabled alongside prod, which would suppress its
    // POM default. Uncheck/recheck must retain that enable across other edits.
    let mut request = baseline.clone();
    let stored = json!({"profiles":["local","prod"]});
    request["local"]["document"]["systems"]["fixture"] = json!({"options":stored});
    request["modelSelection"] = json!({"fingerprint":fingerprint(stored.clone()),
        "activeChoices":{"profiles":["local","nexus","prod"]}, "invocationChoices":stored});
    assert_eq!(
        edit(&mut request, json!(["nexus", "prod"])),
        json!(["-local", "prod"])
    );
    assert_eq!(
        edit(&mut request, json!(["dev", "nexus", "prod"])),
        json!(["-local", "dev", "prod"])
    );
    assert_eq!(
        edit(&mut request, json!(["dev", "local", "nexus", "prod"])),
        json!(["dev", "local", "prod"])
    );
    let mut request = baseline;
    request["local"]["document"]["systems"]["fixture"] = json!({"options":{"profiles":["prod"]}});
    request["modelSelection"] = json!({"fingerprint":fingerprint(json!({"profiles":["prod"]})),
        "activeChoices":{"profiles":["nexus","prod"]}});
    assert_eq!(
        edit(&mut request, json!(["nexus", "dev", "prod"])),
        json!(["dev", "prod"])
    );
}

#[test]
fn observed_edits_preserve_manifest_arguments_and_explicit_clears() {
    let mut manifest = option_edit_fixture()["manifest"].clone();
    let option = &mut manifest["buildSystems"][0]["options"][0];
    option["allowCustom"] = json!(true);
    option["default"] = json!(["dev"]);
    let resolve = |request| {
        build_resolve_options_command::<Manifest>(json!({
            "manifest":manifest, "buildSystemID":"fixture", "request":request
        }))
        .unwrap()
    };
    let edit = |stored: Value, active: Value, selected: Value| {
        let baseline = resolve(json!({"options": stored}));
        assert_eq!(baseline["status"], "ok", "{baseline}");
        let result = resolve(json!({
            "options":stored, "modelValues":{"profiles":["dev","prod","extra"]},
            "modelExcludePrefixes":{"profiles":"-"},
            "modelSelection":{"fingerprint":baseline["options"]["fingerprint"],"activeChoices":{"profiles":active}},
            "selectedChoices":{"profiles":selected}
        }));
        assert_eq!(result["status"], "ok", "{result}");
        result["options"]["options"][0].clone()
    };
    assert_eq!(
        edit(
            json!({}),
            json!(["dev", "extra"]),
            json!(["dev", "extra", "prod"])
        )["value"],
        json!(["dev", "prod"])
    );
    let cleared = edit(json!({"profiles":["prod"]}), json!(["prod"]), json!([]));
    assert_eq!(cleared["source"], "user");
    assert_eq!(cleared["value"], json!([]));
}

#[test]
fn detection_merges_linked_roots_across_outermost_depth_and_ignored_paths() {
    let workspace = TemporaryWorkspace::new("build-detect-linked-roots");
    workspace
        .write("settings.gradle.kts", "rootProject.name = \"outer\"\n")
        .write(
            "nested/sub/settings.gradle.kts",
            "rootProject.name = \"sub\"\n",
        )
        .write(
            "a/b/c/d/e/f/g/h/settings.gradle.kts",
            "rootProject.name = \"deep\"\n",
        )
        .write(
            ".hidden/sub/settings.gradle.kts",
            "rootProject.name = \"hidden\"\n",
        )
        .write("no-marker/readme.txt", "nothing here\n");

    let manifest = fixture("build-command-output-file.plugin.json");
    let baseline = detect(&workspace, vec![manifest.clone()], json!({}));
    assert_eq!(instance_ids(&baseline), ["gradle:."]);
    assert_eq!(instance(&baseline, "gradle:.")["linked"], json!(false));
    assert_eq!(
        baseline["systems"],
        json!([{
            "pluginID": "dev.lithe.fixture.build-command-output-file",
            "buildSystemID": "gradle",
            "displayName": "Gradle",
            "markers": ["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"],
        }])
    );

    let detect_linked = |roots: Value| {
        let outcome = build_detect_command::<Manifest>(json!({
            "workspaceRoot": workspace.root(),
            "plugins": [{"manifest": manifest.clone()}],
            "linkedRoots": roots,
        }))
        .expect("payload is well formed");
        assert_eq!(outcome["status"], "ok", "{outcome}");
        outcome["detection"].clone()
    };

    let linked = detect_linked(json!({
        "gradle": [
            "nested/sub",
            "a/b/c/d/e/f/g/h",
            ".hidden/sub",
            "missing/dir",
            "no-marker"
        ]
    }));
    assert_eq!(
        instance_ids(&linked),
        [
            "gradle:.",
            "gradle:.hidden/sub",
            "gradle:a/b/c/d/e/f/g/h",
            "gradle:nested/sub",
        ]
    );
    assert_eq!(instance(&linked, "gradle:.")["linked"], json!(false));
    assert_eq!(
        instance(&linked, "gradle:nested/sub")["linked"],
        json!(true)
    );
    assert_eq!(
        instance(&linked, "gradle:nested/sub")["markers"],
        json!(["nested/sub/settings.gradle.kts"])
    );
    assert_eq!(
        instance(&linked, "gradle:a/b/c/d/e/f/g/h")["linked"],
        json!(true)
    );
    assert_eq!(
        instance(&linked, "gradle:.hidden/sub")["linked"],
        json!(true)
    );

    // Linking an already auto-detected root keeps it marked as linked without duplicating it.
    let relinked = detect_linked(json!({ "gradle": ["."] }));
    assert_eq!(instance_ids(&relinked), ["gradle:."]);
    assert_eq!(instance(&relinked, "gradle:.")["linked"], json!(true));

    // Invalid linkedRoots entries reject cleanly.
    let invalid = build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace.root(),
        "plugins": [{"manifest": manifest}],
        "linkedRoots": {"gradle": ["../outside"]},
    }))
    .unwrap();
    assert_eq!(invalid["status"], "rejected");
    assert_eq!(invalid["error"]["code"], "plugin.build.invalidRoot");
}

#[cfg(unix)]
#[test]
fn detection_drops_linked_roots_that_escape_workspace_through_symlinks() {
    use std::os::unix::fs::symlink;

    let workspace = TemporaryWorkspace::new("build-detect-linked-symlink");
    let outside = TemporaryWorkspace::new("build-detect-linked-outside");
    outside.write("settings.gradle.kts", "rootProject.name = \"outside\"\n");
    symlink(&outside.0, workspace.0.join("escaped")).unwrap();

    let outcome = build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace.root(),
        "plugins": [{"manifest": fixture("build-command-output-file.plugin.json")}],
        "linkedRoots": { "gradle": ["escaped"] },
    }))
    .expect("payload is well formed");
    assert_eq!(outcome["status"], "ok", "{outcome}");
    assert_eq!(instance_ids(&outcome["detection"]), Vec::<String>::new());
}

/// `build.detect` projects deduplicated backend activation targets from the
/// winning instances it actually detected: plugins without a backend, plugins
/// with no matching markers, and shadowed plugins are omitted, while multiple
/// roots or multiple build systems of one plugin collapse into a single entry.
#[test]
fn detection_projects_deduplicated_backend_activations_from_winning_instances() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/build/detect-backend-activations-v1.json"
    ))
    .unwrap();
    let plugins: Vec<Value> = fixture["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|manifest| json!({ "manifest": manifest }))
        .collect();

    // Empty workspace: no markers matched, so no backend activates.
    let empty_ws = TemporaryWorkspace::new("build-backend-empty");
    let empty_outcome = build_detect_command::<Manifest>(json!({
        "workspaceRoot": empty_ws.root(),
        "plugins": plugins,
    }))
    .expect("payload is well formed");
    assert_eq!(empty_outcome["status"], "ok", "{empty_outcome}");
    assert_eq!(empty_outcome["detection"]["instances"], json!([]));
    assert_eq!(empty_outcome["detection"]["backendActivations"], json!([]));

    // No build plugins at all still emits an empty backendActivations list.
    let no_owners = build_detect_command::<Manifest>(json!({
        "workspaceRoot": empty_ws.root(),
        "plugins": [],
    }))
    .expect("payload is well formed");
    assert_eq!(no_owners["status"], "ok", "{no_owners}");
    assert_eq!(no_owners["detection"]["backendActivations"], json!([]));

    // Workspace with multiple roots and multiple build systems deduplicates per plugin.
    let workspace = TemporaryWorkspace::new("build-backend-populated");
    for file in fixture["files"].as_array().unwrap() {
        workspace.write(file.as_str().unwrap(), "");
    }
    let populated = build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace.root(),
        "plugins": plugins,
    }))
    .expect("payload is well formed");
    assert_eq!(populated["status"], "ok", "{populated}");
    assert_eq!(populated["detection"]["rejected"], json!([]));
    assert_eq!(
        populated["detection"]["backendActivations"],
        fixture["expectedDetectedActivations"]
    );

    // Shadowed plugin with a backend must not appear when a higher-priority winner takes over.
    let shadowed = build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace.root(),
        "plugins": [
            { "manifest": fixture["plugins"][0] },
            { "manifest": fixture["shadowingWinner"] },
        ],
    }))
    .expect("payload is well formed");
    assert_eq!(shadowed["status"], "ok", "{shadowed}");
    assert_eq!(shadowed["detection"]["backendActivations"], json!([]));

    // A manually linked root under an ignored directory activates its plugin's backend.
    let linked_ws = TemporaryWorkspace::new("build-backend-linked");
    linked_ws.write(".hidden/pom.xml", "");
    let linked = build_detect_command::<Manifest>(json!({
        "workspaceRoot": linked_ws.root(),
        "plugins": [{ "manifest": fixture["plugins"][0] }],
        "linkedRoots": { "maven": [".hidden"] },
    }))
    .expect("payload is well formed");
    assert_eq!(linked["status"], "ok", "{linked}");
    assert_eq!(
        linked["detection"]["backendActivations"],
        json!([{
            "index": 0,
            "pluginID": "dev.lithe.fixture.build-backend-maven",
            "buildSystemIDs": ["maven"]
        }])
    );

    // Distinct request entries sharing a pluginID that win disjoint build systems
    // preserve their own request index rather than merging into the first winner.
    let dup_plugins: Vec<Value> = fixture["duplicatePluginVersions"]["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|manifest| json!({ "manifest": manifest }))
        .collect();
    let duplicates = build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace.root(),
        "plugins": dup_plugins,
    }))
    .expect("payload is well formed");
    assert_eq!(duplicates["status"], "ok", "{duplicates}");
    assert_eq!(
        duplicates["detection"]["backendActivations"],
        fixture["duplicatePluginVersions"]["expectedActivations"]
    );
}
