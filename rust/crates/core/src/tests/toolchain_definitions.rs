use crate::toolchain::definitions::{registry, validate_declarations};
use lithe_plugin_manifest::{validate_command, validate_manifest_value, validated_manifest_json};
use serde_json::{json, Value};

fn definition(id: &str) -> Value {
    json!({
        "id":id,"displayName":"Fixture compiler",
        "executableLayouts":[{"path":"bin/compiler"}],
        "executables":[
            {"id":"pin","kind":"setting","settingID":"executable","layer":"project"},
            {"id":"project","kind":"toolchain","scope":"project"},
            {"id":"default","kind":"setting","settingID":"executable","layer":"global"},
            {"id":"global","kind":"toolchain","scope":"global"},
            {"id":"shell","kind":"command","command":"compiler"},
            {"id":"automatic","kind":"toolchain","scope":"installed"}
        ],
        "version":{"arguments":["--version"],"pattern":"([0-9]+(?:\\.[0-9]+)*)"},
        "commands":["compiler"],"exports":[{"name":"COMPILER_HOME","value":"${home}"}],
        "pathPrepend":["${home}/bin"],"launch":["${executable}","${arguments}"]
    })
}

fn manifest(id: &str, definition: Value) -> Value {
    json!({"schemaVersion":0,"id":id,"displayName":"Fixture tool","version":"1.0.0",
        "pluginAPIVersion":0,"requires":{"toolDefinitions":0},
        "vendor":{"id":"org.example","displayName":"Fixture publisher","signatureRequirement":"publisherPackage"},
        "toolDefinitions":[definition]})
}

#[test]
fn tool_definitions_are_complete_contributions_without_languages_or_backend() {
    let plugin = manifest(
        "dev.lithe.fixture.compiler",
        definition("dev.lithe.fixture.compiler:compiler"),
    );
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    let result = registry(
        &json!({"plugins":[{"manifest":plugin}]}),
        validated_manifest_json,
    )
    .unwrap();
    assert_eq!(
        result["definitions"][0]["definition"]["id"],
        "dev.lithe.fixture.compiler:compiler"
    );
    assert_eq!(result["providers"], json!([]));
    assert_eq!(result["conflicts"], json!([]));
}

#[test]
fn tool_definitions_second_tool_needs_only_plugin_data() {
    for (plugin, tool, command) in [
        ("dev.lithe.fixture.compiler", "compiler", "compiler"),
        ("dev.lithe.fixture.renderer", "renderer", "render-engine"),
    ] {
        let mut definition = definition(&format!("{plugin}:{tool}"));
        definition["commands"] = json!([command]);
        definition["executables"][4]["command"] = json!(command);
        assert!(validate_manifest_value(manifest(plugin, definition)).is_ok());
    }
}

/// `category` and `audience` only group a tool on the settings page, so they pass
/// through the registry unchanged and accept only the fixed display values.
#[test]
fn tool_definitions_declare_settings_category_and_audience() {
    let mut tagged = definition("dev.lithe.fixture.compiler:compiler");
    tagged["category"] = json!("build");
    tagged["audience"] = json!("plugin");
    let mut plugin = manifest("dev.lithe.fixture.compiler", tagged);
    // The fields are toolDefinitions 1, so a host that supports only 0 never installs it.
    let rejected =
        validate_manifest_value(plugin.clone()).expect_err("version 0 refuses settings categories");
    assert_eq!(rejected.field.as_deref(), Some("requires.toolDefinitions"));
    plugin["requires"]["toolDefinitions"] = json!(1);
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    let result = registry(
        &json!({"plugins":[{"manifest":plugin}]}),
        validated_manifest_json,
    )
    .unwrap();
    let registered = &result["definitions"][0]["definition"];
    assert_eq!(registered["category"], "build");
    assert_eq!(registered["audience"], "plugin");
    for (field, value) in [
        ("category", json!("compiler")),
        ("category", json!(1)),
        ("audience", json!("system")),
    ] {
        let mut changed = definition("dev.lithe.fixture.compiler:compiler");
        changed[field] = value;
        assert!(
            validate_declarations("dev.lithe.fixture.compiler", &[changed], &[]).is_err(),
            "{field}"
        );
    }
}

