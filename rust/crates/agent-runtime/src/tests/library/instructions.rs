//! The library's instructions in an agent's instruction file: only Lithe's
//! block is written, sets compose by their switches and agent lists, a save
//! brings every following agent up to date, the user's own text moves into
//! the library on import, and a library or file from before blocks reads on.

use super::backups::{with_block, BEGIN, END};
use super::*;
use crate::library::{compose_for_test, rewrite_for_test, state_tokens, sync_result_tokens};
use sha2::{Digest, Sha256};

/// A library whose sets are `sets`, followed by the agent or not.
fn instructions_library(sets: Value, following: bool) -> Value {
    json!({
        "instructions": {
            "sets": sets,
            "agents": { AGENT_KEY: { "enabled": following } }
        }
    })
}

/// One set on for every agent, with `text`.
fn shared(text: &str) -> Value {
    json!([{ "id": "shared", "name": "Shared", "text": text, "on": true }])
}

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl LibraryTest {
    fn instructions_state(&self) -> Value {
        self.agent()["instructions"].clone()
    }

    /// `agentLibrary.apply` of an import, with the library's revision unless
    /// `change` names one.
    fn import(&self, mut change: Value) -> Result<Value, String> {
        change["category"] = json!("instructions");
        change["op"] = json!("import");
        if change.get("revision").is_none() {
            change["revision"] = self.read()["revision"].clone();
        }
        self.harness
            .runtime
            .execute(
                "agentLibrary.apply",
                json!({ "agent": AGENT_KEY, "change": change }),
            )
            .map_err(|error| error.details.unwrap_or_default())
    }
}

#[test]
fn block_layouts_follow_the_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/agents/library-instructions-v1.json"
    ))
    .unwrap();
    assert_eq!(fixture["markers"], json!({ "begin": BEGIN, "end": END }));
    for case in fixture["layouts"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let file = case["file"].as_str().unwrap();
        let text = case["text"].as_str().unwrap();
        let keep_own = case["keepOwn"].as_bool().unwrap_or(true);
        let expected = case["expected"].as_str().unwrap();
        let written = rewrite_for_test(file, text, keep_own);
        assert_eq!(written, expected, "{name}");
        assert_eq!(
            rewrite_for_test(&written, text, true),
            written,
            "{name}: writing the same text again changes nothing and never grows the file"
        );
    }
    assert_eq!(fixture["states"], json!(state_tokens()));
    assert_eq!(fixture["syncResults"], json!(sync_result_tokens()));
}

#[test]
fn sets_compose_in_list_order_for_the_agents_they_name() {
    let library = json!({
        "instructions": {
            "sets": [
                { "id": "a", "name": "A", "text": "For everyone.\n\n", "on": true },
                { "id": "b", "name": "B", "text": "Switched off.", "on": false },
                { "id": "c", "name": "C", "text": "Only for a/b.", "on": true, "agents": ["a/b"] },
                { "id": "d", "name": "D", "text": "Only for x/y.", "on": true, "agents": ["x/y"] },
                { "id": "e", "name": "E", "text": "   ", "on": true }
            ],
            "agents": { "a/b": { "enabled": true, "extra": "  Extra for a/b.  " } }
        }
    });
    assert_eq!(
        compose_for_test(library.clone(), "a/b"),
        "For everyone.\n\nOnly for a/b.\n\nExtra for a/b.\n"
    );
    assert_eq!(compose_for_test(library.clone(), "a/c"), "For everyone.\n");
    assert_eq!(
        compose_for_test(library, "x/y"),
        "For everyone.\n\nOnly for x/y.\n"
    );

    let test = LibraryTest::new("instruction sets", CONFIGURATION_GRANTS);
    let refused = |instructions: Value| {
        let revision = test.read()["revision"].clone();
        test.harness.refused(
            "agentLibrary.save",
            json!({ "revision": revision, "library": { "instructions": instructions } }),
        )
    };
    let set = |agents: Value| json!({ "sets": [{ "id": "a", "name": "A", "text": "x", "on": true, "agents": agents }] });
    assert_eq!(
        refused(set(json!(["no-plugin"]))),
        "agentLibrary.invalidLibrary"
    );
    assert_eq!(
        refused(set(json!(["a/b", "a/b"]))),
        "agentLibrary.invalidLibrary",
        "an agent is listed once"
    );
    assert_eq!(
        refused(json!({ "sets": [{ "id": "a", "name": "A", "text": "x" }], "active": "a" })),
        "agentLibrary.invalidLibrary",
        "a save switches sets on one by one"
    );
    assert_eq!(
        refused(json!({ "sets": [{ "id": "a", "name": "A", "text": "x", "default": true }] })),
        "agents.invalidPayload",
        "a field Core does not know is refused"
    );
}

