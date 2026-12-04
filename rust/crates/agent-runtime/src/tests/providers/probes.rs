//! Reaching a provider for the user (`agentProviders.fetchModels` and
//! `agentProviders.testConnection`): the plugin's `probe` function makes
//! the request; Core decides when it happens and what it may reach, and
//! checks what comes back.

use super::*;

/// Synthetic secrets; no real service accepts them.
const KEY: &str = "test-key-not-real";
const HEADER_VALUE: &str = "test-header-not-real";

fn assert_secrets_hidden(text: &str, place: &str) {
    assert!(!text.contains(KEY), "the key shows in {place}");
    assert!(
        !text.contains(HEADER_VALUE),
        "a header value shows in {place}"
    );
}

/// [`providers_manifest`] with every operation and a probe function that
/// answers `probes`.
fn probes_manifest(probes: &[&str]) -> Value {
    let mut manifest = providers_manifest(ALL_OPERATIONS);
    let providers = &mut manifest["agents"][0]["configuration"]["providers"];
    providers["probe"] = json!("providers.probe");
    providers["probes"] = json!(probes);
    manifest
}

fn probe_answer(result: Value) -> Value {
    json!({ "format": "litheAgentProvidersProbe", "version": 0, "result": result })
}

fn listed() -> Value {
    let mut answer = probe_answer(json!({ "category": "ok", "status": 200, "durationMs": 120 }));
    answer["models"] = json!([
        { "id": "alpha-large", "name": "Alpha Large", "contextWindow": 200000 },
        { "id": "alpha-small" }
    ]);
    answer
}

struct ProbeTest {
    test: ProvidersTest,
    /// What `providers.probe` answers; none fails the call.
    answer: Arc<Mutex<Option<Value>>>,
}

impl ProbeTest {
    fn new(name: &str, probes: &[&str]) -> Self {
        let test = Self::with_manifest(name, probes_manifest(probes));
        test.test.write_config(sample_config());
        test
    }

    fn with_manifest(name: &str, manifest: Value) -> Self {
        let test = ProvidersTest::with_manifest(name, PROVIDER_GRANTS, manifest);
        let answer = Arc::new(Mutex::new(Some(listed())));
        let (probe, read, edit) = (answer.clone(), test.answer.clone(), test.edit.clone());
        test.harness
            .link
            .set_answer(move |function, params| match function {
                "providers.read" => match read.lock().unwrap().clone() {
                    Some(answer) => Ok(answer),
                    None => providers_read(params),
                },
                "providers.edit" => providers_edit(params, *edit.lock().unwrap()),
                "providers.probe" | "example.providers.probe" => probe
                    .lock()
                    .unwrap()
                    .clone()
                    .ok_or_else(|| failure("backend.timeout")),
                other => sample_backend(other, params),
            });
        Self { test, answer }
    }

    fn answer(&self, answer: Option<Value>) {
        *self.answer.lock().unwrap() = answer;
    }

    fn run(&self, command: &str, mut request: Value) -> Value {
        request["agent"] = json!(AGENT_KEY);
        self.test.harness.run(command, request)
    }

    /// The whole error of a refused probe, as Core would format it.
    fn refusal(&self, command: &str, mut request: Value) -> String {
        request["agent"] = json!(AGENT_KEY);
        match self.test.harness.runtime.execute(command, request) {
            Ok(answer) => panic!("{command} was not refused: {answer}"),
            Err(error) => format!("{error:?}"),
        }
    }

    /// The calls of the probe function, by either name a test declares.
    fn calls(&self) -> Vec<Value> {
        let link = &self.test.harness.link;
        let mut calls = link.calls_of("providers.probe");
        calls.extend(link.calls_of("example.providers.probe"));
        calls
    }
}

