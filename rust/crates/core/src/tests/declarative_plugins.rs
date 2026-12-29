use lithe_plugin_manifest::{
    command_installer_default_directory_command, command_installer_plan_command,
    command_installer_requirements_command, discover_tests_command,
    language_server_launch_plan_command, resolve_settings_command, run_plan_command,
    test_plan_command, validate_command, workspace_configuration_command,
};
use serde_json::{json, Value};

macro_rules! contract_file {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../shared/plugins/contract/v1/",
            $path
        ))
    };
}

const PHP_FIXTURE: &str = contract_file!("fixtures/languages/language-packaged-server.plugin.json");
const HELLO_FIXTURE: &str = contract_file!("fixtures/manifest/hello-lithe.plugin.json");
const WEB_PANEL_FIXTURE: &str = contract_file!("fixtures/ui/web-panel.plugin.json");
const GO_FIXTURE: &str = contract_file!("fixtures/languages/language-system-command.plugin.json");
const NODE_RUNTIME_FIXTURE: &str = contract_file!("fixtures/languages/node-runtime.plugin.json");
const UNTRUSTED_SERVER_FIXTURE: &str =
    contract_file!("fixtures/languages/language-server-untrusted.plugin.json");
const BUILD_TOOLCHAINS_FIXTURE: &str =
    contract_file!("fixtures/build-systems/build-toolchains.plugin.json");
const PUBLISHER_BUNDLED_FIXTURE: &str =
    contract_file!("fixtures/package-trust/publisher-bundled.plugin.json");
const CARGO_BUILD_FIXTURE: &str =
    contract_file!("fixtures/build-systems/build-static-file.plugin.json");
const GO_BUILD_FIXTURE: &str =
    contract_file!("fixtures/build-systems/build-command-stdout.plugin.json");
const GRADLE_BUILD_FIXTURE: &str =
    contract_file!("fixtures/build-systems/build-command-output-file.plugin.json");
const GRADLE_PROVIDER_FIXTURE: &str =
    contract_file!("fixtures/build-providers/build-provider.plugin.json");
const MIX_PROVIDER_FIXTURE: &str =
    contract_file!("fixtures/build-providers/build-provider-language-server.plugin.json");
const SETTINGS_FIXTURE: &str = contract_file!("fixtures/settings/settings.plugin.json");
const BACKEND_FIXTURE: &str = contract_file!("fixtures/backend/backend.plugin.json");
const WORKSPACE_BACKEND_FIXTURE: &str =
    contract_file!("fixtures/backend/backend-workspace.plugin.json");
const COMMAND_BACKEND_FIXTURE: &str =
    contract_file!("fixtures/backend/command-backend.plugin.json");
const EDITOR_VIEW_AI_FIXTURE: &str =
    contract_file!("fixtures/backend/editor-view-ai-generate.plugin.json");
const RECENT_PROJECTS_IMPORT_FIXTURE: &str =
    contract_file!("fixtures/backend/recent-projects-import.plugin.json");
const EXTENSION_POINT_FIXTURE: &str =
    contract_file!("fixtures/extensions/extension-point.plugin.json");
const EXTENSION_FIXTURE: &str = contract_file!("fixtures/extensions/extension.plugin.json");
const FUNCTION_EXPORTER_FIXTURE: &str =
    contract_file!("fixtures/backend/plugin-functions-exporter.plugin.json");
const FUNCTION_CALLER_FIXTURE: &str =
    contract_file!("fixtures/backend/plugin-functions-caller.plugin.json");
const DEBUG_ADAPTER_FIXTURE: &str =
    contract_file!("fixtures/debug-adapters/debug-adapter.plugin.json");
const DEBUG_ADAPTER_LANGUAGE_SERVER_FIXTURE: &str =
    contract_file!("fixtures/debug-adapters/debug-adapter-language-server.plugin.json");
const DEBUG_ADAPTER_REMOTE_ATTACH_FIXTURE: &str =
    contract_file!("fixtures/debug-adapters/debug-adapter-remote-attach.plugin.json");
const DEBUG_ADAPTER_FEATURES_FIXTURE: &str =
    contract_file!("fixtures/debug-adapters/debug-adapter-features.plugin.json");
const TOOL_REFERENCE_FIXTURE: &str =
    contract_file!("fixtures/run/tool-reference-launch.plugin.json");
const DEBUG_ADAPTER_REJECTIONS: &str =
    contract_file!("fixtures/debug-adapters/debug-adapter-rejections.json");
const EDITOR_ACTIONS_FIXTURE: &str = contract_file!("fixtures/editor/editor-actions.plugin.json");
const LANGUAGE_SERVER_BACKEND_FIXTURE: &str =
    contract_file!("fixtures/languages/language-server-backend-launch.plugin.json");
const EDITOR_PROVIDERS_FIXTURE: &str =
    contract_file!("fixtures/editor/editor-providers.plugin.json");
const GRAMMAR_FIXTURE: &str = contract_file!("fixtures/languages/language-grammar.plugin.json");
const PROJECT_GENERATOR_FIXTURE: &str =
    contract_file!("fixtures/project-generators/project-generator.plugin.json");
const PROJECT_GENERATOR_TOOL_FIXTURE: &str =
    contract_file!("fixtures/project-generators/project-generator-tool-field.plugin.json");
const COMMAND_INSTALLER_FIXTURE: &str =
    contract_file!("fixtures/command-installers/command-installer.plugin.json");
const COMMAND_INSTALLER_DOWNLOAD_FIXTURE: &str =
    contract_file!("fixtures/command-installers/command-installer-download.plugin.json");
const COMMAND_INSTALLER_BUILD_FIXTURE: &str =
    contract_file!("fixtures/command-installers/command-installer-build.plugin.json");
const COMMAND_INSTALLER_AGENT_FIXTURE: &str =
    contract_file!("fixtures/command-installers/command-installer-agent.plugin.json");
const COMMAND_INSTALLER_PLANS: &str =
    contract_file!("fixtures/command-installers/command-installer-plans.json");
const RUN_CONFIGURATION_TYPES_FIXTURE: &str =
    contract_file!("fixtures/run-configuration-types/run-configuration-types.plugin.json");
const BEFORE_LAUNCH_TASKS_FIXTURE: &str =
    contract_file!("fixtures/before-launch-tasks/before-launch-tasks.plugin.json");
const INVALID_MANIFESTS: &str = contract_file!("fixtures/manifest/invalid-manifests.json");
const TOOL_DOWNLOADS_FIXTURE: &str =
    contract_file!("fixtures/toolchains/tool-downloads.plugin.json");
const AGENTS_FIXTURE: &str = contract_file!("fixtures/agents/agents.plugin.json");
const TERMINAL_AGENT_FIXTURE: &str = contract_file!("fixtures/agents/terminal-agent.plugin.json");
const COMMAND_PLANS: &str = contract_file!("fixtures/languages/command-plans.json");

fn fixture(name: &str) -> Value {
    let source = match name {
        "language-packaged-server.plugin.json" => PHP_FIXTURE,
        "language-system-command.plugin.json" => GO_FIXTURE,
        "hello-lithe.plugin.json" => HELLO_FIXTURE,
        "web-panel.plugin.json" => WEB_PANEL_FIXTURE,
        "native-terminal.plugin.json" => contract_file!("fixtures/ui/native-terminal.plugin.json"),
        "native-panel.plugin.json" => contract_file!("fixtures/ui/native-panel.plugin.json"),
        "process-view.plugin.json" => contract_file!("fixtures/ui/process-view.plugin.json"),
        "new-items.plugin.json" => contract_file!("fixtures/ui/new-items.plugin.json"),
        "custom-editor.plugin.json" => contract_file!("fixtures/ui/custom-editor.plugin.json"),
        "file-menu.plugin.json" => contract_file!("fixtures/ui/file-menu.plugin.json"),
        "commit-actions.plugin.json" => contract_file!("fixtures/ui/commit-actions.plugin.json"),
        "native-settings.plugin.json" => contract_file!("fixtures/ui/native-settings.plugin.json"),
        "native-dependencies.plugin.json" => {
            contract_file!("fixtures/ui/native-dependencies.plugin.json")
        }
        "node-runtime.plugin.json" => NODE_RUNTIME_FIXTURE,
        "language-server-untrusted.plugin.json" => UNTRUSTED_SERVER_FIXTURE,
        "build-toolchains.plugin.json" => BUILD_TOOLCHAINS_FIXTURE,
        "publisher-bundled.plugin.json" => PUBLISHER_BUNDLED_FIXTURE,
        "build-static-file.plugin.json" => CARGO_BUILD_FIXTURE,
        "build-command-stdout.plugin.json" => GO_BUILD_FIXTURE,
        "build-command-output-file.plugin.json" => GRADLE_BUILD_FIXTURE,
        "build-provider.plugin.json" => GRADLE_PROVIDER_FIXTURE,
        "build-provider-language-server.plugin.json" => MIX_PROVIDER_FIXTURE,
        "settings.plugin.json" => SETTINGS_FIXTURE,
        "backend.plugin.json" => BACKEND_FIXTURE,
        "backend-workspace.plugin.json" => WORKSPACE_BACKEND_FIXTURE,
        "command-backend.plugin.json" => COMMAND_BACKEND_FIXTURE,
        "editor-view-ai-generate.plugin.json" => EDITOR_VIEW_AI_FIXTURE,
        "recent-projects-import.plugin.json" => RECENT_PROJECTS_IMPORT_FIXTURE,
        "extension-point.plugin.json" => EXTENSION_POINT_FIXTURE,
        "extension.plugin.json" => EXTENSION_FIXTURE,
        "plugin-functions-exporter.plugin.json" => FUNCTION_EXPORTER_FIXTURE,
        "plugin-functions-caller.plugin.json" => FUNCTION_CALLER_FIXTURE,
        "debug-adapter.plugin.json" => DEBUG_ADAPTER_FIXTURE,
        "debug-adapter-language-server.plugin.json" => DEBUG_ADAPTER_LANGUAGE_SERVER_FIXTURE,
        "debug-adapter-remote-attach.plugin.json" => DEBUG_ADAPTER_REMOTE_ATTACH_FIXTURE,
        "debug-adapter-features.plugin.json" => DEBUG_ADAPTER_FEATURES_FIXTURE,
        "tool-reference-launch.plugin.json" => TOOL_REFERENCE_FIXTURE,
        "language-grammar.plugin.json" => GRAMMAR_FIXTURE,
        "language-server-backend-launch.plugin.json" => LANGUAGE_SERVER_BACKEND_FIXTURE,
        "editor-providers.plugin.json" => EDITOR_PROVIDERS_FIXTURE,
        "project-generator.plugin.json" => PROJECT_GENERATOR_FIXTURE,
        "project-generator-tool-field.plugin.json" => PROJECT_GENERATOR_TOOL_FIXTURE,
        "command-installer.plugin.json" => COMMAND_INSTALLER_FIXTURE,
        "command-installer-download.plugin.json" => COMMAND_INSTALLER_DOWNLOAD_FIXTURE,
        "command-installer-build.plugin.json" => COMMAND_INSTALLER_BUILD_FIXTURE,
        "command-installer-agent.plugin.json" => COMMAND_INSTALLER_AGENT_FIXTURE,
        "run-configuration-types.plugin.json" => RUN_CONFIGURATION_TYPES_FIXTURE,
        "before-launch-tasks.plugin.json" => BEFORE_LAUNCH_TASKS_FIXTURE,
        "agents.plugin.json" => AGENTS_FIXTURE,
        "terminal-agent.plugin.json" => TERMINAL_AGENT_FIXTURE,
        "tool-downloads.plugin.json" => TOOL_DOWNLOADS_FIXTURE,
        other => panic!("unknown fixture {other}"),
    };
    serde_json::from_str(source).expect("fixture manifest is JSON")
}

fn validate(manifest: Value) -> Value {
    validate_command(json!({ "manifest": manifest })).expect("payload is well formed")
}

#[test]
fn contract_fixtures_and_official_plugins_validate() {
    for source in [
        PHP_FIXTURE,
        GO_FIXTURE,
        HELLO_FIXTURE,
        WEB_PANEL_FIXTURE,
        NODE_RUNTIME_FIXTURE,
        UNTRUSTED_SERVER_FIXTURE,
        PUBLISHER_BUNDLED_FIXTURE,
        BACKEND_FIXTURE,
        WORKSPACE_BACKEND_FIXTURE,
        COMMAND_BACKEND_FIXTURE,
        EDITOR_VIEW_AI_FIXTURE,
        RECENT_PROJECTS_IMPORT_FIXTURE,
        FUNCTION_EXPORTER_FIXTURE,
        FUNCTION_CALLER_FIXTURE,
        DEBUG_ADAPTER_FIXTURE,
        DEBUG_ADAPTER_REMOTE_ATTACH_FIXTURE,
        DEBUG_ADAPTER_FEATURES_FIXTURE,
        TOOL_REFERENCE_FIXTURE,
        GRAMMAR_FIXTURE,
        EDITOR_ACTIONS_FIXTURE,
        LANGUAGE_SERVER_BACKEND_FIXTURE,
        EDITOR_PROVIDERS_FIXTURE,
        PROJECT_GENERATOR_TOOL_FIXTURE,
        COMMAND_INSTALLER_FIXTURE,
        COMMAND_INSTALLER_DOWNLOAD_FIXTURE,
        COMMAND_INSTALLER_AGENT_FIXTURE,
        RUN_CONFIGURATION_TYPES_FIXTURE,
        BEFORE_LAUNCH_TASKS_FIXTURE,
        AGENTS_FIXTURE,
        TERMINAL_AGENT_FIXTURE,
    ] {
        let outcome = validate(serde_json::from_str(source).unwrap());
        assert_eq!(outcome["status"], "ok", "{outcome}");
    }
}

/// The package cannot grant itself host-seal trust on a host that does not
/// offer `packageTrust`, or downgrade independently installed copies to
/// unsigned/local-only trust.
#[test]
fn bundled_publisher_trust_requires_an_explicit_host_capability() {
    let manifest: Value = serde_json::from_str(PUBLISHER_BUNDLED_FIXTURE).unwrap();
    let mut host = json!({"languages":[0], "languageServers":[0]});
    let refused =
        validate_command(json!({"manifest": manifest, "hostCapabilities": host})).unwrap();
    assert_eq!(refused["error"]["code"], "plugin.api.unsupported");
    assert_eq!(refused["error"]["field"], "requires.packageTrust");
    host["packageTrust"] = json!([0]);
    let accepted =
        validate_command(json!({"manifest": manifest, "hostCapabilities": host})).unwrap();
    assert_eq!(accepted["status"], "ok", "{accepted}");
    assert_eq!(
        accepted["plugin"]["vendor"]["bundledSignatureRequirement"],
        "sameTeamAsHost"
    );

    for (field, value) in [
        ("signatureRequirement", "none"),
        ("signatureRequirement", "sameTeamAsHost"),
        ("bundledSignatureRequirement", "publisherPackage"),
        ("bundledSignatureRequirement", "none"),
    ] {
        let mut bad = manifest.clone();
        bad["vendor"][field] = json!(value);
        assert_eq!(validate(bad)["status"], "rejected", "{field}: {value}");
    }
    let mut unofficial = manifest.clone();
    unofficial["id"] = json!("io.example.fixture");
    assert_eq!(validate(unofficial)["status"], "rejected");
    let mut missing = manifest.clone();
    missing["requires"]
        .as_object_mut()
        .unwrap()
        .remove("packageTrust");
    assert_eq!(validate(missing)["error"]["field"], "requires");
    let mut unused = manifest;
    unused["vendor"]
        .as_object_mut()
        .unwrap()
        .remove("bundledSignatureRequirement");
    assert_eq!(validate(unused)["error"]["field"], "requires.packageTrust");
}

