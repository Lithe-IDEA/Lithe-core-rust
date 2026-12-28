//! An agent's model, providers and profiles: what Core lets a plugin report,
//! the operations it declares, and changes through a staged copy.

use super::*;

const PROVIDER_GRANTS: &[&str] = &[
    "agents.native",
    "agents.run",
    "agents.sessions.read",
    "agents.configuration",
    "backend.launch",
];

const ALL_OPERATIONS: &[&str] = &[
    "addProvider",
    "updateProvider",
    "removeProvider",
    "setProviderEnabled",
    "setModel",
    "setProvider",
    "setProfile",
];

/// The synthetic plugin with providers declared for its agent, editing only
/// `operations`.
fn providers_manifest(operations: &[&str]) -> Value {
    let mut manifest = manifest();
    manifest["permissions"] = json!(PROVIDER_GRANTS);
    manifest["agents"][0]["configuration"] = json!({
        "files": [{ "id": "main", "roots": ["${userHome}/.sample/config.json"] }],
        "providers": {
            "read": "providers.read",
            "edit": "providers.edit",
            "operations": operations
        }
    });
    manifest
}

fn read_json(path: &Path) -> Value {
    match fs::read(path) {
        Ok(bytes) if !bytes.is_empty() => serde_json::from_slice(&bytes).expect("JSON"),
        _ => json!({}),
    }
}

