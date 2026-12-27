use lithe_plugin_marketplace::{
    install_review_command, recommend_for_workspace_command, resolve_source_command,
    validate_index_command,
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

const INDEX: &str = contract_file!("fixtures/marketplace/index.json");
const INDEX_CASES: &str = contract_file!("fixtures/marketplace/index-cases.json");
const INVALID_ENTRIES: &str = contract_file!("fixtures/marketplace/invalid-index-entries.json");
const SOURCE_URLS: &str = contract_file!("fixtures/marketplace/source-urls.json");
const UNREVIEWED_CASES: &str = contract_file!("fixtures/marketplace/unreviewed-cases.json");
const DEPENDENCIES: &str = contract_file!("fixtures/marketplace/dependencies.json");
const RECOMMENDATIONS: &str = contract_file!("fixtures/marketplace/recommendations.json");
const RECOMMENDATION_CASES: &str =
    contract_file!("fixtures/marketplace/recommendations-cases.json");
const INSTALL_REVIEWS: &str = contract_file!("fixtures/marketplace/install-reviews.json");
const PHP_FIXTURE: &str = contract_file!("fixtures/languages/language-packaged-server.plugin.json");
const GO_FIXTURE: &str = contract_file!("fixtures/languages/language-system-command.plugin.json");
const MIX_FIXTURE: &str =
    contract_file!("fixtures/build-providers/build-provider-language-server.plugin.json");
const BUILD_PROVIDER_FIXTURE: &str =
    contract_file!("fixtures/build-providers/build-provider.plugin.json");
const CARGO_FIXTURE: &str = contract_file!("fixtures/build-systems/build-static-file.plugin.json");

fn json_file(source: &str) -> Value {
    serde_json::from_str(source).expect("fixture is JSON")
}

fn manifest_fixture(name: &str) -> Value {
    match name {
        "language-packaged-server.plugin.json" => json_file(PHP_FIXTURE),
        "language-system-command.plugin.json" => json_file(GO_FIXTURE),
        "build-provider-language-server.plugin.json" => json_file(MIX_FIXTURE),
        "build-provider.plugin.json" => json_file(BUILD_PROVIDER_FIXTURE),
        "build-static-file.plugin.json" => json_file(CARGO_FIXTURE),
        other => panic!("unknown fixture {other}"),
    }
}

fn validate(index: Value, source_kind: &str, platform: &str) -> Value {
    validate_for_host(index, source_kind, platform, None)
}

fn validate_for_host(
    index: Value,
    source_kind: &str,
    platform: &str,
    host_capabilities: Option<&Value>,
) -> Value {
    let mut payload = json!({
        "index": index,
        "sourceKind": source_kind,
        "platform": platform,
    });
    if let Some(capabilities) = host_capabilities {
        payload["hostCapabilities"] = capabilities.clone();
    }
    validate_index_command(payload).expect("payload is well formed")
}

/// Asserts that every key in `expected` has the same value in `actual`, so a
/// fixture states only the facts it is about.
fn assert_subset(actual: &Value, expected: &Value, context: &str) {
    match expected {
        Value::Object(fields) => {
            for (key, value) in fields {
                assert_subset(&actual[key], value, &format!("{context}.{key}"));
            }
        }
        _ => assert_eq!(actual, expected, "{context}"),
    }
}

fn apply_edit(target: &mut Value, edit: &Value) {
    let path = edit["path"].as_str().unwrap();
    let (parent_path, key) = path.rsplit_once('/').unwrap();
    let parent = target.pointer_mut(parent_path).expect("edit parent exists");
    match edit["op"].as_str().unwrap() {
        "set" => match parent {
            Value::Array(items) => items[key.parse::<usize>().unwrap()] = edit["value"].clone(),
            Value::Object(fields) => {
                fields.insert(key.to_string(), edit["value"].clone());
            }
            _ => panic!("cannot edit {path}"),
        },
        "remove" => {
            parent.as_object_mut().unwrap().remove(key);
        }
        other => panic!("unknown edit {other}"),
    }
}

#[test]
fn index_fixture_cases_match_expected_availability() {
    let cases = json_file(INDEX_CASES);
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let outcome = validate_for_host(
            json_file(INDEX),
            case["sourceKind"].as_str().unwrap(),
            case["platform"].as_str().unwrap(),
            case.get("hostCapabilities"),
        );
        assert_eq!(outcome["status"], "ok", "{name}: {outcome}");
        let plugins = outcome["index"]["plugins"].as_array().unwrap();
        let expected_plugins = case["expected"]["plugins"].as_array().unwrap();
        assert_eq!(plugins.len(), expected_plugins.len(), "{name}: {outcome}");
        for (actual, expected) in plugins.iter().zip(expected_plugins) {
            assert_subset(actual, expected, name);
        }
        let rejected = outcome["index"]["rejected"].as_array().unwrap();
        let expected_rejected = case["expected"]["rejected"].as_array().unwrap();
        assert_eq!(rejected.len(), expected_rejected.len(), "{name}: {outcome}");
        for (actual, expected) in rejected.iter().zip(expected_rejected) {
            assert_eq!(actual["id"], expected["id"], "{name}");
            assert_eq!(
                actual["error"]["code"], expected["code"],
                "{name}: {actual}"
            );
        }
    }
}