/// `executableLinksOutsideHome` is an addition within version 0: a manifest that sets it
/// still requires `toolDefinitions: 0`, and only a boolean is accepted.
#[test]
fn tool_definitions_may_let_their_program_link_outside_the_home_within_version_0() {
    let mut linked = definition("dev.lithe.fixture.compiler:compiler");
    linked["executableLinksOutsideHome"] = json!(true);
    let plugin = manifest("dev.lithe.fixture.compiler", linked);
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    let result = registry(
        &json!({"plugins":[{"manifest":plugin}]}),
        validated_manifest_json,
    )
    .unwrap();
    assert_eq!(
        result["definitions"][0]["definition"]["executableLinksOutsideHome"],
        true
    );
    for value in [json!("true"), json!(1), json!(null)] {
        let mut changed = definition("dev.lithe.fixture.compiler:compiler");
        changed["executableLinksOutsideHome"] = value.clone();
        let rejected = validate_declarations("dev.lithe.fixture.compiler", &[changed], &[])
            .expect_err("only a boolean is accepted");
        assert_eq!(
            rejected.field.as_deref(),
            Some("toolDefinitions.executableLinksOutsideHome"),
            "{value}"
        );
    }
}

/// No plugin needs a host-attested origin for a short ID.
#[test]
fn registry_accepts_short_ids_from_any_enabled_plugin() {
    let plugin = manifest("dev.lithe.fixture.compiler", definition("compiler"));
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    let result = registry(
        &json!({"plugins":[{"manifest":plugin}]}),
        validated_manifest_json,
    )
    .unwrap();
    assert_eq!(result["definitions"][0]["definition"]["id"], "compiler");
    assert_eq!(
        result["definitions"][0]["pluginID"],
        "dev.lithe.fixture.compiler"
    );
    assert_eq!(result["conflicts"], json!([]));
    // The retired host-supplied origin flag is an unknown field, not silently ignored.
    assert!(registry(
        &json!({"plugins":[{"manifest":plugin,"verifiedOfficial":true}]}),
        validated_manifest_json
    )
    .is_err());
}

/// Install order and plugin ID must not pick an owner, so differing claims stay unowned.
#[test]
fn registry_leaves_a_contested_tool_id_unowned_and_registers_the_rest() {
    let first = manifest("dev.lithe.fixture.first", definition("compiler"));
    let mut different = definition("compiler");
    different["executableLayouts"] = json!([{"path":"bin/other-compiler"}]);
    let second = manifest("dev.lithe.fixture.second", different);
    let mut third = manifest("dev.lithe.fixture.third", definition("renderer"));
    third["toolDefinitions"]
        .as_array_mut()
        .unwrap()
        .push(definition("dev.lithe.fixture.third:private"));
    for plugins in [
        json!([{"manifest":first},{"manifest":second},{"manifest":third}]),
        json!([{"manifest":third},{"manifest":second},{"manifest":first}]),
    ] {
        let result = registry(&json!({"plugins":plugins}), validated_manifest_json).unwrap();
        let ids: Vec<_> = result["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["definition"]["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["dev.lithe.fixture.third:private", "renderer"]);
        assert_eq!(
            result["conflicts"],
            json!([{"tool":"compiler","pluginIDs":["dev.lithe.fixture.first","dev.lithe.fixture.second"]}])
        );
    }
    assert!(validate_manifest_value(manifest(
        "dev.lithe.fixture.first",
        definition("dev.lithe.fixture.second:compiler")
    ))
    .is_err());
}

