//! Lithe's global model provider list (`aiProviders.*`).

use super::*;
use base64::Engine as _;
use lithe_diagnostics::core_events::capture;
use lithe_request_context::{trace, Source};

const PNG_HEADER: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
const JPEG_HEADER: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
const ICO_HEADER: &[u8] = &[0x00, 0x00, 0x01, 0x00, 0x01, 0x00];
const WEBP_HEADER: &[u8] = b"RIFF\x10\x00\x00\x00WEBPVP8 ";
const GIF_HEADER: &[u8] = b"GIF89a\x01\x00\x01\x00";

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../fixtures/agents/ai-providers-v1.json"
    ))
    .unwrap()
}

fn global_harness(name: &str) -> Harness {
    let harness = Harness::new(name, ALL_GRANTS);
    let dir = harness.dir.path().to_path_buf();
    harness.run(
        "agentLibrary.configure",
        json!({
            "directory": path_text(&dir.join("library")),
            "userHome": path_text(&dir.join("home")),
        }),
    );
    harness
}

#[test]
fn global_providers_match_fixture_validation_and_round_trip() {
    let fixture = fixture();
    let harness = global_harness("ai providers fixture");

    assert_eq!(
        harness.run("aiProviders.list", json!({})),
        json!({ "providers": [] })
    );

    let ((), events) = capture::run(false, || {
        for provider in fixture["validProviders"].as_array().unwrap() {
            harness.run("aiProviders.save", json!({ "provider": provider }));
        }
    });
    let saved_events: Vec<_> = events
        .iter()
        .filter(|event| event.event == "agent.providers.list_updated")
        .collect();
    assert_eq!(saved_events.len(), 2);
    assert_eq!(saved_events[0].fields["added"], true);
    assert_eq!(saved_events[0].fields["renamed"], false);
    assert_eq!(saved_events[0].fields["providers"], 1);
    assert_eq!(saved_events[1].fields["providers"], 2);

    let listed = harness.run("aiProviders.list", json!({}));
    assert_eq!(listed["providers"].as_array().unwrap().len(), 2);
    assert_eq!(listed["providers"][0]["id"], "my-relay");
    assert_eq!(
        listed["providers"][0]["accounts"].as_array().unwrap().len(),
        2
    );
    assert_eq!(listed["providers"][1]["id"], "local-ollama");
    assert_eq!(listed["providers"][1]["enabled"], false);

    for case in fixture["refusedProviders"].as_array().unwrap() {
        let details = harness.refused("aiProviders.save", json!({ "provider": case["provider"] }));
        assert_eq!(
            details,
            case["details"].as_str().unwrap(),
            "{}",
            case["case"]
        );
    }
}