#[test]
fn accepted_entries_are_normalized_newest_first() {
    let outcome = validate(json_file(INDEX), "official", "darwin-arm64");
    let zig = &outcome["index"]["plugins"][3];
    assert_eq!(zig["tags"], json!(["language", "zig"]));
    assert_eq!(
        zig["localizedDescriptions"],
        json!({ "zh-Hans": "Zig 语言服务器与测试运行集成。" })
    );
    // The index lists 1.9.0 before 2.0.0; hosts always see newest first.
    assert_eq!(zig["versions"][0]["version"], "2.0.0");
    assert_eq!(zig["versions"][1]["version"], "1.9.0");
    assert_eq!(zig["latestReleaseDate"], "2026-09-20");
    assert_eq!(zig["repository"], "https://github.com/example/lithe-zig");
}

#[test]
fn a_release_tag_prefix_is_derived_only_from_one_consistent_convention() {
    let elixir = |edit: Option<&str>| {
        let mut entry = json_file(INDEX)["plugins"][3].clone();
        assert_eq!(entry["id"], "io.example.elixir-tools");
        if let Some(url) = edit {
            *entry
                .pointer_mut("/versions/1/downloads/0/downloadURL")
                .unwrap() = json!(url);
        }
        let outcome = validate(
            json!({ "schemaVersion": 0, "plugins": [entry] }),
            "thirdParty",
            "darwin-arm64",
        );
        assert_eq!(outcome["index"]["rejected"], json!([]), "{outcome}");
        outcome["index"]["plugins"][0]["releaseTagPrefix"].clone()
    };
    assert_eq!(elixir(None), json!("v"));
    let base = "https://github.com/example/lithe-elixir/releases/download";
    for tag in [
        // Another plugin's prefix in the same entry: two conventions.
        "elixir-v2.0.0",
        // A tag for a version other than the one listing it.
        "v2.0.1",
        // No version at the end, and an escaped segment.
        "latest",
        "v%32.0.0",
    ] {
        let url = format!("{base}/{tag}/elixir-tools-2.0.0.zip");
        assert_eq!(elixir(Some(&url)), Value::Null, "{tag}");
    }
}

#[test]
fn invalid_index_entries_report_their_stable_codes() {
    let cases = json_file(INVALID_ENTRIES);
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut entry = json_file(INDEX)["plugins"][0].clone();
        for edit in case["edits"].as_array().unwrap() {
            apply_edit(&mut entry, edit);
        }
        let outcome = validate(
            json!({ "schemaVersion": 0, "plugins": [entry] }),
            "thirdParty",
            "darwin-arm64",
        );
        assert_eq!(outcome["status"], "ok", "{name}: {outcome}");
        assert!(
            outcome["index"]["plugins"].as_array().unwrap().is_empty(),
            "{name}: {outcome}"
        );
        assert_eq!(
            outcome["index"]["rejected"][0]["error"]["code"], case["expectedCode"],
            "{name}: {outcome}"
        );
    }
}

