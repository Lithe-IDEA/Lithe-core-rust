//! Request headers a change carries where the plugin declares
//! `editsHeaders`: values reach the plugin's `edit` and nothing else, and a
//! header without a value keeps the one the provider has.

use super::*;

/// A synthetic header value; no real service accepts it.
const VALUE: &str = "test-header-not-real";

fn assert_value_hidden(text: &str, place: &str) {
    assert!(!text.contains(VALUE), "a header value shows in {place}");
}

/// [`providers_manifest`] with every operation and `editsHeaders`.
fn headers_manifest() -> Value {
    let mut manifest = providers_manifest(ALL_OPERATIONS);
    manifest["agents"][0]["configuration"]["providers"]["editsHeaders"] = json!(true);
    manifest
}

/// [`providers_read`] of a file that keeps a provider's headers as a table
/// of values, reported by name with whether each has a value.
fn headers_read(params: &Value) -> Result<Value, AgentCallFailure> {
    let mut answer = providers_read(params)?;
    for provider in answer["providers"].as_array_mut().unwrap() {
        if let Some(table) = provider.as_object_mut().unwrap().remove("headers") {
            let headers: Vec<Value> = table
                .as_object()
                .unwrap()
                .iter()
                .map(|(name, value)| json!({ "name": name, "valueSet": !value.is_null() }))
                .collect();
            provider["headers"] = json!(headers);
        }
    }
    Ok(answer)
}

/// [`providers_edit`] that also writes the headers a change carries: a
/// header with a value takes it, one without keeps the provider's value
/// for that name (case ignored), and a change without headers keeps them
/// all. With `dropping`, it writes the provider without its headers.
fn headers_edit(params: &Value, dropping: bool) -> Result<Value, AgentCallFailure> {
    let staging = PathBuf::from(params["file"]["staging"].as_str().unwrap());
    let before = read_json(&staging);
    let change = &params["change"];
    let edited = providers_edit(params, Edit::Apply)?;
    let Some(id) = change["provider"]["id"].as_str() else {
        return Ok(edited);
    };
    let old = before["providers"][id]["headers"].clone();
    let headers = match change.get("headers") {
        None => old,
        Some(given) => {
            let mut table = serde_json::Map::new();
            for header in given.as_array().unwrap() {
                let name = header["name"].as_str().unwrap();
                let value = header.get("value").cloned().unwrap_or_else(|| {
                    old.as_object()
                        .and_then(|old| {
                            old.iter()
                                .find(|(kept, _)| kept.eq_ignore_ascii_case(name))
                                .map(|(_, value)| value.clone())
                        })
                        .unwrap_or(Value::Null)
                });
                table.insert(name.to_string(), value);
            }
            Value::Object(table)
        }
    };
    let mut config = read_json(&staging);
    let row = config["providers"][id].as_object_mut().unwrap();
    match headers {
        Value::Object(table) if !table.is_empty() && !dropping => {
            row.insert("headers".into(), Value::Object(table));
        }
        _ => {
            row.remove("headers");
        }
    }
    let changed = config != before;
    fs::write(&staging, serde_json::to_vec(&config).unwrap()).unwrap();
    Ok(json!({ "format": "litheAgentProvidersEdit", "version": 0, "changed": changed }))
}

struct HeadersTest {
    test: ProvidersTest,
    /// Whether `providers.edit` loses the headers.
    dropping: Arc<Mutex<bool>>,
}

impl HeadersTest {
    fn new(name: &str) -> Self {
        let test = ProvidersTest::with_manifest(name, PROVIDER_GRANTS, headers_manifest());
        let dropping = Arc::new(Mutex::new(false));
        let (drops, answer) = (dropping.clone(), test.answer.clone());
        test.harness
            .link
            .set_answer(move |function, params| match function {
                "providers.read" => match answer.lock().unwrap().clone() {
                    Some(answer) => Ok(answer),
                    None => headers_read(params),
                },
                "providers.edit" => headers_edit(params, *drops.lock().unwrap()),
                other => sample_backend(other, params),
            });
        Self { test, dropping }
    }

    /// The headers of the provider `id` in the configuration file.
    fn kept(&self, id: &str) -> Value {
        read_json(&self.test.config_file())["providers"][id]["headers"].clone()
    }
}

