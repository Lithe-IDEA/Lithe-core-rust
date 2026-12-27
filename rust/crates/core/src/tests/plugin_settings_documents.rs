//! Consumer-facing command regressions for plugin settings document ownership.

use serde_json::{json, Value};

fn manifest() -> Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../shared/plugins/contract/v1/fixtures/settings/settings.plugin.json"
    )))
    .unwrap()
}

fn execute(command: &str, payload: Value) -> Value {
    serde_json::from_str(&crate::execute_json(
        &json!({
            "command": command, "payload": payload
        })
        .to_string(),
    ))
    .unwrap()
}

#[test]
fn settings_owner_mismatch_reports_the_owner_field_without_exposing_state() {
    let declared = manifest();
    for owner in [
        json!({"pluginID":"dev.example.other", "version":declared["version"]}),
        json!({"pluginID":declared["id"], "version":"999.0.0"}),
    ] {
        let response = execute(
            "plugins.declarative.settingsState",
            json!({"manifest":declared, "owner":owner}),
        );
        let data = &response["data"];
        assert_eq!(data["status"], "rejected", "{response}");
        assert_eq!(data["error"]["code"], "plugin.settings.ownerChanged");
        assert_eq!(data["error"]["field"], "owner");
        assert_eq!(
            data["error"]["message"],
            "The manifest does not match the captured installed package identity."
        );
        assert!(data.get("state").is_none());
    }
}

#[test]
fn settings_state_dispatches_with_core_owned_sources_and_normalized_scope() {
    let result = execute(
        "plugins.declarative.settingsState",
        json!({
            "manifest": manifest(),
            "globalDocument": "{\"dev.lithe.fixture.settings\":{\"dialyzer\":false}}",
            "projectDocument": "{\"dev.lithe.fixture.settings\":{\"mixEnv\":\"test\"}}"
        }),
    );
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["data"]["status"], "ok", "{result}");
    let state = &result["data"]["state"];
    assert_eq!(state["pluginID"], "dev.lithe.fixture.settings");
    let rows = state["rows"].as_array().unwrap();
    let dialyzer = rows
        .iter()
        .find(|row| row["declaration"]["id"] == "dialyzer")
        .unwrap();
    assert_eq!(dialyzer["effective"]["value"], false);
    assert_eq!(dialyzer["effective"]["source"], "global");
    let checks = rows
        .iter()
        .find(|row| row["declaration"]["id"] == "checks")
        .unwrap();
    assert_eq!(checks["scope"], "global");
    assert_eq!(checks["effect"], "nextRun");
    let mix = rows
        .iter()
        .find(|row| row["declaration"]["id"] == "mixEnv")
        .unwrap();
    assert_eq!(mix["global"]["value"], "dev");
    assert_eq!(mix["effective"]["value"], "test");
    assert_eq!(mix["effective"]["source"], "project");
}

#[test]
fn complete_edit_fixture_preserves_types_siblings_and_atomic_rejection() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/settings-documents.json"
    )))
    .unwrap();
    for case in fixture["editCases"].as_array().unwrap() {
        let result = execute(
            "plugins.declarative.editSettings",
            json!({
                "manifest": fixture["manifest"], "scope":case["scope"],
                "document":case["document"], "edits":case["edits"]
            }),
        );
        assert_eq!(result["ok"], true, "case {}: {result}", case["name"]);
        let outcome = &result["data"];
        if let Some(code) = case["errorCode"].as_str() {
            assert_eq!(
                outcome["status"], "rejected",
                "case {}: {result}",
                case["name"]
            );
            assert_eq!(
                outcome["error"]["code"], code,
                "case {}: {result}",
                case["name"]
            );
            assert!(
                outcome.get("edit").is_none(),
                "rejected edits must not expose partial content"
            );
        } else {
            assert_eq!(outcome["status"], "ok", "case {}: {result}", case["name"]);
            let text = outcome["edit"]["document"].as_str().unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(text).unwrap(),
                case["expected"],
                "case {}",
                case["name"]
            );
            assert_eq!(
                outcome["edit"]["effects"], case["effects"],
                "case {}",
                case["name"]
            );
            assert_eq!(
                outcome["edit"]["delete"],
                case["delete"].as_bool().unwrap_or(false)
            );
            if case["unchanged"] == true {
                assert_eq!(outcome["edit"]["changed"], false);
                assert_eq!(text, case["document"].as_str().unwrap());
            }
        }
    }
}