#[test]
fn fetch_models_asks_the_plugin_about_a_provider_the_agent_has() {
    let probe = ProbeTest::new("probe models", &["fetchModels", "testConnection"]);
    let read = probe.test.read();
    assert_eq!(read["probes"], json!(["fetchModels", "testConnection"]));
    assert_eq!(read["editsHeaders"], false);
    let before = fs::read(probe.test.config_file()).unwrap();

    let (answer, logs) = capture::run(false, || {
        probe.run(
            "agentProviders.fetchModels",
            json!({ "provider": { "id": "alpha" } }),
        )
    });
    assert_eq!(
        answer,
        json!({
            "agent": AGENT_KEY,
            "result": { "category": "ok", "status": 200, "durationMs": 120 },
            "models": [
                { "id": "alpha-large", "name": "Alpha Large", "contextWindow": 200000 },
                { "id": "alpha-small" }
            ]
        })
    );
    let calls = probe.calls();
    assert_eq!(calls.len(), 1);
    let params = &calls[0];
    assert_eq!(params["agentID"], AGENT);
    assert_eq!(params["probe"], "fetchModels");
    assert_eq!(
        params["provider"],
        json!({
            "id": "alpha", "baseUrl": "https://alpha.example.test/v1",
            "protocol": "responses", "keyVariable": "ALPHA_API_KEY"
        }),
        "Core fills in what the agent has for the provider"
    );
    assert_eq!(params["existing"], true);
    assert_eq!(params["timeoutMilliseconds"], 20000);
    assert_eq!(params["maximumResponseBytes"], 8 * 1024 * 1024);
    assert_eq!(
        params["files"][0]["path"],
        path_text(&probe.test.config_file())
    );
    assert!(params.get("key").is_none() && params.get("headers").is_none());

    let finished = logs
        .iter()
        .find(|log| log.event == "agent.providers.probe_finished")
        .expect("the probe is logged");
    assert_eq!(finished.fields["probe"], json!("fetchModels"));
    assert_eq!(finished.fields["category"], json!("ok"));
    assert_eq!(finished.fields["status"], json!(200));
    assert_eq!(finished.fields["models"], json!(2));
    assert_eq!(finished.fields["draft"], json!(false));
    let fields = format!("{:?}", finished.fields);
    assert!(
        !fields.contains("alpha.example.test") && !fields.contains("alpha-large"),
        "the log has no endpoint and no model"
    );

    assert_eq!(
        fs::read(probe.test.config_file()).unwrap(),
        before,
        "a probe changes nothing"
    );
    assert!(probe
        .test
        .harness
        .link
        .calls_of("providers.edit")
        .is_empty());
    assert_eq!(
        probe.test.read()["models"],
        read["models"],
        "fetched models are not kept"
    );

    // A provider whose endpoint the environment holds.
    probe.run(
        "agentProviders.fetchModels",
        json!({ "provider": { "id": "beta" } }),
    );
    assert_eq!(
        probe.calls()[1]["provider"],
        json!({ "id": "beta", "baseUrl": "https://beta.example.test", "keyVariable": "BETA_TOKEN" })
    );
}

