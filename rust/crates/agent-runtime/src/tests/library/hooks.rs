//! Hooks of the library: the name and description that stay in
//! `library.json`, portable events written into an agent under the names its
//! plugin declares and read back from them, the reason a hook cannot go into
//! an agent, and the groups of hooks agents hold outside the library.

use super::*;
use crate::library::check_library_for_test;
use std::collections::BTreeSet;

const OTHER_KEY: &str = "dev.lithe.test.agents/other";

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../fixtures/agents/library-hooks-v1.json"
    ))
    .unwrap()
}

/// The configuration plugin with `hooks` as its agent's
/// `configuration.hooks`.
fn declared(hooks: Value) -> Value {
    let mut manifest = configuration_manifest();
    manifest["agents"][0]["configuration"]["hooks"] = hooks;
    manifest
}

/// The library hook `id` of a fixture case's `hook`, with a command.
fn kept(id: &str, hook: &Value) -> Value {
    let mut hook = hook.clone();
    hook["id"] = json!(id);
    hook["command"] = json!(format!("run-{id}"));
    hook
}

/// The `hook` of the plugin's last `edit`.
fn last_edit(test: &LibraryTest) -> Value {
    test.harness
        .link
        .calls_of("configuration.edit")
        .last()
        .expect("an edit")["change"]["hook"]
        .clone()
}

fn hook_state(read: &Value, id: &str) -> (Value, Value) {
    (
        read["states"]["hooks"][id][AGENT_KEY].clone(),
        read["stateDetails"]["hooks"][id][AGENT_KEY]["reason"].clone(),
    )
}

fn write_config(test: &LibraryTest, config: Value) {
    fs::write(test.config_file(), serde_json::to_vec(&config).unwrap()).unwrap();
}

