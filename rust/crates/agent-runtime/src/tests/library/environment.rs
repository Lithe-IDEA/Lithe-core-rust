//! Environment variables of the library: values kept in `library.json` and
//! never answered or logged, written into the file the plugin names through
//! a staged copy, their states and reasons, and found variables imported
//! with their values.

use super::*;

const SECRET: &str = "sk-secret-value-1";
const OTHER_SECRET: &str = "sk-secret-value-2";

fn write_config(test: &LibraryTest, config: Value) {
    fs::write(test.config_file(), serde_json::to_vec(&config).unwrap()).unwrap();
}

fn state(read: &Value, name: &str) -> (Value, Value) {
    (
        read["states"]["environment"][name][AGENT_KEY].clone(),
        read["stateDetails"]["environment"][name][AGENT_KEY]["reason"].clone(),
    )
}

fn change(op: &str, name: &str) -> Value {
    json!({ "category": "environment", "op": op, "name": name })
}

fn library_file(test: &LibraryTest) -> String {
    fs::read_to_string(test.library.join("library.json")).unwrap()
}

/// Asserts no answer or log shows a value.
fn shows_no_value(text: &str) {
    assert!(
        !text.contains(SECRET) && !text.contains(OTHER_SECRET),
        "a value was shown: {text}"
    );
}

#[test]
fn values_stay_in_the_library_and_go_only_into_the_agent() {
    let test = LibraryTest::new("library environment", CONFIGURATION_GRANTS);
    test.save(json!({
        "environment": [{ "name": "API_TOKEN", "value": SECRET, "note": "For the sample API" }]
    }));
    let read = test.read();
    assert_eq!(
        read["library"]["environment"],
        json!([{ "name": "API_TOKEN", "valueSet": true, "note": "For the sample API" }])
    );
    shows_no_value(&read.to_string());
    assert!(
        library_file(&test).contains(SECRET),
        "library.json keeps the value"
    );

    // A save of what was read keeps the value; a rename keeps it too.
    test.save(read["library"].clone());
    assert!(library_file(&test).contains(SECRET));
    test.save(json!({
        "environment": [{ "name": "SAMPLE_TOKEN", "renamedFrom": "API_TOKEN", "valueSet": true }]
    }));
    assert!(library_file(&test).contains(SECRET));
    assert!(!library_file(&test).contains("renamedFrom"));
    assert_eq!(
        state(&test.read(), "SAMPLE_TOKEN"),
        (json!("off"), Value::Null)
    );

    let (changed, logs) = capture::run(false, || test.apply(change("put", "SAMPLE_TOKEN")));
    assert!(changed);
    assert_eq!(
        read_file(&test.config_file())["environment"]["SAMPLE_TOKEN"],
        SECRET
    );
    for log in &logs {
        let fields = serde_json::to_string(&log.fields).unwrap();
        shows_no_value(&fields);
        assert!(
            !fields.contains("SAMPLE_TOKEN"),
            "logs carry no name: {fields}"
        );
    }
    let read = test.read();
    shows_no_value(&read.to_string());
    assert_eq!(state(&read, "SAMPLE_TOKEN").0, "on");
    assert_eq!(
        read["agents"][0]["environment"],
        json!([{ "name": "SAMPLE_TOKEN", "valueSet": true, "origin": "user", "inLibrary": true }])
    );
    assert_eq!(read["found"]["environment"], json!([]));
    assert!(
        read["agents"][0].get("backup").is_some(),
        "the put is backed up"
    );
    assert!(!test.apply(change("put", "SAMPLE_TOKEN")), "already there");

    // A new value in the library differs from the agent's until a put.
    test.save(json!({ "environment": [{ "name": "SAMPLE_TOKEN", "value": OTHER_SECRET }] }));
    assert_eq!(
        state(&test.read(), "SAMPLE_TOKEN"),
        (json!("conflict"), Value::Null)
    );
    assert!(test.apply(change("put", "SAMPLE_TOKEN")));
    assert_eq!(
        read_file(&test.config_file())["environment"]["SAMPLE_TOKEN"],
        OTHER_SECRET
    );

    assert!(test.apply(change("remove", "SAMPLE_TOKEN")));
    assert!(read_file(&test.config_file())["environment"]
        .get("SAMPLE_TOKEN")
        .is_none());
    assert_eq!(state(&test.read(), "SAMPLE_TOKEN").0, "off");
    assert_eq!(
        test.refused_change(change("remove", "SAMPLE_TOKEN")),
        "agentLibrary.notInAgent"
    );
    assert_eq!(
        test.refused_change(change("put", "MISSING")),
        "agentLibrary.unknownItem"
    );
}