#[test]
fn a_library_with_one_active_set_reads_on_and_composes_byte_for_byte() {
    // What a library saved before each set had its own switch composed: the
    // active set's text without its trailing space, one blank line, the
    // agent's extra text trimmed, one final line break.
    let old_sets = json!([
        { "id": "other", "name": "Other", "text": "Not active." },
        { "id": "default", "name": "Default", "text": "Shared rule.\n\n  " }
    ]);
    let old = json!({
        "instructions": {
            "sets": old_sets,
            "active": "default",
            "agents": { AGENT_KEY: { "enabled": true, "extra": "\nOnly here.\n" } }
        }
    });
    let composed = "Shared rule.\n\nOnly here.\n";
    assert_eq!(compose_for_test(old.clone(), AGENT_KEY), composed);

    // A Core that predates blocks wrote the composed text as the whole file
    // and kept its digest.
    let test = LibraryTest::new("instructions from before blocks", CONFIGURATION_GRANTS);
    fs::create_dir_all(&test.library).unwrap();
    fs::write(
        test.library.join("library.json"),
        serde_json::to_vec(&json!({ "version": 0, "library": old })).unwrap(),
    )
    .unwrap();
    fs::write(
        test.library.join("state.json"),
        serde_json::to_vec(
            &json!({ "version": 0, "instructions": { AGENT_KEY: sha256(composed) } }),
        )
        .unwrap(),
    )
    .unwrap();
    let file = test.instructions_file();
    fs::write(&file, composed).unwrap();

    let read = test.read();
    assert_eq!(
        read["library"]["instructions"],
        json!({
            "sets": [
                { "id": "other", "name": "Other", "text": "Not active.", "on": false },
                { "id": "default", "name": "Default", "text": "Shared rule.\n\n  ", "on": true }
            ],
            "agents": { AGENT_KEY: { "enabled": true, "extra": "\nOnly here.\n" } }
        }),
        "the active set is on, every other set off, and `active` is gone"
    );
    assert_eq!(
        test.instructions_state(),
        json!({ "path": path_text(&file), "state": "stale", "ownLines": 0 }),
        "the whole file is Lithe's"
    );
    assert!(test.apply(json!({ "category": "instructions", "op": "write" })));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        with_block("", composed),
        "the old file becomes a block of the same text"
    );
    assert_eq!(test.written_instructions(), Some(json!(sha256(composed))));
    assert_eq!(test.instructions_state()["state"], "current");

    // Saving the library as read keeps the text the agent gets.
    let saved = test.save_answer(read["library"].clone());
    assert_eq!(
        saved["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "unchanged" }])
    );
    let stored = fs::read_to_string(test.library.join("library.json")).unwrap();
    assert!(!stored.contains("\"active\""), "a save writes the switches");

    // An `active` that names no set is a damaged library.
    fs::write(
        test.library.join("library.json"),
        br#"{"version":0,"library":{"instructions":{"sets":[],"active":"gone"}}}"#,
    )
    .unwrap();
    assert_eq!(
        test.harness.refused("agentLibrary.read", json!({})),
        "agentLibrary.invalidLibraryFile"
    );
}