/// The agent's hook rows of `read`, for the agent `key`.
fn agent_hooks(read: &Value, key: &str) -> Vec<Value> {
    read["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["agent"] == key)
        .expect("the agent")["hooks"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn names_and_descriptions_stay_in_the_library() {
    let test = LibraryTest::new("library hook names", CONFIGURATION_GRANTS);
    let hooks = json!([
        {
            "id": "z-check", "name": "Alpha check",
            "description": "Runs the sample check when a turn stops.",
            "event": "Stop", "command": "sample-check"
        },
        { "id": "b-guard", "event": "PreToolUse", "matcher": "Write", "command": "guard" },
        { "id": "y-same", "name": "Same", "event": "Stop", "command": "same-y" },
        { "id": "x-same", "name": "Same", "event": "Stop", "command": "same-x" }
    ]);
    test.save(library_with(json!([]), hooks.clone()));
    assert_eq!(test.read()["library"]["hooks"], hooks);

    assert!(test.apply(json!({ "category": "hooks", "op": "put", "id": "z-check" })));
    assert_eq!(
        last_edit(&test),
        json!({ "event": "Stop", "command": "sample-check" }),
        "the plugin is never given a hook's name or description"
    );
    assert_eq!(
        read_file(&test.config_file())["hooks"],
        json!([{ "event": "Stop", "command": "sample-check" }])
    );
    assert_eq!(hook_state(&test.read(), "z-check").0, "on");

    let matches =
        |request: Value| test.harness.run("agentLibrary.read", request)["matches"]["hooks"].clone();
    assert_eq!(
        matches(json!({ "query": "TURN STOPS" })),
        json!(["z-check"])
    );
    assert_eq!(matches(json!({ "query": "alpha" })), json!(["z-check"]));
    assert_eq!(
        matches(json!({ "sort": "name" })),
        json!(["z-check", "b-guard", "x-same", "y-same"]),
        "a name sorts in place of the id, and the id breaks a tie"
    );

    let invalid = |hook: Value| check_library_for_test(library_with(json!([]), json!([hook])));
    let long = "d".repeat(1025);
    for (hook, field) in [
        (
            json!({ "id": "a", "name": " Lead", "event": "Stop", "command": "x" }),
            "hooks[0].name",
        ),
        (
            json!({ "id": "a", "name": "", "event": "Stop", "command": "x" }),
            "hooks[0].name",
        ),
        (
            json!({ "id": "a", "description": long, "event": "Stop", "command": "x" }),
            "hooks[0].description",
        ),
        (
            json!({ "id": "a", "event": "turn-end", "matcher": "shell", "command": "x" }),
            "hooks[0].matcher",
        ),
        (
            json!({ "id": "a", "event": "before-tool", "matcher": "resume", "command": "x" }),
            "hooks[0].matcher",
        ),
        (
            json!({ "id": "a", "event": "turn-start", "command": "x" }),
            "hooks[0].event",
        ),
        (
            json!({ "id": "a", "event": "Pre Tool", "command": "x" }),
            "hooks[0].event",
        ),
    ] {
        assert_eq!(invalid(hook.clone()), Err(field.to_string()), "{hook}");
    }
    for hook in [
        json!({
            "id": "a", "name": "Guard edits", "description": "",
            "event": "before-tool", "matcher": "edit", "command": "x"
        }),
        json!({ "id": "a", "event": "session-start", "matcher": "fork", "command": "x" }),
        json!({ "id": "a", "event": "PreToolUse", "matcher": "Edit|Write", "command": "x" }),
    ] {
        assert_eq!(invalid(hook.clone()), Ok(()), "{hook}");
    }
}

#[test]
fn portable_hooks_are_written_and_refused_as_the_shared_fixture_says() {
    let fixture = fixture();
    let test = LibraryTest::with_manifest(
        "library hook events",
        CONFIGURATION_GRANTS,
        declared(fixture["declaration"].clone()),
    );
    write_config(&test, json!({ "hookEvents": fixture["hookEvents"] }));
    let cases = fixture["writes"].as_array().unwrap();
    let ids: Vec<String> = (0..cases.len())
        .map(|index| format!("case-{index}"))
        .collect();
    let hooks: Vec<Value> = cases
        .iter()
        .zip(&ids)
        .map(|(case, id)| kept(id, &case["hook"]))
        .collect();
    test.save(library_with(json!([]), json!(hooks)));

    let read = test.read();
    assert_eq!(read["portableHookEvents"], fixture["portableEvents"]);
    assert_eq!(read["agents"][0]["hookSupport"], fixture["declaration"]);
    let mut reasons = BTreeSet::new();
    for (case, id) in cases.iter().zip(&ids) {
        let name = case["name"].as_str().unwrap();
        let reason = &case["reason"];
        if reason.is_null() {
            assert_eq!(hook_state(&read, id), (json!("off"), Value::Null), "{name}");
            continue;
        }
        reasons.insert(reason.as_str().unwrap().to_string());
        assert_eq!(
            hook_state(&read, id),
            (json!("unsupported"), reason.clone()),
            "{name}"
        );
        assert_eq!(
            test.refused_change(json!({ "category": "hooks", "op": "put", "id": id })),
            *reason,
            "{name}"
        );
    }
    let edits = test.harness.link.calls_of("configuration.edit").len();
    assert_eq!(edits, 0, "a refused hook is never sent to the plugin");

    for (case, id) in cases.iter().zip(&ids) {
        if !case["reason"].is_null() {
            continue;
        }
        let name = case["name"].as_str().unwrap();
        assert!(
            test.apply(json!({ "category": "hooks", "op": "put", "id": id })),
            "{name}"
        );
        let mut written = case["written"].clone();
        written["command"] = json!(format!("run-{id}"));
        assert_eq!(last_edit(&test), written, "{name}");
        let read = test.read();
        assert_eq!(hook_state(&read, id), (json!("on"), Value::Null), "{name}");
        let row = agent_hooks(&read, AGENT_KEY)
            .into_iter()
            .find(|row| row["command"] == written["command"])
            .expect("the written hook");
        assert_eq!(row["inLibrary"], true, "{name}");
        let portable = case["hook"]["event"]
            .as_str()
            .unwrap()
            .contains('-')
            .then(|| case["hook"].clone());
        assert_eq!(row.get("portable").cloned(), portable, "{name}");
    }
    assert!(
        test.read()["found"]["hooks"].as_array().unwrap().is_empty(),
        "every written hook is the library's"
    );

    // A portable hook cannot go into an agent whose plugin declares no
    // names for it; a hook named by the CLI's event still can.
    let plain = LibraryTest::new("library hooks undeclared", CONFIGURATION_GRANTS);
    let without = &fixture["withoutDeclaration"];
    plain.save(library_with(
        json!([]),
        json!([
            kept("portable", &without["hook"]),
            { "id": "native", "event": "Stop", "command": "run-native" }
        ]),
    ));
    let read = plain.read();
    assert!(read["agents"][0].get("hookSupport").is_none());
    assert_eq!(
        hook_state(&read, "portable"),
        (json!("unsupported"), without["reason"].clone())
    );
    assert_eq!(
        plain.refused_change(json!({ "category": "hooks", "op": "put", "id": "portable" })),
        without["reason"]
    );
    assert!(plain.apply(json!({ "category": "hooks", "op": "put", "id": "native" })));
    reasons.insert(without["reason"].as_str().unwrap().to_string());

    // Without a file for hooks, no hook can go into the agent.
    let untargeted = LibraryTest::with_manifest(
        "library hooks untargeted",
        CONFIGURATION_GRANTS,
        declared(fixture["declaration"].clone()),
    );
    let without = &fixture["withoutTarget"];
    write_config(&untargeted, json!({ "hooksTarget": false }));
    untargeted.save(library_with(
        json!([]),
        json!([kept("portable", &without["hook"])]),
    ));
    assert_eq!(
        hook_state(&untargeted.read(), "portable"),
        (json!("unsupported"), without["reason"].clone())
    );
    assert_eq!(
        untargeted.refused_change(json!({ "category": "hooks", "op": "put", "id": "portable" })),
        without["reason"]
    );
    reasons.insert(without["reason"].as_str().unwrap().to_string());

    let listed: BTreeSet<String> = fixture["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reason| reason.as_str().unwrap().to_string())
        .collect();
    assert_eq!(reasons, listed, "the fixture shows every reason");
}

#[test]
fn an_agents_hooks_read_back_as_the_portable_events_they_are() {
    let fixture = fixture();
    let test = LibraryTest::with_manifest(
        "library hooks read back",
        CONFIGURATION_GRANTS,
        declared(fixture["declaration"].clone()),
    );
    let cases = fixture["readsBack"].as_array().unwrap();
    let held: Vec<Value> = cases
        .iter()
        .enumerate()
        .map(|(index, case)| {
            let mut hook = case["hook"].clone();
            hook["command"] = json!(format!("held-{index}"));
            hook
        })
        .collect();
    write_config(
        &test,
        json!({ "hooks": held, "hookEvents": fixture["hookEvents"] }),
    );
    let rows = agent_hooks(&test.read(), AGENT_KEY);
    assert_eq!(rows.len(), cases.len());
    for (case, row) in cases.iter().zip(&rows) {
        let portable = &case["portable"];
        assert_eq!(
            row.get("portable").unwrap_or(&Value::Null),
            portable,
            "{}",
            case["hook"]
        );
        assert_eq!(row["inLibrary"], false);
    }
}

/// The configuration plugin with a second agent, `other`, whose files are
/// under `~/.other` and whose CLI names the portable events differently.
fn two_agents() -> Value {
    let mut manifest = declared(fixture()["declaration"].clone());
    let mut other = manifest["agents"][0].clone();
    other["id"] = json!("other");
    other["displayName"] = json!("Other Agent");
    other.as_object_mut().unwrap().remove("sessionSources");
    other["configuration"] = json!({
        "files": [{ "id": "main", "roots": ["${userHome}/.other/config.json"] }],
        "read": "configuration.read",
        "edit": "configuration.edit",
        "hooks": { "events": {
            "turn-end": { "event": "Stop" },
            "after-tool": { "event": "PostToolUse", "matchers": { "shell": "Bash" } }
        } }
    });
    manifest["agents"].as_array_mut().unwrap().push(other);
    manifest["activationEvents"]
        .as_array_mut()
        .unwrap()
        .push(json!("onAgent:other"));
    manifest
}

#[test]
fn found_hooks_are_grouped_and_removed_in_the_librarys_terms() {
    let test =
        LibraryTest::with_manifest("library hooks found", CONFIGURATION_GRANTS, two_agents());
    let other = test.home.join(".other");
    fs::create_dir_all(&other).unwrap();
    write_config(
        &test,
        json!({
            "hooks": [
                { "event": "TurnEnded", "command": "notify" },
                { "event": "ToolFinished", "matcher": "file_read", "command": "lint" }
            ],
            "hookEvents": fixture()["hookEvents"]
        }),
    );
    fs::write(
        other.join("config.json"),
        serde_json::to_vec(&json!({
            "hooks": [
                { "event": "Stop", "command": "notify" },
                { "event": "PostToolUse", "matcher": "Bash", "command": "lint" }
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    // Agents come in the catalog's order, `other` before `sample`.
    assert_eq!(
        test.read()["found"]["hooks"],
        json!([
            {
                "event": "turn-end", "command": "notify",
                "copies": [{ "agent": OTHER_KEY, "index": 0 }, { "agent": AGENT_KEY, "index": 0 }],
                "importable": true
            },
            {
                "event": "after-tool", "matcher": "shell", "command": "lint",
                "copies": [{ "agent": OTHER_KEY, "index": 1 }],
                "importable": true
            },
            {
                "event": "ToolFinished", "matcher": "file_read", "command": "lint",
                "copies": [{ "agent": AGENT_KEY, "index": 1 }],
                "importable": true
            }
        ])
    );

    // The group taken into the library is that hook in both agents.
    test.save(library_with(
        json!([]),
        json!([{ "id": "notify", "event": "turn-end", "command": "notify" }]),
    ));
    let read = test.read();
    assert_eq!(read["states"]["hooks"]["notify"][AGENT_KEY], "on");
    assert_eq!(read["states"]["hooks"]["notify"][OTHER_KEY], "on");
    assert_eq!(read["found"]["hooks"].as_array().unwrap().len(), 2);
    assert_eq!(agent_hooks(&read, OTHER_KEY)[0]["inLibrary"], true);

    assert_eq!(
        test.refused_change(json!({
            "category": "hooks", "op": "remove", "id": "notify",
            "hook": { "event": "TurnEnded", "command": "notify" }
        })),
        "agentLibrary.invalidChange"
    );
    assert_eq!(
        test.refused_change(json!({ "category": "hooks", "op": "remove" })),
        "agentLibrary.invalidChange"
    );
    assert_eq!(
        test.refused_change(json!({ "category": "hooks", "op": "remove", "id": "absent" })),
        "agentLibrary.unknownItem"
    );
    assert!(test.apply(json!({ "category": "hooks", "op": "remove", "id": "notify" })));
    assert_eq!(
        last_edit(&test),
        json!({ "event": "TurnEnded", "command": "notify" }),
        "the library hook is removed under the CLI's name"
    );
    assert!(test.apply(json!({
        "category": "hooks", "op": "remove",
        "hook": { "event": "ToolFinished", "matcher": "file_read", "command": "lint" }
    })));
    assert_eq!(read_file(&test.config_file())["hooks"], json!([]));
    let read = test.read();
    assert_eq!(read["states"]["hooks"]["notify"][AGENT_KEY], "off");
    assert_eq!(read["states"]["hooks"]["notify"][OTHER_KEY], "on");
}
