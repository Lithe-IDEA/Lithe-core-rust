//! A synthetic CLI whose catalog projects the provider selected in the real config.

use super::*;

fn catalog(test: &ProvidersTest) -> PathBuf {
    test.home.join(".sample/catalog.json")
}

fn fixture_with_catalog(name: &str) -> ProvidersTest {
    let mut ops = ALL_OPERATIONS.to_vec();
    ops.push("setProviderModels");
    let test = activation_test(name, &ops);
    let mut manifest = providers_manifest(&ops);
    manifest["agents"][0]["configuration"]["files"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id":"catalog", "roots":["${userHome}/.sample/catalog.json"]
        }));
    test.harness.run(
        "agents.configure",
        json!({"plugins":[{"manifest":manifest,"grantedPermissions":PROVIDER_GRANTS}]}),
    );
    let main = test.config_file();
    let path = catalog(&test);
    let edit = test.edit.clone();
    test.harness.link.set_answer(move |function, params| match function {
        "providers.read" => providers_read(params).map(|mut answer| {
            let files = params["files"].as_array().unwrap();
            let file = files.iter().find(|file|file["id"]=="catalog").unwrap();
            let data = read_json(Path::new(file["path"].as_str().unwrap()));
            answer["targets"]["modelCatalog"] = json!("catalog");
            answer["presets"] = json!([{"id":"custom-chat","name":"Chat","wire":"chatCompletions","protocol":"chat"}]);
            for provider in answer["providers"].as_array_mut().unwrap() {
                if let Some(models) = data["cache"][provider["id"].as_str().unwrap()].as_array() {
                    provider["models"] = Value::Array(models.iter().map(|model|model["id"].clone()).collect());
                }
            }
            answer
        }),
        "providers.edit" => {
            let change = &params["change"];
            let staging = Path::new(params["file"]["staging"].as_str().unwrap());
            let mut data = read_json(staging);
            let before = data.clone();
            match change["op"].as_str().unwrap() {
                "setProviderModels" => {
                    assert_eq!(params["file"]["id"], "catalog");
                    assert_eq!(change.as_object().unwrap().len(), 3);
                    let id = change["id"].as_str().unwrap();
                    data["cache"][id] = change["models"].clone();
                    let config = read_json(&main);
                    let current = config["provider"].as_str().unwrap();
                    if current == id && matches!(*edit.lock().unwrap(), Edit::Wrong) {
                        return Err(failure("plugin.failed"));
                    }
                    data["models"] = data["cache"][current].clone();
                }
                "setProvider" => {
                    assert_eq!(params["file"]["id"], "main");
                    assert_eq!(change.as_object().unwrap().len(), 2);
                    if matches!(*edit.lock().unwrap(), Edit::Ignore) {
                        return Err(failure("plugin.failed"));
                    }
                    data["provider"] = change["id"].clone();
                    let cached = read_json(&path);
                    data["bound"] = json!(cached["cache"][change["id"].as_str().unwrap()]
                        .as_array().is_some_and(|models| !models.is_empty()));
                }
                _ => return providers_edit(params, Edit::Apply),
            }
            fs::write(staging, serde_json::to_vec(&data).unwrap()).unwrap();
            Ok(json!({"format":"litheAgentProvidersEdit","version":0,"changed":data!=before}))
        }
        other => sample_backend(other,params),
    });
    test
}

fn select_relay(test: &ProvidersTest) {
    test.apply(json!({"op":"addProvider", "provider":{"id":"relay","name":"Relay","baseUrl":"https://chat.relay.example.com/v1","protocol":"chat"}}));
    test.apply(json!({"op":"setProvider","id":"relay"}));
    assert_eq!(read_json(&test.config_file())["bound"], false);
}

#[test]
fn first_catalog_binds_an_already_selected_provider() {
    for select in [false, true] {
        let test = fixture_with_catalog("catalog first binding");
        select_relay(&test);
        if select {
            use_global_model(&test, json!({"modelId":"model-a"}));
        } else {
            activate(&test, json!({"activate":["model-a"]}));
        }
        assert_eq!(read_json(&test.config_file())["bound"], true);
        assert_eq!(read_json(&catalog(&test))["models"][0]["id"], "model-a");
    }
}

#[test]
fn clearing_the_selected_catalog_detaches_it_after_the_last_model() {
    let test = fixture_with_catalog("catalog detach");
    select_relay(&test);
    activate(&test, json!({"activate":["model-a"]}));
    assert_eq!(read_json(&test.config_file())["bound"], true);
    activate(&test, json!({"deactivate":["model-a"]}));
    assert_eq!(read_json(&catalog(&test))["models"], json!([]));
    assert_eq!(read_json(&test.config_file())["bound"], false);
    assert_eq!(test.read()["activeGlobalModels"], json!([]));
}