/// index.json's entry `io.example.zig-support` with `edits` laid over it.
fn community_entry(edits: &Value) -> Value {
    let index = json_file(INDEX);
    let mut entry = index["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "io.example.zig-support")
        .unwrap()
        .clone();
    for (field, value) in edits.as_object().unwrap() {
        entry[field] = value.clone();
    }
    entry
}

#[test]
fn unreviewed_fixture_cases_never_disturb_the_index() {
    let index = json_file(INDEX);
    let alone = validate(index.clone(), "thirdParty", "darwin-arm64");
    let own_plugins = alone["index"]["plugins"].as_array().unwrap();
    let own_rejected = alone["index"]["rejected"].as_array().unwrap();
    assert!(own_plugins
        .iter()
        .all(|plugin| plugin["unreviewed"] == false));

    let cases = json_file(UNREVIEWED_CASES);
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let unreviewed = case.get("unreviewed").cloned().unwrap_or_else(|| {
            let entries = case["entries"].as_array().unwrap();
            let plugins: Vec<Value> = entries.iter().map(community_entry).collect();
            json!({ "schemaVersion": 0, "plugins": plugins })
        });
        let outcome = validate_index_command(json!({
            "index": index,
            "unreviewed": unreviewed,
            "sourceKind": "thirdParty",
            "platform": "darwin-arm64",
        }))
        .unwrap();
        assert_eq!(outcome["status"], "ok", "{name}: {outcome}");
        let plugins = outcome["index"]["plugins"].as_array().unwrap();
        let (own, added) = plugins.split_at(own_plugins.len());
        assert_eq!(own, own_plugins, "{name}");
        assert!(
            added.iter().all(|plugin| plugin["unreviewed"] == true),
            "{name}: {outcome}"
        );
        let ids: Vec<&Value> = added.iter().map(|plugin| &plugin["id"]).collect();
        let accepted: Vec<&Value> = case["accepted"].as_array().unwrap().iter().collect();
        assert_eq!(ids, accepted, "{name}: {outcome}");

        let rejected = outcome["index"]["rejected"].as_array().unwrap();
        let (own, refused) = rejected.split_at(own_rejected.len());
        assert_eq!(own, own_rejected, "{name}");
        let refused: Vec<Value> = refused
            .iter()
            .map(|entry| {
                json!({
                    "id": entry["id"],
                    "code": entry["error"]["code"],
                    "field": entry["error"]["field"],
                })
            })
            .collect();
        assert_eq!(json!(refused), case["rejected"], "{name}: {outcome}");
    }
}

#[test]
fn an_unreviewed_entry_cannot_take_an_id_the_index_names() {
    let id = "io.github.example.zig-extra";
    let mut reviewed = community_entry(&json!({ "id": id }));
    for broken in [false, true] {
        if broken {
            // The index's own entry is refused, and its ID stays reserved.
            reviewed["license"] = json!("");
        }
        let outcome = validate_index_command(json!({
            "index": { "schemaVersion": 0, "plugins": [reviewed.clone()] },
            "unreviewed": {
                "schemaVersion": 0,
                "plugins": [community_entry(&json!({ "id": id, "name": "Impostor" }))],
            },
            "sourceKind": "thirdParty",
            "platform": "darwin-arm64",
        }))
        .unwrap();
        let plugins = outcome["index"]["plugins"].as_array().unwrap();
        assert_eq!(plugins.len(), usize::from(!broken), "{outcome}");
        assert!(
            plugins.iter().all(|plugin| plugin["name"] != "Impostor"),
            "{outcome}"
        );
        let last = outcome["index"]["rejected"].as_array().unwrap().last();
        assert_eq!(
            last.unwrap()["error"]["code"],
            "plugin.index.duplicate",
            "{outcome}"
        );
    }
}