/// Identical normalized short-ID definitions across plugins aggregate into one shared entry.
#[test]
fn registry_aggregates_identical_short_tool_definitions_across_plugins() {
    let first = manifest("dev.lithe.fixture.first", definition("compiler"));
    let second = manifest("dev.lithe.fixture.second", definition("compiler"));
    for plugins in [
        json!([{"manifest":first},{"manifest":second}]),
        json!([{"manifest":second},{"manifest":first}]),
    ] {
        let result = registry(&json!({"plugins":plugins}), validated_manifest_json).unwrap();
        assert_eq!(result["conflicts"], json!([]));
        assert_eq!(result["definitions"].as_array().map(Vec::len), Some(1));
        let entry = &result["definitions"][0];
        assert_eq!(entry["definition"]["id"], "compiler");
        assert_eq!(entry["pluginID"], "dev.lithe.fixture.first");
        assert_eq!(
            entry["pluginIDs"],
            json!(["dev.lithe.fixture.first", "dev.lithe.fixture.second"])
        );
        let plan = crate::execute_json(
            &json!({
                "id": "shared-plan",
                "command": "toolchains.discoveryPlan",
                "payload": {
                    "registry": {"plugins": plugins},
                    "platform": "macos"
                }
            })
            .to_string(),
        );
        let plan: Value = serde_json::from_str(&plan).unwrap();
        assert_eq!(plan["ok"], true, "{plan}");
        assert_eq!(
            plan["data"]["plan"]["tools"][0]["pluginIDs"],
            json!(["dev.lithe.fixture.first", "dev.lithe.fixture.second"])
        );
    }
    // Any semantic difference still triggers a conflict instead of silently picking one.
    let mut changed = definition("compiler");
    changed["version"]["arguments"] = json!(["-v"]);
    let differing = manifest("dev.lithe.fixture.second", changed);
    let conflict = registry(
        &json!({"plugins":[{"manifest":first},{"manifest":differing}]}),
        validated_manifest_json,
    )
    .unwrap();
    assert_eq!(conflict["definitions"], json!([]));
    assert_eq!(
        conflict["conflicts"],
        json!([{"tool":"compiler","pluginIDs":["dev.lithe.fixture.first","dev.lithe.fixture.second"]}])
    );
}

/// A provider that lists a contested tool still registers; only the definition is withheld.
#[test]
fn registry_keeps_providers_that_name_a_contested_tool() {
    let first = manifest("dev.lithe.fixture.first", definition("compiler"));
    let mut different = definition("compiler");
    different["displayName"] = json!("Different compiler");
    let second = manifest("dev.lithe.fixture.second", different);
    let provider = json!({"schemaVersion":0,"id":"dev.lithe.fixture.provider","displayName":"Provider","version":"1.0.0",
        "pluginAPIVersion":0,"requires":{"toolchainProviders":0,"backend":0},
        "vendor":{"id":"org.example","displayName":"Fixture","signatureRequirement":"publisherPackage"},
        "permissions":["backend.launch","toolchains.provide"],
        "toolchainProviders":[{"id":"installs","displayName":"Installs","tools":["compiler"]}],
        "backend":{"launch":{"kind":"packaged","path":"bin/provider"}}});
    let plugins = json!([{"manifest":first},{"manifest":second},{"manifest":provider}]);
    let result = registry(&json!({"plugins":plugins}), validated_manifest_json).unwrap();
    assert_eq!(result["definitions"], json!([]));
    assert_eq!(
        result["providers"][0]["pluginID"],
        "dev.lithe.fixture.provider"
    );
    assert_eq!(result["conflicts"][0]["tool"], "compiler");
}

/// The same plugin ID twice makes the enabled set ambiguous, so the whole batch is refused.
#[test]
fn registry_rejects_duplicate_plugin_ids() {
    let first = manifest("dev.lithe.fixture.compiler", definition("compiler"));
    let second = manifest("dev.lithe.fixture.compiler", definition("renderer"));
    assert!(registry(
        &json!({"plugins":[{"manifest":first},{"manifest":second}]}),
        validated_manifest_json
    )
    .is_err());
}

