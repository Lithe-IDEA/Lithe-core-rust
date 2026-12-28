//! The models a plugin lists for an agent: what Core accepts from it, which
//! models Lithe's pickers show, the checks of a model, effort or speed
//! change, the defaults a model change carries, the CLI's own model menu and
//! the settings as one group.

use super::*;

const MODEL_OPERATIONS: &[&str] = &["setModel", "setEffort", "setSpeed"];
const MENU_OPERATIONS: &[&str] = &["setModel", "setEffort", "setSpeed", "setModelMenu"];

/// The models the synthetic CLI offers, the way a plugin would list them.
fn catalog() -> Value {
    json!([
        {
            "id": "alpha-large", "name": "Alpha Large", "provider": "local",
            "efforts": ["low", "medium", "high", "xhigh"], "defaultEffort": "medium",
            "speeds": ["standard", "fast"], "defaultSpeed": "standard",
            "contextWindow": 400000, "description": "The largest Alpha model."
        },
        {
            "id": "alpha-mini", "name": "Alpha Mini", "provider": "local",
            "efforts": ["low", "medium"], "defaultEffort": "medium",
            "speeds": ["standard"], "contextWindow": 128000
        },
        { "id": "gateway-chat", "name": "Gateway Chat", "provider": "gateway", "contextWindow": 200000 }
    ])
}

/// `providers.read` of a CLI that keeps its model, effort, speed and model
/// menu in `main`. Without a menu in the file the CLI's menu lists every
/// model. A value in the file's `env` table stands for an environment
/// variable that sets it, which wins over the file.
fn models_read(params: &Value, catalog: &Value) -> Value {
    let config = read_json(Path::new(params["files"][0]["path"].as_str().unwrap()));
    let user = json!({ "layer": "user", "file": "main" });
    let current = |key: &str, default: &str| match (
        config["env"][key].as_str(),
        config[key].as_str(),
    ) {
        (Some(id), _) => json!({
            "id": id,
            "source": { "layer": "environment", "variable": format!("ALPHA_{}", key.to_uppercase()) }
        }),
        (None, Some(id)) => json!({ "id": id, "source": user }),
        (None, None) => json!({ "id": default, "source": { "layer": "default" } }),
    };
    let listed: Vec<&Value> = catalog
        .as_array()
        .unwrap()
        .iter()
        .map(|model| &model["id"])
        .collect();
    let menu: Vec<&Value> = match config["menu"].as_array() {
        Some(menu) => listed
            .iter()
            .copied()
            .filter(|id| menu.contains(id))
            .collect(),
        None => listed,
    };
    json!({
        "format": "litheAgentProviders",
        "version": 0,
        "providers": [
            { "id": "local", "name": "Local", "builtIn": true },
            { "id": "gateway", "name": "Gateway", "baseUrl": "https://gateway.example.test/v1" }
        ],
        "model": current("model", "alpha-large"),
        "models": catalog,
        "efforts": [
            { "id": "low", "name": "Low" }, { "id": "medium", "name": "Medium" },
            { "id": "high", "name": "High" }, { "id": "xhigh", "name": "Extra high" }
        ],
        "speeds": [{ "id": "standard", "name": "Standard" }, { "id": "fast", "name": "Fast" }],
        "effort": current("effort", "medium"),
        "speed": current("speed", "standard"),
        "modelMenu": menu,
        "targets": { "model": "main", "modelMenu": "main" }
    })
}

fn models_edit(params: &Value) -> Result<Value, AgentCallFailure> {
    let staging = PathBuf::from(params["file"]["staging"].as_str().unwrap());
    let mut config = read_json(&staging);
    let before = config.clone();
    let change = &params["change"];
    match change["op"].as_str().unwrap() {
        "setModel" => {
            config["model"] = change["model"].clone();
            for key in ["effort", "speed"] {
                if let Some(value) = change.get(key) {
                    config[key] = value.clone();
                }
            }
        }
        "setEffort" => config["effort"] = change["effort"].clone(),
        "setSpeed" => config["speed"] = change["speed"].clone(),
        "setModelMenu" => config["menu"] = change["models"].clone(),
        _ => return Err(failure("plugin.params.invalid")),
    }
    let changed = config != before;
    if changed {
        fs::write(&staging, serde_json::to_vec(&config).unwrap()).unwrap();
    }
    Ok(json!({ "format": "litheAgentProvidersEdit", "version": 0, "changed": changed }))
}

struct ModelsTest {
    test: ProvidersTest,
    /// The models the synthetic plugin lists now.
    catalog: Arc<Mutex<Value>>,
    /// Whether `providers.edit` fails.
    failing: Arc<Mutex<bool>>,
}

