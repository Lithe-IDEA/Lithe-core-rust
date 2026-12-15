//! Providers Lithe keeps for an agent whose CLI holds one active custom
//! endpoint (`listKeptBy: "lithe"`). The synthetic plugin keeps keys in a
//! stand-in for its credentials, never the platform's.

use super::keys::assert_hidden;
use super::*;

const KEY: &str = "test-key-not-real";
const BASE_URL: &str = "SAMPLE_BASE_URL";
const TOKEN: &str = "SAMPLE_TOKEN";
const MODEL: &str = "SAMPLE_MODEL";

const LITHE_OPERATIONS: &[&str] = &[
    "addProvider",
    "updateProvider",
    "removeProvider",
    "setProvider",
    "setModel",
];

/// The plugin's stand-in credentials, by provider ID.
pub(super) type Credentials = Arc<Mutex<BTreeMap<String, String>>>;

/// `providers.read` of a CLI whose `env` holds one endpoint and its key.
pub(super) fn lithe_read(params: &Value) -> Result<Value, AgentCallFailure> {
    let path = params["files"][0]["path"].as_str().unwrap();
    let env = read_json(Path::new(path))["env"].clone();
    let mut providers = vec![json!({ "id": "official", "name": "Official", "builtIn": true })];
    let mut answer = json!({
        "format": "litheAgentProviders",
        "version": 0,
        "targets": { "providers": "main", "model": "main", "provider": "main" }
    });
    if let Some(url) = env[BASE_URL].as_str() {
        let mut custom = json!({
            "id": "custom", "name": "Custom endpoint", "baseUrl": url,
            "keySet": env.get(TOKEN).is_some()
        });
        if let Some(model) = env.get(MODEL) {
            custom["model"] = model.clone();
        }
        if let Some(models) = env.get("models") {
            custom["models"] = models.clone();
        }
        providers.push(custom);
        answer["provider"] = json!({ "id": "custom" });
    } else {
        answer["provider"] = json!({ "id": "official" });
    }
    if let Some(model) = env.get(MODEL) {
        answer["model"] = json!({ "id": model });
    }
    answer["providers"] = json!(providers);
    Ok(answer)
}

/// `providers.edit` that keeps keys in `credentials` and writes the chosen
/// provider's endpoint, key and model into `env`.
pub(super) fn lithe_edit(
    params: &Value,
    credentials: &Credentials,
) -> Result<Value, AgentCallFailure> {
    let staging = PathBuf::from(params["file"]["staging"].as_str().unwrap());
    let mut config = read_json(&staging);
    let before = config.clone();
    let change = &params["change"];
    let mut credentials = credentials.lock().unwrap();
    let write = |config: &mut Value, provider: &Value, key: Option<&String>| {
        config["env"][BASE_URL] = provider["baseUrl"].clone();
        let env = config["env"].as_object_mut().unwrap();
        match key {
            Some(key) => env.insert(TOKEN.into(), json!(key)),
            None => env.remove(TOKEN),
        };
        if let Some(models) = provider.get("models") {
            env.insert("models".into(), models.clone());
        }
        match provider.get("model") {
            Some(model) => env.insert(MODEL.into(), model.clone()),
            None => env.remove(MODEL),
        };
    };
    match change["op"].as_str().unwrap() {
        "addProvider" | "updateProvider" => {
            let id = change["provider"]["id"].as_str().unwrap().to_string();
            if let Some(key) = change["key"].as_str() {
                credentials.insert(id.clone(), key.into());
            } else if change["clearKey"] == true {
                credentials.remove(&id);
            }
            if change["active"] == true {
                write(&mut config, &change["provider"], credentials.get(&id));
            }
        }
        "removeProvider" => {
            credentials.remove(change["id"].as_str().unwrap());
        }
        "setProvider" => match change.get("provider") {
            Some(provider) => {
                let key = credentials.get(provider["id"].as_str().unwrap());
                write(&mut config, provider, key);
            }
            None => {
                if let Some(env) = config["env"].as_object_mut() {
                    env.remove(BASE_URL);
                    env.remove("models");
                    env.remove(TOKEN);
                }
            }
        },
        "setModel" => config["env"][MODEL] = change["model"].clone(),
        _ => return Err(failure("plugin.params.invalid")),
    }
    let changed = config != before;
    if changed {
        fs::write(&staging, serde_json::to_vec(&config).unwrap()).unwrap();
    }
    Ok(json!({ "format": "litheAgentProvidersEdit", "version": 0, "changed": changed }))
}

