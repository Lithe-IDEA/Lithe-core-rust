//! `plugins.installed.contributions` against the shared contribution catalog
//! fixture, which the desktop host's binding also runs.

use serde_json::{json, Value};

fn contributions(request: &Value) -> Value {
    serde_json::from_str(&crate::execute_json(
        &json!({"command":"plugins.installed.contributions", "payload":request}).to_string(),
    ))
    .unwrap()
}

#[test]
fn shared_contribution_catalog_fixture_projects_every_case() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/installed-contributions.json"
    )))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let response = contributions(&case["request"]);
        assert_eq!(response["ok"], true, "case {}: {response}", case["name"]);
        assert_eq!(response["data"], case["response"], "case {}", case["name"]);
    }
    for case in fixture["invalid"].as_array().unwrap() {
        let response = contributions(&case["request"]);
        assert_eq!(response["ok"], false, "case {}: {response}", case["name"]);
        assert_eq!(
            response["error"]["code"], "invalid_request",
            "case {}",
            case["name"]
        );
    }
}

#[test]
fn more_plugins_than_the_limit_are_refused() {
    let plugins: Vec<Value> = (0..4097)
        .map(|index| json!({"pluginID": format!("dev.lithe.test.p{index}"), "manifest": null}))
        .collect();
    let response = contributions(&json!({ "plugins": plugins }));
    assert_eq!(response["ok"], false, "{response}");
    assert_eq!(response["error"]["code"], "invalid_request");
}

#[test]
fn runtime_dispatch_and_registry_identities_use_only_validated_manifests() {
    let load = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let server = load(include_str!(concat!(env!("CARGO_MANIFEST_DIR"),
        "/../../../shared/plugins/contract/v1/fixtures/languages/language-server-backend-launch.plugin.json")));
    let provider = load(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../shared/plugins/contract/v1/fixtures/toolchains/toolchain-provider.plugin.json"
    )));
    let managed = load(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../shared/plugins/contract/v1/fixtures/toolchains/tool-downloads.plugin.json"
    )));
    let mut rejected = server.clone();
    rejected["unexpected"] = json!(true);
    let plugins: Vec<_> = [&server, &provider, &managed, &rejected]
        .iter()
        .map(|manifest| json!({"pluginID": manifest["id"], "manifest": manifest}))
        .collect();
    let answer = contributions(&json!({"plugins":plugins}));
    let catalog = &answer["data"]["plugins"];
    assert_eq!(catalog[0]["hasBackend"], true, "{answer}");
    assert_eq!(catalog[0]["activationEvents"], json!(["onLanguage:scala"]));
    assert_eq!(
        catalog[0]["languageServers"],
        json!([{"languageID":"scala","backendLaunch":true}])
    );
    assert_eq!(catalog[1]["toolchainProviderIDs"], json!(["mise"]));
    assert_eq!(catalog[2]["hasManagedRuntimes"], true);
    assert_eq!(catalog[2]["requiresTools"], managed["requiresTools"]);
    assert_eq!(catalog[3], json!({"pluginID":server["id"]}));
    assert_eq!(answer["data"]["rejected"][0]["index"], 3);

    let request = json!({"command":"toolchains.registry","payload":{"plugins":[{"manifest":managed},{"manifest":provider}]}});
    let result = load(&crate::execute_json(&request.to_string()));
    let identities = &result["data"]["registry"]["identities"];
    assert_eq!(identities[0]["id"], managed["id"], "{result}");
    assert_eq!(identities[0]["hasManagedRuntimes"], true);
    assert_eq!(identities[1]["id"], provider["id"]);
    assert_eq!(identities[1]["displayName"], provider["displayName"]);
    assert_eq!(identities[1]["version"], provider["version"]);
    assert_eq!(identities[1]["hasManagedRuntimes"], false);
}