impl ModelsTest {
    fn new(name: &str, operations: &[&str]) -> Self {
        let test = ProvidersTest::new(name, PROVIDER_GRANTS, operations);
        let catalog = Arc::new(Mutex::new(catalog()));
        let failing = Arc::new(Mutex::new(false));
        let (listed, fails) = (catalog.clone(), failing.clone());
        test.harness
            .link
            .set_answer(move |function, params| match function {
                "providers.read" => Ok(models_read(params, &listed.lock().unwrap())),
                "providers.edit" if *fails.lock().unwrap() => Err(failure("plugin.failed")),
                "providers.edit" => models_edit(params),
                other => sample_backend(other, params),
            });
        test.write_config(json!({ "model": "alpha-large" }));
        Self {
            test,
            catalog,
            failing,
        }
    }

    /// Each listed model's ID and whether it is shown.
    fn shown(&self) -> Vec<(String, bool)> {
        self.test.read()["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| {
                (
                    model["id"].as_str().unwrap().to_string(),
                    model["shown"].as_bool().unwrap(),
                )
            })
            .collect()
    }

    fn show(&self, show: &[&str], hide: &[&str]) -> bool {
        self.test.harness.run(
            "agentProviders.showModels",
            json!({ "agent": AGENT_KEY, "show": show, "hide": hide }),
        )["changed"]
            .as_bool()
            .unwrap()
    }

    fn show_refused(&self, show: &[&str], hide: &[&str]) -> String {
        self.test.harness.refused(
            "agentProviders.showModels",
            json!({ "agent": AGENT_KEY, "show": show, "hide": hide }),
        )
    }

    fn settings(&self) -> Value {
        self.test.harness.run(
            "agentProviders.readModelSettings",
            json!({ "agent": AGENT_KEY }),
        )["settings"]
            .clone()
    }

    fn apply_settings(&self, settings: Value) -> bool {
        self.apply_settings_answer(settings)["changed"]
            .as_bool()
            .unwrap()
    }

    /// The whole answer of `agentProviders.applyModelSettings`.
    fn apply_settings_answer(&self, settings: Value) -> Value {
        self.test.harness.run(
            "agentProviders.applyModelSettings",
            json!({ "agent": AGENT_KEY, "settings": settings }),
        )
    }

    /// The change the plugin's `edit` got last.
    fn last_edit(&self) -> Value {
        self.test
            .harness
            .link
            .calls_of("providers.edit")
            .last()
            .expect("the plugin was asked to edit")["change"]
            .clone()
    }

    fn settings_refused(&self, settings: Value) -> String {
        self.test.harness.refused(
            "agentProviders.applyModelSettings",
            json!({ "agent": AGENT_KEY, "settings": settings }),
        )
    }

    fn set_catalog(&self, catalog: Value) {
        *self.catalog.lock().unwrap() = catalog;
    }

    fn models_file(&self) -> PathBuf {
        self.test.library.join("models.json")
    }
}

fn shown(pairs: &[(&str, bool)]) -> Vec<(String, bool)> {
    pairs
        .iter()
        .map(|(id, shown)| (id.to_string(), *shown))
        .collect()
}