#[test]
fn global_providers_rename_reorder_remove_and_icons_stay_consistent() {
    let harness = global_harness("ai providers lifecycle");
    let first = json!({
        "id": "alpha",
        "name": "Alpha",
        "baseUrl": "https://alpha.example.com/v1",
        "protocol": "responses"
    });
    let second = json!({
        "id": "beta",
        "name": "Beta",
        "baseUrl": "https://beta.example.com/v1",
        "protocol": "chatCompletions"
    });
    harness.run("aiProviders.save", json!({ "provider": first }));
    harness.run("aiProviders.save", json!({ "provider": second }));

    // A new provider cannot claim an icon file without setIcon.
    let spoofed = json!({
        "id": "gamma",
        "name": "Gamma",
        "baseUrl": "https://gamma.example.com/v1",
        "protocol": "anthropicMessages",
        "icon": { "kind": "file", "format": "png" }
    });
    let after_spoof = harness.run("aiProviders.save", json!({ "provider": spoofed }));
    assert!(after_spoof["providers"][2].get("icon").is_none());
    assert!(after_spoof["providers"][2].get("iconPath").is_none());

    // Duplicate ID on rename is refused, as is an unknown previousId.
    assert_eq!(
        harness.refused(
            "aiProviders.save",
            json!({ "provider": second, "previousId": "alpha" })
        ),
        "aiProviders.duplicateId"
    );
    assert_eq!(
        harness.refused(
            "aiProviders.save",
            json!({ "provider": first, "previousId": "missing" })
        ),
        "aiProviders.unknownProvider"
    );

    // Every accepted image format is stored under ai-provider-icons/ and returned as iconPath.
    for (header, expected_format, expected_ext) in [
        (PNG_HEADER, "png", "png"),
        (JPEG_HEADER, "jpeg", "jpg"),
        (ICO_HEADER, "ico", "ico"),
        (WEBP_HEADER, "webp", "webp"),
        (GIF_HEADER, "gif", "gif"),
    ] {
        let encoded = base64::engine::general_purpose::STANDARD.encode(header);
        let listed = harness.run(
            "aiProviders.setIcon",
            json!({ "id": "alpha", "data": encoded }),
        );
        let alpha = &listed["providers"][0];
        assert_eq!(
            alpha["icon"],
            json!({ "kind": "file", "format": expected_format })
        );
        let path = PathBuf::from(alpha["iconPath"].as_str().unwrap());
        assert!(
            path.is_file(),
            "icon file should exist for {expected_format}"
        );
        assert_eq!(
            path.extension().and_then(|e| e.to_str()),
            Some(expected_ext)
        );
    }

    // SVG and oversized icons are refused.
    let svg = base64::engine::general_purpose::STANDARD.encode(b"<svg><script/></svg>");
    assert_eq!(
        harness.refused("aiProviders.setIcon", json!({ "id": "alpha", "data": svg })),
        "aiProviders.invalidIcon"
    );
    let too_large = base64::engine::general_purpose::STANDARD.encode(vec![0u8; 256 * 1024 + 1]);
    assert_eq!(
        harness.refused(
            "aiProviders.setIcon",
            json!({ "id": "alpha", "data": too_large })
        ),
        "aiProviders.invalidIcon"
    );

    // Set a PNG icon then rename alpha -> alpha-renamed; the icon file moves with it.
    let png = base64::engine::general_purpose::STANDARD.encode(PNG_HEADER);
    let with_png = harness.run("aiProviders.setIcon", json!({ "id": "alpha", "data": png }));
    let old_icon = PathBuf::from(with_png["providers"][0]["iconPath"].as_str().unwrap());
    assert!(old_icon.is_file());

    let renamed = json!({
        "id": "alpha-renamed",
        "name": "Alpha Renamed",
        "baseUrl": "https://alpha.example.com/v1",
        "protocol": "responses",
        "icon": { "kind": "file", "format": "png" }
    });
    let after_rename = harness.run(
        "aiProviders.save",
        json!({ "provider": renamed, "previousId": "alpha" }),
    );
    let new_icon = PathBuf::from(after_rename["providers"][0]["iconPath"].as_str().unwrap());
    assert!(!old_icon.exists());
    assert!(new_icon.is_file());

    // Reorder requires every ID once.
    assert_eq!(
        harness.refused("aiProviders.reorder", json!({ "ids": ["beta", "gamma"] })),
        "aiProviders.invalidOrder"
    );
    assert_eq!(
        harness.refused(
            "aiProviders.reorder",
            json!({ "ids": ["beta", "beta", "gamma"] })
        ),
        "aiProviders.invalidOrder"
    );
    let reordered = harness.run(
        "aiProviders.reorder",
        json!({ "ids": ["gamma", "alpha-renamed", "beta"] }),
    );
    let ids: Vec<&str> = reordered["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["gamma", "alpha-renamed", "beta"]);

    // Switching icon to builtin cleans up the old icon file; remove deletes the provider too.
    let builtin = json!({
        "id": "alpha-renamed",
        "name": "Alpha Renamed",
        "baseUrl": "https://alpha.example.com/v1",
        "protocol": "responses",
        "icon": { "kind": "builtin", "name": "globe" }
    });
    harness.run("aiProviders.save", json!({ "provider": builtin }));
    assert!(!new_icon.exists());

    // Clearing icon via setIcon with omitted data works, and remove deletes its icon file.
    harness.run(
        "aiProviders.setIcon",
        json!({ "id": "beta", "data": base64::engine::general_purpose::STANDARD.encode(PNG_HEADER) }),
    );
    let beta_icon = harness
        .dir
        .path()
        .join("library/ai-provider-icons/beta.png");
    assert!(beta_icon.is_file());
    let after_remove = harness.run("aiProviders.remove", json!({ "id": "beta" }));
    assert!(!beta_icon.exists());
    assert_eq!(after_remove["providers"].as_array().unwrap().len(), 2);
    assert_eq!(
        harness.refused("aiProviders.remove", json!({ "id": "beta" })),
        "aiProviders.unknownProvider"
    );

    // Clearing icon with data: null removes it cleanly.
    harness.run(
        "aiProviders.setIcon",
        json!({ "id": "gamma", "data": base64::engine::general_purpose::STANDARD.encode(PNG_HEADER) }),
    );
    let cleared = harness.run("aiProviders.setIcon", json!({ "id": "gamma" }));
    assert!(cleared["providers"][0].get("icon").is_none());
}

#[test]
fn global_providers_refuse_background_changes_and_corrupt_file() {
    let harness = global_harness("ai providers guards");
    let provider = json!({
        "id": "alpha",
        "name": "Alpha",
        "baseUrl": "https://alpha.example.com/v1",
        "protocol": "responses"
    });

    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    for (command, payload) in [
        ("aiProviders.save", json!({ "provider": provider })),
        ("aiProviders.remove", json!({ "id": "alpha" })),
        ("aiProviders.reorder", json!({ "ids": [] })),
        ("aiProviders.setIcon", json!({ "id": "alpha" })),
    ] {
        assert_eq!(
            harness.refused(command, payload),
            "aiProviders.userActionRequired",
            "{command}"
        );
    }
    trace::replace(previous);

    let list_path = harness.dir.path().join("library/ai-providers.json");
    fs::create_dir_all(list_path.parent().unwrap()).unwrap();
    fs::write(&list_path, "{ not valid json").unwrap();
    assert_eq!(
        harness.refused("aiProviders.list", json!({})),
        "aiProviders.invalidFile"
    );
}

#[test]
fn use_global_model_matches_preset_wire_and_writes_cli_config() {
    let test = ProvidersTest::new("use global model", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    test.harness
        .link
        .set_answer(|function, params| match function {
            "providers.read" => providers_read(params).map(|mut answer| {
                answer["models"] = json!([
                    { "id": "builtin-default", "name": "Built-in Default" }
                ]);
                answer["presets"] = json!([
                    {
                        "id": "custom-responses",
                        "name": "OpenAI Responses",
                        "protocol": "openai-responses",
                        "wire": "responses",
                        "keyVariable": "RELAY_API_KEY"
                    }
                ]);
                answer
            }),
            "providers.edit" => providers_edit(params, Edit::Apply),
            other => sample_backend(other, params),
        });

    // Save two global providers: one supporting responses (compatible) and one supporting only gemini (incompatible).
    test.harness.run(
        "aiProviders.save",
        json!({
            "provider": {
                "id": "my-relay",
                "name": "My Relay",
                "baseUrl": "https://chat.relay.example.com/v1",
                "protocol": "chatCompletions",
                "endpoints": [
                    { "protocol": "responses", "baseUrl": "https://responses.relay.example.com/v1" }
                ],
                "models": [
                    { "id": "deepseek-r1", "protocol": "responses", "selected": true }
                ]
            }
        }),
    );
    test.harness.run(
        "aiProviders.save",
        json!({
            "provider": {
                "id": "gemini-only",
                "name": "Gemini Only",
                "baseUrl": "https://gemini.example.com/v1beta",
                "protocol": "geminiGenerateContent"
            }
        }),
    );
    test.harness.run(
        "aiProviders.save",
        json!({
            "provider": {
                "id": "paused",
                "name": "Paused",
                "baseUrl": "https://paused.example.com/v1",
                "protocol": "responses",
                "enabled": false
            }
        }),
    );

    // Selecting a model on a compatible global provider writes addProvider + setProvider + setModel
    // (even though deepseek-r1 is not in the plugin's built-in models catalog).
    let applied = test.harness.run(
        "agentProviders.useGlobalModel",
        json!({
            "agent": AGENT_KEY,
            "providerId": "my-relay",
            "modelId": "deepseek-r1",
            "key": "sk-synthetic-test-key"
        }),
    );
    assert_eq!(applied["changed"], json!(true));
    assert_eq!(applied["wire"], json!("responses"));
    assert_eq!(applied["protocol"], json!("openai-responses"));
    assert_eq!(
        applied["baseUrl"],
        json!("https://responses.relay.example.com/v1")
    );

    let after = test.read();
    assert_eq!(after["provider"]["id"], json!("my-relay"));
    assert_eq!(after["model"]["id"], json!("deepseek-r1"));
    let written = after["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "my-relay")
        .expect("my-relay written to CLI config");
    assert_eq!(
        written["baseUrl"],
        json!("https://responses.relay.example.com/v1")
    );
    assert_eq!(written["protocol"], json!("openai-responses"));
    assert_eq!(written["keyVariable"], json!("RELAY_API_KEY"));
    assert_eq!(written["keySet"], json!(true));

    // Incompatible wire protocol is refused cleanly without touching CLI config.
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({
                "agent": AGENT_KEY,
                "providerId": "gemini-only",
                "modelId": "gemini-2.5-pro"
            })
        ),
        "agentProviders.incompatibleProtocol"
    );

    // Disabled global provider is refused.
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({
                "agent": AGENT_KEY,
                "providerId": "paused",
                "modelId": "gpt-5"
            })
        ),
        "agentProviders.invalidChange"
    );

    // Background requests are refused.
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({
                "agent": AGENT_KEY,
                "providerId": "my-relay",
                "modelId": "deepseek-r1"
            })
        ),
        "agentLibrary.userActionRequired"
    );
    trace::replace(previous);
}