#[test]
fn installed_contributions_localizes_ui_titles_in_two_passes_and_falls_back_on_invalid_file() {
    let manifest = json!({
        "schemaVersion": 0,
        "id": "dev.lithe.test.uil10n",
        "displayName": "Sample UI",
        "version": "0.1.0",
        "pluginAPIVersion": 0,
        "requires": { "ui": 0, "backend": 0 },
        "vendor": { "id": "dev.lithe", "displayName": "Lithe", "signatureRequirement": "publisherPackage" },
        "permissions": ["ui.contribute", "backend.launch", "documents.read"],
        "activationEvents": ["onView:dev.lithe.test.uil10n.editor", "onView:dev.lithe.test.uil10n.panel", "onView:dev.lithe.test.uil10n.window", "onCommand:dev.lithe.test.uil10n.open"],
        "ui": {
            "toolWindows": [{
                "id": "dev.lithe.test.uil10n.panel",
                "title": "Sample Panel",
                "placement": "right",
                "text": "hello"
            }],
            "windows": [{
                "id": "dev.lithe.test.uil10n.window",
                "title": "Sample Window",
                "processView": { "function": "window.open", "protocol": 1 }
            }],
            "commands": [{
                "id": "dev.lithe.test.uil10n.open",
                "title": "Open Sample Window",
                "windowID": "dev.lithe.test.uil10n.window",
                "placements": ["commandPalette", "menu"]
            }],
            "commitActions": [{
                "id": "dev.lithe.test.uil10n.commit",
                "title": "Generate Commit",
                "function": "commit.generate"
            }],
            "customEditors": [{
                "id": "dev.lithe.test.uil10n.editor",
                "title": "Sample Editor",
                "files": ["*.sample"],
                "processView": { "function": "editor.open", "protocol": 1 }
            }]
        },
        "backend": { "launch": { "kind": "packaged", "path": "bin/backend" } }
    });

    // Pass 1: language requested without files asks the host for candidate paths and keeps manifest titles.
    let plan = contributions(&json!({
        "language": "zh-Hans-CN",
        "plugins": [{ "pluginID": "dev.lithe.test.uil10n", "manifest": manifest }]
    }));
    assert_eq!(plan["ok"], true, "{plan}");
    assert_eq!(plan["data"]["toolWindows"][0]["title"], "Sample Panel");
    assert_eq!(plan["data"]["localizations"][0]["pluginIndex"], 0);
    assert_eq!(
        plan["data"]["localizations"][0]["pluginID"],
        "dev.lithe.test.uil10n"
    );
    assert_eq!(plan["data"]["localizations"][0]["readRequired"], true);
    assert_eq!(
        plan["data"]["localizations"][0]["candidates"],
        json!(["l10n/zh-Hans-CN.json", "l10n/zh-Hans.json", "l10n/zh.json"])
    );

    // Pass 2: broken regional file is refused whole and reported; valid zh-Hans file is applied.
    let broken = json!({
        "ui": { "commands": { "dev.lithe.test.uil10n.unknown": { "title": "无效" } } }
    })
    .to_string();
    let valid = json!({
        "ui": {
            "toolWindows": { "dev.lithe.test.uil10n.panel": { "title": "示例面板" } },
            "windows": { "dev.lithe.test.uil10n.window": { "title": "示例窗口" } },
            "commands": { "dev.lithe.test.uil10n.open": { "title": "打开示例窗口" } },
            "commitActions": { "dev.lithe.test.uil10n.commit": { "title": "生成提交" } },
            "customEditors": { "dev.lithe.test.uil10n.editor": { "title": "示例编辑器" } }
        }
    })
    .to_string();
    let localized = contributions(&json!({
        "language": "zh-Hans-CN",
        "plugins": [{
            "pluginID": "dev.lithe.test.uil10n",
            "manifest": manifest,
            "localizations": {
                "l10n/zh-Hans-CN.json": broken,
                "l10n/zh-Hans.json": valid
            }
        }]
    }));
    assert_eq!(localized["ok"], true, "{localized}");
    assert_eq!(localized["data"]["toolWindows"][0]["title"], "示例面板");
    assert_eq!(localized["data"]["windows"][0]["title"], "示例窗口");
    assert_eq!(
        localized["data"]["toolCommands"][0]["title"],
        "打开示例窗口"
    );
    assert_eq!(localized["data"]["commitActions"][0]["title"], "生成提交");
    assert_eq!(localized["data"]["customEditors"][0]["title"], "示例编辑器");
    assert_eq!(
        localized["data"]["localizations"][0]["applied"],
        "l10n/zh-Hans.json"
    );
    assert_eq!(
        localized["data"]["localizations"][0]["rejected"][0]["path"],
        "l10n/zh-Hans-CN.json"
    );
    assert_eq!(
        localized["data"]["localizations"][0]["rejected"][0]["error"]["code"],
        "plugin.ui.invalidLocalization"
    );

    // Omitting language omits localizations from the response; localizations without language is invalid_request.
    let without_language = contributions(&json!({
        "plugins": [{ "pluginID": "dev.lithe.test.uil10n", "manifest": manifest }]
    }));
    assert_eq!(without_language["ok"], true, "{without_language}");
    assert!(without_language["data"].get("localizations").is_none());

    let missing_language = contributions(&json!({
        "plugins": [{
            "pluginID": "dev.lithe.test.uil10n",
            "manifest": manifest,
            "localizations": { "l10n/zh-Hans.json": valid }
        }]
    }));
    assert_eq!(missing_language["ok"], false, "{missing_language}");
    assert_eq!(missing_language["error"]["code"], "invalid_request");
}