#[test]
fn a_file_from_before_blocks_that_the_user_changed_keeps_the_users_text() {
    let test = LibraryTest::new("changed file from before blocks", CONFIGURATION_GRANTS);
    test.save(instructions_library(shared("Shared rule."), false));
    // The digest of what an old Core wrote, but the user changed the file
    // since: none of it is Lithe's any more.
    fs::write(
        test.library.join("state.json"),
        serde_json::to_vec(
            &json!({ "version": 0, "instructions": { AGENT_KEY: sha256("Shared rule.\n") } }),
        )
        .unwrap(),
    )
    .unwrap();
    let file = test.instructions_file();
    fs::write(&file, "Shared rule.\nAnd mine.\n").unwrap();
    assert_eq!(test.instructions_state()["state"], "noBlock");
    assert_eq!(test.instructions_state()["ownLines"], 2);

    let saved = test.save_answer(instructions_library(shared("Shared rule."), true));
    assert_eq!(
        saved["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "written" }]),
        "no confirmation: the user's text is kept"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        with_block("Shared rule.\nAnd mine.\n", "Shared rule.\n")
    );
}

#[test]
fn a_save_writes_only_the_block_and_keeps_the_users_text_byte_for_byte() {
    let test = LibraryTest::new("instruction block", CONFIGURATION_GRANTS);
    let file = test.instructions_file();
    fs::write(&file, "# Mine\r\n\r\n  keep  \r\n").unwrap();
    let sets = |first: &str| {
        json!([
            { "id": "one", "name": "One", "text": first, "on": true },
            { "id": "two", "name": "Two", "text": "Second set.", "on": true }
        ])
    };

    let saved = test.save_answer(instructions_library(sets("First set."), true));
    assert_eq!(
        saved["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "written" }])
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!(
            "# Mine\r\n\r\n  keep  \r\n\r\n{BEGIN}\r\nFirst set.\r\n\r\nSecond set.\r\n{END}\r\n"
        ),
        "the block goes after the user's text, with the file's line breaks"
    );
    assert_eq!(
        test.instructions_state(),
        json!({ "path": path_text(&file), "state": "current", "ownLines": 3 })
    );

    // Text the user adds after the block stays where it is.
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str("\r\nAdded later.\r\n");
    fs::write(&file, &text).unwrap();
    assert_eq!(test.instructions_state()["state"], "current");
    assert_eq!(test.instructions_state()["ownLines"], 5);
    let saved = test.save_answer(instructions_library(sets("First, changed."), true));
    assert_eq!(saved["instructions"][0]["result"], "written");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!(
            "# Mine\r\n\r\n  keep  \r\n\r\n{BEGIN}\r\nFirst, changed.\r\n\r\nSecond set.\r\n{END}\r\n\r\nAdded later.\r\n"
        )
    );
    let saved = test.save_answer(instructions_library(sets("First, changed."), true));
    assert_eq!(
        saved["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "unchanged" }])
    );

    // A library that gives the agent nothing takes the block out.
    let off = json!([{ "id": "one", "name": "One", "text": "First.", "on": false }]);
    let saved = test.save_answer(instructions_library(off, true));
    assert_eq!(saved["instructions"][0]["result"], "written");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "# Mine\r\n\r\n  keep  \r\n\r\nAdded later.\r\n"
    );
    assert_eq!(test.written_instructions(), None);
    assert_eq!(test.instructions_state()["state"], "current");

    // An agent that does not follow is not written, and its block reads as
    // out of date once the library changes.
    test.save(instructions_library(shared("Shared."), true));
    let saved = test.save_answer(instructions_library(shared("Shared, changed."), false));
    assert_eq!(saved["instructions"], json!([]));
    assert_eq!(test.instructions_state()["state"], "stale");
    assert_eq!(
        test.refused_change(json!({ "category": "instructions", "op": "write" })),
        "agentLibrary.instructionsOff"
    );
}

#[test]
fn an_edited_block_is_written_only_when_the_user_replaces_it() {
    let test = LibraryTest::new("edited block", CONFIGURATION_GRANTS);
    let file = test.instructions_file();
    fs::write(&file, "Mine.\n").unwrap();
    test.save(instructions_library(shared("Shared rule."), true));
    let edited = with_block("Mine.\n", "Edited by hand.\n");
    fs::write(&file, &edited).unwrap();
    assert_eq!(test.instructions_state()["state"], "edited");

    let saved = test.save_answer(instructions_library(shared("New rule."), true));
    assert_eq!(
        saved["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "skipped", "reason": "agentLibrary.otherInstructions" }])
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    assert_eq!(
        test.refused_change(json!({ "category": "instructions", "op": "write" })),
        "agentLibrary.otherInstructions"
    );
    assert!(test.apply(json!({ "category": "instructions", "op": "write", "replace": true })));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        with_block("Mine.\n", "New rule.\n")
    );
    assert_eq!(test.instructions_state()["state"], "current");
}

#[test]
fn extra_blocks_and_stray_marker_lines_are_cleaned_up_without_growth() {
    let test = LibraryTest::new("extra blocks", CONFIGURATION_GRANTS);
    let file = test.instructions_file();
    fs::write(&file, "Mine.\n").unwrap();
    test.save(instructions_library(shared("Shared rule."), true));
    // A copy of Lithe's block and a stray end line, as a merge might leave.
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str(&format!("\nTheirs.\n{END}\n{BEGIN}\nShared rule.\n{END}\n"));
    fs::write(&file, &text).unwrap();
    assert_eq!(
        test.instructions_state()["state"],
        "stale",
        "every block holds Lithe's text, but there is more than one"
    );

    assert!(test.apply(json!({ "category": "instructions", "op": "write" })));
    let cleaned = format!("Mine.\n\n{BEGIN}\nShared rule.\n{END}\n\nTheirs.\n");
    assert_eq!(fs::read_to_string(&file).unwrap(), cleaned);
    assert!(!test.apply(json!({ "category": "instructions", "op": "write" })));
    assert_eq!(fs::read_to_string(&file).unwrap(), cleaned);

    // A begin line without an end line is a stray: the file reads as
    // having no block, and a write keeps the user's text and adds one.
    fs::write(&file, format!("Mine.\n{BEGIN}\nUnfinished.\n")).unwrap();
    assert_eq!(test.instructions_state()["state"], "noBlock");
    assert!(test.apply(json!({ "category": "instructions", "op": "write" })));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!("Mine.\nUnfinished.\n\n{BEGIN}\nShared rule.\n{END}\n")
    );
}

#[test]
fn marker_lines_in_the_library_text_cannot_end_the_block() {
    let test = LibraryTest::new("inert markers", CONFIGURATION_GRANTS);
    let file = test.instructions_file();
    let text = format!("Before.\n{END}\n{BEGIN}\nAfter.");
    let saved = test.save_answer(instructions_library(shared(&text), true));
    assert_eq!(saved["instructions"][0]["result"], "written");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!(
            "{BEGIN}\nBefore.\n<!-- lithe :end -->\n<!-- lithe :begin (written by Lithe from the agent library) -->\nAfter.\n{END}\n"
        )
    );
    assert_eq!(test.instructions_state()["state"], "current");
    assert_eq!(test.instructions_state()["ownLines"], 0);
    let saved = test.save_answer(instructions_library(shared(&text), true));
    assert_eq!(saved["instructions"][0]["result"], "unchanged");
}