#[test]
fn a_variable_without_a_value_or_a_target_cannot_be_put() {
    let test = LibraryTest::new("library environment reasons", CONFIGURATION_GRANTS);
    test.save(
        json!({ "environment": [{ "name": "NO_VALUE" }, { "name": "VALUED", "value": SECRET }] }),
    );
    let read = test.read();
    assert_eq!(
        read["library"]["environment"][0],
        json!({ "name": "NO_VALUE", "valueSet": false })
    );
    assert_eq!(
        state(&read, "NO_VALUE"),
        (json!("unsupported"), json!("agentLibrary.valueMissing"))
    );
    assert_eq!(
        test.refused_change(change("put", "NO_VALUE")),
        "agentLibrary.valueMissing"
    );

    write_config(&test, json!({ "environmentTarget": false }));
    let read = test.read();
    assert_eq!(
        state(&read, "VALUED"),
        (json!("unsupported"), json!("agentLibrary.noTarget"))
    );
    assert_eq!(read["agents"][0]["targets"]["environment"], false);
    assert_eq!(
        test.refused_change(change("put", "VALUED")),
        "agentLibrary.noTarget"
    );

    // The agent holds the name with a value the plugin does not report.
    write_config(
        &test,
        json!({ "environment": { "NO_VALUE": null, "VALUED": null } }),
    );
    let read = test.read();
    assert_eq!(
        state(&read, "NO_VALUE"),
        (json!("conflict"), json!("agentLibrary.valueMissing"))
    );
    assert_eq!(state(&read, "VALUED"), (json!("conflict"), Value::Null));
    assert_eq!(
        read["agents"][0]["environment"][0],
        json!({ "name": "NO_VALUE", "valueSet": false, "origin": "user", "inLibrary": false })
    );

    let revision = test.read()["revision"].clone();
    for library in [
        json!({ "environment": [{ "name": "1ST", "value": "v" }] }),
        json!({ "environment": [{ "name": "WITH-DASH", "value": "v" }] }),
        json!({ "environment": [{ "name": "A", "value": "v" }, { "name": "A", "value": "w" }] }),
        json!({ "environment": [{ "name": "A", "value": "nul\u{0}" }] }),
    ] {
        let refused = test.harness.refused(
            "agentLibrary.save",
            json!({ "revision": revision, "library": library }),
        );
        assert_eq!(refused, "agentLibrary.invalidLibrary", "{library}");
    }
}

#[test]
fn found_variables_are_imported_with_their_values() {
    let test = LibraryTest::new("library environment import", CONFIGURATION_GRANTS);
    write_config(
        &test,
        json!({ "environment": { "FROM_AGENT": SECRET, "HIDDEN": null } }),
    );
    let read = test.read();
    shows_no_value(&read.to_string());
    assert_eq!(
        read["found"]["environment"],
        json!([
            {
                "name": "FROM_AGENT",
                "copies": [{ "agent": AGENT_KEY, "index": 0, "variant": 0 }],
                "variants": 1, "inLibrary": false, "importable": true, "importFrom": AGENT_KEY
            },
            {
                "name": "HIDDEN",
                "copies": [{ "agent": AGENT_KEY, "index": 1, "variant": 0 }],
                "variants": 1, "inLibrary": false, "importable": true, "importFrom": AGENT_KEY,
                "valuesMissing": true
            }
        ])
    );

    let import = |name: &str, revision: Value| {
        test.harness.run(
            "agentLibrary.apply",
            json!({
                "agent": AGENT_KEY,
                "change": { "category": "environment", "op": "import", "name": name, "revision": revision }
            }),
        )
    };
    let answer = import("FROM_AGENT", test.read()["revision"].clone());
    assert_eq!(answer["changed"], true);
    shows_no_value(&answer.to_string());
    assert!(
        library_file(&test).contains(SECRET),
        "the value is imported"
    );
    assert_eq!(
        read_file(&test.config_file())["environment"]["FROM_AGENT"],
        SECRET,
        "the agent's file stays as it was"
    );
    assert_eq!(state(&test.read(), "FROM_AGENT").0, "on");

    import("HIDDEN", test.read()["revision"].clone());
    let read = test.read();
    assert_eq!(
        read["library"]["environment"][1],
        json!({ "name": "HIDDEN", "valueSet": false })
    );
    assert_eq!(
        state(&read, "HIDDEN"),
        (json!("conflict"), json!("agentLibrary.valueMissing"))
    );
    assert_eq!(
        read["found"]["environment"],
        json!([{
            "name": "HIDDEN",
            "copies": [{ "agent": AGENT_KEY, "index": 1, "variant": 0, "differsFromLibrary": true }],
            "variants": 1, "inLibrary": true, "importable": false,
            "reason": "agentLibrary.itemExists"
        }])
    );

    let revision = test.read()["revision"].clone();
    let refused = |name: &str, revision: Value| {
        test.harness.refused(
            "agentLibrary.apply",
            json!({
                "agent": AGENT_KEY,
                "change": { "category": "environment", "op": "import", "name": name, "revision": revision }
            }),
        )
    };
    assert_eq!(
        refused("FROM_AGENT", revision.clone()),
        "agentLibrary.itemExists"
    );
    assert_eq!(refused("ELSEWHERE", revision), "agentLibrary.notInAgent");
    assert_eq!(
        refused("FROM_AGENT", json!("stale")),
        "agentLibrary.revisionChanged"
    );
}