#[test]
fn new_items_resolve_titles_and_validate_provider_results() {
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../../../shared/plugins/contract/v1/fixtures/ui/new-items.plugin.json"
    ))
    .unwrap();
    let loc: Value =
        serde_json::from_str(include_str!("../../../../fixtures/plugins/new-items.json")).unwrap();
    let catalog = contributions(
        &json!({"language":loc["language"],"plugins":[{"pluginID":manifest["id"],"manifest":manifest,"localizations":loc["localizations"]}]}),
    );
    let entries = &catalog["data"]["newItems"];
    assert_eq!(entries[0]["title"], "新建类型", "{catalog}");
    assert_eq!(entries[0]["variants"][0]["title"], "记录");
    assert_eq!(entries[0]["variants"][1]["title"], "Protocol");
    assert_eq!(entries[1]["kind"], "directory");
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../../shared/plugins/contract/v1/fixtures/ui/new-item-results.json"
    ))
    .unwrap();
    for case in cases["cases"].as_array().unwrap() {
        let request = json!({
            "command": "plugins.newItems.decode",
            "payload": {"kind":case["kind"],"result":case["result"]}
        });
        let result: Value =
            serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap();
        assert_eq!(result["ok"], true, "{case}: {result}");
        let data = &result["data"];
        if case["rejected"] == true {
            assert_eq!(
                data["error"]["code"], "plugin.ui.invalidNewItem",
                "{case}: {result}"
            );
        } else {
            assert_eq!(data["result"], case["result"], "{case}: {result}");
        }
    }
}