/// The synthetic plugin's `providers.read`. Its file keeps providers by ID,
/// profiles by name and an `env` table; an endpoint in `env` is reported as
/// a provider's typed endpoint and every other variable by name only.
fn providers_read(params: &Value) -> Result<Value, AgentCallFailure> {
    let file = params["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["id"] == "main"))
        .ok_or_else(|| failure("plugin.params.invalid"))?;
    let config_path = Path::new(file["path"].as_str().unwrap());
    let config = read_json(config_path);
    let user = json!({ "layer": "user", "file": "main" });
    let mut providers = vec![json!({
        "id": "local", "name": "Local", "protocol": "chat", "builtIn": true
    })];
    if let Some(table) = config["providers"].as_object() {
        for (id, provider) in table {
            let mut row = provider.clone();
            // A key is reported only as whether there is one.
            let key_set = row.as_object_mut().unwrap().remove("key").is_some();
            row["id"] = json!(id);
            row["keySet"] = json!(key_set);
            row["source"] = user.clone();
            providers.push(row);
        }
    }
    let env = config["env"].as_object().cloned().unwrap_or_default();
    if let Some(url) = env.get("BETA_BASE_URL") {
        providers.push(json!({
            "id": "beta", "name": "Beta", "baseUrl": url, "keyVariable": "BETA_TOKEN",
            "source": { "layer": "environment", "variable": "BETA_BASE_URL" }
        }));
    }
    let environment_names: Vec<&String> =
        env.keys().filter(|name| *name != "BETA_BASE_URL").collect();
    let model = match (env.get("ALPHA_MODEL"), config["model"].as_str()) {
        (Some(model), _) => json!({
            "id": model, "source": { "layer": "environment", "variable": "ALPHA_MODEL" }
        }),
        (None, Some(model)) => json!({ "id": model, "source": user }),
        (None, None) => json!({ "id": "alpha-default", "source": { "layer": "default" } }),
    };
    let profiles: Vec<Value> = config["profiles"]
        .as_object()
        .map(|table| {
            table
                .iter()
                .map(|(name, profile)| {
                    let mut row = profile.clone();
                    row["name"] = json!(name);
                    row["source"] =
                        json!({ "layer": "user", "path": config_path.with_file_name("profiles.json") });
                    row
                })
                .collect()
        })
        .unwrap_or_default();
    let mut answer = json!({
        "format": "litheAgentProviders",
        "version": 0,
        "cliVersion": "1.2.3",
        "model": model,
        "providers": providers,
        "profiles": profiles,
        "account": { "label": "Signed in with a subscription" },
        "environmentNames": environment_names,
        "targets": { "providers": "main", "model": "main", "provider": "main", "profile": "main" }
    });
    if let Some(provider) = config["provider"].as_str() {
        answer["provider"] = json!({ "id": provider, "source": user });
    }
    if let Some(profile) = config["profile"].as_str() {
        answer["profile"] = json!({ "name": profile, "source": user });
    }
    Ok(answer)
}

/// How the synthetic plugin's `providers.edit` behaves.
#[derive(Clone, Copy)]
enum Edit {
    Apply,
    /// Reports a change but writes something else.
    Wrong,
    /// Leaves the copy as it is and reports no change.
    Ignore,
    /// Makes the change in the copy but reports no change.
    Unreported,
}

fn providers_edit(params: &Value, edit: Edit) -> Result<Value, AgentCallFailure> {
    let staging = PathBuf::from(params["file"]["staging"].as_str().unwrap());
    let mut config = read_json(&staging);
    let before = config.clone();
    let change = &params["change"];
    match change["op"].as_str().unwrap() {
        "addProvider" | "updateProvider" => {
            let mut provider = change["provider"].clone();
            let id = provider["id"].as_str().unwrap().to_string();
            provider.as_object_mut().unwrap().remove("id");
            let kept = config["providers"][id.as_str()]["key"].clone();
            if change.get("key").is_some() {
                provider["key"] = change["key"].clone();
            } else if change["clearKey"] != true && !kept.is_null() {
                provider["key"] = kept;
            }
            // An update keeps the models listed under the provider.
            let models = config["providers"][id.as_str()]["models"].clone();
            if !models.is_null() {
                provider["models"] = models;
            }
            config["providers"][id.as_str()] = provider;
        }
        "removeProvider" => {
            config["providers"]
                .as_object_mut()
                .unwrap()
                .remove(change["id"].as_str().unwrap());
        }
        "setProviderEnabled" => {
            config["providers"][change["id"].as_str().unwrap()]["enabled"] =
                change["enabled"].clone();
        }
        "setProviderModels" => {
            let ids: Vec<Value> = change["models"]
                .as_array()
                .unwrap()
                .iter()
                .map(|model| model["id"].clone())
                .collect();
            config["providers"][change["id"].as_str().unwrap()]["models"] = json!(ids);
        }
        "setModel" => config["model"] = change["model"].clone(),
        "setProvider" => config["provider"] = change["id"].clone(),
        "setProfile" => config["profile"] = change["name"].clone(),
        _ => return Err(failure("plugin.params.invalid")),
    }
    match edit {
        Edit::Wrong => config = json!({ "noise": true }),
        Edit::Ignore => config = before.clone(),
        Edit::Apply | Edit::Unreported => {}
    }
    let changed = config != before;
    if changed {
        fs::write(&staging, serde_json::to_vec(&config).unwrap()).unwrap();
    }
    let reported = changed && !matches!(edit, Edit::Unreported);
    Ok(json!({ "format": "litheAgentProvidersEdit", "version": 0, "changed": reported }))
}

struct ProvidersTest {
    harness: Harness,
    edit: Arc<Mutex<Edit>>,
    /// An answer `providers.read` gives in place of reading the file.
    answer: Arc<Mutex<Option<Value>>>,
    home: PathBuf,
    library: PathBuf,
}

impl ProvidersTest {
    fn new(name: &str, grants: &[&str], operations: &[&str]) -> Self {
        Self::with_manifest(name, grants, providers_manifest(operations))
    }

    /// A test whose plugin has `manifest`, such as [`providers_manifest`]
    /// with more declared.
    fn with_manifest(name: &str, grants: &[&str], manifest: Value) -> Self {
        let harness = Harness::new(name, ALL_GRANTS);
        harness.run(
            "agents.configure",
            json!({ "plugins": [{ "manifest": manifest, "grantedPermissions": grants }] }),
        );
        let home = harness.dir.path().join("home");
        let library = harness.dir.path().join("library");
        harness.run(
            "agentLibrary.configure",
            json!({ "directory": path_text(&library), "userHome": path_text(&home) }),
        );
        let edit = Arc::new(Mutex::new(Edit::Apply));
        let answer: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let (current_edit, current_answer) = (edit.clone(), answer.clone());
        harness
            .link
            .set_answer(move |function, params| match function {
                "providers.read" => match current_answer.lock().unwrap().clone() {
                    Some(answer) => Ok(answer),
                    None => providers_read(params),
                },
                "providers.edit" => providers_edit(params, *current_edit.lock().unwrap()),
                other => sample_backend(other, params),
            });
        fs::create_dir_all(home.join(".sample")).unwrap();
        Self {
            harness,
            edit,
            answer,
            home,
            library,
        }
    }

    fn config_file(&self) -> PathBuf {
        self.home.join(".sample").join("config.json")
    }

    fn write_config(&self, config: Value) {
        fs::write(self.config_file(), serde_json::to_vec(&config).unwrap()).unwrap();
    }

    fn read(&self) -> Value {
        self.harness
            .run("agentProviders.read", json!({ "agent": AGENT_KEY }))["agents"][0]
            .clone()
    }

    fn apply(&self, change: Value) -> bool {
        self.apply_answer(change)["changed"].as_bool().unwrap()
    }

    /// The whole answer of `agentProviders.apply`.
    fn apply_answer(&self, change: Value) -> Value {
        self.harness.run(
            "agentProviders.apply",
            json!({ "agent": AGENT_KEY, "change": change }),
        )
    }

    fn refused(&self, change: Value) -> String {
        self.harness.refused(
            "agentProviders.apply",
            json!({ "agent": AGENT_KEY, "change": change }),
        )
    }

    /// The `readError` of an answer `providers.read` gives.
    fn read_error(&self, answer: Value) -> Value {
        *self.answer.lock().unwrap() = Some(answer);
        let error = self.read()["readError"].clone();
        *self.answer.lock().unwrap() = None;
        error
    }

    fn staged_files(&self) -> usize {
        fs::read_dir(self.library.join("staging")).map_or(0, |entries| entries.count())
    }
}

fn sample_config() -> Value {
    json!({
        "model": "alpha-large",
        "provider": "alpha",
        "providers": {
            "alpha": {
                "name": "Alpha", "baseUrl": "https://alpha.example.test/v1",
                "protocol": "responses", "keyVariable": "ALPHA_API_KEY", "enabled": true
            }
        },
        "profiles": { "work": { "model": "beta-small", "provider": "beta" } },
        "env": { "BETA_BASE_URL": "https://beta.example.test", "BETA_TOKEN": "beta-secret-value" }
    })
}

fn snapshot(extra: Value) -> Value {
    let mut answer = json!({
        "format": "litheAgentProviders",
        "version": 0,
        "providers": [{ "id": "alpha", "name": "Alpha" }]
    });
    for (key, value) in extra.as_object().unwrap() {
        answer[key.as_str()] = value.clone();
    }
    answer
}

#[test]
fn providers_are_read_with_their_sources_and_names_only() {
    let test = ProvidersTest::new("providers read", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    let agent = test.read();
    let config_path = path_text(&test.config_file());
    assert_eq!(agent["agent"], AGENT_KEY);
    assert_eq!(agent["mayConfigure"], true);
    assert_eq!(agent["operations"], json!(ALL_OPERATIONS));
    assert_eq!(agent["cliVersion"], "1.2.3");
    assert_eq!(agent["model"]["id"], "alpha-large");
    assert_eq!(
        agent["model"]["source"],
        json!({ "layer": "user", "file": "main", "path": config_path }),
        "Core adds the path it resolved for a declared file"
    );
    assert_eq!(
        agent["provider"]["name"], "Alpha",
        "the current provider's name comes from the list"
    );
    let providers = agent["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 3);
    assert_eq!(providers[0]["builtIn"], true);
    assert_eq!(providers[1]["keyVariable"], "ALPHA_API_KEY");
    assert_eq!(
        providers[2]["baseUrl"], "https://beta.example.test",
        "an endpoint kept in the environment table is a typed endpoint"
    );
    assert_eq!(providers[2]["source"]["variable"], "BETA_BASE_URL");
    assert_eq!(
        agent["profiles"][0]["source"]["path"],
        path_text(&test.config_file().with_file_name("profiles.json")),
        "a path the plugin found is shown as written"
    );
    assert_eq!(agent["environmentNames"], json!(["BETA_TOKEN"]));
    assert_eq!(agent["account"]["label"], "Signed in with a subscription");
    assert_eq!(agent["files"][0]["path"], config_path);
    assert!(
        !agent.to_string().contains("beta-secret-value"),
        "a variable's value never reaches the host"
    );

    let listed = test.harness.run("agentProviders.read", json!({}));
    assert_eq!(listed["agents"].as_array().unwrap().len(), 1);

    let not_granted = ProvidersTest::new("providers not granted", ALL_GRANTS, ALL_OPERATIONS);
    let entry = not_granted.harness.run("agentProviders.read", json!({}))["agents"][0].clone();
    assert_eq!(entry["mayConfigure"], false);
    assert!(entry.get("providers").is_none());
    assert!(not_granted
        .harness
        .link
        .calls_of("providers.read")
        .is_empty());
}

#[test]
fn answers_that_could_carry_secrets_or_exceed_limits_are_refused() {
    let test = ProvidersTest::new("providers privacy", PROVIDER_GRANTS, ALL_OPERATIONS);
    let invalid = json!("agentProviders.invalidSnapshot");
    let provider = |extra: Value| {
        let mut row = json!({ "id": "alpha", "name": "Alpha" });
        for (key, value) in extra.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        snapshot(json!({ "providers": [row] }))
    };
    for (case, answer) in [
        ("a key value", provider(json!({ "apiKey": "alpha-secret" }))),
        (
            "header values",
            provider(json!({ "headers": { "X-Alpha": "secret" } })),
        ),
        (
            "a header value as a name",
            provider(json!({ "headerNames": ["Bearer alpha-secret"] })),
        ),
        (
            "a key value as a variable",
            provider(json!({ "keyVariable": "sk-alpha-secret" })),
        ),
        (
            "a user and password",
            provider(json!({ "baseUrl": "https://user:pass@alpha.example.test" })),
        ),
        (
            "a query",
            provider(json!({ "baseUrl": "https://alpha.example.test/v1?key=secret" })),
        ),
        (
            "a fragment",
            provider(json!({ "baseUrl": "https://alpha.example.test/v1#token" })),
        ),
        (
            "another scheme",
            provider(json!({ "baseUrl": "file:///etc/alpha" })),
        ),
        ("a long name", provider(json!({ "name": "a".repeat(129) }))),
        (
            "too many providers",
            snapshot(
                json!({ "providers": (0..65).map(|i| json!({ "id": format!("p{i}"), "name": "P" })).collect::<Vec<_>>() }),
            ),
        ),
        (
            "too many names",
            snapshot(
                json!({ "environmentNames": (0..65).map(|i| format!("ALPHA_{i}")).collect::<Vec<_>>() }),
            ),
        ),
        (
            "a repeated ID",
            snapshot(
                json!({ "providers": [{ "id": "alpha", "name": "A" }, { "id": "alpha", "name": "B" }] }),
            ),
        ),
        (
            "an undeclared file",
            snapshot(
                json!({ "model": { "id": "alpha-large", "source": { "layer": "user", "file": "other" } } }),
            ),
        ),
        (
            "a relative path",
            snapshot(
                json!({ "model": { "id": "alpha-large", "source": { "layer": "user", "path": "config.json" } } }),
            ),
        ),
        (
            "an environment layer without its variable",
            snapshot(
                json!({ "model": { "id": "alpha-large", "source": { "layer": "environment" } } }),
            ),
        ),
        (
            "an undeclared target",
            snapshot(json!({ "targets": { "model": "other" } })),
        ),
        (
            "another format",
            snapshot(json!({ "format": "litheAgentConfiguration" })),
        ),
    ] {
        assert_eq!(test.read_error(answer), invalid, "{case}");
    }
    let accepted = test.read_error(provider(json!({
        "baseUrl": "http://[::1]:8080/v1",
        "headerNames": ["X-Alpha-Key"],
        "queryParameterNames": ["api-version"]
    })));
    assert!(accepted.is_null(), "names and a clean endpoint pass");

    use crate::library::is_endpoint_for_test as is_endpoint;
    assert!(is_endpoint("https://alpha.example.test"));
    assert!(is_endpoint("http://127.0.0.1:4000/v1/"));
    assert!(!is_endpoint("https://"));
    assert!(!is_endpoint("https://@alpha.example.test"));
    assert!(!is_endpoint("https://alpha.example.test/a b"));
    assert!(!is_endpoint(&format!(
        "https://alpha.example.test/{}",
        "a".repeat(2048)
    )));
}

#[test]
fn changes_go_through_a_checked_staged_copy() {
    let test = ProvidersTest::new("providers changes", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    let file = test.config_file();

    let (changed, logs) = capture::run(false, || {
        test.apply(json!({ "op": "addProvider", "provider": {
            "id": "gamma", "name": "Gamma", "baseUrl": "https://gamma.example.test/v1",
            "protocol": "chat", "keyVariable": "GAMMA_API_KEY", "enabled": false
        } }))
    });
    assert!(changed);
    let applied = logs
        .iter()
        .find(|log| log.event == "agent.providers.change_applied")
        .expect("the change is logged");
    assert_eq!(applied.fields["change"], json!("addProvider"));
    assert!(applied.fields.contains_key("duration_ms"));
    assert!(!format!("{:?}", applied.fields).contains("gamma.example"));
    assert_eq!(read_json(&file)["providers"]["gamma"]["name"], "Gamma");
    assert_eq!(
        read_json(&file)["env"]["BETA_TOKEN"],
        "beta-secret-value",
        "the plugin keeps what it does not change"
    );
    let edits = test.harness.link.calls_of("providers.edit");
    assert!(PathBuf::from(edits[0]["file"]["staging"].as_str().unwrap())
        .starts_with(test.library.join("staging")));
    assert_eq!(test.staged_files(), 0);

    assert!(test.apply(json!({ "op": "updateProvider", "provider": {
        "id": "gamma", "name": "Gamma Two", "baseUrl": "https://gamma.example.test/v2"
    } })));
    assert!(test.apply(json!({ "op": "setProviderEnabled", "id": "alpha", "enabled": false })));
    assert!(!test.apply(json!({ "op": "setProviderEnabled", "id": "alpha", "enabled": false })));
    assert!(test.apply(json!({ "op": "setModel", "model": "alpha-small" })));
    assert!(test.apply(json!({ "op": "setProvider", "id": "gamma" })));
    assert!(test.apply(json!({ "op": "setProfile", "name": "work" })));
    assert!(test.apply(json!({ "op": "removeProvider", "id": "gamma" })));
    let agent = test.read();
    assert_eq!(agent["model"]["id"], "alpha-small");
    assert_eq!(agent["profile"]["name"], "work");
    assert!(agent["providers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|provider| provider["id"] != "gamma"));

    let expect = |change: Value, code: &str| assert_eq!(test.refused(change), code);
    expect(
        json!({ "op": "addProvider", "provider": { "id": "alpha", "name": "Alpha" } }),
        "agentProviders.providerExists",
    );
    expect(
        json!({ "op": "removeProvider", "id": "local" }),
        "agentProviders.builtInProvider",
    );
    expect(
        json!({ "op": "updateProvider", "provider": { "id": "absent", "name": "A" } }),
        "agentProviders.unknownProvider",
    );
    expect(
        json!({ "op": "setProvider", "id": "absent" }),
        "agentProviders.unknownProvider",
    );
    expect(
        json!({ "op": "setProviderEnabled", "id": "beta", "enabled": true }),
        "agentProviders.noEnabledState",
    );
    expect(
        json!({ "op": "setProfile", "name": "absent" }),
        "agentProviders.unknownProfile",
    );
    expect(
        json!({ "op": "addProvider", "provider": { "id": "delta", "name": "Delta", "baseUrl": "https://delta.example.test/?key=secret" } }),
        "agentProviders.invalidEndpoint",
    );
    expect(
        json!({ "op": "addProvider", "provider": { "id": "delta", "name": "Delta", "apiKey": "secret" } }),
        "agentProviders.invalidChange",
    );
    expect(
        json!({ "op": "addProvider", "provider": { "id": "delta", "name": "Delta", "keyVariable": "delta secret" } }),
        "agentProviders.invalidChange",
    );
    expect(json!({ "op": "setModel" }), "agentProviders.invalidChange");
    expect(json!({ "op": "rename" }), "agentProviders.invalidChange");

    let mut config = read_json(&file);
    config["env"]["ALPHA_MODEL"] = json!("alpha-env");
    test.write_config(config);
    expect(
        json!({ "op": "setModel", "model": "alpha-large" }),
        "agentProviders.overridden",
    );

    let before = fs::read(&file).unwrap();
    *test.edit.lock().unwrap() = Edit::Wrong;
    expect(
        json!({ "op": "setProvider", "id": "alpha" }),
        "agentProviders.editNotApplied",
    );
    assert_eq!(
        fs::read(&file).unwrap(),
        before,
        "a wrong edit never reaches the file"
    );
    assert_eq!(test.staged_files(), 0);

    // A plugin that ignores a change and says nothing changed cannot pass
    // it off as made, nor can one that makes it in its copy and says it
    // did not: the file as it is must hold the change.
    for edit in [Edit::Ignore, Edit::Unreported] {
        *test.edit.lock().unwrap() = edit;
        expect(
            json!({ "op": "setProvider", "id": "alpha" }),
            "agentProviders.editNotApplied",
        );
        assert_eq!(fs::read(&file).unwrap(), before);
    }
    *test.edit.lock().unwrap() = Edit::Ignore;
    assert!(
        !test.apply(json!({ "op": "setProfile", "name": "work" })),
        "what the file already holds needs no edit"
    );
    assert_eq!(test.staged_files(), 0, "every staged copy is removed");
    *test.edit.lock().unwrap() = Edit::Apply;

    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let background = test.refused(json!({ "op": "setProvider", "id": "alpha" }));
    trace::replace(previous);
    assert_eq!(background, "agentLibrary.userActionRequired");
}

#[test]
fn only_declared_operations_and_declaring_agents_are_served() {
    let test = ProvidersTest::new("providers declared", PROVIDER_GRANTS, &["setModel"]);
    test.write_config(sample_config());
    assert_eq!(test.read()["operations"], json!(["setModel"]));
    let (refused, logs) = capture::run(false, || {
        test.refused(json!({ "op": "removeProvider", "id": "alpha" }))
    });
    assert_eq!(refused, "agentProviders.unsupportedOperation");
    let failed = logs
        .iter()
        .find(|log| log.event == "agent.providers.change_failed")
        .expect("the refusal is logged");
    assert_eq!(
        failed.fields["reason"],
        json!("agentProviders.unsupportedOperation")
    );
    assert!(
        test.harness.link.calls_of("providers.edit").is_empty(),
        "an undeclared operation never reaches the plugin"
    );
    assert!(test.apply(json!({ "op": "setModel", "model": "alpha-small" })));

    let library = LibraryHarness::without_providers();
    assert_eq!(
        library.run("agentProviders.read", json!({}))["agents"],
        json!([])
    );
    assert_eq!(
        library.refused("agentProviders.read", json!({ "agent": AGENT_KEY })),
        "agentProviders.notDeclared"
    );
    assert_eq!(
        library.refused(
            "agentProviders.apply",
            json!({ "agent": AGENT_KEY, "change": { "op": "setModel", "model": "alpha-small" } }),
        ),
        "agentProviders.notDeclared"
    );
    assert_eq!(
        library.refused(
            "agentProviders.read",
            json!({ "agent": AGENT_KEY, "extra": 1 })
        ),
        "agents.invalidPayload"
    );

    let unconfigured = Harness::new("providers unconfigured", ALL_GRANTS);
    assert_eq!(
        unconfigured.refused("agentProviders.read", json!({})),
        "agentLibrary.notConfigured"
    );
}

/// A harness whose agent declares configuration files but no providers.
struct LibraryHarness;

impl LibraryHarness {
    fn without_providers() -> Harness {
        let harness = Harness::new("providers undeclared", ALL_GRANTS);
        let mut manifest = manifest();
        manifest["permissions"] = json!(PROVIDER_GRANTS);
        manifest["agents"][0]["configuration"] = json!({
            "instructions": { "roots": ["${userHome}/.sample/INSTRUCTIONS.md"] }
        });
        harness.run(
            "agents.configure",
            json!({ "plugins": [{ "manifest": manifest, "grantedPermissions": PROVIDER_GRANTS }] }),
        );
        let dir = harness.dir.path().to_path_buf();
        harness.run(
            "agentLibrary.configure",
            json!({ "directory": path_text(&dir.join("library")), "userHome": path_text(&dir.join("home")) }),
        );
        harness
    }
}

mod backups;
mod global;
mod headers;
mod keys;
mod models;
mod presets;
mod probes;
mod saved;
