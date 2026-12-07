//! Subagents, slash commands and rules of the library: documents written
//! into the directories the plugin declares through a staged copy the
//! plugin edits and reads back, their states from what Core recorded it
//! wrote, the reasons one cannot go into an agent, found documents and
//! imports, and the backups of the files a put or a removal changes.

use super::*;

/// The configuration plugin whose agent declares a directory for each
/// document category: subagents keep a model and tools, commands an
/// argument hint, rules no field.
fn declared() -> Value {
    let mut manifest = configuration_manifest();
    let configuration = &mut manifest["agents"][0]["configuration"];
    configuration["subagents"] = json!({
        "roots": ["${userHome}/.sample/agents"], "extension": "json", "fields": ["model", "tools"]
    });
    configuration["commands"] = json!({
        "roots": ["${userHome}/.sample/commands"], "extension": "json", "fields": ["argumentHint"]
    });
    configuration["rules"] = json!({ "roots": ["${userHome}/.sample/rules"], "extension": "json" });
    manifest
}

fn reviewer() -> Value {
    json!({
        "name": "reviewer",
        "description": "Reviews a diff before it is merged.",
        "body": "Review the diff and list what is wrong.",
        "fields": { "model": "fast", "effort": "high", "tools": ["Read", "Grep"] }
    })
}

fn directory(test: &LibraryTest, category: &str) -> PathBuf {
    let name = match category {
        "subagents" => "agents",
        other => other,
    };
    test.home.join(".sample").join(name)
}

fn write_document(test: &LibraryTest, category: &str, file: &str, document: &[u8]) -> PathBuf {
    let directory = directory(test, category);
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join(file);
    fs::write(&path, document).unwrap();
    path
}