#[test]
fn missing_files_are_empty_but_empty_existing_documents_are_rejected() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/settings-documents.json"
    )))
    .unwrap();
    let valid = execute(
        "plugins.declarative.settingsState",
        json!({"manifest": fixture["manifest"]}),
    );
    assert_eq!(valid["data"]["status"], "ok", "{valid}");
    let invalid = execute(
        "plugins.declarative.settingsState",
        json!({"manifest": fixture["manifest"], "projectDocument":""}),
    );
    assert_eq!(
        invalid["data"]["error"]["code"], "plugin.settings.invalidDocument",
        "{invalid}"
    );
}

#[test]
fn invalid_stored_values_fall_back_without_hiding_raw_executable_overrides() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/settings-documents.json"
    )))
    .unwrap();
    let result = execute(
        "plugins.declarative.settingsState",
        json!({"manifest": fixture["manifest"],
        "globalDocument": "{\"dev.example.settings\":{\"flag\":\"false\",\"program\":\"relative\",\"dormant\":true}}",
        "projectDocument": "{\"dev.example.settings\":{\"count\":9}}"}),
    );
    let state = &result["data"]["state"];
    let rows = state["rows"].as_array().unwrap();
    let flag = rows
        .iter()
        .find(|row| row["declaration"]["id"] == "flag")
        .unwrap();
    assert_eq!(flag["effective"]["value"], true);
    assert_eq!(flag["effective"]["source"], "default");
    let count = rows
        .iter()
        .find(|row| row["declaration"]["id"] == "count")
        .unwrap();
    assert_eq!(count["effective"]["value"], 3);
    assert_eq!(state["settings"]["program"], "relative");
    assert!(state["settings"].get("dormant").is_none());
}

#[test]
fn document_size_and_batch_limits_reject_before_returning_replacement_text() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/settings-documents.json"
    )))
    .unwrap();
    let oversized = execute(
        "plugins.declarative.editSettings",
        json!({"manifest":fixture["manifest"],
        "scope":"global", "document":" ".repeat(1024*1024+1), "edits":[{"id":"flag","value":false}]}),
    );
    assert_eq!(
        oversized["data"]["error"]["code"],
        "plugin.settings.invalidDocument"
    );
    let edits: Vec<_> = (0..33)
        .map(|_| json!({"id":"flag","value":false}))
        .collect();
    let oversized = execute(
        "plugins.declarative.editSettings",
        json!({"manifest":fixture["manifest"],
        "scope":"global", "edits":edits}),
    );
    assert_eq!(
        oversized["data"]["error"]["code"],
        "plugin.settings.invalidEdit"
    );
}

#[test]
fn plugins_without_setting_declarations_do_not_request_native_document_reads() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/settings-documents.json"
    )))
    .unwrap();
    let mut manifest = fixture["manifest"].clone();
    manifest.as_object_mut().unwrap().remove("settings");
    manifest["requires"]
        .as_object_mut()
        .unwrap()
        .remove("settings");
    let result = execute(
        "plugins.declarative.settingsState",
        json!({"manifest": manifest}),
    );
    assert_eq!(result["data"]["status"], "ok", "{result}");
    assert_eq!(result["data"]["state"]["storage"]["readRequired"], false);
    assert_eq!(result["data"]["state"]["rows"], json!([]));
}