struct LitheTest {
    test: ProvidersTest,
    credentials: Credentials,
    /// Whether `providers.edit` fails.
    failing: Arc<Mutex<bool>>,
}

impl LitheTest {
    fn new(name: &str) -> Self {
        let test = ProvidersTest::new(name, PROVIDER_GRANTS, LITHE_OPERATIONS);
        let mut manifest = providers_manifest(LITHE_OPERATIONS);
        manifest["agents"][0]["configuration"]["providers"]["listKeptBy"] = json!("lithe");
        test.harness.run(
            "agents.configure",
            json!({ "plugins": [{ "manifest": manifest, "grantedPermissions": PROVIDER_GRANTS }] }),
        );
        let credentials = Credentials::default();
        let failing = Arc::new(Mutex::new(false));
        let (kept, fails) = (credentials.clone(), failing.clone());
        test.harness
            .link
            .set_answer(move |function, params| match function {
                "providers.read" => lithe_read(params),
                "providers.edit" if *fails.lock().unwrap() => Err(failure("plugin.failed")),
                "providers.edit" => lithe_edit(params, &kept),
                other => sample_backend(other, params),
            });
        test.write_config(json!({ "env": { "OTHER": "kept" } }));
        Self {
            test,
            credentials,
            failing,
        }
    }

    fn env(&self) -> Value {
        read_json(&self.test.config_file())["env"].clone()
    }

    fn edits(&self) -> usize {
        self.test.harness.link.calls_of("providers.edit").len()
    }

    fn saved_file(&self) -> PathBuf {
        self.test.library.join("saved-providers.json")
    }
}

fn relay() -> Value {
    json!({
        "id": "relay", "name": "Relay", "baseUrl": "https://relay.example.test",
        "protocol": "messages", "model": "relay-large"
    })
}

fn spare() -> Value {
    json!({ "id": "spare", "name": "Spare", "baseUrl": "https://spare.example.test" })
}