#[test]
fn an_agent_whose_plugin_lists_no_models_has_none() {
    let test = ProvidersTest::new("models none", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    let agent = test.read();
    assert_eq!(
        agent["models"],
        json!([]),
        "no list unless the plugin gives one"
    );
    assert!(agent.get("efforts").is_none());
    assert!(agent.get("speeds").is_none());
    assert_eq!(
        test.harness.refused(
            "agentProviders.showModels",
            json!({ "agent": AGENT_KEY, "hide": ["alpha-large"] }),
        ),
        "agentProviders.unknownModel"
    );
    assert_eq!(
        test.harness.run(
            "agentProviders.readModelSettings",
            json!({ "agent": AGENT_KEY })
        )["settings"],
        json!({ "hidden": [], "model": "alpha-large" })
    );
    assert!(
        test.apply(json!({ "op": "setModel", "model": "any-model-name" })),
        "without a list, any model name is the plugin's to judge"
    );
    assert_eq!(
        test.refused(json!({ "op": "setEffort", "effort": "high" })),
        "agentProviders.unsupportedOperation"
    );
}

#[test]
fn a_listed_model_follows_the_limits() {
    let test = ProvidersTest::new("models limits", PROVIDER_GRANTS, MODEL_OPERATIONS);
    let invalid = json!("agentProviders.invalidSnapshot");
    let model = |extra: Value| {
        let mut row = json!({ "id": "alpha-large", "efforts": ["high"], "speeds": ["fast"] });
        for (key, value) in extra.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        row
    };
    let answer = |models: Value, extra: Value| {
        let mut answer = snapshot(json!({
            "models": models,
            "efforts": [{ "id": "high" }],
            "speeds": [{ "id": "fast" }]
        }));
        for (key, value) in extra.as_object().unwrap() {
            answer[key.as_str()] = value.clone();
        }
        answer
    };
    let many = |count: usize| {
        json!((0..count)
            .map(|i| json!({ "id": format!("model-{i}") }))
            .collect::<Vec<_>>())
    };
    for (case, bad) in [
        ("too many models", answer(many(513), json!({}))),
        (
            "a repeated model",
            answer(json!([model(json!({})), model(json!({}))]), json!({})),
        ),
        (
            "a blank model ID",
            answer(json!([model(json!({ "id": " " }))]), json!({})),
        ),
        (
            "a provider the snapshot does not list",
            answer(json!([model(json!({ "provider": "absent" }))]), json!({})),
        ),
        (
            "an effort the agent does not offer",
            answer(json!([model(json!({ "efforts": ["max"] }))]), json!({})),
        ),
        (
            "a default the model does not take",
            answer(
                json!([model(json!({ "defaultSpeed": "standard" }))]),
                json!({}),
            ),
        ),
        (
            "too many efforts",
            answer(
                json!([]),
                json!({ "efforts": (0..17).map(|i| json!({ "id": format!("e{i}") })).collect::<Vec<_>>() }),
            ),
        ),
        (
            "an effort ID with a space",
            answer(json!([]), json!({ "efforts": [{ "id": "very high" }] })),
        ),
        (
            "a context window of nothing",
            answer(json!([model(json!({ "contextWindow": 0 }))]), json!({})),
        ),
        (
            "a context window too large",
            answer(
                json!([model(json!({ "contextWindow": 1_000_000_001_u64 }))]),
                json!({}),
            ),
        ),
        (
            "a long description",
            answer(
                json!([model(json!({ "description": "a".repeat(1025) }))]),
                json!({}),
            ),
        ),
        (
            "a field Core does not know",
            answer(json!([model(json!({ "price": 3 }))]), json!({})),
        ),
        (
            "a menu with a model not listed",
            answer(json!([model(json!({}))]), json!({ "modelMenu": ["gamma"] })),
        ),
        (
            "an undeclared menu target",
            answer(json!([]), json!({ "targets": { "modelMenu": "other" } })),
        ),
        (
            "an effort in use from an undeclared file",
            answer(
                json!([]),
                json!({ "effort": { "id": "high", "source": { "layer": "user", "file": "other" } } }),
            ),
        ),
    ] {
        assert_eq!(test.read_error(bad), invalid, "{case}");
    }
    assert!(
        test.read_error(answer(many(512), json!({}))).is_null(),
        "512 models are within the limit"
    );
    assert!(test
        .read_error(answer(
            json!([model(
                json!({ "provider": "alpha", "contextWindow": 1_000_000_000_u64 })
            )]),
            json!({ "modelMenu": ["alpha-large"], "effort": { "id": "high" } })
        ))
        .is_null());
}

#[test]
fn every_listed_model_is_shown_until_the_user_hides_it() {
    let test = ModelsTest::new("models shown", MODEL_OPERATIONS);
    assert_eq!(
        test.shown(),
        shown(&[
            ("alpha-large", true),
            ("alpha-mini", true),
            ("gateway-chat", true)
        ]),
        "every listed model is shown by default"
    );
    let agent = test.test.read();
    assert_eq!(agent["models"][0]["contextWindow"], 400000);
    assert_eq!(agent["models"][0]["defaultEffort"], "medium");
    assert_eq!(
        agent["efforts"][3],
        json!({ "id": "xhigh", "name": "Extra high" })
    );
    assert_eq!(agent["effort"]["source"]["layer"], "default");

    let reads = test.test.harness.link.calls_of("providers.read").len();
    let (changed, logs) = capture::run(false, || test.show(&[], &["gateway-chat"]));
    assert!(changed);
    assert_eq!(
        test.test.harness.link.calls_of("providers.read").len(),
        reads,
        "Core checks the switch against the models it remembers"
    );
    let applied = logs
        .iter()
        .find(|log| log.event == "agent.providers.change_applied")
        .expect("the switch is logged");
    assert_eq!(applied.fields["change"], json!("showModels"));
    assert!(test.test.harness.link.calls_of("providers.edit").is_empty());
    assert_eq!(
        read_json(&test.test.config_file()),
        json!({ "model": "alpha-large" }),
        "without setModelMenu only Lithe's pickers change"
    );
    assert!(
        !test.show(&[], &["gateway-chat"]),
        "hiding it again changes nothing"
    );

    // The plugin lists a new model and stops listing the hidden one.
    let mut models = catalog();
    let models_list = models.as_array_mut().unwrap();
    models_list.remove(2);
    models_list.push(json!({ "id": "alpha-next", "name": "Alpha Next", "provider": "local" }));
    test.set_catalog(models);
    assert_eq!(
        test.shown(),
        shown(&[
            ("alpha-large", true),
            ("alpha-mini", true),
            ("alpha-next", true)
        ]),
        "a new model is shown, a model no longer listed is not listed"
    );
    assert_eq!(
        test.settings()["hidden"],
        json!(["gateway-chat"]),
        "the switch of a model no longer listed is kept"
    );
    assert_eq!(
        test.show_refused(&["gateway-chat"], &[]),
        "agentProviders.unknownModel"
    );

    test.set_catalog(catalog());
    assert_eq!(
        test.shown()[2],
        ("gateway-chat".to_string(), false),
        "a hidden model that comes back stays hidden"
    );
    assert!(test.show(&["gateway-chat"], &["alpha-mini"]));
    assert_eq!(
        test.shown(),
        shown(&[
            ("alpha-large", true),
            ("alpha-mini", false),
            ("gateway-chat", true)
        ])
    );

    for (case, show, hide) in [
        ("nothing to change", &[][..], &[][..]),
        ("both at once", &["alpha-mini"][..], &["alpha-mini"][..]),
        ("a repeated ID", &[][..], &["alpha-mini", "alpha-mini"][..]),
    ] {
        assert_eq!(
            test.show_refused(show, hide),
            "agentProviders.invalidChange",
            "{case}"
        );
    }
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let background = test.show_refused(&[], &["alpha-large"]);
    trace::replace(previous);
    assert_eq!(background, "agentLibrary.userActionRequired");
}

#[test]
fn the_oldest_switches_of_models_no_longer_listed_go_first() {
    let test = ModelsTest::new("models bounded", MODEL_OPERATIONS);
    let gone: Vec<String> = (0..1024).map(|i| format!("gone-{i}")).collect();
    fs::create_dir_all(&test.test.library).unwrap();
    fs::write(
        test.models_file(),
        serde_json::to_vec(&json!({ "version": 0, "agents": { AGENT_KEY: { "hidden": gone } } }))
            .unwrap(),
    )
    .unwrap();
    assert!(test.show(&[], &["alpha-mini", "gateway-chat"]));
    let hidden = test.settings()["hidden"].as_array().unwrap().clone();
    assert_eq!(hidden.len(), 1024);
    assert_eq!(hidden[0], "gone-2", "the two oldest records went");
    assert_eq!(hidden[1022..], [json!("alpha-mini"), json!("gateway-chat")]);

    fs::write(test.models_file(), b"{\"version\": 0, \"agents\": 3}").unwrap();
    assert_eq!(
        test.test.read()["readError"],
        "agentLibrary.unreadable",
        "a broken switch file is reported, not guessed"
    );
}

#[test]
fn a_selection_must_be_in_the_list() {
    let test = ModelsTest::new("models selection", MODEL_OPERATIONS);
    let expect = |change: Value, code: &str| assert_eq!(test.test.refused(change), code);
    expect(
        json!({ "op": "setModel", "model": "absent" }),
        "agentProviders.unknownModel",
    );
    expect(
        json!({ "op": "setEffort", "effort": "turbo" }),
        "agentProviders.unknownEffort",
    );
    expect(
        json!({ "op": "setSpeed", "speed": "warp" }),
        "agentProviders.unknownSpeed",
    );
    expect(
        json!({ "op": "setModel", "model": "alpha-large", "effort": "turbo" }),
        "agentProviders.unknownEffort",
    );
    expect(
        json!({ "op": "setEffort", "effort": "very high" }),
        "agentProviders.invalidChange",
    );
    expect(
        json!({ "op": "setModelMenu", "models": ["alpha-large"] }),
        "agentProviders.invalidChange",
    );
    assert!(test.test.harness.link.calls_of("providers.edit").is_empty());

    assert!(test
        .test
        .apply(json!({ "op": "setEffort", "effort": "high" })));
    assert!(test
        .test
        .apply(json!({ "op": "setSpeed", "speed": "fast" })));
    assert!(test.test.apply(
        json!({ "op": "setModel", "model": "alpha-mini", "effort": "low", "speed": "standard" })
    ));
    let agent = test.test.read();
    assert_eq!(agent["model"]["id"], "alpha-mini");
    assert_eq!(agent["effort"]["id"], "low");
    assert_eq!(agent["speed"]["id"], "standard");
    assert_eq!(agent["effort"]["source"]["layer"], "user");

    let only_model = ModelsTest::new("models undeclared", &["setModel"]);
    assert_eq!(
        only_model
            .test
            .refused(json!({ "op": "setModel", "model": "alpha-mini", "effort": "low" })),
        "agentProviders.unsupportedOperation",
        "a model change carries an effort only where setEffort is declared"
    );
}

#[test]
fn combinations_a_model_does_not_take_are_refused() {
    let test = ModelsTest::new("models combinations", MODEL_OPERATIONS);
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh" }));
    let expect = |change: Value, code: &str| assert_eq!(test.test.refused(change), code);
    expect(
        json!({ "op": "setModel", "model": "alpha-mini", "effort": "high" }),
        "agentProviders.unsupportedCombination",
    );
    expect(
        json!({ "op": "setModel", "model": "alpha-mini", "effort": "low", "speed": "fast" }),
        "agentProviders.unsupportedCombination",
    );
    let before = fs::read(test.test.config_file()).unwrap();
    assert!(test.test.harness.link.calls_of("providers.edit").is_empty());
    assert_eq!(fs::read(test.test.config_file()).unwrap(), before);

    assert!(
        test.test
            .apply(json!({ "op": "setModel", "model": "gateway-chat" })),
        "a model that lists no efforts ignores the one kept"
    );
    expect(
        json!({ "op": "setEffort", "effort": "low" }),
        "agentProviders.unsupportedCombination",
    );
    expect(
        json!({ "op": "setSpeed", "speed": "fast" }),
        "agentProviders.unsupportedCombination",
    );
    assert!(test
        .test
        .apply(json!({ "op": "setModel", "model": "alpha-mini", "effort": "medium" })));
    expect(
        json!({ "op": "setEffort", "effort": "high" }),
        "agentProviders.unsupportedCombination",
    );

    // An effort the CLI's default sets follows the model: Core neither
    // refuses it nor writes the new model's default in its place.
    test.test.write_config(json!({ "model": "alpha-large" }));
    *test.catalog.lock().unwrap() = {
        let mut models = catalog();
        models[1]["efforts"] = json!(["low"]);
        models[1]["defaultEffort"] = json!("low");
        models
    };
    assert_eq!(
        test.test
            .apply_answer(json!({ "op": "setModel", "model": "alpha-mini" })),
        json!({ "changed": true })
    );
    assert_eq!(
        read_json(&test.test.config_file()),
        json!({ "model": "alpha-mini" })
    );
}

/// The catalog with `change` made to the listed model at `index`.
fn catalog_with(index: usize, change: impl FnOnce(&mut Value)) -> Value {
    let mut models = catalog();
    change(&mut models[index]);
    models
}

#[test]
fn global_selection_preflights_the_same_defaults_it_writes() {
    let mut ops = ALL_OPERATIONS.to_vec();
    ops.extend(["setEffort", "setSpeed"]);
    let test = ProvidersTest::new("global model defaults", PROVIDER_GRANTS, &ops);
    test.write_config(json!({"model": "alpha-large", "effort": "xhigh", "speed": "fast"}));
    let catalog = catalog_with(1, |mini| mini["defaultSpeed"] = json!("standard"));
    test.harness.link.set_answer(move |function, params| match function {
        "providers.read" => {
            let mut answer = models_read(params, &catalog);
            let base = providers_read(params)?;
            answer["provider"] = base["provider"].clone();
            answer["providers"] = base["providers"].clone();
            answer["providers"].as_array_mut().unwrap().push(json!({"id":"gateway", "name":"Gateway"}));
            answer["targets"] = base["targets"].clone();
            answer["presets"] = json!([{"id":"custom-chat", "name":"Chat", "wire":"chatCompletions", "protocol":"chat"}]);
            Ok(answer)
        }
        "providers.edit" if params["change"]["op"] == "setModel" => models_edit(params),
        "providers.edit" => providers_edit(params, Edit::Apply),
        other => sample_backend(other, params),
    });
    test.harness.run("aiProviders.save", json!({"provider": {"id":"relay", "name":"Relay", "baseUrl":"https://relay.example.test", "protocol":"chatCompletions", "models":[{"id":"alpha-mini"}]}}));
    let answer = test.harness.run(
        "agentProviders.useGlobalModel",
        json!({"agent":AGENT_KEY, "providerId":"relay", "modelId":"alpha-mini"}),
    );
    assert_eq!(answer["replaced"]["effort"]["to"], "medium");
    assert_eq!(answer["replaced"]["speed"]["to"], "standard");
}

#[test]
fn a_model_change_carries_the_new_models_defaults() {
    let test = ModelsTest::new("models carried", MODEL_OPERATIONS);
    test.set_catalog(catalog_with(1, |mini| {
        mini["defaultSpeed"] = json!("standard")
    }));
    let to_mini = json!({ "op": "setModel", "model": "alpha-mini" });
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh", "speed": "fast" }));
    let (answer, logs) = capture::run(false, || test.test.apply_answer(to_mini.clone()));
    assert_eq!(
        answer,
        json!({ "changed": true, "replaced": {
            "effort": { "from": "xhigh", "to": "medium" },
            "speed": { "from": "fast", "to": "standard" }
        } }),
        "the answer says what Core replaced, by the IDs the CLI writes"
    );
    assert_eq!(
        test.last_edit(),
        json!({ "op": "setModel", "model": "alpha-mini", "effort": "medium", "speed": "standard" }),
        "one change hands the plugin the model and both defaults"
    );
    assert_eq!(
        read_json(&test.test.config_file()),
        json!({ "model": "alpha-mini", "effort": "medium", "speed": "standard" })
    );
    let applied = logs
        .iter()
        .find(|log| log.event == "agent.providers.change_applied")
        .expect("the change is logged");
    assert_eq!(applied.fields["change"], json!("setModel"));
    assert_eq!(applied.fields["effort_replaced"], json!(true));
    assert_eq!(applied.fields["speed_replaced"], json!(true));

    // An effort the new model takes stays as it is; only the speed goes.
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "low", "speed": "fast" }));
    assert_eq!(
        test.test.apply_answer(to_mini.clone()),
        json!({ "changed": true, "replaced": { "speed": { "from": "fast", "to": "standard" } } })
    );
    assert_eq!(
        test.last_edit(),
        json!({ "op": "setModel", "model": "alpha-mini", "speed": "standard" })
    );
    assert_eq!(read_json(&test.test.config_file())["effort"], "low");

    // What the change gives is the user's: used as given, never replaced,
    // and refused when the new model does not take it.
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh", "speed": "fast" }));
    assert_eq!(
        test.test
            .apply_answer(json!({ "op": "setModel", "model": "alpha-mini", "effort": "low" })),
        json!({ "changed": true, "replaced": { "speed": { "from": "fast", "to": "standard" } } })
    );
    assert_eq!(
        test.last_edit(),
        json!({ "op": "setModel", "model": "alpha-mini", "effort": "low", "speed": "standard" })
    );
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh", "speed": "fast" }));
    assert_eq!(
        test.test
            .refused(json!({ "op": "setModel", "model": "alpha-mini", "effort": "xhigh" })),
        "agentProviders.unsupportedCombination"
    );

    // Nothing to replace: the answer has no `replaced`, the log no marks.
    test.test
        .write_config(json!({ "model": "alpha-mini", "effort": "low", "speed": "standard" }));
    let (answer, logs) = capture::run(false, || {
        test.test
            .apply_answer(json!({ "op": "setModel", "model": "alpha-large" }))
    });
    assert_eq!(answer, json!({ "changed": true }));
    let applied = logs
        .iter()
        .find(|log| log.event == "agent.providers.change_applied")
        .expect("the change is logged");
    assert!(!applied.fields.contains_key("effort_replaced"));
    assert!(!applied.fields.contains_key("speed_replaced"));
}