#[test]
fn editor_projection_owns_scope_reset_values_and_section_grouping() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/settings-documents.json"
    )))
    .unwrap();
    let mut manifest = fixture["manifest"].clone();
    manifest["settings"][0]["section"] = json!("Server");
    manifest["settings"][1]["section"] = json!("General");
    let result = execute(
        "plugins.declarative.settingsState",
        json!({"manifest": manifest,
        "globalDocument":"{\"dev.example.settings\":{\"flag\":false,\"count\":\"invalid\"}}",
        "projectDocument":"{\"dev.example.settings\":{\"flag\":true}}"}),
    );
    assert_eq!(result["data"]["status"], "ok", "{result}");
    let state = &result["data"]["state"];
    assert_eq!(state["metadata"]["displayName"], "Settings Fixture");
    assert_eq!(state["metadata"]["version"], "1.0.0");
    assert_eq!(state["sections"][0]["title"], "");
    assert_eq!(state["sections"][1]["title"], "General");
    assert_eq!(state["sections"][2]["title"], "Server");
    let rows = state["rows"].as_array().unwrap();
    let flag = rows
        .iter()
        .position(|row| row["declaration"]["id"] == "flag")
        .unwrap();
    let count = rows
        .iter()
        .position(|row| row["declaration"]["id"] == "count")
        .unwrap();
    assert_eq!(state["sections"][1]["rows"], json!([count]));
    assert_eq!(state["sections"][2]["rows"], json!([flag]));
    let project = &state["editors"]["project"];
    assert_eq!(project[flag]["value"], true);
    assert_eq!(project[flag]["input"]["on"], true);
    assert_eq!(project[flag]["resetInput"]["on"], false);
    assert_eq!(project[flag]["resetValue"], false);
    assert_eq!(project[flag]["editable"], true);
    assert_eq!(project[flag]["overridden"], true);
    assert_eq!(project[count]["editable"], false);
    assert_eq!(project[count]["value"], 3);
    assert_eq!(project[count]["input"]["text"], "3");
    assert_eq!(project[count]["invalidStored"], true);
    let global = &state["editors"]["global"];
    assert_eq!(global[flag]["value"], false);
    assert_eq!(global[flag]["resetValue"], true);
    assert_eq!(global[flag]["source"], "global");
    assert_eq!(global[count]["invalidStored"], true);
}

#[test]
fn setting_action_plans_match_shared_fixture_without_starting_a_process() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/settings-actions.json"
    )))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let mut declared = manifest();
        if let Some(confirmation) = case.get("confirmation") {
            declared["settingActions"][0]["confirm"] = confirmation.clone();
        }
        let mut input = case["input"].clone();
        input["manifest"] = declared;
        let response = execute("plugins.declarative.settingsActionPlan", input);
        if let Some(code) = case.get("error") {
            assert_eq!(
                &response["data"]["error"]["code"], code,
                "{case}: {response}"
            );
        } else {
            assert_eq!(response["data"]["plan"], case["plan"], "{case}: {response}");
        }
    }
}

#[test]
fn settings_surfaces_shared_vectors() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/settings-surfaces.json"
    )))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let response = execute(case["command"].as_str().unwrap(), case["input"].clone());
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        let data = &response["data"];
        assert_eq!(
            data["status"], case["status"],
            "{}: {response}",
            case["name"]
        );
        if let Some(count) = case["pages"].as_u64() {
            assert_eq!(
                data["pages"].as_array().unwrap().len() as u64,
                count,
                "{response}"
            );
        }
        if let Some(region) = case.get("region") {
            assert_eq!(
                &data["pages"][0]["contributors"][0]["region"], region,
                "{response}"
            );
        }
        if !case["delivery"].is_null() {
            assert_eq!(data["delivery"], case["delivery"], "{response}");
        }
        if !case["rowIDs"].is_null() {
            assert_eq!(
                json!(data["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["id"].clone())
                    .collect::<Vec<_>>()),
                case["rowIDs"],
                "{response}"
            );
        }
    }
}