#[test]
fn agent_specific_settings_are_checked_and_edited_through_set_setting() {
    let mut ops = ALL_OPERATIONS.to_vec();
    ops.push("setSetting");
    let test = ProvidersTest::new("agent settings", PROVIDER_GRANTS, &ops);
    test.write_config(json!({
        "model": "alpha-default",
        "settings": {
            "sandboxMode": "workspace-write",
            "autoApprove": "false",
            "customPrefix": "lithe"
        }
    }));
    test.harness
        .link
        .set_answer(|function, params| match function {
            "providers.read" => providers_read(params).map(|mut answer| {
                let config_path = PathBuf::from(params["files"][0]["path"].as_str().unwrap());
                let cfg = read_json(&config_path);
                let user = json!({ "layer": "user", "file": "main" });
                answer["settings"] = json!([
                    {
                        "id": "sandboxMode",
                        "label": "Sandbox mode",
                        "description": "Controls filesystem isolation.",
                        "kind": "select",
                        "value": cfg["settings"]["sandboxMode"].as_str().unwrap_or("workspace-write"),
                        "options": [
                            { "id": "read-only", "name": "Read only" },
                            { "id": "workspace-write", "name": "Workspace write" }
                        ],
                        "source": user
                    },
                    {
                        "id": "autoApprove",
                        "label": "Auto approve",
                        "kind": "toggle",
                        "value": cfg["settings"]["autoApprove"].as_str().unwrap_or("false"),
                        "source": user
                    },
                    {
                        "id": "envLocked",
                        "label": "Env locked",
                        "kind": "text",
                        "value": "from-env",
                        "source": { "layer": "environment", "variable": "ALPHA_LOCKED" }
                    }
                ]);
                answer["targets"]["settings"] = json!("main");
                answer
            }),
            "providers.edit" => {
                let change = &params["change"];
                if change["op"] == "setSetting" {
                    let staging = PathBuf::from(params["file"]["staging"].as_str().unwrap());
                    let mut cfg = read_json(&staging);
                    let id = change["id"].as_str().unwrap();
                    let val = change["value"].as_str().unwrap();
                    cfg["settings"][id] = json!(val);
                    fs::write(&staging, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
                    Ok(json!({
                        "format": "litheAgentProvidersEdit",
                        "version": 0,
                        "changed": true
                    }))
                } else {
                    providers_edit(params, Edit::Apply)
                }
            }
            other => sample_backend(other, params),
        });

    let before = test.read();
    assert_eq!(before["settings"].as_array().unwrap().len(), 3);

    // Valid select and toggle edits succeed and reflect in re-read.
    assert!(test.apply(json!({
        "op": "setSetting",
        "id": "sandboxMode",
        "value": "read-only"
    })));
    assert!(test.apply(json!({
        "op": "setSetting",
        "id": "autoApprove",
        "value": "true"
    })));
    let after = test.read();
    assert_eq!(after["settings"][0]["value"], json!("read-only"));
    assert_eq!(after["settings"][1]["value"], json!("true"));

    // Invalid option, unknown setting, and environment-overridden setting are refused cleanly.
    assert_eq!(
        test.refused(json!({ "op": "setSetting", "id": "sandboxMode", "value": "unknown" })),
        "agentProviders.invalidChange"
    );
    assert_eq!(
        test.refused(json!({ "op": "setSetting", "id": "autoApprove", "value": "maybe" })),
        "agentProviders.invalidChange"
    );
    assert_eq!(
        test.refused(json!({ "op": "setSetting", "id": "missing", "value": "x" })),
        "agentProviders.unknownSetting"
    );
    assert_eq!(
        test.refused(json!({ "op": "setSetting", "id": "envLocked", "value": "new" })),
        "agentProviders.overridden"
    );
}

#[test]
fn show_models_persists_per_agent_global_model_visibility_and_hide_builtin() {
    let test = ProvidersTest::new("global visibility", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    test.harness
        .link
        .set_answer(|function, params| match function {
            "providers.read" => providers_read(params).map(|mut answer| {
                answer["models"] = json!([
                    { "id": "builtin-a", "name": "Built-in A" },
                    { "id": "builtin-b", "name": "Built-in B" }
                ]);
                answer
            }),
            "providers.edit" => providers_edit(params, Edit::Apply),
            other => sample_backend(other, params),
        });

    let initial = test.read();
    assert!(initial.get("hiddenGlobalModels").is_none());
    assert!(initial.get("hideBuiltinModels").is_none());

    // Hide global models (including one whose model ID itself contains '/') and hide built-in models.
    let hidden = test.harness.run(
        "agentProviders.showModels",
        json!({
            "agent": AGENT_KEY,
            "hideGlobal": ["relay-one/gpt-5", "openrouter/anthropic/claude-opus-4"],
            "hideBuiltin": true
        }),
    );
    assert_eq!(hidden["changed"], json!(true));

    let after_hide = test.read();
    assert_eq!(
        after_hide["hiddenGlobalModels"],
        json!(["relay-one/gpt-5", "openrouter/anthropic/claude-opus-4"])
    );
    assert_eq!(after_hide["hideBuiltinModels"], json!(true));

    // Hiding a built-in model preserves hiddenGlobalModels and hideBuiltinModels.
    let builtin_hide = test.harness.run(
        "agentProviders.showModels",
        json!({
            "agent": AGENT_KEY,
            "hide": ["builtin-b"]
        }),
    );
    assert_eq!(builtin_hide["changed"], json!(true));
    let after_builtin = test.read();
    assert_eq!(
        after_builtin["hiddenGlobalModels"],
        json!(["relay-one/gpt-5", "openrouter/anthropic/claude-opus-4"])
    );
    assert_eq!(after_builtin["hideBuiltinModels"], json!(true));
    assert_eq!(after_builtin["models"][1]["shown"], json!(false));

    // Showing one global model and re-enabling built-in updates cleanly.
    let partial = test.harness.run(
        "agentProviders.showModels",
        json!({
            "agent": AGENT_KEY,
            "showGlobal": ["relay-one/gpt-5"],
            "hideBuiltin": false
        }),
    );
    assert_eq!(partial["changed"], json!(true));
    let after_partial = test.read();
    assert_eq!(
        after_partial["hiddenGlobalModels"],
        json!(["openrouter/anthropic/claude-opus-4"])
    );
    assert!(after_partial.get("hideBuiltinModels").is_none());

    // Invalid global model keys and conflicting show/hide are refused cleanly.
    for payload in [
        json!({ "agent": AGENT_KEY, "hideGlobal": ["missing-slash"] }),
        json!({ "agent": AGENT_KEY, "hideGlobal": ["bad id/model"] }),
        json!({ "agent": AGENT_KEY, "showGlobal": ["relay-one/m"], "hideGlobal": ["relay-one/m"] }),
    ] {
        assert_eq!(
            test.harness.refused("agentProviders.showModels", payload),
            "agentProviders.invalidChange"
        );
    }
}