#[test]
fn core_replaces_only_a_level_it_can_write() {
    let test = ModelsTest::new("models carried limits", MODEL_OPERATIONS);
    let to_mini = json!({ "op": "setModel", "model": "alpha-mini" });
    let edits = || test.test.harness.link.calls_of("providers.edit").len();

    // An environment variable would hide a written effort, so Core does not
    // write one and refuses the pair as before.
    test.test
        .write_config(json!({ "model": "alpha-large", "env": { "effort": "xhigh" } }));
    assert_eq!(test.test.read()["effort"]["source"]["layer"], "environment");
    assert_eq!(
        test.test.refused(to_mini.clone()),
        "agentProviders.unsupportedCombination"
    );

    // A new model that names no default of the kind has none to carry:
    // alpha-mini names no default speed.
    test.test
        .write_config(json!({ "model": "alpha-large", "speed": "fast" }));
    assert_eq!(
        test.test.refused(to_mini.clone()),
        "agentProviders.unsupportedCombination"
    );
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh" }));
    test.set_catalog(catalog_with(1, |mini| {
        mini.as_object_mut().unwrap().remove("defaultEffort");
    }));
    assert_eq!(
        test.test.refused(to_mini.clone()),
        "agentProviders.unsupportedCombination"
    );
    test.set_catalog(catalog());
    assert_eq!(edits(), 0, "every refusal comes before the plugin is asked");

    // A new model that lists no level of the kind takes none: the one in use
    // is neither checked nor replaced.
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh", "speed": "fast" }));
    assert_eq!(
        test.test
            .apply_answer(json!({ "op": "setModel", "model": "gateway-chat" })),
        json!({ "changed": true })
    );
    assert_eq!(
        test.last_edit(),
        json!({ "op": "setModel", "model": "gateway-chat" })
    );

    // A model the plugin does not list has no defaults, and without a list
    // Core does not check the pair.
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh" }));
    assert_eq!(
        test.test
            .refused(json!({ "op": "setModel", "model": "alpha-absent" })),
        "agentProviders.unknownModel"
    );
    test.set_catalog(json!([]));
    assert_eq!(
        test.test
            .apply_answer(json!({ "op": "setModel", "model": "any-model-name" })),
        json!({ "changed": true })
    );
    assert_eq!(
        test.last_edit(),
        json!({ "op": "setModel", "model": "any-model-name" })
    );

    // Without setEffort (or setSpeed) a model change cannot carry that kind.
    let only_model = ModelsTest::new("models carried undeclared", &["setModel"]);
    only_model
        .test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh" }));
    assert_eq!(
        only_model.test.refused(to_mini.clone()),
        "agentProviders.unsupportedCombination"
    );
    let effort_only = ModelsTest::new("models carried effort only", &["setModel", "setEffort"]);
    effort_only.set_catalog(catalog_with(1, |mini| {
        mini["defaultSpeed"] = json!("standard")
    }));
    effort_only
        .test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh" }));
    assert_eq!(
        effort_only.test.apply_answer(to_mini.clone()),
        json!({ "changed": true, "replaced": { "effort": { "from": "xhigh", "to": "medium" } } }),
        "the speed follows the CLI's default, so only the effort is replaced"
    );
    effort_only
        .test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh", "speed": "fast" }));
    assert_eq!(
        effort_only.test.refused(to_mini),
        "agentProviders.unsupportedCombination",
        "a speed the new model does not take cannot be replaced without setSpeed"
    );
}