#[test]
fn settings_navigation_reserves_capacity_for_host_rows() {
    let mut items = vec![
        json!({"id":"languages","title":"Languages","parent":null,"group":false,"expanded":false}),
    ];
    for index in 0..512 {
        items.push(json!({"id":format!("language:{index}"),"title":format!("Language {index}"),"parent":"languages","group":false,"expanded":false}));
    }
    let response = execute(
        "plugins.settings.navigation",
        json!({"items":items,"query":""}),
    );
    assert_eq!(response["data"]["status"], "ok", "{response}");
    assert_eq!(response["data"]["rows"].as_array().unwrap().len(), 513);
}

fn build_tree(languages: usize) -> Vec<Value> {
    let mut items = vec![
        json!({"id":"build","title":"Build","parent":null,"group":true,"expanded":true}),
        json!({"id":"toolchains","title":"Toolchains","parent":"build","group":false,"expanded":false}),
        json!({"id":"kind:language","title":"Languages","parent":"build","group":true,"expanded":true}),
    ];
    for index in 0..languages {
        items.push(json!({"id":format!("language:{index}"),"title":format!("Language {index}"),"parent":"kind:language","group":false,"expanded":false,"keywords":if index == 9 {"cargo"} else {""}}));
    }
    items
}

fn navigation_rows(items: Vec<Value>, query: &str) -> Vec<Value> {
    let response = execute(
        "plugins.settings.navigation",
        json!({"items":items,"query":query}),
    );
    assert_eq!(response["data"]["status"], "ok", "{response}");
    response["data"]["rows"].as_array().unwrap().clone()
}

/// An expanded kind under a group lists every page at the third level with its
/// path; search lists hits with their path.
#[test]
fn settings_navigation_lists_a_third_level_and_search_hits_with_their_path() {
    let rows = navigation_rows(build_tree(12), "");
    assert_eq!(rows.len(), 3 + 12);
    assert_eq!(rows[2]["level"], 1);
    assert_eq!(rows[3]["level"], 2);
    assert_eq!(rows[14]["id"], "language:11");
    assert_eq!(rows[14]["path"], json!(["Build", "Languages"]));
    assert!(rows.iter().all(|row| row["matched"] == false));

    let rows = navigation_rows(build_tree(12), "CARGO");
    let ids: Vec<_> = rows.iter().map(|row| row["id"].clone()).collect();
    assert_eq!(ids, ["build", "kind:language", "language:9"]);
    assert_eq!(rows[2]["matched"], true);
    assert_eq!(rows[2]["path"], json!(["Build", "Languages"]));
    assert_eq!(rows[0]["matched"], false);

    // A matched kind shows every page below it.
    let rows = navigation_rows(build_tree(12), "languages");
    assert_eq!(rows.len(), 2 + 12);
}

#[test]
fn settings_navigation_rejects_a_fourth_level_cycles_and_unknown_fields() {
    let mut deep = build_tree(1);
    deep.push(json!({"id":"too-deep","title":"Deep","parent":"language:0","group":false,"expanded":false}));
    let mut cycle = build_tree(0);
    cycle.push(json!({"id":"a","title":"A","parent":"b","group":false,"expanded":false}));
    cycle.push(json!({"id":"b","title":"B","parent":"a","group":false,"expanded":false}));
    for items in [deep, cycle] {
        let response = execute(
            "plugins.settings.navigation",
            json!({"items":items,"query":""}),
        );
        assert_eq!(response["data"]["status"], "rejected", "{response}");
    }

    // Fields the projection does not read, such as the removed `limit`, are an
    // invalid request rather than silently ignored.
    let mut unknown = build_tree(1);
    unknown[2]["limit"] = json!(6);
    let response = execute(
        "plugins.settings.navigation",
        json!({"items":unknown,"query":""}),
    );
    assert_eq!(response["error"]["code"], "invalid_request", "{response}");
}

