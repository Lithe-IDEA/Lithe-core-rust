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