#[test]
fn settings_carry_only_the_levels_they_leave_out() {
    let test = ModelsTest::new("models settings carried", MODEL_OPERATIONS);
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "xhigh", "speed": "fast" }));
    let config = fs::read(test.test.config_file()).unwrap();
    assert_eq!(
        test.settings_refused(json!({ "hidden": [], "model": "alpha-mini", "effort": "xhigh" })),
        "agentProviders.unsupportedCombination",
        "an effort the settings give is the user's, also the one in use"
    );
    assert_eq!(fs::read(test.test.config_file()).unwrap(), config);
    assert!(test.test.harness.link.calls_of("providers.edit").is_empty());

    let (answer, logs) = capture::run(false, || {
        test.apply_settings_answer(
            json!({ "hidden": [], "model": "alpha-mini", "speed": "standard" }),
        )
    });
    assert_eq!(
        answer,
        json!({ "changed": true, "replaced": { "effort": { "from": "xhigh", "to": "medium" } } })
    );
    assert_eq!(
        test.last_edit(),
        json!({ "op": "setModel", "model": "alpha-mini", "effort": "medium", "speed": "standard" })
    );
    let applied = logs
        .iter()
        .find(|log| log.event == "agent.providers.change_applied")
        .expect("the group is logged");
    assert_eq!(applied.fields["change"], json!("applyModelSettings"));
    assert_eq!(applied.fields["effort_replaced"], json!(true));
    assert!(!applied.fields.contains_key("speed_replaced"));
}