#[test]
fn installed_contributions_localizes_ui_agents_and_build_systems_with_fallback_and_rejection() {
    let manifest = json!({
        "schemaVersion": 0,
        "id": "dev.lithe.test.fulll10n",
        "displayName": "Full L10n",
        "version": "0.1.0",
        "pluginAPIVersion": 0,
        "requires": { "ui": 0, "agents": 0, "backend": 0, "buildSystems": 0, "buildProviders": 0 },
        "requiresTools": ["sample-agent"],
        "vendor": { "id": "dev.lithe", "displayName": "Lithe", "signatureRequirement": "publisherPackage" },
        "permissions": ["ui.contribute", "agents.run", "backend.launch", "process.build", "languageServer.launch"],
        "activationEvents": [
            "onView:dev.lithe.test.fulll10n.panel",
            "onCommand:dev.lithe.test.fulll10n.open",
            "onBuildSystem:sample"
        ],
        "ui": {
            "toolWindows": [{
                "id": "dev.lithe.test.fulll10n.panel",
                "title": "Sample Panel",
                "placement": "right",
                "text": "hello"
            }],
            "commands": [{
                "id": "dev.lithe.test.fulll10n.open",
                "title": "Open Panel",
                "toolWindowID": "dev.lithe.test.fulll10n.panel",
                "placements": ["commandPalette"]
            }]
        },
        "agents": [{
            "id": "alpha",
            "displayName": "Alpha Agent",
            "tool": "sample-agent",
            "terminal": { "arguments": [] }
        }],
        "buildSystems": [{
            "id": "sample",
            "displayName": "Sample Build",
            "detection": { "markers": ["sample.build"] },
            "invocation": { "executables": [{ "kind": "command", "command": "sample" }] },
            "provider": {
                "launch": { "kind": "systemCommand", "commands": ["sample-provider"] },
                "executesProjectCode": false,
                "mayUseNetwork": false
            },
            "model": { "source": "provider" },
            "options": [{
                "id": "offline",
                "displayName": "Offline",
                "kind": "boolean",
                "arguments": ["--offline"]
            }],
            "tasks": [
                {
                    "id": "build",
                    "displayName": "Build",
                    "group": "build",
                    "scopes": ["workspace"],
                    "source": "provider",
                    "arguments": []
                },
                {
                    "id": "verify",
                    "displayName": "Verify",
                    "group": "verification",
                    "scopes": ["workspace"],
                    "source": "provider",
                    "arguments": []
                }
            ],
            "run": [{
                "id": "serve",
                "source": "provider",
                "name": "Serve App",
                "fromTargets": { "tags": ["application"] },
                "arguments": [],
                "execution": "service"
            }]
        }],
        "backend": { "launch": { "kind": "packaged", "path": "bin/backend" } }
    });

    // Full translation across all 7 requested labels using zh-Hans-CN -> zh-Hans fallback.
    let valid_zh_hans = json!({
        "ui": {
            "toolWindows": { "dev.lithe.test.fulll10n.panel": { "title": "示例面板" } },
            "commands": { "dev.lithe.test.fulll10n.open": { "title": "打开面板" } }
        },
        "agents": {
            "alpha": { "displayName": "阿尔法智能体" }
        },
        "buildSystems": {
            "sample": {
                "displayName": "示例构建",
                "run": { "serve": { "name": "启动服务" } },
                "tasks": { "build": { "displayName": "编译" } }
            }
        },
        "buildOptions": {
            "sample": {
                "offline": { "displayName": "离线模式" }
            }
        }
    })
    .to_string();
    let broken_regional = json!({
        "ui": { "toolWindows": { "dev.lithe.test.fulll10n.panel": { "title": "应被拒绝" } } },
        "buildSystems": { "sample": { "tasks": { "nonexistent": { "displayName": "无效" } } } }
    })
    .to_string();

    let baseline = contributions(&json!({
        "plugins": [{ "pluginID": "dev.lithe.test.fulll10n", "manifest": manifest }]
    }));
    assert!(baseline["data"]["agentPlugins"][0]
        .get("agentDisplayNames")
        .is_none());

    let localized = contributions(&json!({
        "language": "zh-Hans-CN",
        "plugins": [{
            "pluginID": "dev.lithe.test.fulll10n",
            "manifest": manifest,
            "localizations": {
                "l10n/zh-Hans-CN.json": broken_regional,
                "l10n/zh-Hans.json": valid_zh_hans
            }
        }]
    }));
    assert_eq!(localized["ok"], true, "{localized}");
    let data = &localized["data"];
    assert_eq!(
        data["localizations"][0]["applied"], "l10n/zh-Hans.json",
        "{localized}"
    );
    assert_eq!(
        data["localizations"][0]["rejected"][0]["path"],
        "l10n/zh-Hans-CN.json"
    );
    assert_eq!(
        data["localizations"][0]["rejected"][0]["error"]["code"],
        "plugin.build.invalidLocalization"
    );

    // UI titles.
    assert_eq!(data["toolWindows"][0]["title"], "示例面板");
    assert_eq!(data["toolCommands"][0]["title"], "打开面板");

    // Agent display name in agentPlugins and summary capabilities.
    assert_eq!(
        data["agentPlugins"][0]["agents"],
        baseline["data"]["agentPlugins"][0]["agents"]
    );
    assert_eq!(
        data["agentPlugins"][0]["agentDisplayNames"]["alpha"],
        "阿尔法智能体"
    );

    // Build system, run, task (partial fallback for verify), and option.
    let bs = &data["plugins"][0]["buildSystems"][0];
    assert_eq!(bs["displayName"], "示例构建");
    assert_eq!(bs["runs"][0]["name"], "启动服务");
    assert_eq!(bs["tasks"][0]["displayName"], "编译");
    assert_eq!(bs["tasks"][1]["displayName"], "Verify");
    assert_eq!(bs["options"][0]["displayName"], "离线模式");

    // Summary capabilities stay localized and in the exact same order/IDs.
    let caps = data["summaries"][0]["capabilities"].as_array().unwrap();
    let base_caps = baseline["data"]["summaries"][0]["capabilities"]
        .as_array()
        .unwrap();
    assert_eq!(caps.len(), base_caps.len());
    let find_title = |kind: &str, id: &str| {
        caps.iter()
            .find(|c| c["kind"] == kind && c["id"] == id)
            .and_then(|c| c["title"].as_str())
    };
    assert_eq!(find_title("buildSystem", "sample"), Some("示例构建"));
    assert_eq!(find_title("run", "sample"), Some("示例构建"));
    assert_eq!(
        find_title("toolWindow", "dev.lithe.test.fulll10n.panel"),
        Some("示例面板")
    );
    assert_eq!(
        find_title("command", "dev.lithe.test.fulll10n.open"),
        Some("打开面板")
    );
    assert_eq!(find_title("agent", "alpha"), Some("阿尔法智能体"));
    for (base, loc) in base_caps.iter().zip(caps.iter()) {
        assert_eq!(base["kind"], loc["kind"]);
        assert_eq!(base["id"], loc["id"]);
    }

    // Whole-file rejection on invalid agents section drops UI and build translations too.
    let bad_agent = json!({
        "ui": { "toolWindows": { "dev.lithe.test.fulll10n.panel": { "title": "应被拒绝" } } },
        "agents": { "alpha": { "displayName": "x".repeat(65) } },
        "buildSystems": { "sample": { "displayName": "应被拒绝" } }
    })
    .to_string();
    let refused = contributions(&json!({
        "language": "zh",
        "plugins": [{
            "pluginID": "dev.lithe.test.fulll10n",
            "manifest": manifest,
            "localizations": { "l10n/zh.json": bad_agent }
        }]
    }));
    assert_eq!(refused["data"]["localizations"][0]["applied"], Value::Null);
    assert_eq!(
        refused["data"]["localizations"][0]["rejected"][0]["error"]["code"],
        "plugin.ui.invalidLocalization"
    );
    assert_eq!(refused["data"]["toolWindows"][0]["title"], "Sample Panel");
    assert_eq!(
        refused["data"]["plugins"][0]["buildSystems"][0]["displayName"],
        "Sample Build"
    );
    assert!(refused["data"]["agentPlugins"][0]
        .get("agentDisplayNames")
        .is_none());
}