#[test]
fn saved_providers_are_listed_and_switched_with_their_keys() {
    let lithe = LitheTest::new("providers saved");
    let test = &lithe.test;
    let initial = test.read();
    assert_eq!(initial["listKeptBy"], "lithe");
    assert_eq!(
        initial["providers"],
        json!([{
            "id": "official", "name": "Official", "builtIn": true, "keySet": false,
            "saved": false, "origin": "configuration"
        }])
    );

    let ((), logs) = capture::run(false, || {
        assert!(test.apply(json!({ "op": "addProvider", "provider": relay(), "key": KEY })));
        assert_eq!(lithe.credentials.lock().unwrap()["relay"], KEY);
        assert_eq!(
            lithe.env(),
            json!({ "OTHER": "kept" }),
            "saving a provider does not use it"
        );
        let edits = lithe.edits();
        assert!(test.apply(json!({ "op": "addProvider", "provider": spare() })));
        assert_eq!(lithe.edits(), edits, "no key, nothing for the plugin");
        // A key for a saved provider not in use goes only into the plugin's
        // credentials, and the configuration has nothing to show for it.
        let keyed = json!({ "op": "updateProvider", "provider": spare(), "key": KEY });
        assert!(test.apply(keyed));
        assert_eq!(lithe.credentials.lock().unwrap()["spare"], KEY);
        let cleared = json!({ "op": "updateProvider", "provider": spare(), "clearKey": true });
        assert!(test.apply(cleared));
        assert!(!lithe.credentials.lock().unwrap().contains_key("spare"));
        assert_eq!(lithe.env(), json!({ "OTHER": "kept" }));
        let listed = test.read();
        assert_hidden(&listed.to_string(), "the read answer");
        assert_eq!(listed["providers"][1]["id"], "relay");
        assert_eq!(listed["providers"][1]["origin"], "lithe");
        assert_eq!(listed["providers"][1]["saved"], true);
        assert_eq!(listed["providers"][1]["keySet"], true);
        assert_eq!(listed["providers"][1]["model"], "relay-large");
        assert_eq!(listed["providers"][2]["keySet"], false);
        let file = fs::read_to_string(lithe.saved_file()).unwrap();
        assert_hidden(&file, "the saved providers file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(lithe.saved_file())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        assert!(test.apply(json!({ "op": "setProvider", "id": "relay" })));
        let env = lithe.env();
        assert_eq!(env[BASE_URL], "https://relay.example.test");
        assert_eq!(env[TOKEN], KEY, "the plugin writes the key it keeps");
        assert_eq!(env[MODEL], "relay-large");
        assert_eq!(env["OTHER"], "kept");
        let edits = test.harness.link.calls_of("providers.edit");
        let set = &edits.last().unwrap()["change"];
        assert_eq!(set["provider"]["baseUrl"], "https://relay.example.test");
        assert!(set["provider"].get("keySet").is_none());
        let active = test.read();
        assert_hidden(&active.to_string(), "the read answer");
        assert_eq!(active["provider"]["id"], "relay");
        assert_eq!(active["provider"]["name"], "Relay");
        let providers = active["providers"].as_array().unwrap();
        assert_eq!(providers.len(), 3, "the provider in use is listed once");
        assert_eq!(providers[1]["id"], "relay");
        assert_eq!(providers[1]["origin"], "configuration");
        assert_eq!(providers[1]["saved"], true);
        assert_eq!(providers[1]["keySet"], true);
        assert_eq!(providers[2]["id"], "spare");

        assert_eq!(
            test.refused(json!({ "op": "removeProvider", "id": "relay" })),
            "agentProviders.activeProvider"
        );
        assert!(
            test.apply(json!({ "op": "updateProvider", "provider": relay(), "clearKey": true }))
        );
        assert!(lithe.env().get(TOKEN).is_none(), "the key in use goes too");
        assert!(!lithe.credentials.lock().unwrap().contains_key("relay"));
        assert_eq!(test.read()["providers"][1]["keySet"], false);
        assert!(test.apply(json!({ "op": "updateProvider", "provider": relay(), "key": KEY })));
        assert_eq!(lithe.env()[TOKEN], KEY);

        assert!(test.apply(json!({ "op": "setProvider", "id": "spare" })));
        assert_eq!(lithe.env()[BASE_URL], "https://spare.example.test");
        assert!(
            lithe.env().get(TOKEN).is_none(),
            "a provider without a key is written without one"
        );
        assert_eq!(test.read()["provider"]["id"], "spare");
        assert_eq!(test.read()["providers"][1]["keySet"], false);

        assert!(test.apply(json!({ "op": "setProvider", "id": "official" })));
        assert_eq!(
            lithe.env(),
            json!({ "OTHER": "kept" }),
            "the official provider removes only the endpoint and key"
        );
        assert_eq!(test.read()["provider"]["id"], "official");

        assert!(test.apply(json!({ "op": "removeProvider", "id": "relay" })));
        assert!(
            !lithe.credentials.lock().unwrap().contains_key("relay"),
            "removing a provider removes its key"
        );
        let ids: Vec<Value> = test.read()["providers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|provider| provider["id"].clone())
            .collect();
        assert_eq!(ids, vec![json!("official"), json!("spare")]);
    });
    for log in &logs {
        assert_hidden(&format!("{:?}", log.fields), &log.event);
    }
}

#[test]
fn saved_providers_are_checked_and_put_back_when_the_plugin_fails() {
    let lithe = LitheTest::new("providers saved checks");
    let test = &lithe.test;
    assert!(test.apply(json!({ "op": "addProvider", "provider": relay(), "key": KEY })));

    let expect = |change: Value, code: &str| assert_eq!(test.refused(change), code);
    expect(
        json!({ "op": "addProvider", "provider": relay() }),
        "agentProviders.providerExists",
    );
    expect(
        json!({ "op": "addProvider", "provider": { "id": "official", "name": "O", "baseUrl": "https://o.example.test" } }),
        "agentProviders.providerExists",
    );
    expect(
        json!({ "op": "addProvider", "provider": { "id": "twin", "name": "Twin", "baseUrl": "https://relay.example.test" } }),
        "agentProviders.endpointExists",
    );
    expect(
        json!({ "op": "addProvider", "provider": { "id": "bare", "name": "Bare" } }),
        "agentProviders.invalidChange",
    );
    expect(
        json!({ "op": "addProvider", "provider": { "id": "bare", "name": "Bare", "baseUrl": "https://bare.example.test", "keyVariable": "BARE_KEY" } }),
        "agentProviders.invalidChange",
    );
    expect(
        json!({ "op": "updateProvider", "provider": { "id": "official", "name": "O", "baseUrl": "https://o.example.test" } }),
        "agentProviders.builtInProvider",
    );
    expect(
        json!({ "op": "updateProvider", "provider": { "id": "absent", "name": "A", "baseUrl": "https://a.example.test" } }),
        "agentProviders.unknownProvider",
    );
    expect(
        json!({ "op": "removeProvider", "id": "absent" }),
        "agentProviders.unknownProvider",
    );
    expect(
        json!({ "op": "setProvider", "id": "absent" }),
        "agentProviders.unknownProvider",
    );

    let saved = fs::read(lithe.saved_file()).unwrap();
    *lithe.failing.lock().unwrap() = true;
    let ((), logs) = capture::run(false, || {
        expect(
            json!({ "op": "addProvider", "provider": spare(), "key": KEY }),
            "agentProviders.editFailed",
        );
        expect(
            json!({ "op": "removeProvider", "id": "relay" }),
            "agentProviders.editFailed",
        );
    });
    for log in &logs {
        assert_hidden(&format!("{:?}", log.fields), &log.event);
    }
    assert_eq!(
        fs::read(lithe.saved_file()).unwrap(),
        saved,
        "a change the plugin fails leaves the saved providers as they were"
    );
    *lithe.failing.lock().unwrap() = false;
    let ids: Vec<Value> = test.read()["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|provider| provider["id"].clone())
        .collect();
    assert_eq!(ids, vec![json!("official"), json!("relay")]);
    assert!(!lithe.credentials.lock().unwrap().contains_key("spare"));
}

#[test]
fn a_saved_provider_is_probed_with_the_key_the_plugin_keeps() {
    let lithe = LitheTest::new("providers saved probe");
    let test = &lithe.test;
    let mut manifest = providers_manifest(LITHE_OPERATIONS);
    let providers = &mut manifest["agents"][0]["configuration"]["providers"];
    providers["listKeptBy"] = json!("lithe");
    providers["probe"] = json!("providers.probe");
    providers["probes"] = json!(["fetchModels", "testConnection"]);
    test.harness.run(
        "agents.configure",
        json!({ "plugins": [{ "manifest": manifest, "grantedPermissions": PROVIDER_GRANTS }] }),
    );
    let kept = lithe.credentials.clone();
    test.harness
        .link
        .set_answer(move |function, params| match function {
            "providers.read" => lithe_read(params),
            "providers.edit" => lithe_edit(params, &kept),
            "providers.probe" => Ok(json!({
                "format": "litheAgentProvidersProbe", "version": 0,
                "result": { "category": "ok", "status": 200, "durationMs": 3 },
                "models": [{ "id": "relay-large" }]
            })),
            other => sample_backend(other, params),
        });
    assert!(test.apply(json!({ "op": "addProvider", "provider": relay(), "key": KEY })));

    let answer = test.harness.run(
        "agentProviders.fetchModels",
        json!({ "agent": AGENT_KEY, "provider": { "id": "relay" } }),
    );
    assert_eq!(answer["models"], json!([{ "id": "relay-large" }]));
    let params = &test.harness.link.calls_of("providers.probe")[0];
    assert_eq!(
        params["provider"],
        json!({
            "id": "relay", "baseUrl": "https://relay.example.test",
            "protocol": "messages", "model": "relay-large"
        }),
        "a saved provider is found by its saved ID"
    );
    assert_eq!(params["existing"], true);
    assert!(
        params.get("key").is_none(),
        "the plugin uses the key it keeps"
    );
    assert_hidden(&answer.to_string(), "the probe answer");
    assert_eq!(
        test.harness.refused(
            "agentProviders.testConnection",
            json!({ "agent": AGENT_KEY, "provider": { "id": "relay" }, "headers": [{ "name": "X-Team" }] }),
        ),
        "agentProviders.unknownHeader",
        "Lithe keeps no header values for a saved provider"
    );
}

#[test]
fn a_global_model_reuses_the_saved_entry_of_the_same_endpoint_after_a_rename() {
    let lithe = LitheTest::new("saved global model rename");
    let test = &lithe.test;
    let (kept, fails) = (lithe.credentials.clone(), lithe.failing.clone());
    test.harness
        .link
        .set_answer(move |function, params| match function {
            "providers.read" => lithe_read(params).map(|mut answer| {
                answer["models"] = json!([{ "id": "own-model", "name": "Own model" }]);
                answer["presets"] = json!([{
                    "id": "custom-chat",
                    "name": "Chat Completions",
                    "protocol": "openai-completions",
                    "wire": "chatCompletions"
                }]);
                answer
            }),
            "providers.edit" if *fails.lock().unwrap() => Err(failure("plugin.failed")),
            "providers.edit" => lithe_edit(params, &kept),
            other => sample_backend(other, params),
        });
    let provider = |id: &str| {
        json!({
            "id": id,
            "name": "Relay",
            "baseUrl": "https://relay.example.test",
            "protocol": "chatCompletions",
            "models": [{ "id": "relay-large" }, { "id": "relay-huge" }]
        })
    };
    test.harness
        .run("aiProviders.save", json!({ "provider": provider("relay") }));

    // The user picks a model of the global provider for the agent: the entry
    // Lithe saves for the agent holds the endpoint, its key and the model.
    let selected = test.harness.run(
        "agentProviders.useGlobalModel",
        json!({ "agent": AGENT_KEY, "providerId": "relay", "modelId": "relay-large", "key": KEY }),
    );
    assert_eq!(selected["providerId"], json!("relay"));
    assert_eq!(selected["changed"], json!(true));
    assert_eq!(lithe.env()[MODEL], "relay-large");
    assert_eq!(lithe.credentials.lock().unwrap()["relay"], KEY);

    // The one-endpoint configuration cannot distinguish two saved accounts.
    test.harness
        .run("aiProviders.save", json!({"provider": provider("other")}));
    let before = fs::read(test.config_file()).unwrap();
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({
                "agent":AGENT_KEY, "providerId":"other", "modelId":"relay-huge", "key":"other-key"
            })
        ),
        "agentProviders.endpointExists"
    );
    assert_eq!(fs::read(test.config_file()).unwrap(), before);
    assert_eq!(lithe.credentials.lock().unwrap()["relay"], KEY);
    assert_eq!(
        test.read()["activeGlobalModels"],
        json!(["relay/relay-large"])
    );

    // The user renames the global provider, which keeps its endpoint. The
    // agent's own entry keeps the ID it has, and selecting another model of
    // the renamed provider reuses it instead of adding a second entry for
    // the endpoint, which Core would refuse.
    test.harness.run(
        "aiProviders.save",
        json!({ "provider": provider("relay-new"), "previousId": "relay" }),
    );
    let selected = test.harness.run(
        "agentProviders.useGlobalModel",
        json!({ "agent": AGENT_KEY, "providerId": "relay-new", "modelId": "relay-huge" }),
    );
    assert_eq!(
        selected["providerId"],
        json!("relay-new"),
        "the answer names the global provider"
    );
    assert_eq!(selected["modelId"], json!("relay-huge"));
    assert_eq!(lithe.env()[MODEL], "relay-huge");
    assert_eq!(
        lithe.credentials.lock().unwrap()["relay"],
        KEY,
        "the key stays the agent's own entry's"
    );
    let read = test.read();
    assert_eq!(read["provider"]["id"], json!("relay"));
    assert_eq!(read["model"]["id"], json!("relay-huge"));
    assert_eq!(
        read["activeGlobalModels"],
        json!(["relay-new/relay-large", "relay-new/relay-huge"])
    );
    let saved = read["providers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|provider| provider["saved"] == true)
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(saved.len(), 1, "one entry for the endpoint");
    assert_eq!(saved[0]["id"], json!("relay"), "the entry keeps its own ID");
    assert_eq!(saved[0]["model"], json!("relay-huge"));
    assert_eq!(saved[0]["keySet"], json!(true));
}