#[test]
fn test_connection_hands_what_the_user_typed_to_the_plugin_only() {
    let probe = ProbeTest::new("probe connection", &["testConnection"]);
    probe.answer(Some(probe_answer(json!({
        "category": "unauthorized", "status": 401, "code": "invalid_api_key",
        "durationMs": 80, "model": "draft-model"
    }))));
    let request = json!({
        "provider": { "baseUrl": "https://draft.example.test/v1", "protocol": "chat", "model": "draft-model" },
        "key": KEY,
        "headers": [{ "name": "X-Team", "value": HEADER_VALUE }]
    });
    let (answer, logs) = capture::run(false, || {
        let answer = probe.run("agentProviders.testConnection", request.clone());
        assert_secrets_hidden(&probe.test.read().to_string(), "the read answer");
        answer
    });
    assert_eq!(
        answer,
        json!({ "agent": AGENT_KEY, "result": {
            "category": "unauthorized", "status": 401, "code": "invalid_api_key",
            "durationMs": 80, "model": "draft-model"
        } })
    );
    assert_secrets_hidden(&answer.to_string(), "the probe answer");
    let params = &probe.calls()[0];
    assert_eq!(params["probe"], "testConnection");
    assert_eq!(params["key"], KEY, "the plugin gets the key");
    assert_eq!(
        params["headers"],
        json!([{ "name": "X-Team", "value": HEADER_VALUE }])
    );
    assert_eq!(params["existing"], false);
    assert_eq!(params["maximumResponseBytes"], 64 * 1024);
    assert_eq!(
        params["provider"],
        json!({ "baseUrl": "https://draft.example.test/v1", "protocol": "chat", "model": "draft-model" })
    );
    for log in &logs {
        assert_secrets_hidden(&format!("{:?}", log.fields), &log.event);
    }
    let finished = logs
        .iter()
        .find(|log| log.event == "agent.providers.probe_finished")
        .expect("the probe is logged");
    assert_eq!(finished.fields["category"], json!("unauthorized"));
    assert_eq!(finished.fields["status"], json!(401));
    assert_eq!(finished.fields["draft"], json!(true));
    assert!(!finished.fields.contains_key("models"));
    assert_eq!(
        read_json(&probe.test.config_file()),
        sample_config(),
        "a draft is not saved"
    );

    // The user's fields win over the provider's; the rest are the agent's.
    probe.answer(Some(probe_answer(
        json!({ "category": "ok", "status": 200, "durationMs": 40 }),
    )));
    let ok = probe.run(
        "agentProviders.testConnection",
        json!({ "provider": { "id": "alpha", "model": "alpha-small" } }),
    );
    assert_eq!(ok["result"]["category"], "ok");
    assert_eq!(
        probe.calls()[1]["provider"],
        json!({
            "id": "alpha", "baseUrl": "https://alpha.example.test/v1", "protocol": "responses",
            "keyVariable": "ALPHA_API_KEY", "model": "alpha-small"
        })
    );
    assert_eq!(probe.calls()[1]["existing"], true);

    assert!(probe
        .refusal(
            "agentProviders.fetchModels",
            json!({ "provider": { "id": "alpha" } })
        )
        .contains("agentProviders.unsupportedProbe"));
    assert_eq!(probe.calls().len(), 2, "an undeclared probe is never sent");
}