fn contract_settings_file(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/../../../shared/plugins/contract/v1/fixtures/settings/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn localized_state(language: &str, localizations: Option<Value>) -> Value {
    let mut payload = json!({"manifest": manifest(), "language": language});
    if let Some(localizations) = localizations {
        payload["localizations"] = localizations;
    }
    let result = execute("plugins.declarative.settingsState", payload);
    assert_eq!(result["data"]["status"], "ok", "{result}");
    result["data"]["state"].clone()
}

fn section_titles(sections: &Value) -> Vec<String> {
    sections
        .as_array()
        .unwrap()
        .iter()
        .map(|section| section["title"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn settings_state_names_translation_candidates_before_they_are_read() {
    let plain = execute(
        "plugins.declarative.settingsState",
        json!({"manifest": manifest()}),
    );
    assert_eq!(plain["data"]["state"]["localization"], Value::Null);
    let state = localized_state("zh-Hans", None);
    assert_eq!(
        state["localization"],
        json!({"language":"zh-Hans","candidates":["l10n/zh-Hans.json","l10n/zh.json"],
            "maximumBytes":1048576,"readRequired":true,"applied":null,"rejected":[]})
    );
    assert_eq!(state["rows"][0]["declaration"]["title"], "Checks");
}

#[test]
fn settings_state_shows_packaged_translation_and_keeps_manifest_identity() {
    let text = contract_settings_file("l10n/zh-Hans.json");
    let state = localized_state("zh-Hans", Some(json!({ "l10n/zh-Hans.json": text })));
    assert_eq!(state["localization"]["applied"], "l10n/zh-Hans.json");
    let row = |id: &str| {
        state["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["declaration"]["id"] == id)
            .unwrap()
            .clone()
    };
    let checks = row("checks");
    assert_eq!(checks["declaration"]["title"], "检查项");
    assert_eq!(checks["declaration"]["options"][0]["value"], "format");
    assert_eq!(checks["declaration"]["options"][0]["title"], "格式检查");
    assert_eq!(checks["declaration"]["options"][1]["title"], "Credo");
    assert_eq!(row("dialyzer")["declaration"]["title"], "Dialyzer 静态分析");
    let mix_env = row("mixEnv");
    assert_eq!(mix_env["declaration"]["title"], "MIX_ENV");
    assert_eq!(mix_env["declaration"]["section"], "Server");
    assert_eq!(state["actions"][0]["title"], "重建 PLT");
    assert_eq!(state["actions"][0]["function"], "dialyzer.rebuild");
    let english = localized_state("en", Some(json!({})));
    assert_eq!(english["localization"]["applied"], Value::Null);
    assert_eq!(section_titles(&english["sections"]), ["", "Server"]);
    // Translated headings keep the manifest's grouping and order.
    assert_eq!(section_titles(&state["sections"]), ["", "服务器"]);
    for (translated, original) in state["sections"]
        .as_array()
        .unwrap()
        .iter()
        .zip(english["sections"].as_array().unwrap())
    {
        assert_eq!(translated["rows"], original["rows"]);
        assert_eq!(translated["actions"], original["actions"]);
    }
    let elixir = state["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|page| page["key"] == "language:elixir")
        .unwrap();
    assert_eq!(section_titles(&elixir["sections"]), ["", "服务器"]);
    // Translated keywords follow the manifest ones, so either language finds
    // the page; a keyword both name appears once.
    assert_eq!(
        elixir["region"],
        json!({"id": "otp", "keywords": ["OTP", "BEAM", "虚拟机"]})
    );
    assert_eq!(state["region"], Value::Null);
    let english = english["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|page| page["key"] == "language:elixir")
        .unwrap();
    assert_eq!(english["region"]["keywords"], json!(["OTP", "BEAM"]));
}

/// The settings catalog shows each contributor's region and, with an
/// interface language, translates headings and keywords the same way the
/// settings state does.
#[test]
fn settings_catalog_carries_regions_and_translates_them() {
    let declared = manifest();
    let owner = json!({"pluginID": declared["id"], "version": declared["version"]});
    let contributor = |response: &Value| {
        assert_eq!(response["data"]["status"], "ok", "{response}");
        response["data"]["pages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|page| page["key"] == "language:elixir")
            .unwrap()["contributors"][0]
            .clone()
    };
    let plain = contributor(&execute(
        "plugins.settings.catalog",
        json!({"plugins": [{"manifest": declared, "owner": owner, "enabled": true}]}),
    ));
    assert_eq!(section_titles(&plain["sections"]), ["", "Server"]);
    assert_eq!(
        plain["region"],
        json!({"id": "otp", "keywords": ["OTP", "BEAM"]})
    );
    assert_eq!(plain["localization"], Value::Null);

    let text = contract_settings_file("l10n/zh-Hans.json");
    let translated = contributor(&execute(
        "plugins.settings.catalog",
        json!({"language": "zh-Hans", "plugins": [{
            "manifest": declared, "owner": owner, "enabled": true,
            "localizations": {"l10n/zh-Hans.json": text}
        }]}),
    ));
    assert_eq!(section_titles(&translated["sections"]), ["", "服务器"]);
    assert_eq!(
        translated["region"]["keywords"],
        json!(["OTP", "BEAM", "虚拟机"])
    );
    assert_eq!(translated["localization"]["applied"], "l10n/zh-Hans.json");

    let unread = contributor(&execute(
        "plugins.settings.catalog",
        json!({"language": "zh-Hans", "plugins": [{"manifest": declared, "owner": owner, "enabled": true}]}),
    ));
    assert_eq!(unread["localization"]["readRequired"], true);

    let refused = execute(
        "plugins.settings.catalog",
        json!({"language": "zh-Hans", "plugins": [{
            "manifest": declared, "owner": owner, "enabled": true,
            "localizations": {"l10n/en.json": "{}"}
        }]}),
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"]["code"], "invalid_request");
}

#[test]
fn settings_state_localization_fixture_cases() {
    let fixture: Value =
        serde_json::from_str(&contract_settings_file("localization-cases.json")).unwrap();
    assert_eq!(fixture["manifest"], "settings.plugin.json");
    for case in fixture["cases"].as_array().unwrap() {
        let files: serde_json::Map<String, Value> = case["files"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(path, file)| {
                let text = file
                    .as_str()
                    .map_or_else(|| file.to_string(), str::to_owned);
                (path.clone(), json!(text))
            })
            .collect();
        let state = localized_state(
            case["language"].as_str().unwrap(),
            Some(Value::Object(files)),
        );
        let report = &state["localization"];
        assert_eq!(report["applied"], case["applied"], "case {}", case["name"]);
        let rejected: Vec<_> = report["rejected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rejection| {
                assert_eq!(
                    rejection["error"]["code"], "plugin.settings.invalidLocalization",
                    "case {}",
                    case["name"]
                );
                json!({"path": rejection["path"], "field": rejection["error"]["field"]})
            })
            .collect();
        assert_eq!(
            Value::Array(rejected),
            case["rejected"],
            "case {}",
            case["name"]
        );
    }
}

#[test]
fn settings_state_refuses_malformed_localization_requests() {
    for (payload, detail) in [
        (json!({"language": "zh_Hans"}), "language must be a tag"),
        (
            json!({"language": "zh-Hans", "localizations": {"l10n/en.json": "{}"}}),
            "not a candidate",
        ),
        (json!({"localizations": {}}), "require language"),
    ] {
        let mut request = payload.clone();
        request["manifest"] = manifest();
        let response = execute("plugins.declarative.settingsState", request);
        assert_eq!(response["ok"], false, "{payload}: {response}");
        assert_eq!(response["error"]["code"], "invalid_request", "{response}");
        assert!(
            response["error"]["details"]
                .as_str()
                .is_some_and(|details| details.contains(detail)),
            "{response}"
        );
    }
}