#[test]
fn a_file_lithe_cannot_read_reads_as_such_and_is_never_written() {
    let test = LibraryTest::new("unreadable instructions", CONFIGURATION_GRANTS);
    let file = test.instructions_file();
    let bytes = b"Not UTF-8: \xff\xfe\n";
    fs::write(&file, bytes).unwrap();
    assert_eq!(
        test.instructions_state(),
        json!({ "path": path_text(&file), "state": "unreadable" })
    );
    let saved = test.save_answer(instructions_library(shared("Shared rule."), true));
    assert_eq!(
        saved["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "failed", "reason": "agentLibrary.unreadable" }])
    );
    assert_eq!(fs::read(&file).unwrap(), bytes);

    let large = "x".repeat(1024 * 1024 + 1);
    fs::write(&file, &large).unwrap();
    assert_eq!(test.instructions_state()["state"], "tooLarge");
    assert_eq!(
        test.refused_change(json!({ "category": "instructions", "op": "write" })),
        "agentLibrary.fileTooLarge"
    );
}

#[test]
fn a_save_reports_each_following_agent() {
    let test = LibraryTest::new("instruction sync", CONFIGURATION_GRANTS);
    // The configuration plugin's agent, an agent whose block the user
    // edited, one whose file Lithe cannot read and one that does not
    // follow; and another plugin's agent without the configuration grant.
    let mut granted = configuration_manifest();
    let sample = granted["agents"][0].clone();
    granted["activationEvents"] = json!([
        "onAgent:sample",
        "onAgent:edited",
        "onAgent:unreadable",
        "onAgent:apart"
    ]);
    let agents = granted["agents"].as_array_mut().unwrap();
    for name in ["edited", "unreadable", "apart"] {
        let mut agent = sample.clone();
        agent["id"] = json!(name);
        agent.as_object_mut().unwrap().remove("sessionSources");
        agent["configuration"]["instructions"]["roots"] =
            json!([format!("${{userHome}}/.{name}/INSTRUCTIONS.md")]);
        agents.push(agent);
    }
    let mut ungranted = configuration_manifest();
    ungranted["id"] = json!("dev.lithe.test.ungranted");
    ungranted["agents"][0]["configuration"]["instructions"]["roots"] =
        json!(["${userHome}/.ungranted/INSTRUCTIONS.md"]);
    let configured = test.harness.run(
        "agents.configure",
        json!({ "plugins": [
            { "manifest": granted, "grantedPermissions": CONFIGURATION_GRANTS },
            { "manifest": ungranted, "grantedPermissions": ALL_GRANTS }
        ] }),
    );
    assert_eq!(configured["rejected"], json!([]));
    let key = |name: &str| format!("{PLUGIN}/{name}");
    let ungranted_key = "dev.lithe.test.ungranted/sample";
    let file_of = |name: &str| test.home.join(format!(".{name}")).join("INSTRUCTIONS.md");
    for name in ["edited", "unreadable", "apart", "ungranted"] {
        fs::create_dir_all(test.home.join(format!(".{name}"))).unwrap();
    }
    let edited = with_block("", "Mine, by hand.\n");
    fs::write(file_of("edited"), &edited).unwrap();
    fs::write(file_of("unreadable"), b"\xff\n").unwrap();

    let following = json!({ "enabled": true });
    let library = json!({
        "instructions": {
            "sets": shared("Shared rule."),
            "agents": {
                AGENT_KEY: following,
                key("edited"): following,
                key("unreadable"): following,
                key("apart"): { "enabled": false },
                ungranted_key: following
            }
        }
    });
    let (saved, logs) = capture::run(false, || test.save_answer(library));
    assert_eq!(
        saved["instructions"],
        json!([
            { "agent": key("edited"), "result": "skipped", "reason": "agentLibrary.otherInstructions" },
            { "agent": AGENT_KEY, "result": "written" },
            { "agent": key("unreadable"), "result": "failed", "reason": "agentLibrary.unreadable" },
            { "agent": ungranted_key, "result": "skipped", "reason": "agentLibrary.notGranted" }
        ]),
        "in the order `agents.list` gives; an agent that does not follow is not listed"
    );
    assert_eq!(
        fs::read_to_string(test.instructions_file()).unwrap(),
        with_block("", "Shared rule.\n")
    );
    assert_eq!(fs::read_to_string(file_of("edited")).unwrap(), edited);
    assert!(!file_of("apart").exists());
    assert!(!file_of("ungranted").exists());
    let applied: Vec<_> = logs
        .iter()
        .filter(|log| log.event == "agent.library.change_applied")
        .map(|log| log.fields["agent"].clone())
        .collect();
    assert_eq!(
        applied,
        vec![json!(AGENT)],
        "only a write is logged as applied"
    );
    let failed: Vec<_> = logs
        .iter()
        .filter(|log| log.event == "agent.library.change_failed")
        .map(|log| (log.fields["agent"].clone(), log.fields["reason"].clone()))
        .collect();
    assert_eq!(
        failed,
        vec![
            (json!("edited"), json!("agentLibrary.otherInstructions")),
            (json!("unreadable"), json!("agentLibrary.unreadable")),
            (json!("sample"), json!("agentLibrary.notGranted")),
        ]
    );
}

#[test]
fn import_moves_the_users_text_into_the_library_and_leaves_only_the_block() {
    let test = LibraryTest::new("instruction import", CONFIGURATION_GRANTS);
    let file = test.instructions_file();
    let original = "Own rule.\n\n\nMore of mine.  \n";
    fs::write(&file, original).unwrap();
    test.save(instructions_library(shared("Shared rule."), false));
    assert!(test.backup().is_none());

    // Refusals leave the file and the library as they are.
    assert_eq!(
        test.import(json!({ "id": "mine", "name": "Mine", "revision": "stale" })),
        Err("agentLibrary.revisionChanged".into())
    );
    assert_eq!(
        test.import(json!({ "id": "shared", "name": "Mine" })),
        Err("agentLibrary.setExists".into())
    );
    assert_eq!(
        test.import(json!({ "id": "absent" })),
        Err("agentLibrary.unknownItem".into())
    );
    assert_eq!(
        test.import(json!({ "name": "Mine" })),
        Err("agentLibrary.invalidChange".into())
    );
    let unrevised = test.harness.refused(
        "agentLibrary.apply",
        json!({ "agent": AGENT_KEY, "change": { "category": "instructions", "op": "import", "id": "mine" } }),
    );
    assert_eq!(unrevised, "agentLibrary.invalidChange");
    assert_eq!(fs::read_to_string(&file).unwrap(), original);

    let (imported, logs) = capture::run(false, || {
        test.import(json!({ "id": "mine", "name": "Mine" }))
    });
    let imported = imported.unwrap();
    assert_eq!(imported["changed"], true);
    assert_eq!(
        imported["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "written" }])
    );
    let read = test.read();
    assert_eq!(imported["revision"], read["revision"]);
    assert_eq!(
        read["library"]["instructions"],
        json!({
            "sets": [
                { "id": "shared", "name": "Shared", "text": "Shared rule.", "on": true },
                { "id": "mine", "name": "Mine", "text": "Own rule.\n\n\nMore of mine.  ", "on": true, "agents": [AGENT_KEY] }
            ],
            "agents": { AGENT_KEY: { "enabled": true } }
        }),
        "a new set for this agent alone, which the agent now follows; the text keeps its lines as written"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        with_block("", "Shared rule.\n\nOwn rule.\n\n\nMore of mine.\n"),
        "the agent still reads every line it read, now in Lithe's block"
    );
    assert_eq!(
        test.instructions_state(),
        json!({ "path": path_text(&file), "state": "current", "ownLines": 0 })
    );
    assert_eq!(
        test.baselines(),
        vec![original.as_bytes().to_vec()],
        "the file before the import is backed up"
    );
    assert!(logs
        .iter()
        .any(|log| log.event == "agent.library.change_applied"
            && log.fields["change"] == json!("import")));

    // Nothing of the user's is left to import.
    let again = test.import(json!({ "id": "shared" })).unwrap();
    assert_eq!(again["changed"], false);
    assert_eq!(again["revision"], read["revision"]);

    // A restore puts the file back and stops the agent following, so no
    // save writes the block into it again.
    assert_eq!(
        test.restore(None),
        json!({ "restored": true, "unfollowed": true })
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    let read = test.read();
    assert_eq!(
        read["library"]["instructions"]["agents"][AGENT_KEY]["enabled"],
        false
    );
    let saved = test.save_answer(read["library"].clone());
    assert_eq!(saved["instructions"], json!([]));
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn import_into_an_existing_set_appends_once_and_refuses_an_edited_block() {
    let test = LibraryTest::new("instruction import into a set", CONFIGURATION_GRANTS);
    let file = test.instructions_file();
    let sets = json!([
        { "id": "shared", "name": "Shared", "text": "Shared rule.", "on": true },
        { "id": "team", "name": "Team", "text": "Team rule.\n", "on": false, "agents": ["dev.lithe.test.other/agent"] }
    ]);
    test.save(instructions_library(sets, true));
    fs::write(
        &file,
        format!("Mine.\n\n{}", fs::read_to_string(&file).unwrap()),
    )
    .unwrap();

    let imported = test.import(json!({ "id": "team" })).unwrap();
    assert_eq!(imported["changed"], true);
    let team = test.read()["library"]["instructions"]["sets"][1].clone();
    assert_eq!(
        team,
        json!({ "id": "team", "name": "Team", "text": "Team rule.\n\nMine.", "on": true, "agents": ["dev.lithe.test.other/agent", AGENT_KEY] }),
        "the set is switched on and lists the agent too"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        with_block("", "Shared rule.\n\nTeam rule.\n\nMine.\n")
    );

    // Text the set holds already is not added twice.
    let block = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("Mine.\n\n{block}")).unwrap();
    let revision = test.read()["revision"].clone();
    let imported = test.import(json!({ "id": "team" })).unwrap();
    assert_eq!(imported["changed"], true);
    assert_eq!(imported["revision"], revision, "the library did not change");
    assert_eq!(fs::read_to_string(&file).unwrap(), block);

    // The user's text next to a block edited by hand moves only once the
    // user lets the edit go.
    let edited = format!("Mine, again.\n\n{}", with_block("", "Edited.\n"));
    fs::write(&file, &edited).unwrap();
    assert_eq!(
        test.import(json!({ "id": "shared" })),
        Err("agentLibrary.otherInstructions".into())
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    let imported = test
        .import(json!({ "id": "shared", "replace": true }))
        .unwrap();
    assert_eq!(imported["changed"], true);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        with_block("", "Shared rule.\n\nMine, again.\n\nTeam rule.\n\nMine.\n")
    );
}