#[test]
fn validation_normalizes_order_and_spelling_without_touching_arguments() {
    let mut manifest = fixture("language-packaged-server.plugin.json");
    manifest["languages"][0]["fileExtensions"] = json!(["PHTML", ".php", "php"]);
    manifest["permissions"] = json!(["process.test", "process.run", "languageServer.launch"]);
    let outcome = validate(manifest);
    let plugin = &outcome["plugin"];
    assert_eq!(
        plugin["languages"][0]["fileExtensions"],
        json!(["php", "phtml"])
    );
    assert_eq!(
        plugin["permissions"],
        json!(["languageServer.launch", "process.run", "process.test"])
    );
    // Argument order is the command line and must survive normalization.
    assert_eq!(
        plugin["executionProviders"][0]["run"]["arguments"],
        json!(["${file}", "${userArguments}"])
    );
}

/// A leading `.` is optional notation only for extensions. In complete file
/// names and project markers it is part of the name, so hidden files such as
/// `.toolrc` keep matching after normalization.
#[test]
fn validation_keeps_the_leading_dot_of_hidden_file_names() {
    let mut manifest = fixture("language-system-command.plugin.json");
    manifest["languages"][0]["fileExtensions"] = json!([".go"]);
    manifest["languages"][0]["fileNames"] = json!([".toolrc"]);
    manifest["languages"][0]["projectFileNames"] = json!(["go.mod", ".env.example"]);
    manifest["executionProviders"][0]["test"]["projectMarkers"] = json!([".toolrc", "go.mod"]);
    let outcome = validate(manifest);
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let language = &outcome["plugin"]["languages"][0];
    assert_eq!(language["fileExtensions"], json!(["go"]));
    assert_eq!(language["fileNames"], json!([".toolrc"]));
    assert_eq!(
        language["projectFileNames"],
        json!([".env.example", "go.mod"])
    );
    assert_eq!(
        outcome["plugin"]["executionProviders"][0]["test"]["projectMarkers"],
        json!([".toolrc", "go.mod"])
    );
}

/// Every host must reject these manifests with the same stable code, so a
/// package refused on one platform is never accepted by the other.
#[test]
fn invalid_manifest_fixtures_report_their_stable_codes() {
    let fixtures: Value = serde_json::from_str(INVALID_MANIFESTS).unwrap();
    for case in fixtures["cases"].as_array().unwrap() {
        let mut manifest = fixture(case["base"].as_str().unwrap());
        for edit in case["edits"].as_array().unwrap() {
            apply_edit(&mut manifest, edit);
        }
        let outcome = validate(manifest);
        assert_eq!(outcome["status"], "rejected", "{}: {outcome}", case["name"]);
        assert_eq!(
            outcome["error"]["code"], case["expectedCode"],
            "{}: {outcome}",
            case["name"]
        );
        if let Some(field) = case.get("expectedField") {
            assert_eq!(
                &outcome["error"]["field"], field,
                "{}: {outcome}",
                case["name"]
            );
        }
    }
}

/// The install review shows every form an agent runs, every directory its
/// session sources read and every configuration path the agent library
/// reads or changes, so the user sees them before installing.
#[test]
fn agents_are_reviewed_programs() {
    let review = |name: &str| {
        let outcome = lithe_plugin_marketplace::install_review_command(json!({
            "manifest": fixture(name),
        }))
        .expect("payload is well formed");
        outcome["review"]["programs"].as_array().unwrap().clone()
    };
    let programs: Vec<Value> = review("agents.plugin.json")
        .iter()
        .filter(|program| {
            matches!(
                program["kind"].as_str(),
                Some("agent")
                    | Some("agentLatestVersion")
                    | Some("agentSessions")
                    | Some("agentConfiguration")
            )
        })
        .cloned()
        .collect();
    assert_eq!(
        programs,
        vec![
            json!({"kind": "agent", "agentID": "example", "tool": "example-agent", "form": "native", "launchFunction": "example.launch"}),
            json!({"kind": "agent", "agentID": "example", "tool": "example-agent", "form": "terminal", "arguments": [], "resumeArguments": ["--resume", "${sessionID}"]}),
            json!({"kind": "agent", "agentID": "example", "tool": "example-agent", "form": "update", "arguments": ["update"]}),
            json!({
                "kind": "agentConfiguration",
                "agentID": "example",
                "tool": "example-agent",
                "files": [{"id": "main", "roots": ["${userHome}/.example/config.json"]}],
                "editable": true,
                "instructions": ["${env:EXAMPLE_HOME}/INSTRUCTIONS.md", "${userHome}/.example/INSTRUCTIONS.md"],
                "skills": ["${userHome}/.example/skills"],
                "providers": {
                    "operations": ["addProvider", "updateProvider", "removeProvider", "setModel", "setEffort", "setSpeed", "setModelMenu", "setProviderModels", "setProvider"],
                    "probes": ["fetchModels", "testConnection"],
                    "editsHeaders": true
                },
                "mcpServers": {"transports": ["stdio", "http"], "fields": ["environment", "headers", "enabled", "disabledTools"]},
                "hooks": {"events": {
                    "turn-end": {"event": "TurnEnded"},
                    "before-tool": {"event": "ToolStarting", "matchers": {"shell": "shell_exec", "edit": "file_write|file_patch"}},
                    "after-tool": {"event": "ToolFinished", "matchers": {"shell": "shell_exec", "edit": "file_write|file_patch"}},
                    "session-start": {"event": "SessionOpened", "matchers": {"startup": "new", "resume": "resumed"}}
                }},
                "subagents": {"roots": ["${userHome}/.example/agents"], "extension": "md"},
                "commands": {"roots": ["${userHome}/.example/commands"], "extension": "md"},
                "rules": {"roots": ["${userHome}/.example/rules"], "extension": "md"}
            }),
            json!({"kind": "agentLatestVersion", "agentID": "example", "tool": "example-agent", "function": "example.latestVersion"}),
            json!({
                "kind": "agentSessions",
                "agentID": "example",
                "tool": "example-agent",
                "source": "projects",
                "roots": ["${env:EXAMPLE_HOME}/sessions", "${userHome}/.example/sessions"],
                "include": ["**/*.jsonl"]
            }),
        ]
    );

    let forms: Vec<Value> = review("terminal-agent.plugin.json")
        .into_iter()
        .filter(|program| program["kind"] == "agent")
        .collect();
    assert_eq!(
        forms,
        vec![
            json!({"kind": "agent", "agentID": "example", "tool": "example-agent", "form": "terminal", "arguments": ["--interactive"]})
        ]
    );
}

/// The command-installer commands answer the golden cases for this host's
/// platform; `lithe-plugin-manifest` checks the same cases for every
/// platform.
#[test]
fn command_installer_fixtures_match_on_this_host() {
    let plans: Value = serde_json::from_str(COMMAND_INSTALLER_PLANS).unwrap();
    let platform = if cfg!(windows) { "windows" } else { "unix" };
    for case in plans["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let specific = &case["platforms"][platform];
        let plugin = case.get("plugin").unwrap_or(&plans["plugin"]);
        let mut payload = json!({ "manifest": fixture(plugin.as_str().unwrap()) });
        for source in [&case["payload"], &specific["payload"]] {
            for (field, value) in source.as_object().into_iter().flatten() {
                payload[field] = value.clone();
            }
        }
        for edit in case["manifestEdits"].as_array().into_iter().flatten() {
            let pointer = edit["path"].as_str().unwrap();
            *payload["manifest"].pointer_mut(pointer).unwrap() = edit["value"].clone();
        }
        let outcome = match case["operation"].as_str().unwrap() {
            "requirements" => command_installer_requirements_command(payload),
            "plan" => command_installer_plan_command(payload),
            "defaultDirectory" => command_installer_default_directory_command(payload),
            other => panic!("unknown operation {other}"),
        }
        .expect("payload is well formed");
        let expected = if specific.get("expected").is_some() {
            &specific["expected"]
        } else {
            &case["expected"]
        };
        if expected["status"] == "rejected" {
            assert_eq!(outcome["status"], "rejected", "{name}: {outcome}");
            assert_eq!(
                outcome["error"]["code"], expected["code"],
                "{name}: {outcome}"
            );
            assert_eq!(
                outcome["error"]["field"], expected["field"],
                "{name}: {outcome}"
            );
        } else {
            assert_eq!(&outcome, expected, "{name}");
        }
    }
}

/// The install review shows everything an installer runs, so changing its
/// arguments or targets is a new program the user approves again.
#[test]
fn command_installers_are_reviewed_programs() {
    let programs = |manifest: Value| {
        let outcome = lithe_plugin_marketplace::install_review_command(json!({
            "manifest": manifest,
        }))
        .expect("payload is well formed");
        outcome["review"]["programs"].as_array().unwrap().clone()
    };
    let manifest = fixture("command-installer.plugin.json");
    let before = programs(manifest.clone());
    let installers: Vec<&Value> = before
        .iter()
        .filter(|program| program["kind"] == "commandInstaller")
        .collect();
    assert_eq!(installers.len(), 2);
    assert!(installers
        .iter()
        .all(|item| item.get("buildProvider").is_none()));
    let build = programs(fixture("command-installer-build.plugin.json"));
    assert!(build
        .iter()
        .any(|item| item["kind"] == "commandInstaller" && item["buildProvider"] == true));
    assert_eq!(installers[0]["installer"], "sample-dap");
    assert_eq!(installers[1]["timeoutSeconds"], 300);
    let mut changed = manifest;
    changed["commandInstallers"][0]["arguments"] = json!(["install", "example.org/other@latest"]);
    assert_ne!(programs(changed), before);
}