#[test]
fn the_cli_menu_follows_only_where_the_plugin_writes_it() {
    let test = ModelsTest::new("models menu", MENU_OPERATIONS);
    assert!(test.show(&[], &["gateway-chat"]));
    let edits = test.test.harness.link.calls_of("providers.edit");
    assert_eq!(edits.len(), 1);
    assert_eq!(
        edits[0]["change"],
        json!({ "op": "setModelMenu", "models": ["alpha-large", "alpha-mini"] }),
        "the plugin gets the shown models in the order it listed them"
    );
    assert_eq!(
        read_json(&test.test.config_file())["menu"],
        json!(["alpha-large", "alpha-mini"])
    );
    assert_eq!(
        test.test.read()["modelMenu"],
        json!(["alpha-large", "alpha-mini"])
    );
    assert!(!test.show(&[], &["gateway-chat"]));
    assert_eq!(
        test.test.harness.link.calls_of("providers.edit").len(),
        1,
        "a menu that already shows the models is left alone"
    );

    *test.failing.lock().unwrap() = true;
    assert_eq!(
        test.show_refused(&[], &["alpha-mini"]),
        "agentProviders.editFailed"
    );
    assert_eq!(
        test.shown()[1],
        ("alpha-mini".to_string(), true),
        "the switch goes back when the CLI's menu cannot follow"
    );
    *test.failing.lock().unwrap() = false;

    assert!(test.show(&["gateway-chat"], &[]));
    assert_eq!(
        read_json(&test.test.config_file())["menu"],
        json!(["alpha-large", "alpha-mini", "gateway-chat"])
    );
    assert_eq!(test.settings()["hidden"], json!([]));
}