#[test]
fn definition_nested_objects_fail_closed_and_enforce_safe_exports() {
    let base = definition("dev.lithe.fixture.compiler:compiler");
    for (pointer, value) in [
        ("/unexpected", json!(true)),
        ("/version/unexpected", json!(true)),
        ("/exports/0/name", json!("PATH")),
        ("/exports/0/name", json!("Path")),
        ("/exports/0/name", json!("DYLD_INSERT_LIBRARIES")),
        ("/pathPrepend/0", json!("${home}/../escape")),
        ("/version/pattern", json!("no capture")),
        ("/id", json!("dev..lithe.fixture:compiler")),
        ("/version/arguments", json!(["-c", "script"])),
        ("/launch/1", json!("--args=${arguments}")),
        (
            "/discovery",
            json!([{"root":{"kind":"home"},"pattern":"**/compiler"}]),
        ),
    ] {
        let mut changed = base.clone();
        if pointer == "/unexpected" {
            changed["unexpected"] = value;
        } else if pointer == "/version/unexpected" {
            changed["version"]["unexpected"] = value;
        } else if pointer == "/discovery" {
            changed["discovery"] = value;
        } else {
            *changed.pointer_mut(pointer).unwrap() = value;
        }
        assert!(
            validate_declarations("dev.lithe.fixture.compiler", &[changed], &[]).is_err(),
            "{pointer}"
        );
    }
}

// A tool that prints its version only for a subcommand, such as `go version`,
// is probed with that subcommand first; every later argument stays a flag, so a
// probe cannot hand the tool an operand to run.
#[test]
fn a_version_probe_may_lead_with_a_subcommand_followed_only_by_flags() {
    let plugin = "dev.lithe.fixture.compiler";
    let base = definition(&format!("{plugin}:compiler"));
    for (arguments, accepted) in [
        (json!(["version"]), true),
        (json!(["version", "--json"]), true),
        (json!(["-version"]), true),
        (json!(["--version", "-v"]), true),
        (json!(["version", "script"]), false),
        (json!(["--version", "run"]), false),
        (json!(["-c", "script"]), false),
        (json!(["./version"]), false),
        (json!(["version=1"]), false),
    ] {
        let mut changed = base.clone();
        changed["version"]["arguments"] = arguments.clone();
        assert_eq!(
            validate_declarations(plugin, &[changed.clone()], &[]).is_ok(),
            accepted,
            "{arguments}"
        );
        assert_eq!(
            validate_manifest_value(manifest(plugin, changed)).is_ok(),
            accepted,
            "{arguments}"
        );
    }
}

#[test]
fn definition_metadata_cannot_disagree_with_executable_plan_or_cross_layers() {
    let base = definition("dev.lithe.fixture.compiler:compiler");
    for candidate in [
        json!({"kind":"command","command":"another"}),
        json!({"kind":"projectFile","path":"wrapper"}),
        json!({"kind":"environment","variable":"COMPILER_HOME","path":"bin/compiler"}),
        json!({"kind":"toolchain","scope":"installed","insertBefore":"pin"}),
        json!({"kind":"command","command":"compiler","insertBefore":"missing"}),
        json!({"kind":"runtime","runtime":"compiler"}),
        json!({"id":null,"kind":"command","command":"compiler"}),
    ] {
        let mut changed = base.clone();
        changed["executables"]
            .as_array_mut()
            .unwrap()
            .push(candidate);
        assert!(validate_declarations("dev.lithe.fixture.compiler", &[changed], &[]).is_err());
    }
}

#[test]
fn definitions_reuse_shared_candidate_graph_ordering() {
    let mut value = definition("dev.lithe.fixture.compiler:compiler");
    value["commands"] = json!(["compiler", "compiler-alt"]);
    value["executables"].as_array_mut().unwrap().insert(
        4,
        json!({"id":"alternative","kind":"command","command":"compiler-alt","insertAfter":"shell"}),
    );
    let plugin = manifest("dev.lithe.fixture.compiler", value);
    let result = registry(
        &json!({"plugins":[{"manifest":plugin}]}),
        validated_manifest_json,
    )
    .unwrap();
    assert_eq!(
        result["definitions"][0]["definition"]["executables"][4]["id"],
        "shell"
    );
    assert_eq!(
        result["definitions"][0]["definition"]["executables"][5]["id"],
        "alternative"
    );
}