#[test]
fn switching_reconciles_the_binding_when_a_stale_cache_changes_emptiness() {
    let test = fixture_with_catalog("catalog stale switch");
    activate(&test, json!({"activate":["model-a"]}));
    let original = test.harness.run("aiProviders.list", json!({}))["providers"][0].clone();
    let mut reduced = original.clone();
    reduced["models"] = json!([{"id":"model-b"}]);
    for (provider, bound) in [(reduced, false), (original, true)] {
        test.harness
            .run("aiProviders.save", json!({"provider":provider}));
        test.apply(json!({"op":"setProvider","id":"relay"}));
        assert_eq!(read_json(&test.config_file())["bound"], bound);
        let data = read_json(&catalog(&test));
        assert_eq!(data["models"], data["cache"]["relay"]);
        assert_eq!(data["models"].as_array().unwrap().is_empty(), !bound);
        test.apply(json!({"op":"setProvider","id":"local"}));
    }
}

#[test]
fn catalog_refresh_follows_each_kind_of_switch() {
    for change in [
        json!({"op":"setProvider","id":"relay"}),
        json!({"op":"setModel","model":"model-a","providerId":"relay"}),
        Value::Null,
    ] {
        let test = fixture_with_catalog("catalog switch");
        activate(&test, json!({"activate":["model-a"]}));
        let data = read_json(&catalog(&test));
        assert!(data["models"].is_null());
        if change.is_null() {
            use_global_model(&test, json!({"modelId":"model-a"}));
        } else {
            test.apply(change);
        }
        assert_eq!(read_json(&test.config_file())["bound"], true);
        assert_eq!(read_json(&catalog(&test))["models"], data["cache"]["relay"]);
    }
}

#[test]
fn failed_binding_or_refresh_restores_both_files_and_activation() {
    for bind in [true, false] {
        let test = fixture_with_catalog("catalog rollback");
        if bind {
            select_relay(&test);
        }
        let before = fs::read(test.config_file()).unwrap();
        *test.edit.lock().unwrap() = if bind { Edit::Ignore } else { Edit::Wrong };
        let failure = if bind {
            test.harness.refused(
                "agentProviders.activateGlobalModels",
                json!({"agent":AGENT_KEY,"providerId":"relay","activate":["model-a"]}),
            )
        } else {
            test.harness.refused(
                "agentProviders.useGlobalModel",
                json!({"agent":AGENT_KEY,"providerId":"relay","modelId":"model-a"}),
            )
        };
        assert_eq!(failure, "agentProviders.editFailed");
        assert_eq!(fs::read(test.config_file()).unwrap(), before);
        assert!(!catalog(&test).exists());
        assert_eq!(test.read()["activeGlobalModels"], json!([]));
        assert_eq!(test.staged_files(), 0);
    }
}

#[test]
fn failed_refresh_on_ordinary_and_combined_switch_preserves_existing_catalog() {
    for change in [
        json!({"op":"setProvider","id":"relay"}),
        json!({"op":"setModel","model":"model-a","providerId":"relay"}),
    ] {
        let test = fixture_with_catalog("catalog existing rollback");
        activate(&test, json!({"activate":["model-a"]}));
        let config = fs::read(test.config_file()).unwrap();
        let cache = fs::read(catalog(&test)).unwrap();
        let backup = test.read()["backup"].clone();
        *test.edit.lock().unwrap() = Edit::Wrong;
        assert_eq!(test.refused(change), "agentProviders.editFailed");
        assert_eq!(fs::read(test.config_file()).unwrap(), config);
        assert_eq!(fs::read(catalog(&test)).unwrap(), cache);
        assert_eq!(test.read()["backup"], backup);
        assert_eq!(test.staged_files(), 0);
    }
}

#[test]
fn switching_between_catalogs_keeps_both_caches_and_projects_only_the_selected_one() {
    let test = fixture_with_catalog("catalog pair");
    let mut other = test.harness.run("aiProviders.list", json!({}))["providers"][0].clone();
    other["id"] = json!("other");
    test.harness
        .run("aiProviders.save", json!({"provider":other}));
    use_global_model(&test, json!({"modelId":"model-a"}));
    use_global_model(&test, json!({"providerId":"other","modelId":"model-b"}));
    let data = read_json(&catalog(&test));
    assert_eq!(data["models"], json!([{"id":"model-b"}]));
    assert_eq!(data["cache"]["relay"][0]["contextWindow"], 128000);
    test.apply(json!({"op":"setProvider","id":"relay"}));
    let after = read_json(&catalog(&test));
    assert_eq!(after["cache"], data["cache"]);
    assert_eq!(after["models"], data["cache"]["relay"]);
}