#[test]
fn settings_are_read_and_applied_as_one_group() {
    let test = ModelsTest::new("models settings", MENU_OPERATIONS);
    test.test
        .write_config(json!({ "model": "alpha-large", "effort": "high", "speed": "fast" }));
    assert!(test.show(&[], &["gateway-chat"]));
    let plan = test.settings();
    assert_eq!(
        plan,
        json!({ "hidden": ["gateway-chat"], "model": "alpha-large", "effort": "high", "speed": "fast" })
    );

    assert!(test.show(&["gateway-chat"], &["alpha-mini"]));
    assert!(test.test.apply(
        json!({ "op": "setModel", "model": "alpha-mini", "effort": "low", "speed": "standard" })
    ));
    assert_ne!(test.settings(), plan);

    let (changed, logs) = capture::run(false, || test.apply_settings(plan.clone()));
    assert!(changed);
    assert!(logs
        .iter()
        .any(|log| log.event == "agent.providers.change_applied"
            && log.fields["change"] == json!("applyModelSettings")));
    assert_eq!(test.settings(), plan, "the group is back as it was read");
    assert_eq!(
        read_json(&test.test.config_file())["menu"],
        json!(["alpha-large", "alpha-mini"]),
        "the CLI's menu follows the switches written back"
    );
    assert!(
        !test.apply_settings(plan.clone()),
        "the same group changes nothing"
    );

    // A group the list rules out changes nothing at all.
    let config = fs::read(test.test.config_file()).unwrap();
    for (case, settings, code) in [
        (
            "a model not listed",
            json!({ "hidden": [], "model": "absent" }),
            "agentProviders.unknownModel",
        ),
        (
            "a model with an effort it does not take",
            json!({ "hidden": [], "model": "alpha-mini", "effort": "xhigh" }),
            "agentProviders.unsupportedCombination",
        ),
        (
            "a speed the agent does not offer",
            json!({ "hidden": [], "effort": "low", "speed": "warp" }),
            "agentProviders.unknownSpeed",
        ),
        (
            "a repeated hidden model",
            json!({ "hidden": ["alpha-mini", "alpha-mini"] }),
            "agentProviders.invalidChange",
        ),
    ] {
        assert_eq!(test.settings_refused(settings), code, "{case}");
        assert_eq!(fs::read(test.test.config_file()).unwrap(), config, "{case}");
        assert_eq!(test.settings(), plan, "{case}");
    }
    assert_eq!(
        test.settings_refused(json!({ "model": "alpha-large" })),
        "agents.invalidPayload",
        "the group always names its hidden models"
    );

    // Hidden records of models no longer listed are written back as given.
    assert!(test.apply_settings(json!({ "hidden": ["retired-model"] })));
    assert_eq!(test.settings()["hidden"], json!(["retired-model"]));
    assert!(test.shown().iter().all(|(_, shown)| *shown));
}