#[test]
fn probes_are_refused_before_the_plugin_is_called() {
    let probe = ProbeTest::new("probe checks", &["fetchModels", "testConnection"]);
    let header = |name: &str| json!({ "name": name, "value": HEADER_VALUE });
    for (case, request, code) in [
        (
            "an ID the agent does not have",
            json!({ "provider": { "id": "missing" } }),
            "agentProviders.unknownProvider",
        ),
        (
            "no provider at all",
            json!({ "provider": {} }),
            "agentProviders.noEndpoint",
        ),
        (
            "a provider without an endpoint",
            json!({ "provider": { "id": "local" } }),
            "agentProviders.noEndpoint",
        ),
        (
            "an endpoint with a user and password",
            json!({ "provider": { "baseUrl": format!("https://user:{KEY}@draft.example.test") } }),
            "agentProviders.invalidEndpoint",
        ),
        (
            "an endpoint with a query",
            json!({ "provider": { "baseUrl": format!("https://draft.example.test/v1?key={KEY}") } }),
            "agentProviders.invalidEndpoint",
        ),
        (
            "an endpoint of another scheme",
            json!({ "provider": { "baseUrl": "file:///etc/draft" } }),
            "agentProviders.invalidEndpoint",
        ),
        (
            "an ID with a space",
            json!({ "provider": { "id": "a draft", "baseUrl": "https://draft.example.test" } }),
            "agentProviders.invalidProbe",
        ),
        (
            "a protocol of two words",
            json!({ "provider": { "id": "alpha", "protocol": "two words" } }),
            "agentProviders.invalidProbe",
        ),
        (
            "a key as a variable",
            json!({ "provider": { "id": "alpha", "keyVariable": KEY } }),
            "agentProviders.invalidProbe",
        ),
        (
            "an empty model",
            json!({ "provider": { "id": "alpha", "model": "" } }),
            "agentProviders.invalidProbe",
        ),
        (
            "an empty key",
            json!({ "provider": { "id": "alpha" }, "key": "" }),
            "agentProviders.invalidKey",
        ),
        (
            "a key with a line break",
            json!({ "provider": { "id": "alpha" }, "key": format!("{KEY}\n") }),
            "agentProviders.invalidKey",
        ),
        (
            "a header the HTTP client sets",
            json!({ "provider": { "id": "alpha" }, "headers": [header("Host")] }),
            "agentProviders.invalidHeaders",
        ),
        (
            "a header value with a line break",
            json!({ "provider": { "id": "alpha" }, "headers": [
                { "name": "X-Team", "value": format!("{HEADER_VALUE}\r\nX-Other: 1") }
            ] }),
            "agentProviders.invalidHeaders",
        ),
        (
            "a kept header the provider does not have",
            json!({ "provider": { "id": "alpha" }, "headers": [{ "name": "X-Team" }] }),
            "agentProviders.unknownHeader",
        ),
        (
            "a field the payload does not have",
            json!({ "provider": { "id": "alpha" }, "key": KEY, "apiKey": KEY }),
            "agents.invalidPayload",
        ),
        (
            "a field a provider does not have",
            json!({ "provider": { "id": "alpha", "apiKey": KEY }, "headers": [header("X-Team")] }),
            "agents.invalidPayload",
        ),
        (
            "a header field it does not have",
            json!({ "provider": { "id": "alpha" }, "headers": [
                { "name": "X-Team", "value": HEADER_VALUE, "secret": HEADER_VALUE }
            ] }),
            "agents.invalidPayload",
        ),
    ] {
        let ((), logs) = capture::run(false, || {
            let text = probe.refusal("agentProviders.testConnection", request.clone());
            assert!(text.contains(code), "{case}: {text}");
            assert_secrets_hidden(&text, case);
        });
        for log in &logs {
            assert_secrets_hidden(&format!("{:?}", log.fields), case);
        }
    }
    assert!(
        probe.calls().is_empty(),
        "a refused probe never reaches the plugin"
    );
    assert_eq!(
        probe.test.harness.refused(
            "agentProviders.fetchModels",
            json!({ "agent": "other/agent", "provider": { "id": "alpha" } })
        ),
        "agentLibrary.unknownAgent"
    );

    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let background = probe.refusal(
        "agentProviders.fetchModels",
        json!({ "provider": { "id": "alpha" } }),
    );
    trace::replace(previous);
    assert!(background.contains("agentLibrary.userActionRequired"));
    assert!(probe.calls().is_empty(), "nothing probes in the background");

    let undeclared =
        ProbeTest::with_manifest("probe undeclared", providers_manifest(ALL_OPERATIONS));
    undeclared.test.write_config(sample_config());
    assert_eq!(undeclared.test.read()["probes"], json!([]));
    for command in [
        "agentProviders.fetchModels",
        "agentProviders.testConnection",
    ] {
        assert!(undeclared
            .refusal(command, json!({ "provider": { "id": "alpha" } }))
            .contains("agentProviders.unsupportedProbe"));
    }

    let library = LibraryHarness::without_providers();
    assert_eq!(
        library.refused(
            "agentProviders.fetchModels",
            json!({ "agent": AGENT_KEY, "provider": { "id": "alpha" } })
        ),
        "agentProviders.notDeclared"
    );
}