/// Validates the index fixture with a dependency list and returns the
/// dependencies of `io.example.zig-support` and the refusals the list added.
fn with_dependencies(list: Value) -> (Value, Vec<Value>) {
    let index = json_file(INDEX);
    let alone = validate(index.clone(), "thirdParty", "darwin-arm64");
    let outcome = validate_index_command(json!({
        "index": index,
        "dependencies": list,
        "sourceKind": "thirdParty",
        "platform": "darwin-arm64",
    }))
    .unwrap();
    let plugins = outcome["index"]["plugins"].as_array().unwrap();
    let own = alone["index"]["plugins"].as_array().unwrap();
    assert_eq!(plugins.len(), own.len(), "{outcome}");
    for (plugin, own) in plugins.iter().zip(own) {
        assert_eq!(plugin["id"], own["id"]);
        assert_eq!(own["dependencies"], json!([]), "{own}");
        if plugin["id"] != "io.example.zig-support" {
            assert_eq!(plugin, own);
        }
    }
    let zig = plugins
        .iter()
        .find(|plugin| plugin["id"] == "io.example.zig-support");
    let own_refusals = alone["index"]["rejected"].as_array().unwrap().len();
    let refused = outcome["index"]["rejected"].as_array().unwrap()[own_refusals..]
        .iter()
        .map(|entry| json!([entry["id"], entry["error"]["code"], entry["error"]["field"]]))
        .collect();
    (zig.unwrap()["dependencies"].clone(), refused)
}

#[test]
fn listings_carry_the_dependencies_of_the_companion_list() {
    let list = json_file(DEPENDENCIES);
    let expected = list["plugins"][0]["dependencies"].clone();
    assert_eq!(with_dependencies(list.clone()), (expected.clone(), vec![]));

    // An extension of two points of one plugin is one dependency, and an entry
    // for a plugin the index does not list is of no use.
    let mut repeated = list;
    let entry = repeated["plugins"][0]["dependencies"].as_array_mut();
    entry.unwrap().push(expected[0].clone());
    let unlisted = json!({ "id": "io.example.unlisted", "version": "1.0.0", "dependencies": [] });
    repeated["plugins"].as_array_mut().unwrap().push(unlisted);
    assert_eq!(with_dependencies(repeated), (expected, vec![]));
}

#[test]
fn a_malformed_dependency_list_never_disturbs_the_index() {
    let id = "io.example.zig-support";
    let list = |plugins: Value| json!({ "schemaVersion": 0, "plugins": plugins });
    let entry =
        |dependencies: Value| json!({ "id": id, "version": "2.0.0", "dependencies": dependencies });
    let charts = json!([{ "id": "io.example.charts", "name": "Charts" }]);
    let invalid = "plugin.index.invalid";
    let unsupported = json!([
        null,
        "plugin.index.schemaUnsupported",
        "dependencies.schemaVersion"
    ]);
    for (document, dependencies, refusal) in [
        (json!([]), json!([]), unsupported.clone()),
        (
            json!({ "schemaVersion": 1, "plugins": [] }),
            json!([]),
            unsupported,
        ),
        (
            json!({ "schemaVersion": 0 }),
            json!([]),
            json!([null, invalid, "dependencies.plugins"]),
        ),
        (
            list(json!([{ "id": id }])),
            json!([]),
            json!([id, invalid, "dependencies.plugins[0]"]),
        ),
        (
            list(json!([{ "id": id, "version": "2", "dependencies": [] }])),
            json!([]),
            json!([id, invalid, "dependencies.plugins[0].version"]),
        ),
        (
            list(json!([entry(
                json!([{ "id": "Charts", "name": "Charts" }])
            )])),
            json!([]),
            json!([id, invalid, "dependencies.plugins[0].dependencies[0].id"]),
        ),
        (
            list(json!([entry(
                json!([{ "id": "io.example.charts", "name": "a\nb" }])
            )])),
            json!([]),
            json!([id, invalid, "dependencies.plugins[0].dependencies[0].name"]),
        ),
        (
            list(json!([entry(charts.clone()), entry(json!([]))])),
            charts,
            json!([id, "plugin.index.duplicate", "dependencies.plugins[1].id"]),
        ),
    ] {
        let outcome = with_dependencies(document.clone());
        assert_eq!(outcome, (dependencies, vec![refusal]), "{document}");
    }
}