#[test]
fn listed_models_follow_the_saved_provider_in_use() {
    let test = ProvidersTest::new(
        "models saved provider",
        PROVIDER_GRANTS,
        &["addProvider", "setModel"],
    );
    let mut manifest = providers_manifest(&["addProvider", "setModel"]);
    manifest["agents"][0]["configuration"]["providers"]["listKeptBy"] = json!("lithe");
    test.harness.run(
        "agents.configure",
        json!({ "plugins": [{ "manifest": manifest, "grantedPermissions": PROVIDER_GRANTS }] }),
    );
    test.harness.link.set_answer(|function, params| match function {
        "providers.read" => Ok(json!({
            "format": "litheAgentProviders",
            "version": 0,
            "provider": { "id": "custom" },
            "providers": [
                { "id": "official", "name": "Official", "builtIn": true },
                { "id": "custom", "name": "Custom endpoint", "baseUrl": "https://work.example.test/v1" }
            ],
            "models": [
                { "id": "official-model", "provider": "official" },
                { "id": "work-model", "provider": "custom" }
            ],
            "targets": { "model": "main" }
        })),
        other => sample_backend(other, params),
    });
    assert!(test.apply(json!({ "op": "addProvider", "provider": {
        "id": "work", "name": "Work", "baseUrl": "https://work.example.test/v1"
    } })));
    let agent = test.read();
    assert_eq!(agent["provider"]["id"], "work");
    assert_eq!(agent["models"][0]["provider"], "official");
    assert_eq!(
        agent["models"][1]["provider"], "work",
        "a model of the provider in use names the saved provider"
    );
}

#[test]
fn the_shared_fixture_reads_refuses_and_replaces_as_written() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../../shared/plugins/contract/v1/fixtures/agents/model-catalog.json"
    ))
    .unwrap();
    let operations: Vec<&str> = fixture["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| op.as_str().unwrap())
        .collect();
    let test = ProvidersTest::new("models fixture", PROVIDER_GRANTS, &operations);
    *test.answer.lock().unwrap() = Some(fixture["answer"].clone());
    fs::create_dir_all(&test.library).unwrap();
    fs::write(
        test.library.join("models.json"),
        serde_json::to_vec(
            &json!({ "version": 0, "agents": { AGENT_KEY: { "hidden": fixture["hidden"] } } }),
        )
        .unwrap(),
    )
    .unwrap();
    let agent = test.read();
    for (field, expected) in fixture["view"].as_object().unwrap() {
        assert_eq!(&agent[field.as_str()], expected, "{field}");
    }
    for refusal in fixture["refusals"].as_array().unwrap() {
        assert_eq!(
            test.refused(refusal["change"].clone()),
            refusal["code"].as_str().unwrap(),
            "{}",
            refusal["change"]
        );
    }
    assert!(test.harness.link.calls_of("providers.edit").is_empty());

    // The replacements need a plugin that writes the change: it reads the
    // model, effort and speed the file holds over the fixture's answer.
    let answer = fixture["answer"].clone();
    test.harness
        .link
        .set_answer(move |function, params| match function {
            "providers.read" => {
                let config = read_json(Path::new(params["files"][0]["path"].as_str().unwrap()));
                let mut snapshot = answer.clone();
                for key in ["model", "effort", "speed"] {
                    if let Some(id) = config[key].as_str() {
                        snapshot[key] =
                            json!({ "id": id, "source": { "layer": "user", "file": "main" } });
                    }
                }
                Ok(snapshot)
            }
            "providers.edit" => models_edit(params),
            other => sample_backend(other, params),
        });
    for replacement in fixture["replacements"].as_array().unwrap() {
        test.write_config(json!({}));
        assert_eq!(
            test.apply_answer(replacement["change"].clone()),
            replacement["result"],
            "{}",
            replacement["change"]
        );
        let edits = test.harness.link.calls_of("providers.edit");
        assert_eq!(
            edits.last().unwrap()["change"],
            replacement["edit"],
            "{}",
            replacement["change"]
        );
    }
}