#[test]
fn providers_use_packaged_backend_and_query_trigger_only() {
    let plugin = json!({"schemaVersion":0,"id":"dev.lithe.fixture.provider","displayName":"Provider","version":"1.0.0",
        "pluginAPIVersion":0,"requires":{"toolchainProviders":0,"backend":0},
        "vendor":{"id":"org.example","displayName":"Fixture","signatureRequirement":"publisherPackage"},
        "permissions":["backend.launch","toolchains.provide"],
        "toolchainProviders":[{"id":"manager","displayName":"Manager","tools":["compiler"],"watchFiles":[{"pattern":".compiler-version","reader":"native"}]}],
        "backend":{"launch":{"kind":"packaged","path":"bin/provider"}}});
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    let mut changed = plugin.clone();
    changed["backend"]["launch"] =
        json!({"kind":"runtime","tool":"node","entry":"provider/main.mjs"});
    assert!(validate_manifest_value(changed).is_err());
    let mut changed = plugin.clone();
    changed["permissions"] = json!(["backend.launch"]);
    assert_eq!(
        validate_manifest_value(changed).unwrap_err().code,
        "plugin.permission.undeclared"
    );
    let mut changed = plugin.clone();
    changed
        .as_object_mut()
        .unwrap()
        .remove("toolchainProviders");
    changed["requires"]
        .as_object_mut()
        .unwrap()
        .remove("toolchainProviders");
    changed["permissions"] = json!(["backend.launch"]);
    assert!(validate_manifest_value(changed).is_err());
}

#[test]
fn providers_without_watch_files_report_installations_only() {
    let plugin = json!({"schemaVersion":0,"id":"dev.lithe.fixture.provider","displayName":"Provider","version":"1.0.0",
        "pluginAPIVersion":0,"requires":{"toolchainProviders":0,"backend":0},
        "vendor":{"id":"org.example","displayName":"Fixture","signatureRequirement":"publisherPackage"},
        "permissions":["backend.launch","toolchains.provide"],
        "toolchainProviders":[{"id":"installs","displayName":"Installs","tools":["compiler"]}],
        "backend":{"launch":{"kind":"packaged","path":"bin/provider"}}});
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    let mut changed = plugin;
    changed["toolchainProviders"][0]["watchFiles"] = json!([]);
    assert!(validate_manifest_value(changed).is_err());
}

#[test]
fn a_definition_plugin_may_provide_installations_of_its_own_tool() {
    let id = "dev.lithe.fixture.compiler";
    let mut plugin = manifest(id, definition(&format!("{id}:compiler")));
    plugin["requires"] = json!({"toolDefinitions":0,"toolchainProviders":0,"backend":0});
    plugin["permissions"] = json!(["backend.launch", "toolchains.provide"]);
    plugin["toolchainProviders"] =
        json!([{"id":"installs","displayName":"Installs","tools":[format!("{id}:compiler")]}]);
    plugin["backend"] = json!({"launch":{"kind":"packaged","path":"bin/provider"}});
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    let result = registry(
        &json!({"plugins":[{"manifest":plugin}]}),
        validated_manifest_json,
    )
    .unwrap();
    assert_eq!(result["definitions"][0]["pluginID"], id);
    assert_eq!(result["providers"][0]["pluginID"], id);
}