/// A download installer's review entry shows every archive it may fetch, so
/// a new URL or digest is a new program the user approves again; it runs no
/// tool, so the entry has no tool or arguments.
#[test]
fn download_installers_are_reviewed_programs() {
    let programs = |manifest: Value| {
        let outcome = lithe_plugin_marketplace::install_review_command(json!({
            "manifest": manifest,
        }))
        .expect("payload is well formed");
        outcome["review"]["programs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|program| program["kind"] == "commandInstaller")
            .cloned()
            .collect::<Vec<_>>()
    };
    let manifest = fixture("command-installer-download.plugin.json");
    let before = programs(manifest.clone());
    assert_eq!(before.len(), 1);
    let program = &before[0];
    assert_eq!(program["installer"], "sample-lldb");
    assert_eq!(program["timeoutSeconds"], 900);
    assert!(program.get("tool").is_none() && program.get("arguments").is_none());
    let artifacts = program["download"]["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 3);
    // The review lists the digest Core checks, in lowercase.
    let macos = artifacts
        .iter()
        .find(|artifact| artifact["os"] == "macos")
        .unwrap();
    assert_eq!(
        macos["sha256"],
        "2f114a990e1b368dd1dbd33c80c0e719767af2d228391ec0df0571c957f9ac91"
    );
    for (pointer, value) in [
        (
            "/commandInstallers/0/download/artifacts/0/url",
            json!("https://downloads.example.org/other.zip"),
        ),
        (
            "/commandInstallers/0/download/artifacts/1/sha256",
            json!("0".repeat(64)),
        ),
        ("/commandInstallers/0/download/version", json!("1.2.4")),
    ] {
        let mut changed = manifest.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert_ne!(programs(changed), before, "{pointer}");
    }
}

/// A host that declares `commandInstallers` 0 does not know download
/// installers, so it refuses a plugin that needs them before installing it.
#[test]
fn download_installers_need_a_host_with_version_1() {
    let manifest = fixture("command-installer-download.plugin.json");
    let host = json!({ "commandInstallers": [0], "debugAdapters": [0], "languages": [0] });
    let refused = validate_command(json!({ "manifest": manifest, "hostCapabilities": host }))
        .expect("payload is well formed");
    assert_eq!(
        refused["error"]["code"], "plugin.api.unsupported",
        "{refused}"
    );
    assert_eq!(refused["error"]["field"], "requires.commandInstallers");
    let host = json!({ "commandInstallers": [0, 1], "debugAdapters": [0], "languages": [0] });
    let accepted = validate_command(json!({ "manifest": manifest, "hostCapabilities": host }))
        .expect("payload is well formed");
    assert_eq!(accepted["status"], "ok", "{accepted}");
}

/// A malformed request is a Core failure, not a rejection.
#[test]
fn command_installer_requests_decode_strictly() {
    let manifest = fixture("command-installer.plugin.json");
    assert!(command_installer_plan_command(
        json!({ "manifest": manifest, "installerID": "sample-ls", "target": "elsewhere" })
    )
    .is_err());
    assert!(command_installer_default_directory_command(
        json!({ "manifest": manifest, "installerID": "sample-ls" })
    )
    .is_err());
    // A platform names a supported pair by its two fields and nothing else.
    let manifest = fixture("command-installer-download.plugin.json");
    assert!(command_installer_plan_command(json!({
        "manifest": manifest,
        "installerID": "sample-lldb",
        "target": "managed",
        "platform": { "os": "macos" }
    }))
    .is_err());
    assert!(command_installer_requirements_command(json!({
        "manifest": manifest,
        "platform": { "os": "macos", "arch": "arm64", "libc": "musl" }
    }))
    .is_err());
}

#[test]
fn command_plan_fixtures_match_golden_expansions() {
    let fixtures: Value = serde_json::from_str(COMMAND_PLANS).unwrap();
    for case in fixtures["cases"].as_array().unwrap() {
        let mut payload = json!({
            "manifest": fixture(case["plugin"].as_str().unwrap()),
            "request": case["request"],
        });
        if let Some(arguments) = case.get("manifestArguments") {
            payload["manifest"]["languageServers"][0]["arguments"] = arguments.clone();
        }
        // A launch plan selects its process by language or by build system.
        for key in ["languageID", "buildSystemID"] {
            if let Some(value) = case.get(key) {
                payload[key] = value.clone();
            }
        }
        let outcome = match case["operation"].as_str().unwrap() {
            "runPlan" => run_plan_command(payload),
            "discoverTests" => discover_tests_command(payload),
            "testPlan" => test_plan_command(payload),
            "languageServerLaunchPlan" => language_server_launch_plan_command(payload),
            other => panic!("unknown operation {other}"),
        }
        .expect("payload is well formed");
        let expected = &case["expected"];
        if expected["status"] == "rejected" {
            assert_eq!(outcome["status"], "rejected", "{}: {outcome}", case["name"]);
            assert_eq!(
                outcome["error"]["code"], expected["code"],
                "{}: {outcome}",
                case["name"]
            );
        } else {
            assert_eq!(&outcome, expected, "{}", case["name"]);
        }
    }
}

/// `${...}` in a language-server argument is a launch variable: the plan
/// expands it, and `${pluginDir}` must be followed by a path inside the
/// package.
#[test]
fn language_server_arguments_expand_launch_variables() {
    let mut manifest = fixture("language-packaged-server.plugin.json");
    manifest["languageServers"][0]["arguments"] =
        json!(["--stdio", "--config=${pluginDir}/config/server.json"]);
    assert_eq!(validate(manifest.clone())["status"], "ok");
    let outcome = language_server_launch_plan_command(json!({
        "manifest": manifest,
        "languageID": "php",
        "request": {
            "pluginDirectory": "/plugins/php",
            "stateDirectory": "/state/php",
            "workspaceStateDirectory": "/state/php/workspace",
            "projectCodeAllowed": true,
            "architecture": "arm64"
        }
    }))
    .expect("payload is well formed");
    assert_eq!(
        outcome["plan"]["arguments"],
        json!(["--stdio", "--config=/plugins/php/config/server.json"])
    );
    assert!(
        outcome["plan"]["requiredPackagePaths"]
            .as_array()
            .unwrap()
            .contains(&json!("config/server.json")),
        "{outcome}"
    );

    let mut bare = fixture("language-packaged-server.plugin.json");
    bare["languageServers"][0]["arguments"] = json!(["--stdio", "--log=${pluginDir}"]);
    assert_eq!(validate(bare)["error"]["code"], "plugin.template.invalid");
}

/// The validation probe runs before the host has read the plugin's settings,
/// so it cannot depend on one.
#[test]
fn validation_probe_cannot_use_settings() {
    let mut manifest = fixture("language-system-command.plugin.json");
    manifest["requires"]["settings"] = json!(0);
    manifest["settings"] = json!([
        { "id": "verbose", "type": "boolean", "title": "Verbose", "default": false }
    ]);
    manifest["languageServers"][0]["validationArguments"] =
        json!(["version", "${setting:verbose}"]);
    let outcome = validate(manifest.clone());
    assert_eq!(outcome["status"], "rejected", "{outcome}");
    assert_eq!(outcome["error"]["code"], "plugin.template.invalid");

    // The same setting is fine where the server starts.
    manifest["languageServers"][0]["validationArguments"] = json!(["version"]);
    manifest["languageServers"][0]["arguments"] = json!(["-verbose=${setting:verbose}"]);
    assert_eq!(validate(manifest)["status"], "ok");
}

/// A setting declaration is part of the normalized manifest, ordered by ID so
/// every host shows and stores the same list.
#[test]
fn settings_are_normalized_in_identifier_order() {
    let outcome = validate(fixture("node-runtime.plugin.json"));
    let ids: Vec<&str> = outcome["plugin"]["settings"]
        .as_array()
        .expect("normalized manifest lists the settings")
        .iter()
        .map(|setting| setting["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["heapMB", "logLevel", "telemetry"]);
}

/// A runtime launch names a tool definition the manifest lists in
/// `requiresTools`; the host adds no runtime of its own.
#[test]
fn runtime_launch_names_a_listed_tool() {
    let mut manifest = fixture("node-runtime.plugin.json");
    manifest["languageServers"][0]["launch"]["tool"] = json!("java");
    let unlisted = validate(manifest.clone());
    assert_eq!(unlisted["status"], "rejected", "{unlisted}");
    assert_eq!(unlisted["error"]["code"], "plugin.runtime.undeclared");
    assert!(
        unlisted["error"]["field"]
            .as_str()
            .unwrap()
            .ends_with("launch.tool"),
        "{unlisted}"
    );

    manifest["requiresTools"] = json!(["java"]);
    assert_eq!(validate(manifest)["status"], "ok");
}

/// A host that sends its capabilities refuses only the plugins that need a
/// capability it does not offer; a plugin without build systems never depends
/// on them.
#[test]
fn a_host_refuses_only_plugins_that_need_a_capability_it_does_not_offer() {
    let mix = fixture("build-provider-language-server.plugin.json");
    let outcome = validate(mix.clone());
    assert_eq!(outcome["status"], "ok", "{outcome}");
    assert_eq!(
        outcome["plugin"]["requires"],
        json!({ "buildProviders": 0, "buildSystems": 0, "languageServers": 0, "languages": 0 })
    );

    let validate_on = |manifest: &Value, host: &Value| {
        validate_command(json!({ "manifest": manifest, "hostCapabilities": host }))
            .expect("payload is well formed")
    };
    let language_only = fixture("language-packaged-server.plugin.json");
    let host_without_builds = json!({
        "executionProviders": [0], "languageServers": [0], "languages": [0]
    });
    assert_eq!(
        validate_on(&language_only, &host_without_builds)["status"],
        "ok"
    );

    let refused = validate_on(&mix, &host_without_builds);
    assert_eq!(refused["status"], "rejected", "{refused}");
    assert_eq!(refused["error"]["code"], "plugin.api.unsupported");
    assert_eq!(refused["error"]["field"], "requires.buildProviders");

    let mut host_with_builds = host_without_builds.clone();
    host_with_builds["buildSystems"] = json!([0]);
    host_with_builds["buildProviders"] = json!([0]);
    assert_eq!(validate_on(&mix, &host_with_builds)["status"], "ok");
}

/// Provider orchestration is independent of declarative build commands and
/// process launching, including when the provider shares a language server.
#[test]
fn build_providers_require_their_own_host_capability() {
    let mut host = json!({
        "buildSystems": [0], "languageServers": [0], "languages": [0], "settings": [0]
    });
    let template = validate_command(json!({
        "manifest": fixture("build-static-file.plugin.json"), "hostCapabilities": host
    }))
    .unwrap();
    assert_eq!(template["status"], "ok", "{template}");

    for (name, build_system_id) in [
        ("build-provider.plugin.json", "gradle"),
        ("build-provider-language-server.plugin.json", "mix"),
    ] {
        let manifest = fixture(name);
        for versions in [None, Some(json!([1])), Some(json!([0]))] {
            host.as_object_mut().unwrap().remove("buildProviders");
            if let Some(versions) = versions {
                host["buildProviders"] = versions;
            }
            let outcome = validate_command(json!({
                "manifest": manifest, "hostCapabilities": host
            }))
            .unwrap();
            if host["buildProviders"] == json!([0]) {
                assert_eq!(outcome["status"], "ok", "{name}: {outcome}");
            } else {
                assert_eq!(outcome["status"], "rejected", "{name}: {outcome}");
                assert_eq!(outcome["error"]["code"], "plugin.api.unsupported");
                assert_eq!(outcome["error"]["field"], "requires.buildProviders");
            }
        }
        // Tooling without a host table may validate and plan what Core supports.
        let outcome = validate(manifest.clone());
        assert_eq!(outcome["status"], "ok", "{name}: {outcome}");
        let launch = language_server_launch_plan_command(json!({
            "manifest": manifest,
            "buildSystemID": build_system_id,
            "request": {
                "pluginDirectory": "/plugins/provider",
                "stateDirectory": "/state/provider",
                "workspaceStateDirectory": "/state/provider/workspace",
                "projectCodeAllowed": true,
                "architecture": "arm64"
            }
        }))
        .unwrap();
        assert_eq!(launch["status"], "ok", "{name}: {launch}");
        assert_eq!(
            launch["plan"]["buildProvider"]["buildSystemID"],
            build_system_id
        );
    }
}

/// The install review must show a change to anything that decides what a
/// runtime-launched server executes, including the code it is told to load
/// through its initialization options.
#[test]
fn runtime_launch_and_initialization_options_are_reviewed_programs() {
    let outcome = lithe_plugin_marketplace::install_review_command(json!({
        "manifest": fixture("publisher-bundled.plugin.json"),
    }))
    .expect("payload is well formed");
    let programs = outcome["review"]["programs"].as_array().unwrap();
    let server = programs
        .iter()
        .find(|program| program["kind"] == "runtimeLanguageServer")
        .expect("the runtime launch is listed");
    assert_eq!(server["entry"], "server.jar");
    // The runtime the plugin ships is reviewed as part of its program; it is
    // not a runtime the host is asked to provide.
    assert_eq!(server["packagedRuntime"], "runtime/${arch}/bin/java");
    assert!(programs.iter().all(|program| program["kind"] != "runtime"));

    let outcome = lithe_plugin_marketplace::install_review_command(json!({
        "manifest": fixture("node-runtime.plugin.json"),
    }))
    .expect("payload is well formed");
    assert!(outcome["review"]["programs"]
        .as_array()
        .unwrap()
        .contains(&json!({
            "kind": "runtime", "tool": "node", "minimumVersion": "18.17"
        })));
}

#[test]
fn malformed_payload_is_a_core_failure_not_a_rejection() {
    assert!(run_plan_command(json!({ "manifest": {} })).is_err());
    assert!(validate_command(json!("plugin.json")).is_err());
    assert!(language_server_launch_plan_command(json!({ "manifest": {} })).is_err());
}

fn apply_edit(manifest: &mut Value, edit: &Value) {
    let path = edit["path"].as_str().unwrap();
    let (parent_path, key) = path.rsplit_once('/').unwrap();
    let parent = manifest
        .pointer_mut(parent_path)
        .unwrap_or_else(|| panic!("missing edit parent {parent_path}"));
    match edit["op"].as_str().unwrap() {
        "set" => match parent {
            Value::Object(object) => {
                object.insert(key.to_string(), edit["value"].clone());
            }
            Value::Array(array) => array[key.parse::<usize>().unwrap()] = edit["value"].clone(),
            _ => panic!("edit parent {parent_path} is not a container"),
        },
        "remove" => {
            parent.as_object_mut().unwrap().remove(key);
        }
        other => panic!("unknown edit op {other}"),
    }
}

/// Data-only UI must activate by stable identity, normalize presentation order,
/// and stay unable to invoke a foreign window or inject executable content.
#[test]
fn ui_contributions_are_normalized_without_interpreting_text() {
    let mut manifest = fixture("hello-lithe.plugin.json");
    manifest["ui"]["commands"][0]["placements"] =
        json!(["menu", "toolbar", "menu", "commandPalette"]);
    manifest["ui"]["toolWindows"][0]["text"] = json!("<script>not executable</script>");
    let outcome = validate(manifest);
    assert_eq!(outcome["status"], "ok", "{outcome}");
    assert_eq!(
        outcome["plugin"]["ui"]["commands"][0]["placements"],
        json!(["commandPalette", "toolbar", "menu"])
    );
    assert_eq!(
        outcome["plugin"]["ui"]["toolWindows"][0]["text"],
        "<script>not executable</script>"
    );
    for placement in ["left", "bottom", "right"] {
        let mut manifest = fixture("hello-lithe.plugin.json");
        manifest["ui"]["toolWindows"][0]["placement"] = json!(placement);
        let result = validate(manifest);
        assert_eq!(result["status"], "ok", "{result}");
        assert_eq!(
            result["plugin"]["ui"]["toolWindows"][0]["placement"],
            placement
        );
    }
}

/// A plugin may bring its own page instead of literal text. The page is a
/// package file behind its own consent, and a host that does not offer `ui`
/// never receives it, so it cannot fall back to showing the page as text.
#[test]
fn web_tool_windows_need_a_host_that_offers_ui_and_a_package_page() {
    let outcome = validate(fixture("web-panel.plugin.json"));
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let windows = &outcome["plugin"]["ui"]["toolWindows"];
    assert_eq!(windows[0]["id"], "dev.lithe.fixture.web-panel.notes");
    assert!(windows[0].get("web").is_none());
    assert_eq!(windows[1]["web"], json!({ "entry": "ui/index.html" }));
    assert!(windows[1].get("text").is_none());
    assert_eq!(
        outcome["plugin"]["permissions"],
        json!(["ui.contribute", "ui.web"])
    );

    let validate_on = |host: Value| {
        validate_command(json!({
            "manifest": fixture("web-panel.plugin.json"),
            "hostCapabilities": host,
        }))
        .expect("payload is well formed")
    };
    let without_ui = validate_on(json!({ "languages": [0] }));
    assert_eq!(without_ui["status"], "rejected", "{without_ui}");
    assert_eq!(without_ui["error"]["code"], "plugin.api.unsupported");
    assert_eq!(without_ui["error"]["field"], "requires.ui");
    assert_eq!(validate_on(json!({ "ui": [0] }))["status"], "ok");

    for entry in [
        "index.html",
        "ui/pages/tree.html",
        "ui/index.htm",
        "../index.html",
        "/ui/index.html",
        "ui//index.html",
        "ui/./index.html",
        "https://example.com/index.html",
        "ui/index.html#x",
    ] {
        let mut manifest = fixture("web-panel.plugin.json");
        manifest["ui"]["toolWindows"][0]["web"]["entry"] = json!(entry);
        let accepted = validate(manifest)["status"] == "ok";
        let expected = matches!(entry, "index.html" | "ui/pages/tree.html");
        assert_eq!(accepted, expected, "{entry}");
    }
}

/// A native library is a distinct capability, never an implicit part of UI.
#[test]
fn native_views_require_host_support_and_can_use_an_optional_backend() {
    for name in ["native-panel.plugin.json", "native-settings.plugin.json"] {
        let mut manifest = fixture(name);
        let host = json!({"ui":[0], "settings":[0], "nativeUI":[0]});
        let admitted =
            validate_command(json!({"manifest":manifest, "hostCapabilities":host})).unwrap();
        assert_eq!(admitted["status"], "ok", "{admitted}");
        assert!(admitted["plugin"].get("backend").is_none());
        for versions in [
            json!({"ui":[0], "settings":[0]}),
            json!({"ui":[0], "settings":[0], "nativeUI":[1]}),
        ] {
            let request = json!({"manifest":manifest,"hostCapabilities":versions});
            for result in [
                validate_command(request.clone()).unwrap(),
                lithe_plugin_marketplace::install_review_command(request).unwrap(),
            ] {
                assert_eq!(
                    result["error"]["code"], "plugin.api.unsupported",
                    "{result}"
                );
                assert_eq!(result["error"]["field"], "requires.nativeUI");
            }
        }
        manifest["backend"] = json!({"launch":{"kind":"packaged", "path":"bin/backend"}});
        manifest["requires"]["backend"] = json!(0);
        assert_eq!(
            validate(manifest.clone())["error"]["code"],
            "plugin.permission.undeclared"
        );
        manifest["permissions"] = json!(["ui.contribute", "backend.launch"]);
        let result = validate(manifest);
        assert_eq!(result["status"], "ok", "{result}");
    }
}

/// Native bodies bypass the backend tree/patch decoder on both surfaces.
#[test]
fn native_views_keep_their_pins_in_settings_and_install_review() {
    use lithe_plugin_manifest::{
        apply_result_command, settings_catalog_command, settings_state_command,
    };
    use lithe_plugin_marketplace::install_review_command;

    let settings = fixture("native-settings.plugin.json");
    let owner = json!({"pluginID":settings["id"], "version":settings["version"]});
    let state = settings_state_command(json!({"manifest":settings,"owner":owner})).unwrap();
    let own = &settings["settingRegions"][0]["nativeView"];
    let placed = &settings["settingRegions"][1]["nativeView"];
    assert_eq!(
        state["state"]["region"],
        json!({"id":"general", "keywords":[], "nativeView":own})
    );
    let page = json!({"id":"options", "keywords":["options"], "nativeView":placed});
    assert_eq!(state["state"]["pages"][0]["region"], page);
    let catalog = |enabled: bool| {
        settings_catalog_command(json!({"plugins":[{
            "manifest":settings, "enabled":enabled, "owner":owner
        }]}))
        .unwrap()
    };
    assert_eq!(catalog(true)["pages"][0]["contributors"][0]["region"], page);
    assert_eq!(catalog(false)["pages"], json!([]));

    let mut panel = fixture("native-panel.plugin.json");
    let window = &panel["ui"]["toolWindows"][0];
    let native = window["nativeView"].clone();
    for (manifest, surface) in [
        (&panel, json!({"toolWindowID":window["id"]})),
        (&settings, json!({"settingRegionID":"general"})),
    ] {
        let result =
            apply_result_command(json!({"manifest":manifest,"surface":surface,"result":{}}))
                .unwrap();
        assert_eq!(result["error"]["code"], "plugin.ui.invalidView");
    }
    panel["requires"]["settings"] = json!(0);
    panel["settingRegions"] = json!([{"id":"same", "nativeView":native}]);
    let first = install_review_command(json!({"manifest":panel})).unwrap();
    let approved = &first["review"]["programs"];
    assert_eq!(
        *approved,
        json!([{"kind":"nativeView", "library":native["library"], "sha256":native["sha256"]}])
    );
    let review = |manifest: &Value| {
        install_review_command(json!({"manifest":manifest,"approvedPrograms":approved})).unwrap()
    };
    for limit in [1, 64, 65, 256] {
        panel["settingRegions"][0]["nativeView"]["maxPending"] = json!(limit);
        assert_eq!(review(&panel)["review"]["programs"], *approved);
    }
    assert_eq!(review(&panel)["review"]["newPrograms"], json!([]));
    panel["settingRegions"][0]["nativeView"] = own.clone();
    let changed = review(&panel);
    assert_eq!(changed["review"]["newPrograms"][0]["sha256"], own["sha256"]);
    panel["ui"]["toolWindows"][0]["nativeView"]["sha256"] = json!("a".repeat(64));
    assert_eq!(
        review(&panel)["review"]["newPrograms"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn native_views_reject_nonportable_libraries_malformed_pins_and_mixed_bodies() {
    let panel = fixture("native-panel.plugin.json");
    for path in [
        "",
        ".dll",
        "lib/.so",
        "../x.so",
        "lib/./x.dll",
        "lib//x.dll",
        "lib/../x.dylib",
        "/x.so",
        "C:/x.dll",
        "lib\\x.dll",
        "lib/x.so:stream",
        "lib/NUL.dll",
        "lib./x.so",
        "lib/x\n.so",
        "lib/%2e%2e/x.so",
        "https://example.org/x.so",
        "lib/${arch}/x.dll",
        "x.so.1",
        &format!("{}.so", "a".repeat(254)),
    ] {
        let mut invalid = panel.clone();
        invalid["ui"]["toolWindows"][0]["nativeView"]["library"] = json!(path);
        assert_eq!(
            validate(invalid)["error"]["field"],
            "ui.toolWindows[0].nativeView.library",
            "{path}"
        );
    }
    for hash in [
        "0".repeat(63),
        "f".repeat(65),
        "g".repeat(64),
        "A".repeat(64),
    ] {
        let mut invalid = panel.clone();
        invalid["ui"]["toolWindows"][0]["nativeView"]["sha256"] = json!(hash);
        assert_eq!(
            validate(invalid)["error"]["field"],
            "ui.toolWindows[0].nativeView.sha256"
        );
    }
    for (key, body) in [
        ("text", json!("")),
        ("web", json!({"entry":"ui/index.html"})),
        ("view", json!({"function":"draw"})),
    ] {
        let mut invalid = panel.clone();
        invalid["ui"]["toolWindows"][0][key] = body;
        assert_eq!(validate(invalid)["error"]["field"], "ui.toolWindows[0]");
    }
    let mut missing_event = panel;
    missing_event["activationEvents"] = json!([]);
    assert_eq!(
        validate(missing_event)["error"]["code"],
        "plugin.activation.invalid"
    );
}

/// Declared dependencies are part of what a native load runs: projections keep
/// them, install review pins them, and a changed dependency needs a new
/// approval. A view without them stays exactly as before.
#[test]
fn native_view_dependencies_stay_pinned_in_projections_and_install_review() {
    use lithe_plugin_manifest::settings_state_command;
    use lithe_plugin_marketplace::install_review_command;

    let mut panel = fixture("native-dependencies.plugin.json");
    assert_eq!(validate(panel.clone())["status"], "ok");
    let native = panel["ui"]["toolWindows"][0]["nativeView"].clone();

    // A settings region projects the declaration unchanged, dependencies
    // included.
    panel["requires"]["settings"] = json!(0);
    panel["settingRegions"] = json!([{"id":"general", "nativeView":native}]);
    let owner = json!({"pluginID":panel["id"], "version":panel["version"]});
    let state = settings_state_command(json!({"manifest":panel, "owner":owner})).unwrap();
    assert_eq!(
        state["state"]["region"],
        json!({"id":"general", "keywords":[], "nativeView":native})
    );

    let first = install_review_command(json!({"manifest": panel})).unwrap();
    let programs = first["review"]["programs"].as_array().unwrap().clone();
    assert_eq!(programs.len(), 1, "{programs:?}");
    assert_eq!(programs[0]["kind"], "nativeView");
    assert_eq!(programs[0]["library"], native["library"]);
    assert_eq!(programs[0]["sha256"], native["sha256"]);
    assert_eq!(programs[0]["dependencies"], native["dependencies"]);

    let approved = json!(programs);
    let review = |manifest: &Value| {
        install_review_command(json!({"manifest":manifest, "approvedPrograms":approved})).unwrap()
    };
    assert_eq!(review(&panel)["review"]["newPrograms"], json!([]));

    // A changed dependency digest is a new program; the entry pin alone does
    // not cover it.
    let mut changed = panel.clone();
    changed["ui"]["toolWindows"][0]["nativeView"]["dependencies"][1]["sha256"] =
        json!("3".repeat(64));
    let new_programs = review(&changed)["review"]["newPrograms"].clone();
    assert_eq!(new_programs.as_array().unwrap().len(), 1, "{new_programs}");
    assert_eq!(
        new_programs[0]["dependencies"],
        changed["ui"]["toolWindows"][0]["nativeView"]["dependencies"]
    );

    // A view without dependencies is reviewed and projected as before.
    let plain = fixture("native-panel.plugin.json");
    let plain_review = install_review_command(json!({"manifest": plain})).unwrap();
    let plain_program = &plain_review["review"]["programs"][0];
    assert_eq!(
        *plain_program,
        json!({
            "kind":"nativeView",
            "library":plain["ui"]["toolWindows"][0]["nativeView"]["library"],
            "sha256":plain["ui"]["toolWindows"][0]["nativeView"]["sha256"]
        })
    );
}

/// Dependency declarations are refused for the same portable paths and
/// digests as the entry library, and for the shapes a staging host cannot
/// resolve unambiguously.
#[test]
fn native_view_dependencies_reject_unusable_declarations() {
    let panel = fixture("native-dependencies.plugin.json");
    let field = "ui.toolWindows[0].nativeView";
    for path in [
        "",
        ".dll",
        "lib/.so",
        "../x.so",
        "lib/./x.dll",
        "lib//x.dll",
        "/x.so",
        "C:/x.dll",
        "lib\\x.dll",
        "lib/NUL.dll",
        "lib/x.so.1",
        "https://example.org/x.so",
    ] {
        let mut invalid = panel.clone();
        invalid["ui"]["toolWindows"][0]["nativeView"]["dependencies"][0]["library"] = json!(path);
        assert_eq!(
            validate(invalid)["error"]["field"],
            format!("{field}.dependencies[0].library"),
            "{path}"
        );
    }
    for hash in [
        "0".repeat(63),
        "f".repeat(65),
        "g".repeat(64),
        "A".repeat(64),
    ] {
        let mut invalid = panel.clone();
        invalid["ui"]["toolWindows"][0]["nativeView"]["dependencies"][1]["sha256"] = json!(hash);
        assert_eq!(
            validate(invalid)["error"]["field"],
            format!("{field}.dependencies[1].sha256")
        );
    }
    // The view's own library is not a dependency of itself.
    let mut own = panel.clone();
    own["ui"]["toolWindows"][0]["nativeView"]["dependencies"][0]["library"] =
        json!("lib/panel.dll");
    assert_eq!(
        validate(own)["error"]["field"],
        format!("{field}.dependencies[0].library")
    );
    // Two dependencies that a host stages beside the entry library must not
    // name the same file, on any platform.
    for duplicate in ["lib/helper.dll", "vendor/Helper.dll"] {
        let mut invalid = panel.clone();
        invalid["ui"]["toolWindows"][0]["nativeView"]["dependencies"][1]["library"] =
            json!(duplicate);
        assert_eq!(
            validate(invalid)["error"]["field"],
            format!("{field}.dependencies[1].library"),
            "{duplicate}"
        );
    }
    let mut many = panel.clone();
    let libraries: Vec<Value> = (0..33)
        .map(|index| {
            json!({
                "library": format!("lib/helper{index:02}.dll"),
                "sha256": "1".repeat(64)
            })
        })
        .collect();
    many["ui"]["toolWindows"][0]["nativeView"]["dependencies"] = json!(libraries);
    assert_eq!(
        validate(many)["error"]["field"],
        format!("{field}.dependencies")
    );
    for dependencies in [json!(null), json!([]), json!({"library":"lib/helper.dll"})] {
        let mut invalid = panel.clone();
        invalid["ui"]["toolWindows"][0]["nativeView"]["dependencies"] = dependencies.clone();
        assert_eq!(
            validate(invalid)["error"]["code"],
            "plugin.manifest.invalid",
            "{dependencies}"
        );
    }
    let mut tuple = panel;
    tuple["ui"]["toolWindows"][0]["nativeView"]["dependencies"][0] =
        json!(["lib/helper.dll", "1".repeat(64)]);
    assert_eq!(validate(tuple)["error"]["code"], "plugin.manifest.invalid");
}

/// A plugin backend is a reviewed server process of the plugin itself. It is
/// planned without a workspace, its plan names exactly the host services its
/// permissions grant, and a host that does not run `backend` never gets it.
#[test]
fn plugin_backend_is_planned_without_a_workspace_and_names_its_host_services() {
    let outcome = validate(fixture("backend.plugin.json"));
    assert_eq!(outcome["status"], "ok", "{outcome}");
    assert_eq!(
        outcome["plugin"]["backend"]["launch"],
        json!({ "kind": "packaged", "path": "bin/backend" })
    );

    let plan_for = |manifest: Value, request: Value| {
        language_server_launch_plan_command(json!({
            "manifest": manifest,
            "backend": true,
            "request": request,
        }))
        .expect("payload is well formed")
    };
    let request = json!({
        "pluginDirectory": "/plugins/backend",
        "stateDirectory": "/state/backend",
        "architecture": "arm64"
    });
    let launch = plan_for(fixture("backend.plugin.json"), request.clone());
    assert_eq!(launch["status"], "ok", "{launch}");
    assert_eq!(
        launch["plan"]["launch"],
        json!({ "kind": "packaged", "path": "bin/backend" })
    );
    assert_eq!(
        launch["plan"]["arguments"],
        json!(["--state", "/state/backend"])
    );
    assert_eq!(launch["plan"]["requiredDirectories"], json!(["state"]));
    assert_eq!(
        launch["plan"]["backend"],
        json!({ "hostServices": ["credentials"], "version": 0 })
    );

    // Without credentials.store the session may request no host service.
    let mut manifest = fixture("backend.plugin.json");
    manifest["permissions"] = json!(["backend.launch", "ui.contribute", "ui.web"]);
    let launch = plan_for(manifest, request.clone());
    assert_eq!(
        launch["plan"]["backend"],
        json!({ "hostServices": [], "version": 0 })
    );

    // A plugin without a backend has nothing to start.
    let launch = plan_for(fixture("web-panel.plugin.json"), request.clone());
    assert_eq!(launch["error"]["code"], "plugin.launch.unavailable");

    // A selection names one process only.
    assert!(language_server_launch_plan_command(json!({
        "manifest": fixture("backend.plugin.json"),
        "backend": true,
        "languageID": "php",
        "request": request,
    }))
    .is_err());

    let review = lithe_plugin_marketplace::install_review_command(json!({
        "manifest": fixture("backend.plugin.json"),
    }))
    .expect("payload is well formed");
    assert!(review["review"]["programs"]
        .as_array()
        .unwrap()
        .contains(&json!({
            "kind": "packagedBackend",
            "path": "bin/backend",
            "arguments": ["--state", "${stateDir}"],
            "validationArguments": [],
        })));

    let hosted = |host: Value| {
        validate_command(json!({
            "manifest": fixture("backend.plugin.json"),
            "hostCapabilities": host,
        }))
        .expect("payload is well formed")
    };
    let without_backend = hosted(json!({ "ui": [0] }));
    assert_eq!(without_backend["error"]["code"], "plugin.api.unsupported");
    assert_eq!(without_backend["error"]["field"], "requires.backend");
    assert_eq!(hosted(json!({ "backend": [0], "ui": [0] }))["status"], "ok");
}

/// A `backend` process starts without a page, its plan names the `backend`
/// version so the host may start it on `onWorkspaceOpen`, and
/// `workspace.metadata` grants the `workspace` host service and the
/// `getHostPaths` method grant; a host that does not serve that method drops
/// the grant when it starts the backend. A host that does not offer `backend`
/// refuses the manifest instead of starting a process it would misuse.
#[test]
fn workspace_backend_is_planned_with_its_version_and_workspace_service() {
    let outcome = validate(fixture("backend-workspace.plugin.json"));
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let launch = language_server_launch_plan_command(json!({
        "manifest": fixture("backend-workspace.plugin.json"),
        "backend": true,
        "request": {
            "pluginDirectory": "/plugins/workspace-backend",
            "stateDirectory": "/state/workspace-backend",
            "architecture": "arm64"
        },
    }))
    .expect("payload is well formed");
    assert_eq!(launch["status"], "ok", "{launch}");
    assert_eq!(
        launch["plan"]["backend"],
        json!({
            "hostServices": ["lithe/host/workspace/getHostPaths", "workspace"],
            "version": 0
        })
    );

    let hosted = |host: Value| {
        validate_command(json!({
            "manifest": fixture("backend-workspace.plugin.json"),
            "hostCapabilities": host,
        }))
        .expect("payload is well formed")
    };
    let without_backend = hosted(json!({ "languages": [0] }));
    assert_eq!(without_backend["error"]["code"], "plugin.api.unsupported");
    assert_eq!(without_backend["error"]["field"], "requires.backend");
    assert_eq!(hosted(json!({ "backend": [0] }))["status"], "ok");
}

/// A build-system plugin declaring `onBuildSystem:<id>` needs no page, command
/// or `onWorkspaceOpen` to admit its `backend`: the host activates the backend
/// on demand once workspace detection matches that build system.
#[test]
fn build_system_backend_is_accepted_without_workspace_open_event() {
    let manifest = json!({
        "schemaVersion": 0,
        "id": "dev.lithe.fixture.build-backend",
        "displayName": "Build Backend",
        "version": "1.0.0",
        "pluginAPIVersion": 0,
        "requires": { "backend": 0, "buildSystems": 0 },
        "vendor": { "id": "org.example", "displayName": "Example", "signatureRequirement": "publisherPackage" },
        "permissions": ["backend.launch", "process.build", "workspace.metadata"],
        "activationEvents": ["onBuildSystem:maven"],
        "languages": [],
        "buildSystems": [{
            "id": "maven",
            "displayName": "Maven",
            "detection": { "markers": ["pom.xml"] },
            "invocation": { "executables": [{ "kind": "command", "command": "mvn" }] }
        }],
        "backend": {
            "launch": { "kind": "packaged", "path": "bin/backend" },
            "arguments": ["--state", "${stateDir}"]
        }
    });
    let outcome = validate(manifest.clone());
    assert_eq!(outcome["status"], "ok", "{outcome}");

    let launch = language_server_launch_plan_command(json!({
        "manifest": manifest.clone(),
        "backend": true,
        "request": {
            "pluginDirectory": "/plugins/build-backend",
            "stateDirectory": "/state/build-backend",
            "architecture": "arm64"
        },
    }))
    .expect("payload is well formed");
    assert_eq!(launch["status"], "ok", "{launch}");
    assert_eq!(
        launch["plan"]["backend"],
        json!({
            "hostServices": ["lithe/host/workspace/getHostPaths", "workspace"],
            "version": 0
        })
    );

    let mut missing_event = manifest.clone();
    missing_event["activationEvents"] = json!([]);
    let rejected = validate(missing_event);
    assert_eq!(rejected["status"], "rejected", "{rejected}");
    assert_eq!(rejected["error"]["code"], "plugin.manifest.invalid");
    assert_eq!(rejected["error"]["field"], "backend");

    // Wrong onBuildSystem:<id> leaves the backend with no matching trigger.
    let mut wrong_event = manifest.clone();
    wrong_event["activationEvents"] = json!(["onBuildSystem:gradle"]);
    let rejected_wrong = validate(wrong_event);
    assert_eq!(rejected_wrong["status"], "rejected", "{rejected_wrong}");
    assert_eq!(rejected_wrong["error"]["code"], "plugin.manifest.invalid");
    assert_eq!(rejected_wrong["error"]["field"], "backend");

    // Duplicate matching events follow the existing sorted_unique normalization policy.
    let mut duplicate_event = manifest.clone();
    duplicate_event["activationEvents"] = json!(["onBuildSystem:maven", "onBuildSystem:maven"]);
    let normalized = validate(duplicate_event);
    assert_eq!(normalized["status"], "ok", "{normalized}");

    // A matching event plus an unmatched extra event still fails activation-event validation.
    let mut extra_invalid_event = manifest;
    extra_invalid_event["activationEvents"] =
        json!(["onBuildSystem:maven", "onBuildSystem:gradle"]);
    let rejected_extra = validate(extra_invalid_event);
    assert_eq!(rejected_extra["status"], "rejected", "{rejected_extra}");
    assert_eq!(rejected_extra["error"]["code"], "plugin.activation.invalid");
    assert_eq!(rejected_extra["error"]["field"], "activationEvents");
}

/// `workspace.recentProjects.read` and `.write` are host-method permissions of
/// the backend (plan API-05): the launch plan grants list, edit and setCapacity
/// plus the message methods the confirmation flow uses, and the permissions
/// without a backend are refused because no process would ever exercise them.
#[test]
fn recent_projects_permissions_grant_the_methods_to_the_backend() {
    let outcome = validate(fixture("recent-projects-import.plugin.json"));
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let launch = language_server_launch_plan_command(json!({
        "manifest": fixture("recent-projects-import.plugin.json"),
        "backend": true,
        "request": {
            "pluginDirectory": "/plugins/recent-projects-import",
            "stateDirectory": "/state/recent-projects-import",
            "architecture": "arm64"
        },
    }))
    .expect("payload is well formed");
    assert_eq!(launch["status"], "ok", "{launch}");
    let services = launch["plan"]["backend"]["hostServices"]
        .as_array()
        .unwrap();
    assert!(services.contains(&json!("lithe/host/workspace/recentProjects.list")));
    assert!(services.contains(&json!("lithe/host/workspace/recentProjects.edit")));
    assert!(services.contains(&json!("lithe/host/workspace/recentProjects.setCapacity")));
    assert!(services.contains(&json!("lithe/host/window/showInformation")));

    // Without a backend process the manifest is refused: `requires.backend`
    // no longer matches a declaration, and the host-method permission check
    // in permissions.rs is the second line of the same rule.
    let mut without_backend = fixture("recent-projects-import.plugin.json");
    without_backend.as_object_mut().unwrap().remove("backend");
    let outcome = validate(without_backend);
    assert_eq!(outcome["status"], "rejected", "{outcome}");
    assert_eq!(outcome["error"]["field"], "requires.backend");
}

/// An exporting plugin is sorted by function ID and starts for a call without
/// a page or an event. Only a plugin that declares calls is granted the host
/// service that finds providers: exporting grants nothing, and a call needs
/// no permission because both declarations are the consent.
#[test]
fn plugin_functions_are_normalized_and_granted_only_to_callers() {
    let mut exporter = fixture("plugin-functions-exporter.plugin.json");
    exporter["pluginFunctions"]["exports"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let outcome = validate(exporter);
    assert_eq!(outcome["status"], "ok", "{outcome}");
    assert_eq!(
        outcome["plugin"]["pluginFunctions"]["exports"],
        json!([
            { "id": "document.format", "version": 1, "context": "workspace" },
            { "id": "symbols.list", "version": 2, "context": "workspace" }
        ])
    );

    let backend_plan = |name: &str| {
        language_server_launch_plan_command(json!({
            "manifest": fixture(name),
            "backend": true,
            "request": {
                "pluginDirectory": "/plugins/functions",
                "stateDirectory": "/state/functions",
                "architecture": "arm64"
            },
        }))
        .expect("payload is well formed")
    };
    let exporter_plan = backend_plan("plugin-functions-exporter.plugin.json");
    assert_eq!(exporter_plan["status"], "ok", "{exporter_plan}");
    assert_eq!(
        exporter_plan["plan"]["backend"],
        json!({ "hostServices": [], "version": 0 })
    );
    let caller_plan = backend_plan("plugin-functions-caller.plugin.json");
    assert_eq!(caller_plan["status"], "ok", "{caller_plan}");
    assert_eq!(
        caller_plan["plan"]["backend"],
        json!({ "hostServices": ["functions"], "version": 0 })
    );
}

/// A backend of a plugin with extension points may open channels, whichever
/// side of a point the plugin is on, and needs no permission for it.
#[test]
fn a_backend_with_extension_points_is_granted_channels() {
    let functions = fixture("plugin-functions-caller.plugin.json");
    for name in ["extension-point.plugin.json", "extension.plugin.json"] {
        let mut manifest = fixture(name);
        manifest["backend"] = functions["backend"].clone();
        manifest["requires"]["backend"] = json!(0);
        let permissions = manifest["permissions"].as_array_mut().unwrap();
        permissions.push(json!("backend.launch"));
        let planned = language_server_launch_plan_command(json!({
            "manifest": manifest,
            "backend": true,
            "request": {
                "pluginDirectory": "/plugins/charts",
                "stateDirectory": "/state/charts",
                "architecture": "arm64"
            },
        }))
        .expect("payload is well formed");
        assert_eq!(planned["status"], "ok", "{planned}");
        assert_eq!(
            planned["plan"]["backend"],
            json!({ "hostServices": ["channels"], "version": 0 })
        );
    }
}

/// A backend of a plugin that requires tools may ask where they are, and needs
/// no permission for it.
#[test]
fn a_backend_that_requires_tools_may_resolve_them() {
    let services = |manifest: Value| {
        let planned = language_server_launch_plan_command(json!({
            "manifest": manifest,
            "backend": true,
            "request": {
                "pluginDirectory": "/plugins/backend",
                "stateDirectory": "/state/backend",
                "architecture": "arm64"
            },
        }))
        .expect("payload is well formed");
        assert_eq!(planned["status"], "ok", "{planned}");
        planned["plan"]["backend"]["hostServices"].clone()
    };
    let mut manifest = fixture("backend.plugin.json");
    assert_eq!(services(manifest.clone()), json!(["credentials"]));
    manifest["requiresTools"] = json!(["interpreter"]);
    assert_eq!(services(manifest), json!(["credentials", "tools"]));
}

/// A host that does not know `pluginFunctions` never runs a plugin that uses
/// it, so a plugin cannot export a function nobody will route.
#[test]
fn plugin_functions_need_a_host_that_hosts_them() {
    let hosted = |host: Value| {
        validate_command(json!({
            "manifest": fixture("plugin-functions-caller.plugin.json"),
            "hostCapabilities": host,
        }))
        .expect("payload is well formed")
    };
    let without_functions = hosted(json!({ "backend": [0] }));
    assert_eq!(without_functions["error"]["code"], "plugin.api.unsupported");
    assert_eq!(
        without_functions["error"]["field"],
        "requires.pluginFunctions"
    );
    let host = hosted(json!({ "backend": [0], "pluginFunctions": [0] }));
    assert_eq!(host["status"], "ok", "{host}");
}

/// Icon trust boundaries are shared; native decoding remains with the macOS host.
#[test]
fn ui_icon_declarations_validate_and_preserve_theme_resources() {
    for icon in [
        json!({"host":"database"}),
        json!({"path":"icons/mark.svg"}),
        json!({"path":"icons/mark.png", "darkPath":"icons/mark-dark.png", "mode":"original"}),
    ] {
        let mut manifest = fixture("hello-lithe.plugin.json");
        manifest["ui"]["toolWindows"][0]["icon"] = icon.clone();
        manifest["ui"]["commands"][0]["icon"] = icon.clone();
        let result = validate(manifest);
        assert_eq!(result["status"], "ok", "{result}");
        let mut expected = icon;
        if expected.get("mode").is_none() {
            expected["mode"] = json!("template");
        }
        assert_eq!(result["plugin"]["ui"]["toolWindows"][0]["icon"], expected);
        assert_eq!(result["plugin"]["ui"]["commands"][0]["icon"], expected);
    }
    for icon in [
        json!({}),
        json!({"host":"unknown"}),
        json!({"host":"run","path":"a.svg"}),
        json!({"host":"run","mode":"original"}),
        json!({"path":"../a.svg"}),
        json!({"path":"/a.svg"}),
        json!({"path":"https://host/a.svg"}),
        json!({"path":"a.gif"}),
        json!({"path":"a.svg","darkPath":"../dark.svg"}),
        json!({"path":"a.svg","size":48}),
        json!({"path":"a.svg","color":"red"}),
        json!({"path":"a.svg","mode":"script"}),
        json!({"path":"a//b.svg"}),
        json!({"path":"a/./b.svg"}),
    ] {
        for target in ["toolWindows", "commands"] {
            let mut manifest = fixture("hello-lithe.plugin.json");
            manifest["ui"][target][0]["icon"] = icon.clone();
            assert_eq!(validate(manifest)["status"], "rejected", "{target}: {icon}");
        }
    }
}

/// The shared settings fixture: scoped, page-placed settings with an
/// `immediate` one that only the server's `workspaceConfiguration` may read,
/// project and immediate settings on a language page, a multi-select on a
/// build-system page, and a page button.
fn settings_v2_manifest() -> Value {
    fixture("settings.plugin.json")
}

#[test]
fn immediate_settings_must_be_used_by_workspace_configuration() {
    let mut manifest = settings_v2_manifest();
    manifest["languageServers"][0]["workspaceConfiguration"] = json!({
        "elixirLS": { "dialyzerEnabled": true }
    });
    let rejection = validate(manifest);
    assert_eq!(rejection["status"], "rejected");
    assert!(rejection.to_string().contains("immediate setting dialyzer"));
}
#[test]
fn settings_v2_manifests_validate_and_resolve_by_layer() {
    let manifest = settings_v2_manifest();
    assert_eq!(
        validate(manifest.clone())["status"],
        "ok",
        "{}",
        validate(manifest.clone())
    );

    let resolved = resolve_settings_command(json!({
        "manifest": manifest,
        "settings": { "dialyzer": false, "mixEnv": "test" },
        "projectSettings": { "mixEnv": "prod", "checks": ["credo"] }
    }))
    .unwrap();
    assert_eq!(resolved["status"], "ok", "{resolved}");
    let by_id = |id: &str| {
        resolved["settings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|setting| setting["id"] == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(by_id("mixEnv")["value"], "prod");
    assert_eq!(by_id("mixEnv")["source"], "project");
    assert_eq!(by_id("dialyzer")["value"], false);
    assert_eq!(by_id("dialyzer")["source"], "global");
    // A global-scope setting ignores the project layer.
    assert_eq!(by_id("checks")["value"], json!(["format"]));
    assert_eq!(by_id("checks")["source"], "default");

    let configuration = workspace_configuration_command(json!({
        "manifest": manifest,
        "settings": { "dialyzer": false },
        "projectSettings": {},
        "languageID": "elixir"
    }))
    .unwrap();
    assert_eq!(
        configuration["configuration"],
        json!({ "elixirLS": { "dialyzerEnabled": false } })
    );
}

#[test]
fn settings_v2_rejects_unsafe_setting_use() {
    let rejected = |manifest: Value| {
        let outcome = validate(manifest);
        assert_eq!(outcome["status"], "rejected", "{outcome}");
    };
    // An immediate setting cannot reach the process command line.
    let mut immediate_argument = settings_v2_manifest();
    immediate_argument["languageServers"][0]["arguments"] =
        json!(["--stdio", "--dialyzer=${setting:dialyzer}"]);
    rejected(immediate_argument);
    // Free text must be a whole value or follow a `name=` prefix.
    let mut spliced_text = settings_v2_manifest();
    spliced_text["languageServers"][0]["arguments"] = json!(["--stdio", "x${setting:mixEnv}y"]);
    rejected(spliced_text);
    // Text settings need a pattern.
    let mut unpatterned = settings_v2_manifest();
    unpatterned["settings"][1]
        .as_object_mut()
        .unwrap()
        .remove("pattern");
    rejected(unpatterned);
    // An action names a plugin function.
    let mut bad_action = settings_v2_manifest();
    bad_action["settingActions"][0]["function"] = json!("Not A Function");
    rejected(bad_action);
    // Settings are a capability the manifest has to list.
    let mut unlisted = settings_v2_manifest();
    unlisted["requires"]
        .as_object_mut()
        .unwrap()
        .remove("settings");
    rejected(unlisted);
}

/// Runs one case of the shared debug adapter rejection fixture through the
/// layer it names, so every host reports the same code and location.
fn debug_rejection(baseline: &Value, case: &Value) -> (String, String) {
    use crate::debug::adapters::{
        check_package_resources, plan, DebugAdapterDeclaration, DebugRequest, PackageResource,
        StartFacts,
    };
    let mut input = baseline.clone();
    for edit in case["edits"].as_array().unwrap() {
        apply_edit(&mut input, edit);
    }
    let metadata = &input["context"]["manifestMetadata"];
    let adapters = input["block"]["debugAdapters"].clone();
    let events: Vec<String> = adapters
        .as_array()
        .unwrap()
        .iter()
        .map(|adapter| format!("onDebug:{}", adapter["id"].as_str().unwrap()))
        .collect();
    let mut manifest = fixture("debug-adapter.plugin.json");
    manifest["pluginAPIVersion"] = metadata["pluginAPIVersion"].clone();
    match metadata.get("requires") {
        Some(requires) => manifest["requires"] = requires.clone(),
        None => {
            manifest.as_object_mut().unwrap().remove("requires");
        }
    }
    // A case lists the tools its processes may name; without the member, no
    // tool is listed.
    if let Some(tools) = metadata.get("requiresTools") {
        manifest["requiresTools"] = tools.clone();
    }
    manifest["permissions"] = metadata["permissions"].clone();
    manifest["activationEvents"] = json!(events);
    // The fixture's own settings belong to its own adapters; a case declares the
    // settings it needs in `block`.
    manifest.as_object_mut().unwrap().remove("settings");
    for (key, value) in input["block"].as_object().unwrap() {
        manifest[key] = value.clone();
    }
    let outcome = validate_command(
        json!({ "manifest": manifest, "hostCapabilities": input["context"]["hostCapabilities"] }),
    )
    .expect("payload is well formed");
    let layer = case["layer"].as_str().unwrap();
    if outcome["status"] == "rejected" {
        assert!(
            matches!(layer, "schema" | "coreManifest"),
            "{}: manifest rejected in layer {layer}: {outcome}",
            case["id"]
        );
        let error = &outcome["error"];
        return (
            error["code"].as_str().unwrap().into(),
            error["field"].as_str().unwrap_or_default().into(),
        );
    }
    let plugin = &outcome["plugin"];
    let adapter: DebugAdapterDeclaration =
        serde_json::from_value(plugin["debugAdapters"][0].clone()).unwrap();
    let rejection = match layer {
        "corePlan" => {
            let facts: StartFacts = serde_json::from_value(json!({
                "registration": input["context"]["registration"],
                "runtimeSelection": input["context"]["runtimeSelection"],
                "target": input["context"]["target"],
            }))
            .unwrap();
            let request = match input["context"].get("request") {
                Some(request) => serde_json::from_value(request.clone()).unwrap(),
                None => DebugRequest::Launch,
            };
            plan(&adapter, request, &facts)
        }
        "coreInstall" => {
            let resources: Vec<PackageResource> =
                serde_json::from_value(input["context"]["packageResources"].clone()).unwrap();
            check_package_resources(
                &serde_json::from_value::<Vec<DebugAdapterDeclaration>>(
                    plugin["debugAdapters"].clone(),
                )
                .unwrap(),
                &resources,
            )
        }
        other => panic!(
            "{}: layer {other} accepted the manifest: {outcome}",
            case["id"]
        ),
    };
    let rejection = rejection.expect_err("the case must be rejected");
    (
        rejection.code().into(),
        rejection.field().unwrap_or_default().into(),
    )
}

#[test]
fn debug_adapter_rejection_fixtures_report_their_code_and_field() {
    let fixtures: Value = serde_json::from_str(DEBUG_ADAPTER_REJECTIONS).unwrap();
    for case in fixtures["cases"].as_array().unwrap() {
        let (code, field) = debug_rejection(&fixtures["baseline"], case);
        assert_eq!(code, case["expected"]["code"], "{}", case["id"]);
        // Serde decode errors name the field only in their message.
        if case["layer"] != "schema" {
            assert_eq!(field, case["expected"]["field"], "{}", case["id"]);
        }
    }
}

#[test]
fn debug_adapter_executable_may_be_a_link_to_a_file_inside_the_package() {
    use crate::debug::adapters::{
        check_package_resources, DebugAdapterDeclaration, PackageResource,
    };
    let outcome = validate(fixture("debug-adapter.plugin.json"));
    let adapters: Vec<DebugAdapterDeclaration> =
        serde_json::from_value(outcome["plugin"]["debugAdapters"].clone()).unwrap();
    let resources: Vec<PackageResource> = serde_json::from_value(json!([
        {"path": "bin/example-dap", "kind": "symlink", "target": "../libexec/dap"},
        {"path": "libexec/dap", "kind": "file"},
        {"path": "schemas/launch.json", "kind": "file"},
    ]))
    .unwrap();
    check_package_resources(&adapters, &resources)
        .expect("a link to a packaged file is installable");

    // The same file declared in a non-canonical form is still the same file.
    let mut plain = serde_json::to_value(&adapters).unwrap();
    plain[0]["launch"]["process"]["launch"]["path"] = json!("./bin//example-dap");
    let adapters: Vec<DebugAdapterDeclaration> = serde_json::from_value(plain).unwrap();
    check_package_resources(&adapters, &resources).expect("path forms name one file");
}

#[test]
fn debug_adapter_fixture_is_accepted_with_normalized_requests() {
    let outcome = validate(fixture("debug-adapter.plugin.json"));
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let adapter = &outcome["plugin"]["debugAdapters"][0];
    assert_eq!(adapter["requests"], json!(["launch", "attach"]));
    assert_eq!(adapter["launch"]["transport"], "stdio");
}

#[test]
fn debug_adapter_console_commands_are_sorted_for_the_host() {
    let outcome = validate(fixture("debug-adapter.plugin.json"));
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let console = &outcome["plugin"]["debugAdapters"][0]["console"];
    assert_eq!(
        console["commands"],
        json!([
            { "name": "breakpoint set", "description": "Set a breakpoint" },
            { "name": "frame variable" },
        ])
    );
    assert_eq!(console["commandPrefix"], "`");
}

fn debug_start(request: &str, target: Value) -> Value {
    lithe_plugin_manifest::debug_start_arguments_command(json!({
        "manifest": fixture("debug-adapter.plugin.json"),
        "adapterID": "example",
        "request": request,
        "facts": {
            "registration": { "generation": 3, "currentGeneration": 3 },
            "target": target,
        },
    }))
    .expect("payload is well formed")
}

#[test]
fn debug_adapter_launch_plan_carries_the_process_and_the_descriptor() {
    let plan = language_server_launch_plan_command(json!({
        "manifest": fixture("debug-adapter.plugin.json"),
        "debugAdapterID": "example",
        "request": {
            "pluginDirectory": "/plugins/example",
            "stateDirectory": "/state/example",
            "architecture": "arm64"
        },
    }))
    .expect("payload is well formed");
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(
        plan["plan"]["launch"],
        json!({ "kind": "packaged", "path": "bin/example-dap" })
    );
    assert_eq!(plan["plan"]["arguments"], json!(["--stdio"]));
    let descriptor = &plan["plan"]["debugAdapter"];
    assert_eq!(
        descriptor["providerID"],
        "dev.lithe.fixture.debug-adapter/example"
    );
    assert_eq!(descriptor["adapterID"], "example-dap");
    assert_eq!(descriptor["transport"], "stdio");
    assert_eq!(
        descriptor["disabledCapabilities"],
        json!(["supportsStepBack"])
    );
}

#[test]
fn debug_adapter_launch_plan_uses_the_declared_execution_host() {
    let mut manifest = fixture("debug-adapter.plugin.json");
    let plan = |manifest: &Value, probe: bool| {
        language_server_launch_plan_command(json!({
            "manifest": manifest,
            "debugAdapterID": "example",
            "request": {
                "pluginDirectory": "/plugins/example",
                "stateDirectory": "/state/example",
                "architecture": "x86_64",
                "remoteWorkspace": true,
                "probeLocalPlacement": probe
            },
        }))
        .expect("payload is well formed")
    };
    let default = plan(&manifest, false);
    assert_eq!(
        default["error"]["code"], "plugin.launch.platformUnavailable",
        "{default}"
    );

    manifest["debugAdapters"][0]["launch"]["process"]["placement"] = json!("ui");
    let ui_probe = plan(&manifest, true);
    assert_eq!(ui_probe["plan"]["placement"], "ui", "{ui_probe}");
    assert!(ui_probe["plan"]["launch"].is_null());
    let ui = plan(&manifest, false);
    assert_eq!(ui["plan"]["placement"], "ui", "{ui}");
    assert_eq!(ui["plan"]["launch"]["kind"], "packaged");

    let process = &mut manifest["debugAdapters"][0]["launch"]["process"];
    process["placement"] = json!("workspace");
    process["launch"] = json!({"kind":"systemCommand", "commands":["example-dap"]});
    let workspace = plan(&manifest, true);
    assert_eq!(workspace["plan"]["placement"], "workspace", "{workspace}");
    assert_eq!(workspace["plan"]["launch"]["kind"], "systemCommand");
    assert_eq!(workspace["plan"]["requiredDirectories"], json!([]));
    assert_eq!(workspace["plan"]["debugAdapter"]["transport"], "stdio");
}

#[test]
fn debug_adapter_launch_plan_reads_only_its_global_executable_setting() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/debug-adapters/debug-adapter-executable-setting.plugin.json"
    ))
    .unwrap();
    let plan = |settings: Value| {
        language_server_launch_plan_command(json!({
            "manifest": manifest,
            "debugAdapterID": "example",
            "request": {
                "pluginDirectory": "/plugins/example", "stateDirectory": "/state/example",
                "architecture": "arm64", "settings": settings,
                "projectSettings": { "debuggerPath": "/project/untrusted" }
            },
        }))
        .expect("payload is well formed")
    };
    for settings in [json!({}), json!({ "debuggerPath": "" })] {
        let result = plan(settings);
        assert_eq!(result["status"], "ok", "{result}");
        assert_eq!(
            result["plan"]["launch"],
            json!({ "kind": "systemCommand", "commands": ["example-dap"] })
        );
    }
    for path in ["/tools/my debugger", r"C:\Tools\my debugger.exe"] {
        let result = plan(json!({ "debuggerPath": path }));
        assert_eq!(result["status"], "ok", "{result}");
        assert_eq!(result["plan"]["launch"]["configuredExecutable"], path);
    }
    let result = plan(json!({ "debuggerPath": "relative/adapter" }));
    assert_eq!(
        result["error"]["code"], "plugin.launch.invalidRequest",
        "{result}"
    );
    assert_eq!(result["error"]["field"], "settings.debuggerPath");

    for (field, value) in [("scope", json!("project")), ("effect", json!("restart"))] {
        let mut invalid = manifest.clone();
        invalid["settings"][0][field] = value;
        let result = validate_command(json!({ "manifest": invalid })).unwrap();
        assert_eq!(
            result["error"]["field"], "debugAdapters[0].launch.executableSetting",
            "{result}"
        );
    }
}

#[test]
fn debug_adapter_launch_plan_refuses_unknown_adapters_and_mixed_selectors() {
    let request = json!({
        "pluginDirectory": "/plugins/example",
        "stateDirectory": "/state/example",
        "architecture": "arm64"
    });
    let missing = language_server_launch_plan_command(json!({
        "manifest": fixture("debug-adapter.plugin.json"),
        "debugAdapterID": "missing",
        "request": request,
    }))
    .expect("payload is well formed");
    assert_eq!(missing["error"]["code"], "plugin.launch.unavailable");
    assert!(language_server_launch_plan_command(json!({
        "manifest": fixture("debug-adapter.plugin.json"),
        "debugAdapterID": "example",
        "backend": true,
        "request": request,
    }))
    .is_err());
}

#[test]
fn debug_adapter_inside_the_language_server_has_no_process_of_its_own() {
    let outcome = validate(fixture("debug-adapter-language-server.plugin.json"));
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let launch = &outcome["plugin"]["debugAdapters"][0]["launch"];
    assert_eq!(
        launch,
        &json!({
            "transport": "tcpLanguageServer",
            "endpoint": { "languageID": "example", "command": "example.startDebugSession" },
        })
    );

    // The adapter plans the plugin's language server, and the descriptor tells
    // the host which command to ask it for the port.
    let plan = language_server_launch_plan_command(json!({
        "manifest": fixture("debug-adapter-language-server.plugin.json"),
        "debugAdapterID": "example",
        "request": {
            "pluginDirectory": "/plugins/example",
            "stateDirectory": "/state/example",
            "projectCodeAllowed": true,
            "architecture": "arm64"
        },
    }))
    .expect("payload is well formed");
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(
        plan["plan"]["launch"],
        json!({ "kind": "systemCommand", "commands": ["example-ls"] })
    );
    let descriptor = &plan["plan"]["debugAdapter"];
    assert_eq!(
        descriptor["providerID"],
        "dev.lithe.fixture.debug-adapter-language-server/example"
    );
    assert_eq!(descriptor["transport"], "tcpLanguageServer");
    assert_eq!(
        descriptor["endpoint"],
        json!({ "languageID": "example", "command": "example.startDebugSession" })
    );
}

#[test]
fn debug_adapter_inside_a_backend_launched_language_server_plans_without_scratch_directories() {
    // The server's session asks the backend with the directories of its own
    // start; resolving the adapter must not demand them.
    let mut manifest = fixture("language-server-backend-launch.plugin.json");
    manifest["requires"]["debugAdapters"] = json!(0);
    manifest["permissions"]
        .as_array_mut()
        .unwrap()
        .extend([json!("debug.launch"), json!("debug.attach")]);
    manifest["activationEvents"]
        .as_array_mut()
        .unwrap()
        .push(json!("onDebug:scala"));
    manifest["debugAdapters"] = json!([{
        "id": "scala",
        "displayName": "Scala Debugger",
        "adapterID": "scala-dap",
        "requests": ["attach"],
        "selectors": [{ "targetKinds": ["connection"], "languageIDs": ["scala"] }],
        "launch": {
            "transport": "tcpLanguageServer",
            "endpoint": { "languageID": "scala", "command": "debug-adapter-start" }
        },
        "configurations": {
            "attach": { "targetBindings": { "connection": { "host": "hostName", "port": "port" } } }
        }
    }]);
    let plan = language_server_launch_plan_command(json!({
        "manifest": manifest,
        "debugAdapterID": "scala",
        "request": {
            "pluginDirectory": "/plugins/scala",
            "stateDirectory": "/state/scala",
            "architecture": "arm64"
        },
    }))
    .expect("payload is well formed");
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(plan["plan"]["launch"]["kind"], "backend");
    assert_eq!(plan["plan"]["launch"]["function"], "metals.resolveLaunch");
    assert!(plan["plan"].get("resolveParams").is_none());
    assert_eq!(plan["plan"]["requiredDirectories"], json!([]));
    let descriptor = &plan["plan"]["debugAdapter"];
    assert_eq!(descriptor["transport"], "tcpLanguageServer");
    assert_eq!(descriptor["endpoint"]["command"], "debug-adapter-start");
}

#[test]
fn debug_adapter_inside_the_language_server_is_a_reviewed_program() {
    let review = lithe_plugin_marketplace::install_review_command(json!({
        "manifest": fixture("debug-adapter-language-server.plugin.json"),
    }))
    .expect("payload is well formed");
    let programs = review["review"]["programs"].as_array().unwrap();
    let adapter = programs
        .iter()
        .find(|program| program["debugAdapter"] == "example")
        .expect("the adapter is listed");
    assert_eq!(adapter["kind"], "languageServerDebugAdapter");
    assert_eq!(adapter["transport"], "tcpLanguageServer");
    // Pointing the adapter at another command is a new program to approve.
    assert_eq!(adapter["endpoint"]["command"], "example.startDebugSession");
    // The server itself stays a program of its own, reviewed once.
    assert!(programs
        .iter()
        .any(|program| program["languageID"] == "example"));
}

#[test]
fn debug_adapter_inside_the_language_server_rejects_inconsistent_launches() {
    let cases = [
        (
            "a process beside the language server",
            json!({
                "process": { "launch": { "kind": "systemCommand", "commands": ["x"] } },
                "transport": "tcpLanguageServer",
                "endpoint": { "languageID": "example", "command": "example.start" },
            }),
            "debugAdapters[0].launch.process",
        ),
        (
            "no endpoint",
            json!({ "transport": "tcpLanguageServer" }),
            "debugAdapters[0].launch.endpoint",
        ),
        (
            "a language server the plugin does not declare",
            json!({
                "transport": "tcpLanguageServer",
                "endpoint": { "languageID": "absent", "command": "example.start" },
            }),
            "debugAdapters[0].launch.endpoint.languageID",
        ),
        (
            "no language",
            json!({
                "transport": "tcpLanguageServer",
                "endpoint": { "command": "example.start" },
            }),
            "debugAdapters[0].launch.endpoint.languageID",
        ),
        (
            "a command with whitespace",
            json!({
                "transport": "tcpLanguageServer",
                "endpoint": { "languageID": "example", "command": "example start" },
            }),
            "debugAdapters[0].launch.endpoint.command",
        ),
        (
            "no command",
            json!({
                "transport": "tcpLanguageServer",
                "endpoint": { "languageID": "example" },
            }),
            "debugAdapters[0].launch.endpoint.command",
        ),
        (
            "a fixed port as well",
            json!({
                "transport": "tcpLanguageServer",
                "endpoint": { "languageID": "example", "command": "example.start", "port": 5005 },
            }),
            "debugAdapters[0].launch.endpoint",
        ),
        (
            "no process on stdio",
            json!({ "transport": "stdio" }),
            "debugAdapters[0].launch.process",
        ),
        (
            "language server fields on a fixed port",
            json!({
                "process": { "launch": { "kind": "systemCommand", "commands": ["x"] } },
                "transport": "tcpPort",
                "endpoint": { "port": 5005, "command": "example.start" },
            }),
            "debugAdapters[0].launch.endpoint",
        ),
    ];
    for (name, launch, field) in cases {
        let mut manifest = fixture("debug-adapter-language-server.plugin.json");
        manifest["debugAdapters"][0]["launch"] = launch;
        let outcome = validate(manifest);
        assert_eq!(outcome["status"], "rejected", "{name}: {outcome}");
        assert_eq!(
            outcome["error"]["code"], "plugin.manifest.invalid",
            "{name}: {outcome}"
        );
        assert_eq!(outcome["error"]["field"], field, "{name}: {outcome}");
    }
}

#[test]
fn debug_start_arguments_fill_bindings_without_overriding_defaults() {
    let launch = debug_start(
        "launch",
        json!({ "kind": "file", "path": "/work/main.ex", "workingDirectory": "/work" }),
    );
    assert_eq!(launch["status"], "ok", "{launch}");
    assert_eq!(
        launch["arguments"],
        json!({ "stopOnEntry": false, "program": "/work/main.ex", "cwd": "/work" })
    );
    let attach = debug_start("attach", json!({ "kind": "process", "processID": 42 }));
    assert_eq!(attach["arguments"], json!({ "processId": 42 }));
}

fn remote_start_with(manifest: Value, adapter: &str, request: &str, target: Value) -> Value {
    lithe_plugin_manifest::debug_start_arguments_command(json!({
        "manifest": manifest,
        "adapterID": adapter,
        "request": request,
        "facts": {
            "registration": { "generation": 3, "currentGeneration": 3 },
            "target": target,
        },
    }))
    .expect("payload is well formed")
}

fn remote_start(adapter: &str, target: Value) -> Value {
    remote_start_with(
        fixture("debug-adapter-remote-attach.plugin.json"),
        adapter,
        "attach",
        target,
    )
}

/// A local source root, absolute on the platform the test runs on.
fn local_root() -> &'static str {
    if cfg!(windows) {
        r"C:\work\src"
    } else {
        "/work/src"
    }
}

fn connection_target(host: &str, port: u64) -> Value {
    json!({ "kind": "connection", "host": host, "port": port })
}

#[test]
fn debug_adapter_remote_attach_fixture_validates_and_keeps_its_bindings() {
    let outcome = validate(fixture("debug-adapter-remote-attach.plugin.json"));
    assert_eq!(outcome["status"], "ok", "{outcome}");
    let nested = outcome["plugin"]["debugAdapters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|adapter| adapter["id"] == "nested")
        .expect("the fixture declares the nested adapter");
    assert_eq!(
        nested["configurations"]["attach"]["targetBindings"]["connection"],
        json!({
            "host": "connect.host",
            "port": "connect.port",
            "pathMappings": {
                "shape": "objects",
                "argument": "pathMappings",
                "localKey": "localRoot",
                "remoteKey": "remoteRoot",
            },
        })
    );
}

#[test]
fn debug_start_arguments_put_a_remote_endpoint_where_each_adapter_reads_it() {
    let flat = remote_start("flat", connection_target("build.example.org", 5005));
    assert_eq!(flat["status"], "ok", "{flat}");
    // Defaults stay and the endpoint joins them.
    assert_eq!(
        flat["arguments"],
        json!({ "timeout": 5000, "hostName": "build.example.org", "port": 5005 })
    );
    assert_eq!(
        flat["connection"],
        json!({ "host": "build.example.org", "port": 5005, "remote": true })
    );
    let nested = remote_start("nested", connection_target("build.example.org", 5678));
    assert_eq!(
        nested["arguments"],
        json!({
            "justMyCode": false,
            "connect": { "host": "build.example.org", "port": 5678 },
        })
    );
    let joined = remote_start("joined", connection_target("build.example.org", 2345));
    assert_eq!(
        joined["arguments"],
        json!({ "request": "attach", "target": "build.example.org:2345" })
    );
}

#[test]
fn debug_start_arguments_bracket_an_ipv6_host_only_in_a_joined_address() {
    let joined = remote_start("joined", connection_target("2001:db8::1", 2345));
    assert_eq!(joined["arguments"]["target"], "[2001:db8::1]:2345");
    let flat = remote_start("flat", connection_target("2001:db8::1", 2345));
    assert_eq!(flat["arguments"]["hostName"], "2001:db8::1");
    assert_eq!(flat["connection"]["host"], "2001:db8::1");
}

#[test]
fn debug_start_arguments_map_source_roots_in_the_shape_the_adapter_takes() {
    let local = local_root();
    let mut target = connection_target("build.example.org", 5678);
    target["pathMappings"] = json!([
        { "local": local, "remote": "/srv/app" },
        { "local": local, "remote": "/opt/lib" },
    ]);
    let nested = remote_start("nested", target.clone());
    assert_eq!(nested["status"], "ok", "{nested}");
    assert_eq!(
        nested["arguments"]["pathMappings"],
        json!([
            { "localRoot": local, "remoteRoot": "/srv/app" },
            { "localRoot": local, "remoteRoot": "/opt/lib" },
        ])
    );
    // An adapter with one local and one remote root takes one mapping.
    let mut single = connection_target("build.example.org", 5678);
    single["pathMappings"] = json!([{ "local": local, "remote": "/srv/app" }]);
    let scalar = remote_start("scalar", single);
    assert_eq!(
        scalar["arguments"],
        json!({
            "address": "build.example.org",
            "port": 5678,
            "localRoot": local,
            "remoteRoot": "/srv/app",
        })
    );
    // A dictionary is keyed by the side the binding names; the other root is
    // the value.
    let keyed = remote_start("keyed", target.clone());
    assert_eq!(keyed["status"], "ok", "{keyed}");
    assert_eq!(
        keyed["arguments"]["sourceMap"],
        json!({ "/srv/app": local, "/opt/lib": local })
    );
    // Pairs keep the order of the mappings and the roots within each pair.
    let paired = remote_start("paired", target);
    assert_eq!(paired["status"], "ok", "{paired}");
    assert_eq!(
        paired["arguments"]["sourceMap"],
        json!([["/srv/app", local], ["/opt/lib", local]])
    );
    // No mapping means no argument, not an empty one.
    for adapter in ["nested", "keyed", "paired"] {
        let none = remote_start(adapter, connection_target("build.example.org", 5678));
        assert_eq!(none["status"], "ok", "{adapter}: {none}");
        for name in ["pathMappings", "sourceMap"] {
            assert!(none["arguments"].get(name).is_none(), "{adapter}: {none}");
        }
    }
}

#[test]
fn debug_start_arguments_tell_the_host_which_endpoints_may_leave_this_machine() {
    for (host, remote) in [
        ("localhost", false),
        ("LocalHost", false),
        ("127.0.0.1", false),
        ("127.8.9.10", false),
        ("::1", false),
        ("10.0.0.5", true),
        ("0.0.0.0", true),
        ("build.example.org", true),
        // A name is never proven local from its text.
        ("localhost.example.org", true),
        ("::ffff:127.0.0.1", true),
    ] {
        let started = remote_start("flat", connection_target(host, 5005));
        assert_eq!(started["status"], "ok", "{host}: {started}");
        assert_eq!(started["connection"]["remote"], remote, "{host}");
    }
}

#[test]
fn debug_start_arguments_refuse_a_remote_target_without_a_usable_endpoint() {
    let too_long = format!("{}.example", "a".repeat(250));
    for host in [
        "",
        "http://build.example.org",
        "build.example.org:5005",
        "[::1]",
        "build example",
        "user@build.example.org",
        "build.example.org/path",
        "-build.example.org",
        "build..example.org",
        "1.2.3",
        "300.1.1.1.1",
        too_long.as_str(),
    ] {
        let refused = remote_start("flat", connection_target(host, 5005));
        assert_eq!(
            refused["error"]["code"], "debug.target.invalid",
            "{host}: {refused}"
        );
        assert_eq!(refused["error"]["field"], "target.host", "{host}");
    }
    let no_host = remote_start("flat", json!({ "kind": "connection", "port": 5005 }));
    assert_eq!(no_host["error"]["field"], "target.host", "{no_host}");
    let no_port = remote_start(
        "flat",
        json!({ "kind": "connection", "host": "build.example.org" }),
    );
    assert_eq!(no_port["error"]["field"], "target.port", "{no_port}");
    for port in [0_u64, 65_536, 4_294_967_296] {
        let refused = remote_start("flat", connection_target("build.example.org", port));
        assert_eq!(
            refused["error"]["code"], "debug.target.invalid",
            "{port}: {refused}"
        );
        assert_eq!(refused["error"]["field"], "target.port", "{port}");
    }
}

#[test]
fn debug_start_arguments_refuse_path_mappings_the_adapter_cannot_use() {
    let local = local_root();
    let with = |mappings: Value| {
        let mut target = connection_target("build.example.org", 5678);
        target["pathMappings"] = mappings;
        remote_start("nested", target)
    };
    let too_many: Vec<Value> = (0..17)
        .map(|index| json!({ "local": local, "remote": format!("/srv/{index}") }))
        .collect();
    for (name, mappings) in [
        ("too many", Value::Array(too_many)),
        ("empty remote", json!([{ "local": local, "remote": "" }])),
        ("empty local", json!([{ "local": "", "remote": "/srv" }])),
        (
            "multi-line remote",
            json!([{ "local": local, "remote": "/srv\n/etc" }]),
        ),
        (
            "relative local",
            json!([{ "local": "src", "remote": "/srv" }]),
        ),
    ] {
        let refused = with(mappings);
        assert_eq!(
            refused["error"]["code"], "debug.target.invalid",
            "{name}: {refused}"
        );
        assert_eq!(refused["error"]["field"], "target.pathMappings", "{name}");
    }
    // A shape that cannot hold everything the user gave is refused, not
    // trimmed: `scalar` takes one mapping, and a dictionary keyed by the remote
    // root has no room for two mappings from the same remote root.
    let mut two = connection_target("build.example.org", 5678);
    two["pathMappings"] = json!([
        { "local": local, "remote": "/srv/app" },
        { "local": local, "remote": "/opt/lib" },
    ]);
    let refused = remote_start("scalar", two);
    assert_eq!(
        refused["error"]["code"], "debug.target.invalid",
        "{refused}"
    );
    assert_eq!(
        refused["error"]["field"], "target.pathMappings",
        "{refused}"
    );
    let mut same_remote = connection_target("build.example.org", 5678);
    same_remote["pathMappings"] = json!([
        { "local": local, "remote": "/srv/app" },
        { "local": format!("{local}/other"), "remote": "/srv/app" },
    ]);
    let refused = remote_start("keyed", same_remote.clone());
    assert_eq!(
        refused["error"]["code"], "debug.target.invalid",
        "{refused}"
    );
    assert_eq!(
        refused["error"]["field"], "target.pathMappings",
        "{refused}"
    );
    // Pairs and objects hold the same root twice without loss.
    for adapter in ["paired", "nested"] {
        let kept = remote_start(adapter, same_remote.clone());
        assert_eq!(kept["status"], "ok", "{adapter}: {kept}");
    }
    // `flat` declares no mapping argument: dropping the mapping silently would
    // start a session whose breakpoints do not line up.
    let mut target = connection_target("build.example.org", 5005);
    target["pathMappings"] = json!([{ "local": local, "remote": "/srv" }]);
    let refused = remote_start("flat", target);
    assert_eq!(
        refused["error"]["field"], "target.pathMappings",
        "{refused}"
    );
}

#[test]
fn debug_start_arguments_keep_a_remote_target_to_adapters_that_attach_to_one() {
    // The fixture's adapters attach only, so a launch is refused.
    let launch = remote_start_with(
        fixture("debug-adapter-remote-attach.plugin.json"),
        "flat",
        "launch",
        connection_target("build.example.org", 5005),
    );
    assert_eq!(launch["error"]["code"], "debug.request.unsupported");
    // An adapter that attaches to a process has nowhere to put host and port,
    // and one that also launches may not be handed a connection to launch.
    for request in ["attach", "launch"] {
        let refused = remote_start_with(
            fixture("debug-adapter.plugin.json"),
            "example",
            request,
            connection_target("build.example.org", 5005),
        );
        assert_eq!(
            refused["error"]["code"], "debug.target.invalid",
            "{request}: {refused}"
        );
        assert_eq!(refused["error"]["field"], "target.kind", "{request}");
    }
}

#[test]
fn debug_adapter_launch_plan_says_which_adapters_attach_to_a_remote_endpoint() {
    let descriptor = |manifest: &str, adapter: &str| {
        let plan = language_server_launch_plan_command(json!({
            "manifest": fixture(manifest),
            "debugAdapterID": adapter,
            "request": {
                "pluginDirectory": "/plugins/example",
                "stateDirectory": "/state/example",
                "architecture": "arm64"
            },
        }))
        .expect("payload is well formed");
        assert_eq!(plan["status"], "ok", "{plan}");
        plan["plan"]["debugAdapter"]["remoteAttach"].clone()
    };
    let remote = "debug-adapter-remote-attach.plugin.json";
    // The host offers as many mapping rows as the adapter can hold.
    for (adapter, mappings, limit) in [
        ("flat", false, 0),
        ("joined", false, 0),
        ("nested", true, 16),
        ("scalar", true, 1),
        ("keyed", true, 16),
        ("paired", true, 16),
    ] {
        assert_eq!(
            descriptor(remote, adapter),
            json!({ "pathMappings": mappings, "maxPathMappings": limit }),
            "{adapter}"
        );
    }
    assert_eq!(
        descriptor("debug-adapter.plugin.json", "example"),
        Value::Null
    );
}

fn debug_start_native(target: Value) -> Value {
    lithe_plugin_manifest::debug_start_arguments_command(json!({
        "manifest": fixture("debug-adapter.plugin.json"),
        "adapterID": "native",
        "request": "launch",
        "facts": {
            "registration": { "generation": 3, "currentGeneration": 3 },
            "target": target,
        },
    }))
    .expect("payload is well formed")
}

fn debug_executable_plan(adapter: &str, extra: Value) -> Value {
    let mut payload = json!({
        "manifest": fixture("debug-adapter.plugin.json"),
        "adapterID": adapter,
    });
    for (key, value) in extra.as_object().unwrap() {
        payload[key] = value.clone();
    }
    lithe_plugin_manifest::debug_executable_plan_command(payload).expect("payload is well formed")
}

#[test]
fn debug_start_arguments_bind_program_to_the_resolved_executable() {
    // The host resolves a native path, and "absolute" depends on the platform.
    let executable = if cfg!(windows) {
        r"C:\work\main"
    } else {
        "/work/main"
    };
    let launch = debug_start_native(json!({
        "kind": "file",
        "path": "/work/main.c",
        "workingDirectory": "/work",
        "executable": executable,
    }));
    assert_eq!(launch["status"], "ok", "{launch}");
    // The source file is never the program: the host resolved the binary.
    assert_eq!(
        launch["arguments"],
        json!({ "stopOnEntry": false, "program": executable, "cwd": "/work" })
    );
}

#[test]
fn debug_start_arguments_need_an_absolute_resolved_executable() {
    for executable in [None, Some(""), Some("main"), Some("./main")] {
        let mut target = json!({
            "kind": "file",
            "path": "/work/main.c",
            "workingDirectory": "/work",
        });
        if let Some(executable) = executable {
            target["executable"] = json!(executable);
        }
        let refused = debug_start_native(target);
        assert_eq!(
            refused["error"]["code"], "debug.target.invalid",
            "{refused}"
        );
        assert_eq!(refused["error"]["field"], "target.executable", "{refused}");
    }
}

#[test]
fn debug_start_arguments_bind_program_to_the_directory_of_the_target() {
    // The host sends native paths, and the directory depends on the platform.
    let (path, directory) = if cfg!(windows) {
        (r"C:\work\cmd\app\main.go", r"C:\work\cmd\app")
    } else {
        ("/work/cmd/app/main.go", "/work/cmd/app")
    };
    let mut manifest = fixture("debug-adapter.plugin.json");
    manifest["debugAdapters"][0]["configurations"]["launch"]["targetBindings"]["program"] =
        json!("target.directory");
    let launch = lithe_plugin_manifest::debug_start_arguments_command(json!({
        "manifest": manifest,
        "adapterID": "example",
        "request": "launch",
        "facts": {
            "registration": { "generation": 3, "currentGeneration": 3 },
            "target": { "kind": "file", "path": path, "workingDirectory": "/work" },
        },
    }))
    .expect("payload is well formed");
    assert_eq!(launch["status"], "ok", "{launch}");
    // A package debugger builds every file of the directory, not one file.
    assert_eq!(
        launch["arguments"],
        json!({ "stopOnEntry": false, "program": directory, "cwd": "/work" })
    );
}

#[test]
fn debug_start_arguments_fill_adapter_arguments_from_path_facts() {
    let (root, path, directory) = if cfg!(windows) {
        (r"C:\work", r"C:\work\cmd\app\main.go", r"C:\work\cmd\app")
    } else {
        ("/work", "/work/cmd/app/main.go", "/work/cmd/app")
    };
    // Delve's shape: it builds in `dlvCwd`, not in its own working directory,
    // and runs the program in `cwd`, which the debug engine sets to the
    // workspace root when nothing binds it.
    let mut manifest = fixture("debug-adapter.plugin.json");
    manifest["debugAdapters"][0]["configurations"]["launch"]["targetBindings"] = json!({
        "program": "target.directory",
        "cwd": "target.directory",
        "adapterArguments": {
            "dlvCwd": "target.directory",
            "file": "target.path",
            "root": "target.workingDirectory",
        },
    });
    let start = |target: Value| {
        lithe_plugin_manifest::debug_start_arguments_command(json!({
            "manifest": manifest,
            "adapterID": "example",
            "request": "launch",
            "facts": {
                "registration": { "generation": 3, "currentGeneration": 3 },
                "target": target,
            },
        }))
        .expect("payload is well formed")
    };
    let launch = start(json!({ "kind": "file", "path": path, "workingDirectory": root }));
    assert_eq!(launch["status"], "ok", "{launch}");
    assert_eq!(
        launch["arguments"],
        json!({
            "stopOnEntry": false,
            "program": directory,
            "cwd": directory,
            "dlvCwd": directory,
            "file": path,
            "root": root,
        })
    );

    // A fact an adapter argument reads must be there, or the start is refused
    // before the adapter builds in the wrong place.
    let refused = start(json!({ "kind": "file", "path": path }));
    assert_eq!(
        refused["error"]["code"], "debug.target.invalid",
        "{refused}"
    );
    assert_eq!(
        refused["error"]["field"], "target.workingDirectory",
        "{refused}"
    );
}

#[test]
fn debug_start_arguments_bind_cwd_to_the_directory_of_the_target() {
    let (root, path, directory) = if cfg!(windows) {
        (r"C:\work", r"C:\work\lab\main.go", r"C:\work\lab")
    } else {
        ("/work", "/work/lab/main.go", "/work/lab")
    };
    let start = |cwd: &str, target: Value| {
        let mut manifest = fixture("debug-adapter.plugin.json");
        manifest["debugAdapters"][0]["configurations"]["launch"]["targetBindings"] =
            json!({ "cwd": cwd });
        lithe_plugin_manifest::debug_start_arguments_command(json!({
            "manifest": manifest,
            "adapterID": "example",
            "request": "launch",
            "facts": {
                "registration": { "generation": 3, "currentGeneration": 3 },
                "target": target,
            },
        }))
        .expect("payload is well formed")
    };
    let target = json!({ "kind": "file", "path": path, "workingDirectory": root });
    for (cwd, expected) in [
        ("target.directory", directory),
        ("target.workingDirectory", root),
    ] {
        let launch = start(cwd, target.clone());
        assert_eq!(launch["status"], "ok", "{launch}");
        assert_eq!(launch["arguments"]["cwd"], expected, "{cwd}: {launch}");
    }

    // A bare file name has no directory to run in, and a target without a
    // working directory has none either; both are refused before the start.
    for (cwd, target, field) in [
        (
            "target.directory",
            json!({ "kind": "file", "path": "main.go", "workingDirectory": root }),
            "target.path",
        ),
        (
            "target.workingDirectory",
            json!({ "kind": "file", "path": path }),
            "target.workingDirectory",
        ),
    ] {
        let refused = start(cwd, target);
        assert_eq!(
            refused["error"]["code"], "debug.target.invalid",
            "{refused}"
        );
        assert_eq!(refused["error"]["field"], field, "{refused}");
    }
}

#[test]
fn debug_start_arguments_add_an_adapter_argument_to_the_environment() {
    let (root, path, directory) = if cfg!(windows) {
        (r"C:\work", r"C:\work\cmd\app\main.go", r"C:\work\cmd\app")
    } else {
        ("/work", "/work/cmd/app/main.go", "/work/cmd/app")
    };
    // Delve's shape: `go build` runs in `dlvCwd` and reads the directory from
    // `PWD`, which Delve leaves at the host's root, so both name the package.
    let start = |arguments: Value, bindings: Value, target: Value| {
        let mut manifest = fixture("debug-adapter.plugin.json");
        manifest["debugAdapters"][0]["configurations"]["launch"]["arguments"] = arguments;
        manifest["debugAdapters"][0]["configurations"]["launch"]["targetBindings"] = bindings;
        let outcome = lithe_plugin_manifest::debug_start_arguments_command(json!({
            "manifest": manifest,
            "adapterID": "example",
            "request": "launch",
            "facts": {
                "registration": { "generation": 3, "currentGeneration": 3 },
                "target": target,
            },
        }))
        .expect("payload is well formed");
        assert_eq!(outcome["status"], "ok", "{outcome}");
        outcome["arguments"].clone()
    };
    let target = json!({ "kind": "file", "path": path, "workingDirectory": root });
    let into_pwd = json!({ "dlvCwd": "target.directory", "env.PWD": "target.directory" });

    // The variable joins the ones the configuration sets itself.
    let defaults = start(
        json!({ "program": ".", "env": { "GO111MODULE": "auto" } }),
        json!({ "adapterArguments": into_pwd }),
        target.clone(),
    );
    assert_eq!(
        defaults,
        json!({
            "program": ".",
            "dlvCwd": directory,
            "env": { "GO111MODULE": "auto", "PWD": directory },
        })
    );

    // It joins the target's environment too, and a variable the target sets
    // itself stays as the target set it.
    let mut bound = target.clone();
    bound["environment"] = json!({ "PWD": "/elsewhere", "TOKEN": "1" });
    let bound = start(
        json!({}),
        json!({ "env": "target.environment", "adapterArguments": into_pwd }),
        bound,
    );
    assert_eq!(bound["env"], json!({ "PWD": "/elsewhere", "TOKEN": "1" }));

    // With no environment anywhere, the argument starts one.
    let created = start(json!({}), json!({ "adapterArguments": into_pwd }), target);
    assert_eq!(created["env"], json!({ "PWD": directory }));
}

#[test]
fn debug_adapter_arguments_survive_manifest_normalization() {
    let mut manifest = fixture("debug-adapter.plugin.json");
    manifest["debugAdapters"][0]["configurations"]["launch"]["targetBindings"]
        ["adapterArguments"] = json!({ "dlvCwd": "target.directory" });
    let outcome = validate(manifest);
    assert_eq!(outcome["status"], "ok", "{outcome}");
    // Hosts read the normalized declaration, so the binding must survive it.
    assert_eq!(
        outcome["plugin"]["debugAdapters"][0]["configurations"]["launch"]["targetBindings"]
            ["adapterArguments"],
        json!({ "dlvCwd": "target.directory" })
    );
}

#[test]
fn debug_executable_plan_lists_the_configured_path_and_ordered_candidates() {
    let plan = debug_executable_plan(
        "native",
        json!({
            "workspace": "/work/",
            "targetPath": "/work/src/main.c",
            "settings": { "program": "/global/app" },
            "projectSettings": { "program": "/work/out/app" },
        }),
    );
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(
        plan["plan"],
        json!({
            "setting": "program",
            // A project value wins over the global one and says where it came from.
            "configured": { "path": "/work/out/app", "source": "project" },
            "candidates": ["/work/src/main", "/work/build/main"],
        })
    );
}

#[test]
fn debug_executable_plan_reports_no_configured_path_when_the_setting_is_empty() {
    let plan = debug_executable_plan(
        "native",
        json!({ "workspace": "/work", "targetPath": "/work/main.c" }),
    );
    assert_eq!(plan["plan"]["configured"], Value::Null, "{plan}");
    let global = debug_executable_plan(
        "native",
        json!({
            "workspace": "/work",
            "targetPath": "/work/main.c",
            "settings": { "program": "/opt/app" },
        }),
    );
    assert_eq!(
        global["plan"]["configured"],
        json!({ "path": "/opt/app", "source": "global" })
    );
}

#[test]
fn debug_executable_plan_skips_candidates_it_has_no_facts_for() {
    // The settings page has a project but no source file: a candidate named
    // after the file cannot be looked for, so it is left out, not guessed.
    let plan = debug_executable_plan("native", json!({ "workspace": "/work" }));
    assert_eq!(plan["plan"]["candidates"], json!([]), "{plan}");
    let no_project = debug_executable_plan("native", json!({ "targetPath": "/work/main.c" }));
    assert_eq!(
        no_project["plan"]["candidates"],
        json!(["/work/main"]),
        "{no_project}"
    );
}

#[test]
fn debug_executable_plan_is_empty_for_an_adapter_without_a_lookup() {
    let plan = debug_executable_plan("example", json!({ "workspace": "/work" }));
    assert_eq!(plan["status"], "ok", "{plan}");
    assert_eq!(plan["plan"], Value::Null);
    let missing = debug_executable_plan("absent", json!({}));
    assert_eq!(missing["error"]["code"], "plugin.launch.unavailable");
}

/// A backend's own configuration is the final word on every argument it names,
/// so the host passes Core's arguments to the adapter without merging again.
#[test]
fn debug_start_arguments_put_a_backend_configuration_on_top() {
    let start = |configuration: Value| {
        lithe_plugin_manifest::debug_start_arguments_command(json!({
            "manifest": fixture("debug-adapter.plugin.json"),
            "adapterID": "example",
            "request": "launch",
            "facts": {
                "registration": { "generation": 3, "currentGeneration": 3 },
                "target": { "kind": "file", "path": "/work/main.ex", "workingDirectory": "/work" },
            },
            "configuration": configuration,
        }))
        .expect("payload is well formed")
    };
    let started = start(json!({ "stopOnEntry": true, "program": "/work/app.ex", "port": 7 }));
    assert_eq!(started["status"], "ok", "{started}");
    assert_eq!(
        started["arguments"],
        json!({ "stopOnEntry": true, "program": "/work/app.ex", "cwd": "/work", "port": 7 })
    );
    for key in ["noDebug", "__session"] {
        let refused = start(json!({ key: true }));
        assert_eq!(
            refused["error"]["code"], "plugin.debug.invalidStart",
            "{refused}"
        );
        assert_eq!(refused["error"]["field"], format!("configuration.{key}"));
    }
}

#[test]
fn debug_start_arguments_refuse_stale_registrations_and_missing_target_facts() {
    let missing = debug_start("launch", json!({ "kind": "file" }));
    assert_eq!(missing["error"]["code"], "debug.target.invalid");
    let stale = lithe_plugin_manifest::debug_start_arguments_command(json!({
        "manifest": fixture("debug-adapter.plugin.json"),
        "adapterID": "example",
        "request": "launch",
        "facts": {
            "registration": { "generation": 2, "currentGeneration": 3 },
            "target": { "kind": "file", "path": "/work/main.ex" },
        },
    }))
    .expect("payload is well formed");
    assert_eq!(stale["error"]["code"], "debug.provider.stale");
}

/// Backend commands are install-time gated by the `ui` capability, and read
/// permissions grant only their own methods rather than an entire growing
/// service namespace.
#[test]
fn pure_backend_commands_need_ui_and_grant_methods_individually() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/backend/command-backend.plugin.json"
    ))
    .unwrap();
    assert_eq!(validate(manifest.clone())["status"], "ok");
    let mut unlisted = manifest.clone();
    unlisted["requires"].as_object_mut().unwrap().remove("ui");
    assert_ne!(validate(unlisted)["status"], "ok");
    let without_ui =
        validate_command(json!({"manifest": manifest, "hostCapabilities": {"backend":[0]}}))
            .unwrap();
    assert_eq!(without_ui["error"]["code"], "plugin.api.unsupported");
    assert_eq!(without_ui["error"]["field"], "requires.ui");
    let hosted = validate_command(
        json!({"manifest": manifest, "hostCapabilities": {"backend":[0],"ui":[0]}}),
    )
    .unwrap();
    assert_eq!(hosted["status"], "ok", "{hosted}");
    let plan = language_server_launch_plan_command(json!({
        "manifest": manifest, "backend": true,
        "request": {"pluginDirectory":"/plugins/example","stateDirectory":"/state/example","architecture":"arm64"}
    })).unwrap();
    let grants = plan["plan"]["backend"]["hostServices"].as_array().unwrap();
    assert!(grants.contains(&json!("lithe/host/editor/getSelections")));
    assert!(grants.contains(&json!("lithe/host/editor/applyEdits")));
    assert!(!grants.contains(&json!("editor")));
    assert!(!grants.contains(&json!("lithe/host/workspace/readFile")));
}

#[test]
fn terminal_provider_permission_is_not_an_owned_terminal_grant() {
    let mut manifest = fixture("native-terminal.plugin.json");
    let request = json!({"manifest":manifest,"hostCapabilities":{"ui":[0]}});
    let denied = lithe_plugin_marketplace::install_review_command(request).unwrap();
    assert_eq!(denied["error"]["field"], "requires.nativeUI");
    manifest["backend"] = json!({"launch":{"kind":"packaged","path":"bin/backend"}});
    manifest["requires"]["backend"] = json!(0);
    manifest["permissions"] = json!(["ui.contribute", "terminal.provide", "backend.launch"]);
    let plan = language_server_launch_plan_command(json!({
        "manifest":manifest,"backend":true,
        "request":{"pluginDirectory":"/plugins/terminal","stateDirectory":"/state/terminal","architecture":"arm64"}
    })).unwrap();
    assert_eq!(plan["status"], "ok", "{plan}");
    let grants = plan["plan"]["backend"]["hostServices"].as_array().unwrap();
    assert!(!grants
        .iter()
        .any(|s| s.as_str().unwrap().contains("terminal")));
    manifest["permissions"] = json!(["ui.contribute", "terminal.create", "backend.launch"]);
    assert_eq!(
        validate(manifest)["error"]["code"],
        "plugin.permission.undeclared"
    );
}

#[test]
fn terminal_provider_declares_no_native_dependencies() {
    let mut manifest = fixture("native-terminal.plugin.json");
    manifest["ui"]["terminalProviders"][0]["nativeView"]["dependencies"] = json!([
        {"library":"lib/helper.dll","sha256":"1111111111111111111111111111111111111111111111111111111111111111"}
    ]);
    let rejected = validate(manifest);
    assert_eq!(rejected["error"]["code"], "plugin.manifest.invalid");
    assert_eq!(
        rejected["error"]["field"],
        "ui.terminalProviders[0].nativeView.dependencies"
    );
}

#[test]
fn terminal_permission_grants_only_owned_terminal_methods() {
    let manifest: Value = serde_json::from_str(contract_file!(
        "fixtures/backend/terminal-backend.plugin.json"
    ))
    .unwrap();
    assert_eq!(validate(manifest.clone())["status"], "ok");
    let plan = language_server_launch_plan_command(json!({
        "manifest": manifest, "backend": true,
        "request": {"pluginDirectory":"/plugins/terminal","stateDirectory":"/state/terminal","architecture":"arm64"}
    })).unwrap();
    let grants = plan["plan"]["backend"]["hostServices"].as_array().unwrap();
    for method in ["create", "show", "close", "reopen", "dispose", "onExit"] {
        assert!(grants.contains(&json!(format!("lithe/host/terminal/{method}"))));
    }
    assert!(!grants.contains(&json!("terminal")));
    assert!(!grants.contains(&json!("lithe/host/terminal/sendText")));
    // A manifest with a backend lists the `backend` capability.
    let mut unlisted = manifest;
    unlisted["requires"]
        .as_object_mut()
        .unwrap()
        .remove("backend");
    assert_ne!(validate(unlisted)["status"], "ok");
}

#[test]
fn launch_log_directory_is_explicit_for_servers_and_backends() {
    for (fixture_name, selection, process) in [
        (
            "node-runtime.plugin.json",
            json!({"languageID":"fixture"}),
            "languageServers",
        ),
        ("backend.plugin.json", json!({"backend":true}), "backend"),
    ] {
        let mut manifest = fixture(fixture_name);
        let declaration = if process == "backend" {
            &mut manifest["backend"]
        } else {
            &mut manifest["languageServers"][0]
        };
        declaration["arguments"] = json!(["--log=${logDir}/native.log"]);
        let mut payload = selection;
        payload["manifest"] = manifest;
        payload["request"] = json!({"pluginDirectory":"/plugins/example", "stateDirectory":"/state/example", "workspaceStateDirectory":"/state/example/workspace", "projectCodeAllowed":true, "architecture":"arm64"});
        let missing = language_server_launch_plan_command(payload.clone()).unwrap();
        assert_eq!(
            missing["error"]["code"], "plugin.launch.invalidRequest",
            "{missing}"
        );
        payload["request"]["logDirectory"] = json!("relative/logs");
        assert_eq!(
            language_server_launch_plan_command(payload.clone()).unwrap()["error"]["code"],
            "plugin.launch.invalidRequest"
        );
        payload["request"]["logDirectory"] =
            json!("/logs/sessions/current/plugins/io.example/files/");
        let expanded = language_server_launch_plan_command(payload.clone()).unwrap();
        assert_eq!(expanded["status"], "ok", "{expanded}");
        assert!(expanded["plan"]["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a == "--log=/logs/sessions/current/plugins/io.example/files/native.log"));
        assert!(expanded["plan"]["requiredDirectories"]
            .as_array()
            .unwrap()
            .contains(&json!("log")));
        if process != "backend" {
            payload["manifest"]["languageServers"][0]["validationArguments"] = json!(["${logDir}"]);
            assert_eq!(
                language_server_launch_plan_command(payload).unwrap()["status"],
                "rejected"
            );
        }
    }
}