/// The header names of a provider in the read answer, sorted.
fn header_names(provider: &Value) -> Vec<String> {
    let mut names: Vec<String> = provider["headerNames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

fn gamma() -> Value {
    json!({ "id": "gamma", "name": "Gamma", "baseUrl": "https://gamma.example.test/v1" })
}

#[test]
fn header_values_reach_only_the_plugin_edit() {
    let headers = HeadersTest::new("providers headers");
    let test = &headers.test;
    test.write_config(sample_config());

    let ((), logs) = capture::run(false, || {
        assert_eq!(test.read()["editsHeaders"], true);
        assert!(test.apply(
            json!({ "op": "addProvider", "provider": gamma(), "headers": [
            { "name": "X-Team", "value": VALUE }, { "name": "X-Region", "value": "eu" }
        ] })
        ));
        let edits = test.harness.link.calls_of("providers.edit");
        assert_eq!(
            edits[0]["change"]["headers"],
            json!([{ "name": "X-Team", "value": VALUE }, { "name": "X-Region", "value": "eu" }]),
            "the plugin gets the values"
        );
        let read = test.read();
        assert_value_hidden(&read.to_string(), "the read answer");
        let found = test.provider("gamma");
        assert_eq!(header_names(&found), ["X-Region", "X-Team"]);
        assert!(found["headers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|header| header["valueSet"] == true && header.get("value").is_none()));

        // A header the host read back, `valueSet` and all, keeps its value
        // by name, case ignored; one left out goes.
        assert!(test.apply(
            json!({ "op": "updateProvider", "provider": gamma(), "headers": [
            { "name": "x-team", "valueSet": true }, { "name": "X-Trace", "value": "on" }
        ] })
        ));
        let change = &test.harness.link.calls_of("providers.edit")[1]["change"];
        assert_eq!(
            change["headers"],
            json!([{ "name": "x-team" }, { "name": "X-Trace", "value": "on" }]),
            "Core passes on no valueSet"
        );
        assert_eq!(
            headers.kept("gamma"),
            json!({ "x-team": VALUE, "X-Trace": "on" })
        );

        assert!(test.apply(json!({ "op": "updateProvider", "provider": {
            "id": "gamma", "name": "Gamma Two", "baseUrl": "https://gamma.example.test/v1"
        } })));
        assert_eq!(
            headers.kept("gamma"),
            json!({ "x-team": VALUE, "X-Trace": "on" }),
            "a change without headers keeps them"
        );

        assert!(test.apply(json!({ "op": "updateProvider", "provider": gamma(), "headers": [] })));
        assert!(headers.kept("gamma").is_null(), "an empty list drops them");
        assert!(test.provider("gamma").get("headerNames").is_none());

        // An edit that does not show the headers is refused without the
        // value: one that writes the rest, and one that leaves the file as
        // it was and says nothing changed.
        *headers.dropping.lock().unwrap() = true;
        let renamed = json!({
            "id": "gamma", "name": "Gamma Three", "baseUrl": "https://gamma.example.test/v1"
        });
        for provider in [renamed, gamma()] {
            let text = test.refusal_text(json!({ "op": "updateProvider", "provider": provider,
                "headers": [{ "name": "X-Team", "value": VALUE }] }));
            assert!(text.contains("agentProviders.editNotApplied"), "{text}");
            assert_value_hidden(&text, "an edit refusal");
        }
        *headers.dropping.lock().unwrap() = false;
    });
    for log in &logs {
        assert_value_hidden(&format!("{:?}", log.fields), &log.event);
    }
    assert!(logs
        .iter()
        .any(|log| log.event == "agent.providers.change_applied"));
}

#[test]
fn header_changes_are_checked_without_showing_values() {
    let headers = HeadersTest::new("providers header rules");
    let test = &headers.test;
    let mut config = sample_config();
    config["providers"]["alpha"]["headers"] = json!({ "X-Team": VALUE });
    test.write_config(config);
    let alpha = json!({
        "id": "alpha", "name": "Alpha", "baseUrl": "https://alpha.example.test/v1",
        "protocol": "responses", "keyVariable": "ALPHA_API_KEY", "enabled": true
    });
    let update =
        |headers: Value| json!({ "op": "updateProvider", "provider": alpha, "headers": headers });
    let many: Vec<Value> = (0..65)
        .map(|i| json!({ "name": format!("X-H{i}"), "value": VALUE }))
        .collect();
    for (case, change, code) in [
        (
            "a kept header the provider does not have",
            update(json!([{ "name": "X-Missing" }])),
            "agentProviders.unknownHeader",
        ),
        (
            "a kept header on a new provider",
            json!({ "op": "addProvider", "provider": gamma(), "headers": [{ "name": "X-Team" }] }),
            "agentProviders.unknownHeader",
        ),
        (
            "a header the HTTP client sets",
            update(json!([{ "name": "Host", "value": VALUE }])),
            "agentProviders.invalidHeaders",
        ),
        (
            "a name twice, case ignored",
            update(
                json!([{ "name": "X-Team", "value": VALUE }, { "name": "x-team", "value": VALUE }]),
            ),
            "agentProviders.invalidHeaders",
        ),
        (
            "a name with a space",
            update(json!([{ "name": "X Team", "value": VALUE }])),
            "agentProviders.invalidHeaders",
        ),
        (
            "an empty value",
            update(json!([{ "name": "X-Team", "value": "" }])),
            "agentProviders.invalidHeaders",
        ),
        (
            "a value with a line break",
            update(json!([{ "name": "X-Team", "value": format!("{VALUE}\r\nX-Other: 1") }])),
            "agentProviders.invalidHeaders",
        ),
        (
            "a long value",
            update(json!([{ "name": "X-Team", "value": format!("{VALUE}{}", "a".repeat(8192)) }])),
            "agentProviders.invalidHeaders",
        ),
        (
            "too many headers",
            update(json!(many)),
            "agentProviders.invalidHeaders",
        ),
        (
            "an unknown field",
            update(json!([{ "name": "X-Team", "value": VALUE, "secret": VALUE }])),
            "agentProviders.invalidChange",
        ),
    ] {
        let text = test.refusal_text(change);
        assert!(text.contains(code), "{case}: {text}");
        assert_value_hidden(&text, case);
    }
    assert!(
        test.harness.link.calls_of("providers.edit").is_empty(),
        "a refused change never reaches the plugin"
    );
    assert!(test.apply(update(json!([{ "name": "X-TEAM" }]))));
    assert_eq!(headers.kept("alpha"), json!({ "X-TEAM": VALUE }));

    let plain = ProvidersTest::new(
        "providers headers undeclared",
        PROVIDER_GRANTS,
        ALL_OPERATIONS,
    );
    plain.write_config(sample_config());
    assert_eq!(plain.read()["editsHeaders"], false);
    assert_eq!(
        plain.refused(json!({ "op": "addProvider", "provider": gamma(),
            "headers": [{ "name": "X-Team", "value": VALUE }] })),
        "agentProviders.unsupportedOperation",
        "only a plugin that declares editsHeaders takes headers"
    );
}

#[test]
fn reported_headers_carry_names_and_whether_set_only() {
    let test = ProvidersTest::new(
        "providers reported headers",
        PROVIDER_GRANTS,
        ALL_OPERATIONS,
    );
    let invalid = json!("agentProviders.invalidSnapshot");
    let provider = |headers: Value| {
        snapshot(json!({ "providers": [{ "id": "alpha", "name": "Alpha", "headers": headers }] }))
    };
    for (case, answer) in [
        (
            "a header value",
            provider(json!([{ "name": "X-Team", "value": VALUE }])),
        ),
        (
            "headers and headerNames together",
            snapshot(json!({ "providers": [{
                "id": "alpha", "name": "Alpha",
                "headers": [{ "name": "X-Team", "valueSet": true }], "headerNames": ["X-Team"]
            }] })),
        ),
        (
            "a header the HTTP client sets",
            provider(json!([{ "name": "Content-Length", "valueSet": true }])),
        ),
        (
            "a name twice, case ignored",
            provider(json!([{ "name": "X-Team" }, { "name": "x-team" }])),
        ),
        (
            "a variable that is not a name",
            provider(json!([{ "name": "X-Team", "variable": "Bearer token" }])),
        ),
        (
            "too many headers",
            provider(json!((0..65)
                .map(|i| json!({ "name": format!("X-H{i}") }))
                .collect::<Vec<_>>())),
        ),
    ] {
        let error = test.read_error(answer);
        assert_eq!(error, invalid, "{case}");
        assert_value_hidden(&error.to_string(), case);
    }
    *test.answer.lock().unwrap() = Some(provider(json!([
        { "name": "X-Team", "valueSet": true, "variable": "TEAM_HEADER" },
        { "name": "X-Region" }
    ])));
    let alpha = test.read()["providers"][0].clone();
    assert!(alpha.get("readError").is_none());
    assert_eq!(
        alpha["headers"],
        json!([
            { "name": "X-Team", "valueSet": true, "variable": "TEAM_HEADER" },
            { "name": "X-Region", "valueSet": false }
        ])
    );
    assert_eq!(
        alpha["headerNames"],
        json!(["X-Team", "X-Region"]),
        "a host that reads names only sees every header"
    );
}