#[test]
fn whole_index_problems_reject_the_index() {
    for (index, code) in [
        (
            json!({ "schemaVersion": 1, "plugins": [] }),
            "plugin.index.schemaUnsupported",
        ),
        (json!({ "plugins": [] }), "plugin.index.invalid"),
        (json!({ "schemaVersion": 0 }), "plugin.index.invalid"),
        (
            json!({ "schemaVersion": 0, "plugins": [], "mirror": "x" }),
            "plugin.index.invalid",
        ),
        (json!([]), "plugin.index.invalid"),
    ] {
        let outcome = validate(index.clone(), "thirdParty", "darwin-arm64");
        assert_eq!(outcome["status"], "rejected", "{index}: {outcome}");
        assert_eq!(outcome["error"]["code"], code, "{index}: {outcome}");
    }
}

#[test]
fn source_url_fixtures_resolve_to_expected_index_urls() {
    let cases = json_file(SOURCE_URLS);
    for case in cases["cases"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        let mut payload = json!({ "url": input });
        if let Some(commit) = case.get("commit") {
            payload["commit"] = commit.clone();
        }
        let outcome = resolve_source_command(payload).unwrap();
        if let Some(code) = case.get("expectedCode") {
            assert_eq!(outcome["status"], "rejected", "{input}: {outcome}");
            assert_eq!(&outcome["error"]["code"], code, "{input}: {outcome}");
        } else {
            assert_eq!(outcome["status"], "ok", "{input}: {outcome}");
            assert_eq!(outcome["source"], case["expected"], "{input}");
        }
    }
}

#[test]
fn install_review_fixtures_match_golden_outcomes() {
    let cases = json_file(INSTALL_REVIEWS);
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut manifest = manifest_fixture(case["base"].as_str().unwrap());
        for edit in case["edits"].as_array().into_iter().flatten() {
            apply_edit(&mut manifest, edit);
        }
        let mut payload = json!({ "manifest": manifest });
        if let Some(id) = case.get("expectedID") {
            payload["expectedID"] = id.clone();
        }
        if let Some(version) = case.get("expectedVersion") {
            payload["expectedVersion"] = version.clone();
        }
        if let Some(capabilities) = case.get("hostCapabilities") {
            payload["hostCapabilities"] = capabilities.clone();
        }
        if let Some(approved_from) = case.get("approvedFrom") {
            // The approval recorded for the installed version is exactly the
            // program list its own review produced.
            let approved = install_review_command(json!({
                "manifest": manifest_fixture(approved_from.as_str().unwrap())
            }))
            .unwrap();
            payload["approvedPrograms"] = approved["review"]["programs"].clone();
        }
        let outcome = install_review_command(payload).unwrap();
        if let Some(code) = case.get("expectedCode") {
            assert_eq!(outcome["status"], "rejected", "{name}: {outcome}");
            assert_eq!(&outcome["error"]["code"], code, "{name}: {outcome}");
            if let Some(field) = case.get("expectedField") {
                assert_eq!(&outcome["error"]["field"], field, "{name}: {outcome}");
            }
            continue;
        }
        assert_eq!(outcome["status"], "ok", "{name}: {outcome}");
        let review = &outcome["review"];
        let mut expected = case["expected"].clone();
        if let Some(count) = expected.as_object_mut().unwrap().remove("newProgramCount") {
            assert_eq!(
                review["newPrograms"].as_array().unwrap().len() as u64,
                count.as_u64().unwrap(),
                "{name}: {review}"
            );
        }
        assert_subset(review, &expected, name);
    }
}