#[test]
fn probe_answers_are_checked_and_failures_logged() {
    let probe = ProbeTest::new("probe answers", &["fetchModels", "testConnection"]);
    let fetch = "agentProviders.fetchModels";
    let test = "agentProviders.testConnection";
    let with_models = |result: Value, models: Value| {
        let mut answer = probe_answer(result);
        answer["models"] = models;
        answer
    };
    let ok = json!({ "category": "ok", "status": 200, "durationMs": 5 });
    for (case, command, answer) in [
        (
            "another format",
            fetch,
            json!({ "format": "litheAgentProviders", "version": 0, "result": ok, "models": [] }),
        ),
        (
            "another version",
            fetch,
            json!({ "format": "litheAgentProvidersProbe", "version": 1, "result": ok, "models": [] }),
        ),
        (
            "a category of its own",
            test,
            probe_answer(json!({ "category": "refused", "durationMs": 5 })),
        ),
        (
            "an HTTP category without a status",
            test,
            probe_answer(json!({ "category": "notFound", "durationMs": 5 })),
        ),
        (
            "a status that disagrees",
            test,
            probe_answer(json!({ "category": "unauthorized", "status": 404, "durationMs": 5 })),
        ),
        (
            "a failure before any answer with a status",
            test,
            probe_answer(json!({ "category": "timeout", "status": 504, "durationMs": 5 })),
        ),
        (
            "a server code without an error status",
            test,
            probe_answer(
                json!({ "category": "ok", "status": 200, "code": "fine", "durationMs": 5 }),
            ),
        ),
        (
            "a server code that is a message",
            test,
            probe_answer(json!({
                "category": "unauthorized", "status": 401, "durationMs": 5,
                "code": format!("Incorrect API key provided: {KEY}")
            })),
        ),
        (
            "a server message",
            test,
            probe_answer(json!({
                "category": "unauthorized", "status": 401, "durationMs": 5,
                "message": format!("Incorrect API key provided: {KEY}")
            })),
        ),
        (
            "an error text beside the result",
            test,
            json!({
                "format": "litheAgentProvidersProbe", "version": 0, "result": ok,
                "error": format!("echo {HEADER_VALUE}")
            }),
        ),
        (
            "longer than Core waits",
            test,
            probe_answer(json!({ "category": "timeout", "durationMs": 30001 })),
        ),
        (
            "a model on a listing",
            fetch,
            with_models(
                json!({ "category": "ok", "status": 200, "durationMs": 5, "model": "alpha-large" }),
                json!([]),
            ),
        ),
        ("a listing without models", fetch, probe_answer(ok.clone())),
        (
            "models of a failed listing",
            fetch,
            with_models(
                json!({ "category": "unauthorized", "status": 401, "durationMs": 5 }),
                json!([]),
            ),
        ),
        (
            "models of a connection test",
            test,
            with_models(ok.clone(), json!([])),
        ),
        (
            "a model listed twice",
            fetch,
            with_models(
                ok.clone(),
                json!([{ "id": "alpha-large" }, { "id": "alpha-large" }]),
            ),
        ),
        (
            "a model without context",
            fetch,
            with_models(
                ok.clone(),
                json!([{ "id": "alpha-large", "contextWindow": 0 }]),
            ),
        ),
        (
            "too many models",
            fetch,
            with_models(
                ok.clone(),
                json!((0..2049)
                    .map(|i| json!({ "id": format!("m{i}") }))
                    .collect::<Vec<_>>()),
            ),
        ),
    ] {
        probe.answer(Some(answer));
        let (text, logs) = capture::run(false, || {
            probe.refusal(command, json!({ "provider": { "id": "alpha" } }))
        });
        assert!(
            text.contains("agentProviders.invalidProbeAnswer"),
            "{case}: {text}"
        );
        assert_secrets_hidden(&text, case);
        let failed = logs
            .iter()
            .find(|log| log.event == "agent.providers.probe_failed")
            .unwrap_or_else(|| panic!("{case} is logged"));
        assert_eq!(
            failed.fields["reason"],
            json!("agentProviders.invalidProbeAnswer")
        );
        assert_secrets_hidden(&format!("{:?}", failed.fields), case);
    }

    for (command, result) in [
        (
            fetch,
            json!({ "category": "unauthorized", "status": 403, "code": "invalid_api_key", "durationMs": 12 }),
        ),
        (
            fetch,
            json!({ "category": "responseTooLarge", "status": 200, "durationMs": 900 }),
        ),
        (
            test,
            json!({ "category": "responseTooLarge", "durationMs": 900 }),
        ),
        (test, json!({ "category": "noKey", "durationMs": 0 })),
        (fetch, json!({ "category": "unsupported", "durationMs": 0 })),
        (
            test,
            json!({ "category": "redirected", "status": 307, "durationMs": 30 }),
        ),
        (
            test,
            json!({ "category": "requestRejected", "status": 400, "code": "model_not_found", "durationMs": 30 }),
        ),
        (test, json!({ "category": "tlsFailed", "durationMs": 30 })),
    ] {
        probe.answer(Some(probe_answer(result.clone())));
        let answer = probe.run(command, json!({ "provider": { "id": "alpha" } }));
        assert_eq!(answer["result"], result);
        assert!(answer.get("models").is_none());
    }

    probe.answer(None);
    let (text, logs) = capture::run(false, || {
        probe.refusal(test, json!({ "provider": { "id": "alpha" }, "key": KEY }))
    });
    assert!(text.contains("agentProviders.probeFailed"), "{text}");
    assert_secrets_hidden(&text, "a failed call");
    let failed = logs
        .iter()
        .find(|log| log.event == "agent.providers.probe_failed")
        .expect("the failure is logged");
    assert_eq!(failed.fields["reason"], json!("agentProviders.probeFailed"));
    assert_eq!(failed.fields["call_code"], json!("backend.timeout"));
    assert_eq!(failed.fields["probe"], json!("testConnection"));
}