#[test]
fn build_toolchain_consumers_reference_definitions_without_owning_them() {
    let mut plugin: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../shared/plugins/contract/v1/fixtures/build-systems/build-toolchains.plugin.json"
    )))
    .unwrap();
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    plugin["buildSystems"][0]["invocation"]["executables"][0]["toolchainID"] =
        json!("dev.lithe.fixture.compiler:compiler");
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    plugin["buildSystems"][0]["invocation"]["executables"][0]["toolchainID"] =
        json!("dev.lithe.fixture.compiler:../compiler");
    assert!(validate_manifest_value(plugin).is_err());
}

#[test]
fn tool_definitions_do_not_enable_toolchain_layers_in_build_executable_sets() {
    let mut plugin: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../shared/plugins/contract/v1/fixtures/build-systems/build-tool-path.plugin.json"
    )))
    .unwrap();
    plugin["requires"]["toolDefinitions"] = json!(0);
    plugin["toolDefinitions"] = json!([definition("dev.lithe.fixture.build-tool-path:compiler")]);
    assert!(validate_manifest_value(plugin.clone()).is_ok());
    plugin["buildSystems"][0]["invocation"]["executables"][0]["layer"] = json!("project");
    assert!(validate_manifest_value(plugin).is_err());
}

#[test]
fn production_toolchain_fixtures_require_explicit_host_capabilities() {
    let sources = [
        (
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../shared/plugins/contract/v1/fixtures/toolchains/tool-definition.plugin.json"
            )),
            "requires.toolDefinitions",
        ),
        (
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../shared/plugins/contract/v1/fixtures/toolchains/toolchain-provider.plugin.json"
            )),
            "requires.toolchainProviders",
        ),
    ];
    let limited_host = json!({"backend":[0]});
    let capable_host = json!({"backend":[0],"toolDefinitions":[0],"toolchainProviders":[0]});
    for (source, missing) in sources {
        let manifest: Value = serde_json::from_str(source).unwrap();
        assert!(validate_manifest_value(manifest.clone()).is_ok());
        let rejected =
            validate_command(json!({"manifest":manifest,"hostCapabilities":limited_host})).unwrap();
        assert_eq!(rejected["status"], "rejected", "{rejected}");
        assert_eq!(rejected["error"]["code"], "plugin.api.unsupported");
        assert_eq!(rejected["error"]["field"], missing, "{rejected}");
        let accepted =
            validate_command(json!({"manifest":manifest,"hostCapabilities":capable_host})).unwrap();
        assert_eq!(accepted["status"], "ok", "{accepted}");
    }
}

#[test]
fn toolchain_provider_version_one_is_not_admitted_by_a_legacy_only_host() {
    let mut manifest: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../shared/plugins/contract/v1/fixtures/toolchains/toolchain-provider.plugin.json"
    )))
    .unwrap();
    manifest["requires"]["toolchainProviders"] = json!(1);
    let legacy = validate_command(json!({
        "manifest": manifest,
        "hostCapabilities": {"backend": [0], "toolchainProviders": [0]}
    }))
    .unwrap();
    assert_eq!(legacy["status"], "rejected");
    assert_eq!(legacy["error"]["code"], "plugin.api.unsupported");
    assert_eq!(legacy["error"]["field"], "requires.toolchainProviders");
    let current = validate_command(json!({
        "manifest": manifest,
        "hostCapabilities": {"backend": [0], "toolchainProviders": [0, 1]}
    }))
    .unwrap();
    assert_eq!(current["status"], "ok", "{current}");
}

/// Launches, tool references, and executable candidates belong to the base
/// contract, so naming them in `requires` is refused.
#[test]
fn base_contract_features_are_not_listed_in_requires() {
    for capability in ["executableResolution", "serverProcess"] {
        let mut plugin = manifest(
            "dev.lithe.fixture.compiler",
            definition("dev.lithe.fixture.compiler:compiler"),
        );
        plugin["requires"][capability] = json!(0);
        let rejection = validate_manifest_value(plugin).unwrap_err();
        assert_eq!(rejection.code(), "plugin.api.unsupported");
        assert_eq!(
            rejection.field(),
            Some(format!("requires.{capability}").as_str())
        );
    }
}