fn read_document(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn state(read: &Value, category: &str, name: &str) -> (Value, Value) {
    (
        read["states"][category][name][AGENT_KEY].clone(),
        read["stateDetails"][category][name][AGENT_KEY].clone(),
    )
}

fn change(category: &str, op: &str, name: &str) -> Value {
    json!({ "category": category, "op": op, "name": name })
}

fn import(test: &LibraryTest, category: &str, name: &str) -> Value {
    let revision = test.read()["revision"].clone();
    test.harness.run(
        "agentLibrary.apply",
        json!({
            "agent": AGENT_KEY,
            "change": { "category": category, "op": "import", "name": name, "revision": revision }
        }),
    )
}

#[test]
fn a_subagent_is_written_switched_and_removed_through_its_file() {
    let test = LibraryTest::with_manifest("library subagents", CONFIGURATION_GRANTS, declared());
    test.save(json!({ "subagents": [reviewer()] }));
    let read = test.read();
    assert_eq!(read["library"]["subagents"], json!([reviewer()]));
    assert_eq!(
        state(&read, "subagents", "reviewer"),
        (json!("off"), json!({ "unsupportedFields": ["effort"] })),
        "a field the agent does not keep and that narrows nothing is left out and reported"
    );
    let path = directory(&test, "subagents");
    assert_eq!(
        read["agents"][0]["subagents"],
        json!({ "path": path_text(&path), "fields": ["model", "tools"], "items": [] })
    );

    let (changed, logs) =
        capture::run(false, || test.apply(change("subagents", "put", "reviewer")));
    assert!(changed);
    let file = path.join("reviewer.json");
    let written = json!({
        "name": "reviewer",
        "description": "Reviews a diff before it is merged.",
        "body": "Review the diff and list what is wrong.",
        "fields": { "model": "fast", "tools": ["Read", "Grep"] }
    });
    assert_eq!(read_document(&file), written);
    let edit = test
        .harness
        .link
        .calls_of("configuration.edit")
        .last()
        .cloned()
        .unwrap();
    assert_eq!(edit["document"]["category"], "subagents");
    assert_eq!(edit["document"]["file"], "reviewer.json");
    assert_eq!(edit["document"]["exists"], false);
    assert_eq!(
        edit["change"],
        json!({ "category": "subagents", "op": "put", "subagent": written })
    );
    assert!(
        logs.iter()
            .any(|log| log.event == "agent.library.change_applied"
                && log.fields["category"] == "subagents"),
        "the change is logged by category"
    );
    for log in &logs {
        let fields = serde_json::to_string(&log.fields).unwrap();
        assert!(
            !fields.contains("reviewer") && !fields.contains("Review the diff"),
            "logs carry no name, file or body: {fields}"
        );
    }
    assert_eq!(test.staged_files(), 0);

    let read = test.read();
    assert_eq!(state(&read, "subagents", "reviewer").0, "on");
    assert_eq!(
        read["agents"][0]["subagents"]["items"],
        json!([{
            "name": "reviewer", "origin": "user", "file": "reviewer.json",
            "description": "Reviews a diff before it is merged.", "inLibrary": true
        }])
    );
    assert_eq!(read["found"]["subagents"], json!([]));
    assert!(
        read["agents"][0].get("backup").is_some(),
        "the put is backed up"
    );
    assert!(
        !test.apply(change("subagents", "put", "reviewer")),
        "already there"
    );

    // A library edit leaves the written file behind it until the next put.
    let mut edited = reviewer();
    edited["body"] = json!("Review the diff, then the tests.");
    test.save(json!({ "subagents": [edited] }));
    assert_eq!(
        state(&test.read(), "subagents", "reviewer"),
        (
            json!("conflict"),
            json!({ "unsupportedFields": ["effort"] })
        )
    );
    assert!(test.apply(change("subagents", "put", "reviewer")));
    assert_eq!(
        read_document(&file)["body"],
        "Review the diff, then the tests."
    );
    assert_eq!(state(&test.read(), "subagents", "reviewer").0, "on");

    // So does a change made outside Lithe, even to the same document.
    let mut outside = read_document(&file);
    outside["body"] = json!("Changed by hand.");
    fs::write(&file, serde_json::to_vec(&outside).unwrap()).unwrap();
    assert_eq!(state(&test.read(), "subagents", "reviewer").0, "conflict");
    assert!(test.apply(change("subagents", "put", "reviewer")));
    assert_eq!(
        read_document(&file)["body"],
        "Review the diff, then the tests."
    );

    assert!(test.apply(change("subagents", "remove", "reviewer")));
    assert!(!file.exists());
    assert_eq!(state(&test.read(), "subagents", "reviewer").0, "off");
    assert_eq!(
        test.refused_change(change("subagents", "remove", "reviewer")),
        "agentLibrary.notInAgent"
    );
    assert_eq!(
        test.refused_change(change("subagents", "put", "missing")),
        "agentLibrary.unknownItem"
    );
}

#[test]
fn composer_cold_start_uses_only_the_selected_agents_enabled_items() {
    let test = LibraryTest::with_manifest("composer-library", CONFIGURATION_GRANTS, declared());
    test.save(json!({"commands":[{"name":"unused","body":"not enabled"}]}));
    write_document(
        &test,
        "commands",
        "check.json",
        br#"{"name":"check","description":"Check changes","body":"Do it"}"#,
    );
    let skills = test.home.join(".sample/skills/on");
    fs::create_dir_all(&skills).unwrap();
    fs::write(
        skills.join("SKILL.md"),
        "---\nname: on\ndescription: Active skill\n---\n\nBody",
    )
    .unwrap();
    fs::write(test.home.join(".sample/config.json"),serde_json::to_vec(&json!({"servers":{"enabled":{"transport":"stdio","command":"sample","enabled":true},"disabled":{"transport":"stdio","command":"sample","enabled":false}}})).unwrap()).unwrap();
    let h = &test.harness;
    let commands = h.run(
        "agents.composerSuggest",
        json!({"agent":AGENT_KEY,"text":"/","cursor":1}),
    );
    assert_eq!(commands["source"], "library");
    assert_eq!(commands["items"].as_array().unwrap().len(), 1);
    assert_eq!(commands["items"][0]["insertText"], "/check ");
    let resources = h.run(
        "agents.composerSuggest",
        json!({"agent":AGENT_KEY,"text":"¥","cursor":2}),
    );
    let names: Vec<_> = resources["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["enabled", "on", "provided-skill"]);
    let session = h.start();
    assert_eq!(
        h.run(
            "agents.composerSuggest",
            json!({"session":session,"text":"/","cursor":1})
        )["items"],
        commands["items"]
    );
    h.report(&session, json!([{"kind":"composerItems","items":[]}]))
        .unwrap();
    let empty = h.run(
        "agents.composerSuggest",
        json!({"session":session,"text":"/","cursor":1}),
    );
    assert_eq!(empty["source"], "session");
    assert_eq!(empty["items"], json!([]));
}

#[test]
fn a_put_writes_over_no_file_that_holds_something_else() {
    let test = LibraryTest::with_manifest("library file taken", CONFIGURATION_GRANTS, declared());
    test.save(json!({ "subagents": [reviewer()] }));
    // A file the plugin cannot read as a document, and one that holds a
    // document of another name.
    let unreadable = write_document(&test, "subagents", "reviewer.json", b"not a document");
    assert_eq!(
        state(&test.read(), "subagents", "reviewer"),
        (
            json!("unsupported"),
            json!({ "reason": "agentLibrary.fileTaken", "unsupportedFields": ["effort"] })
        )
    );
    assert_eq!(
        test.refused_change(change("subagents", "put", "reviewer")),
        "agentLibrary.fileTaken"
    );
    assert_eq!(fs::read(&unreadable).unwrap(), b"not a document");

    write_document(
        &test,
        "subagents",
        "reviewer.json",
        br#"{"name":"other","description":"Another.","body":"Other."}"#,
    );
    let read = test.read();
    assert_eq!(state(&read, "subagents", "reviewer").0, "unsupported");
    assert_eq!(read["agents"][0]["subagents"]["items"][0]["name"], "other");
    assert_eq!(
        test.refused_change(change("subagents", "put", "reviewer")),
        "agentLibrary.fileTaken"
    );

    // The agent's own document of the name is replaced where it is, under
    // whatever file name it has.
    fs::remove_file(&unreadable).unwrap();
    let own = write_document(
        &test,
        "subagents",
        "my-reviewer.json",
        br#"{"name":"reviewer","description":"Mine.","body":"My own review."}"#,
    );
    assert_eq!(state(&test.read(), "subagents", "reviewer").0, "conflict");
    assert!(test.apply(change("subagents", "put", "reviewer")));
    assert_eq!(
        read_document(&own)["description"],
        "Reviews a diff before it is merged."
    );
    assert!(!directory(&test, "subagents").join("reviewer.json").exists());
    assert_eq!(state(&test.read(), "subagents", "reviewer").0, "on");
}

#[test]
fn fields_and_directories_decide_where_a_document_can_go() {
    let test =
        LibraryTest::with_manifest("library document fields", CONFIGURATION_GRANTS, declared());
    test.save(json!({
        "commands": [{
            "name": "ship",
            "body": "Ship $ARGUMENTS.",
            "fields": { "argumentHint": "<branch>", "model": "fast" }
        }],
        "rules": [
            { "name": "scoped", "body": "Only here.", "fields": { "paths": ["src/**"] } },
            { "name": "everywhere", "body": "Always." }
        ]
    }));
    let read = test.read();
    // A rule's paths narrow where it applies: without them it would apply
    // everywhere, so it goes into no agent that drops them.
    assert_eq!(
        state(&read, "rules", "scoped"),
        (
            json!("unsupported"),
            json!({ "reason": "agentLibrary.fieldUnsupported", "unsupportedFields": ["paths"] })
        )
    );
    assert_eq!(
        test.refused_change(change("rules", "put", "scoped")),
        "agentLibrary.fieldUnsupported"
    );
    assert_eq!(
        state(&read, "rules", "everywhere"),
        (json!("off"), Value::Null)
    );
    assert!(test.apply(change("rules", "put", "everywhere")));
    assert_eq!(
        read_document(&directory(&test, "rules").join("everywhere.json")),
        json!({ "name": "everywhere", "body": "Always." })
    );

    // A command's model narrows nothing: it is left out and reported.
    assert_eq!(
        state(&read, "commands", "ship"),
        (json!("off"), json!({ "unsupportedFields": ["model"] }))
    );
    assert!(test.apply(change("commands", "put", "ship")));
    assert_eq!(
        read_document(&directory(&test, "commands").join("ship.json"))["fields"],
        json!({ "argumentHint": "<branch>" })
    );

    // An agent whose plugin declares no directory of a category.
    let mut manifest = declared();
    manifest["agents"][0]["configuration"]
        .as_object_mut()
        .unwrap()
        .remove("commands");
    let test = LibraryTest::with_manifest("library no commands", CONFIGURATION_GRANTS, manifest);
    test.save(json!({ "commands": [{ "name": "ship", "body": "Ship it." }] }));
    let read = test.read();
    assert_eq!(
        state(&read, "commands", "ship"),
        (
            json!("unsupported"),
            json!({ "reason": "agentLibrary.noTarget" })
        )
    );
    assert!(read["agents"][0].get("commands").is_none());
    assert_eq!(
        test.refused_change(change("commands", "put", "ship")),
        "agentLibrary.noTarget"
    );
}

#[test]
fn the_library_refuses_documents_that_break_its_rules() {
    let test =
        LibraryTest::with_manifest("library document rules", CONFIGURATION_GRANTS, declared());
    let refused = |library: Value| {
        let revision = test.read()["revision"].clone();
        test.harness.refused(
            "agentLibrary.save",
            json!({ "revision": revision, "library": library }),
        )
    };
    for library in [
        json!({ "subagents": [{ "name": "Reviewer", "description": "D", "body": "B" }] }),
        json!({ "subagents": [{ "name": "con", "description": "D", "body": "B" }] }),
        json!({ "subagents": [{ "name": "reviewer", "body": "No description." }] }),
        json!({ "rules": [{ "name": "rule", "description": "Rules have none.", "body": "B" }] }),
        json!({ "commands": [{ "name": "ship", "body": "  " }] }),
        json!({ "commands": [{ "name": "ship", "body": "B", "fields": { "tools": ["Read"] } }] }),
        json!({ "rules": [{ "name": "rule", "body": "B", "fields": { "paths": "src" } }] }),
        json!({ "rules": [{ "name": "rule", "body": "B", "fields": { "paths": ["a", "a"] } }] }),
        json!({ "commands": [{ "name": "ship", "body": "A" }, { "name": "ship", "body": "B" }] }),
    ] {
        assert_eq!(
            refused(library.clone()),
            "agentLibrary.invalidLibrary",
            "{library}"
        );
    }
}

#[test]
fn found_documents_are_imported_and_read_as_on() {
    let test =
        LibraryTest::with_manifest("library document import", CONFIGURATION_GRANTS, declared());
    write_document(
        &test,
        "subagents",
        "helper.json",
        br#"{"name":"helper","description":"Helps.","body":"Help out.","fields":{"model":"slow"}}"#,
    );
    fs::write(
        test.config_file(),
        serde_json::to_vec(&json!({
            "provided": { "subagents": [
                { "name": "cli-agent", "description": "From the CLI.", "provider": "sample-plugin" }
            ] }
        }))
        .unwrap(),
    )
    .unwrap();
    test.save(json!({ "commands": [{ "name": "ship", "body": "Ship it." }] }));
    write_document(
        &test,
        "commands",
        "ship.json",
        br#"{"name":"ship","body":"Ship mine."}"#,
    );

    let read = test.read();
    assert_eq!(
        read["found"]["subagents"],
        json!([
            {
                "name": "helper",
                "copies": [{ "agent": AGENT_KEY, "index": 0, "variant": 0 }],
                "variants": 1, "inLibrary": false, "importable": true, "importFrom": AGENT_KEY
            },
            {
                "name": "cli-agent",
                "copies": [{ "agent": AGENT_KEY, "index": 1, "variant": 0 }],
                "variants": 1, "inLibrary": false, "importable": false,
                "reason": "agentLibrary.notInAgent"
            }
        ])
    );
    assert_eq!(
        read["found"]["commands"],
        json!([{
            "name": "ship",
            "copies": [{ "agent": AGENT_KEY, "index": 0, "variant": 0 }],
            "variants": 1, "inLibrary": true, "importable": false,
            "reason": "agentLibrary.itemExists"
        }])
    );
    assert_eq!(state(&read, "commands", "ship").0, "conflict");

    let answer = import(&test, "subagents", "helper");
    assert_eq!(answer["changed"], true);
    let read = test.read();
    assert_eq!(answer["revision"], read["revision"]);
    assert_eq!(
        read["library"]["subagents"],
        json!([{ "name": "helper", "description": "Helps.", "body": "Help out.", "fields": { "model": "slow" } }])
    );
    assert_eq!(
        state(&read, "subagents", "helper").0,
        "on",
        "the imported file is the library's document"
    );
    assert_eq!(read["found"]["subagents"].as_array().unwrap().len(), 1);
    let content = test
        .harness
        .link
        .calls_of("configuration.read")
        .into_iter()
        .filter(|params| params["content"] == true)
        .count();
    assert!(
        content >= 1,
        "an import reads the document with its content"
    );

    let refused = |name: &str, revision: Value| {
        test.harness.refused(
            "agentLibrary.apply",
            json!({
                "agent": AGENT_KEY,
                "change": { "category": "subagents", "op": "import", "name": name, "revision": revision }
            }),
        )
    };
    let revision = test.read()["revision"].clone();
    assert_eq!(
        refused("helper", revision.clone()),
        "agentLibrary.itemExists"
    );
    assert_eq!(refused("cli-agent", revision), "agentLibrary.notInAgent");
    assert_eq!(
        refused("helper", json!("stale")),
        "agentLibrary.revisionChanged"
    );
    assert_eq!(
        test.refused_change(json!({ "category": "subagents", "op": "link", "name": "helper" })),
        "agentLibrary.invalidChange"
    );
}

#[test]
fn document_edits_are_checked_raced_and_restored() {
    let test =
        LibraryTest::with_manifest("library document edits", CONFIGURATION_GRANTS, declared());
    test.save(json!({ "subagents": [reviewer()] }));

    *test.edit.lock().unwrap() = Edit::Wrong;
    assert_eq!(
        test.refused_change(change("subagents", "put", "reviewer")),
        "agentLibrary.editNotApplied"
    );
    assert!(!directory(&test, "subagents").join("reviewer.json").exists());
    assert_eq!(test.staged_files(), 0);

    let original = br#"{"name":"reviewer","description":"Mine.","body":"My own review."}"#;
    let own = write_document(&test, "subagents", "reviewer.json", original);
    *test.edit.lock().unwrap() = Edit::Race(own.clone());
    assert_eq!(
        test.refused_change(change("subagents", "put", "reviewer")),
        "agentLibrary.fileChanged"
    );
    assert_eq!(
        read_document(&own)["name"],
        "raced",
        "what changed the file meanwhile stays"
    );
    assert_eq!(test.staged_files(), 0);

    // A put over the user's own file and a new file, then a restore: the
    // own file comes back as it was and the new one goes.
    fs::write(&own, original).unwrap();
    *test.edit.lock().unwrap() = Edit::Apply;
    test.save(
        json!({ "subagents": [reviewer()], "commands": [{ "name": "ship", "body": "Ship it." }] }),
    );
    assert!(test.apply(change("subagents", "put", "reviewer")));
    assert!(test.apply(change("commands", "put", "ship")));
    let ship = directory(&test, "commands").join("ship.json");
    assert!(ship.exists());
    assert_eq!(test.restore(None)["restored"], true);
    assert_eq!(fs::read(&own).unwrap(), original);
    assert!(!ship.exists());

    // A removal is backed up and restored the same way.
    let removed = write_document(
        &test,
        "commands",
        "ship.json",
        br#"{"name":"ship","body":"Ship mine."}"#,
    );
    assert!(test.apply(change("commands", "remove", "ship")));
    assert!(!removed.exists());
    assert_eq!(test.read()["agents"][0]["backup"]["modifiedSince"], false);
    test.restore(None);
    assert_eq!(read_document(&removed)["body"], "Ship mine.");
}

#[test]
fn interrupted_restore_of_sibling_rules_retains_pending_files_and_removes_only_empty_parents() {
    let mut manifest = declared();
    manifest["agents"][0]["configuration"]["rules"]["roots"] =
        json!(["${userHome}/.sample/new/nested"]);
    let test =
        LibraryTest::with_manifest("restore sibling documents", CONFIGURATION_GRANTS, manifest);
    test.save(
        json!({"rules":[{"name":"a","body":"A"},{"name":"b","body":"B"},{"name":"c","body":"C"}]}),
    );
    for name in ["a", "b", "c"] {
        assert!(test.apply(change("rules", "put", name)));
    }
    let root = test.home.join(".sample");
    let nested = root.join("new/nested");
    crate::tests::BACKUP_FAULT.set(Some(("history", 1)));
    assert_eq!(
        test.harness
            .refused("agentProviders.restore", json!({"agent":AGENT_KEY})),
        "agentProviders.restoreFailed"
    );
    assert!(!nested.join("a.json").exists());
    assert!(nested.join("b.json").is_file());
    assert!(nested.join("c.json").is_file());
    let result = test.harness.run(
        "agentProviders.restore",
        json!({"agent":AGENT_KEY, "skipUnresolved":true}),
    );
    assert_eq!(result["restoredCount"], 2);
    assert!(!root.join("new").exists());
    assert!(root.is_dir());
}