#[test]
fn the_shared_fixture_probes_as_written() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../../shared/plugins/contract/v1/fixtures/agents/provider-probes.json"
    ))
    .unwrap();
    let mut manifest = providers_manifest(&[]);
    let declared = &mut manifest["agents"][0]["configuration"]["providers"];
    for (key, value) in fixture["providers"].as_object().unwrap() {
        declared[key.as_str()] = value.clone();
    }
    let probe = ProbeTest::with_manifest("probe fixture", manifest);
    *probe.test.answer.lock().unwrap() = Some(fixture["answer"].clone());
    let agent = probe.test.read();
    for (field, expected) in fixture["view"].as_object().unwrap() {
        assert_eq!(&agent[field.as_str()], expected, "{field}");
    }
    for case in fixture["probes"].as_array().unwrap() {
        let command = case["command"].as_str().unwrap();
        probe.answer(Some(case["answer"].clone()));
        let mut view = case["view"].clone();
        view["agent"] = json!(AGENT_KEY);
        assert_eq!(
            probe.run(command, case["request"].clone()),
            view,
            "{command}"
        );
        let params = probe.calls().pop().unwrap();
        for (field, expected) in case["params"].as_object().unwrap() {
            assert_eq!(&params[field.as_str()], expected, "{command} {field}");
        }
        let mut given: Vec<&str> = params
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut wanted: Vec<&str> = case["params"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        wanted.extend(["agentID", "files"]);
        given.sort_unstable();
        wanted.sort_unstable();
        assert_eq!(
            given, wanted,
            "{command}: the plugin gets these fields only"
        );
    }
    let calls = probe.calls().len();
    for refusal in fixture["refusals"].as_array().unwrap() {
        let text = probe.refusal(
            refusal["command"].as_str().unwrap(),
            refusal["request"].clone(),
        );
        assert!(
            text.contains(refusal["code"].as_str().unwrap()),
            "{}: {text}",
            refusal["request"]
        );
    }
    assert_eq!(
        probe.calls().len(),
        calls,
        "a refusal never reaches the plugin"
    );
    for invalid in fixture["invalidAnswers"].as_array().unwrap() {
        probe.answer(Some(invalid["answer"].clone()));
        let text = probe.refusal(
            invalid["command"].as_str().unwrap(),
            json!({ "provider": { "id": "gateway" } }),
        );
        assert!(
            text.contains("agentProviders.invalidProbeAnswer"),
            "{}: {text}",
            invalid["case"]
        );
        assert!(!text.contains("fixture-key-not-real"));
    }
}