/// A version carries its `requires` to the host, unknown capability IDs
/// included, so a host can say what an unavailable version needs.
#[test]
fn versions_list_their_capabilities() {
    let outcome = validate(json_file(INDEX), "thirdParty", "darwin-arm64");
    let elixir = outcome["index"]["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "io.example.elixir-tools")
        .unwrap();
    assert_eq!(
        elixir["versions"][0]["requires"],
        json!({ "debuggers": 0, "languages": 0 })
    );
    assert_eq!(
        elixir["versions"][2]["requires"],
        json!({ "languageServers": 0, "languages": 0 })
    );
    assert_eq!(
        elixir["versions"][1]["requires"],
        json!({ "buildProviders": 0, "buildSystems": 0, "languageServers": 0, "languages": 0 })
    );
    let zig = outcome["index"]["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "io.example.zig-support")
        .unwrap();
    assert_eq!(
        zig["versions"][0]["requires"],
        json!({ "languageServers": 0, "languages": 0 })
    );
}

/// Market filtering uses the same requirements for own and shared providers;
/// hosts without build providers keep the language-only version.
#[test]
fn build_provider_versions_require_host_support_before_download() {
    for manifest in [json_file(BUILD_PROVIDER_FIXTURE), json_file(MIX_FIXTURE)] {
        let mut index = json_file(INDEX);
        let entry = index["plugins"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|entry| entry["id"] == "io.example.elixir-tools")
            .unwrap();
        entry["versions"][1]["requires"] = manifest["requires"].clone();
        let mut host = json!({
            "buildSystems": [0], "languages": [0], "languageServers": [0], "settings": [0]
        });
        for (versions, expected_version) in [
            // The host offers no buildProviders.
            (None, "1.0.0"),
            // The host offers only a contract version Core does not speak.
            (Some(json!([1])), "1.0.0"),
            (Some(json!([0])), "2.0.0"),
        ] {
            host.as_object_mut().unwrap().remove("buildProviders");
            if let Some(versions) = versions {
                host["buildProviders"] = versions;
            }
            let outcome =
                validate_for_host(index.clone(), "thirdParty", "darwin-arm64", Some(&host));
            let plugin = outcome["index"]["plugins"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["id"] == "io.example.elixir-tools")
                .unwrap();
            assert_eq!(
                plugin["availability"]["version"], expected_version,
                "{outcome}"
            );
        }
    }
}

/// Download availability rejects publisher-bundled trust semantics before any
/// archive is transferred, even when the host meets every other requirement.
#[test]
fn publisher_bundled_versions_require_host_trust_support_before_download() {
    let mut index = json_file(INDEX);
    let entry = index["plugins"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["id"] == "io.example.elixir-tools")
        .unwrap();
    entry["versions"] = json!([{
        "version":"3.0.0", "pluginAPIVersion":0, "releaseDate":"2026-10-25",
        "requires":{"languages":0,"packageTrust":0},
        "downloads":[{"platforms":["darwin-arm64"],
            "downloadURL":"https://github.com/example/elixir-tools/releases/download/v3.0.0/elixir.zip",
            "sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]
    }]);
    // Reuse the fixture's repository so only capability availability varies.
    let repository = entry["repository"].as_str().unwrap().to_string();
    entry["versions"][0]["downloads"][0]["downloadURL"] =
        json!(format!("{repository}/releases/download/v3.0.0/elixir.zip"));
    for (capabilities, expected) in [
        (json!({"languages":[0]}), "unsupported"),
        (json!({"languages":[0],"packageTrust":[0]}), "available"),
    ] {
        let outcome = validate_for_host(
            index.clone(),
            "thirdParty",
            "darwin-arm64",
            Some(&capabilities),
        );
        let plugin = outcome["index"]["plugins"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "io.example.elixir-tools")
            .unwrap();
        assert_eq!(plugin["availability"]["status"], expected, "{outcome}");
    }
}

#[test]
fn recommendation_fixtures_match_expected_plugins() {
    let cases = json_file(RECOMMENDATION_CASES);
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let outcome = recommend_for_workspace_command(json!({
            "platform": case["platform"],
            "workspaceFiles": case["workspaceFiles"],
            "catalogs": [{
                "index": json_file(INDEX),
                "sourceKind": case["sourceKind"],
                "indexURL": "https://example.com/lithe-plugin-index.json",
                "recommendations": json_file(RECOMMENDATIONS),
            }],
            "hostCapabilities": case["hostCapabilities"],
            "installedPluginIDs": case["installedPluginIDs"],
            "dismissedPluginIDs": case["dismissedPluginIDs"],
        }))
        .expect("recommendation payload is well formed");
        assert_eq!(outcome["status"], "ok", "{name}: {outcome}");
        let plugins = outcome["recommendation"]["plugins"].as_array().unwrap();
        let expected = case["expectedPlugins"].as_array().unwrap();
        assert_eq!(plugins.len(), expected.len(), "{name}: {outcome}");
        for (actual, want) in plugins.iter().zip(expected) {
            assert_eq!(actual["plugin"]["id"], want["id"], "{name}");
            assert_eq!(actual["matchedMarkers"], want["matchedMarkers"], "{name}");
            assert_eq!(
                actual["matchedExtensions"], want["matchedExtensions"],
                "{name}"
            );
            assert_eq!(
                actual["marketplaceIndexURL"], "https://example.com/lithe-plugin-index.json",
                "{name}"
            );
        }
    }
}

#[test]
fn recommendations_deduplicate_across_catalogs_and_reject_invalid_entries() {
    let outcome = recommend_for_workspace_command(json!({
        "platform": "darwin-arm64",
        "workspaceFiles": ["build.zig", "lib/app.ex"],
        "catalogs": [
            {
                "index": json_file(INDEX),
                "sourceKind": "thirdParty",
                "indexURL": "https://first.example.com/lithe-plugin-index.json",
                "recommendations": {
                    "schemaVersion": 0,
                    "recommendations": [
                        { "pluginID": "io.example.zig-support", "markers": ["build.zig"] },
                        { "pluginID": "io.example.zig-support", "extensions": ["zig"] },
                        { "pluginID": "io.example.bad", "markers": ["../bad"] },
                        { "pluginID": "io.example.empty" },
                        { "pluginID": "io.example.bad-ext", "extensions": [".zig"] },
                        { "pluginID": "io.example.self-cover", "markers": ["m"], "coveredBy": ["io.example.self-cover"] }
                    ]
                }
            },
            {
                "index": json_file(INDEX),
                "sourceKind": "thirdParty",
                "indexURL": "https://second.example.com/lithe-plugin-index.json",
                "recommendations": {
                    "schemaVersion": 0,
                    "recommendations": [
                        { "pluginID": "io.example.zig-support", "markers": ["build.zig"] },
                        { "pluginID": "io.example.elixir-tools", "extensions": ["ex"] }
                    ]
                }
            },
            {
                "index": json_file(INDEX),
                "sourceKind": "thirdParty",
                "recommendations": { "schemaVersion": 99, "recommendations": [] }
            }
        ],
        "hostCapabilities": { "languageServers": [0], "languages": [0] },
        "installedPluginIDs": [],
        "dismissedPluginIDs": []
    }))
    .expect("recommendation payload is well formed");

    assert_eq!(outcome["status"], "ok", "{outcome}");
    let plugins = outcome["recommendation"]["plugins"].as_array().unwrap();
    assert_eq!(plugins.len(), 2, "{outcome}");
    assert_eq!(plugins[0]["plugin"]["id"], "io.example.zig-support");
    assert_eq!(
        plugins[0]["marketplaceIndexURL"],
        "https://first.example.com/lithe-plugin-index.json"
    );
    assert_eq!(plugins[1]["plugin"]["id"], "io.example.elixir-tools");
    assert_eq!(
        plugins[1]["marketplaceIndexURL"],
        "https://second.example.com/lithe-plugin-index.json"
    );

    let rejected = outcome["recommendation"]["rejected"].as_array().unwrap();
    let codes: Vec<&str> = rejected
        .iter()
        .map(|entry| entry["error"]["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        vec![
            "plugin.recommendations.duplicate",
            "plugin.recommendations.invalid",
            "plugin.recommendations.invalid",
            "plugin.recommendations.invalid",
            "plugin.recommendations.invalid",
            "plugin.recommendations.schemaUnsupported",
        ]
    );
}

#[test]
fn recommend_for_workspace_dispatches_through_core_command() {
    use crate::execute_json;
    let request = json!({
        "id": "marketplace-recommend-for-workspace",
        "command": "plugins.marketplace.recommendForWorkspace",
        "payload": {
            "platform": "darwin-arm64",
            "workspaceFiles": ["build.zig"],
            "catalogs": [{
                "index": json_file(INDEX),
                "sourceKind": "thirdParty",
                "recommendations": json_file(RECOMMENDATIONS),
            }],
            "hostCapabilities": { "languageServers": [0], "languages": [0] },
            "installedPluginIDs": [],
            "dismissedPluginIDs": []
        }
    })
    .to_string();
    let reply = execute_json(&request);
    let value: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["data"]["status"], "ok", "{value}");
    assert_eq!(
        value["data"]["recommendation"]["plugins"][0]["plugin"]["id"], "io.example.zig-support",
        "{value}"
    );
}
