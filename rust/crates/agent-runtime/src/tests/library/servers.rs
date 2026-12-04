//! MCP servers of the library: the fields an agent plugin declares it keeps,
//! the values of environment variables and headers, imports from an agent,
//! the groups of items agents hold outside the library, pasted text, and a
//! `library.json` written before these fields.

use super::*;

/// Synthetic values; a test fails if one shows up where values never go.
const SECRET: &str = "test-value-not-real-5c1e";
const HEADER_SECRET: &str = "Bearer test-value-not-real-9d2b";
/// The first bytes of a PNG file, in Base64.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUg==";
const OTHER_KEY: &str = "dev.lithe.test.agents/other";

/// The configuration plugin with `declaration` as its agent's
/// `configuration.mcpServers`.
fn declared(declaration: Value) -> Value {
    let mut manifest = configuration_manifest();
    manifest["agents"][0]["configuration"]["mcpServers"] = declaration;
    manifest
}

/// The `server` of the plugin's last `edit`.
fn last_edit(test: &LibraryTest) -> Value {
    test.harness
        .link
        .calls_of("configuration.edit")
        .last()
        .expect("an edit")["change"]["server"]
        .clone()
}

fn server_state(read: &Value, name: &str) -> (Value, Value) {
    (
        read["states"]["mcpServers"][name][AGENT_KEY].clone(),
        read["stateDetails"]["mcpServers"][name][AGENT_KEY].clone(),
    )
}

fn put(name: &str) -> Value {
    json!({ "category": "mcpServers", "op": "put", "name": name })
}

fn assert_no_values(text: &str, place: &str) {
    assert!(
        !text.contains(SECRET) && !text.contains("test-value-not-real-9d2b"),
        "{place} carries no value"
    );
}

#[test]
fn declared_fields_are_written_and_the_others_reported_unsupported() {
    let fields = json!(["environment", "enabled", "disabledTools"]);
    let test = LibraryTest::with_manifest(
        "library server fields",
        CONFIGURATION_GRANTS,
        declared(json!({ "transports": ["stdio", "http"], "fields": fields })),
    );
    let read = test.read();
    assert_eq!(read["directory"], path_text(&test.library));
    assert_eq!(
        read["agents"][0]["mcpServerSupport"],
        json!({ "transports": ["stdio", "http"], "fields": fields })
    );
    test.save(library_with(
        json!([
            {
                "name": "docs", "transport": "stdio", "command": "docs-mcp",
                "environment": [{ "name": "DOCS_TOKEN", "value": SECRET }],
                "note": "Team docs", "icon": { "type": "image/png", "data": PNG },
                "disabledTools": ["delete_page"],
                "startupTimeoutSeconds": 20, "callTimeoutSeconds": 60
            },
            { "name": "events", "transport": "sse", "url": "https://events.example.test/sse" },
            {
                "name": "remote", "transport": "http", "url": "https://remote.example.test/mcp",
                "headers": [{ "name": "Authorization", "value": HEADER_SECRET }]
            }
        ]),
        json!([]),
    ));
    let read = test.read();
    assert_eq!(
        server_state(&read, "docs"),
        (
            json!("off"),
            json!({ "unsupportedFields": ["startupTimeout", "callTimeout"] })
        )
    );
    assert_eq!(
        server_state(&read, "events"),
        (
            json!("unsupported"),
            json!({ "reason": "agentLibrary.transportUnsupported" })
        )
    );
    assert_eq!(
        server_state(&read, "remote"),
        (
            json!("unsupported"),
            json!({ "reason": "agentLibrary.fieldUnsupported", "unsupportedFields": ["headers"] })
        ),
        "a server whose headers the agent cannot keep would not authenticate"
    );

    assert!(test.apply(put("docs")));
    assert_eq!(
        last_edit(&test),
        json!({
            "name": "docs", "transport": "stdio", "command": "docs-mcp",
            "environment": [{ "name": "DOCS_TOKEN", "value": SECRET }],
            "enabled": true, "disabledTools": ["delete_page"]
        }),
        "the note, the icon and the timeouts the agent does not keep stay in the library"
    );
    assert_eq!(server_state(&test.read(), "docs").0, "on");
    assert_eq!(
        test.refused_change(put("events")),
        "agentLibrary.transportUnsupported"
    );
    assert_eq!(
        test.refused_change(put("remote")),
        "agentLibrary.fieldUnsupported"
    );

    // Switched off, the server is written switched off into an agent that
    // keeps the switch.
    let mut library = test.read()["library"].clone();
    library["mcpServers"][0]["enabled"] = json!(false);
    test.save(library);
    assert_eq!(server_state(&test.read(), "docs").0, "conflict");
    assert!(test.apply(put("docs")));
    assert_eq!(
        read_file(&test.config_file())["servers"]["docs"]["enabled"],
        false
    );
    assert_eq!(server_state(&test.read(), "docs").0, "on");
}

#[test]
fn an_agent_that_keeps_no_switch_gets_no_switched_off_server() {
    let test = LibraryTest::new("library server switch", CONFIGURATION_GRANTS);
    assert_eq!(
        test.read()["agents"][0]["mcpServerSupport"],
        json!({ "transports": ["stdio", "http", "sse"], "fields": [] }),
        "a plugin that declares nothing takes every transport and keeps no further field"
    );
    test.save(library_with(
        json!([
            {
                "name": "docs", "transport": "stdio", "command": "docs-mcp",
                "disabledTools": ["delete_page"], "callTimeoutSeconds": 30
            },
            {
                "name": "paused", "transport": "stdio", "command": "paused-mcp",
                "enabled": false, "pausedAgents": [AGENT_KEY]
            },
            {
                "name": "secret", "transport": "stdio", "command": "secret-mcp",
                "environment": [{ "name": "TOKEN", "value": SECRET }]
            }
        ]),
        json!([]),
    ));
    assert!(test.apply(put("docs")));
    assert_eq!(
        last_edit(&test),
        json!({ "name": "docs", "transport": "stdio", "command": "docs-mcp" })
    );
    assert_eq!(
        server_state(&test.read(), "docs"),
        (
            json!("on"),
            json!({ "unsupportedFields": ["disabledTools", "callTimeout"] })
        ),
        "fields the agent does not keep are not compared"
    );
    let read = test.read();
    assert_eq!(
        server_state(&read, "paused"),
        (
            json!("unsupported"),
            json!({ "reason": "agentLibrary.serverOff", "unsupportedFields": ["enabled"] })
        )
    );
    assert_eq!(
        server_state(&read, "secret").1["reason"],
        "agentLibrary.fieldUnsupported"
    );
    assert_eq!(test.refused_change(put("paused")), "agentLibrary.serverOff");

    // Switching off a server the agent holds: the host takes it out.
    let mut library = read["library"].clone();
    library["mcpServers"][0]["enabled"] = json!(false);
    library["mcpServers"][0]["pausedAgents"] = json!([AGENT_KEY]);
    test.save(library.clone());
    assert_eq!(
        server_state(&test.read(), "docs"),
        (
            json!("conflict"),
            json!({
                "reason": "agentLibrary.serverOff",
                "unsupportedFields": ["enabled", "disabledTools", "callTimeout"]
            })
        )
    );
    assert!(test.apply(json!({ "category": "mcpServers", "op": "remove", "name": "docs" })));
    assert_eq!(server_state(&test.read(), "docs").0, "unsupported");
    library["mcpServers"][0]["enabled"] = json!(true);
    library["mcpServers"][0]
        .as_object_mut()
        .unwrap()
        .remove("pausedAgents");
    test.save(library.clone());
    assert!(test.apply(put("docs")));
    assert_eq!(server_state(&test.read(), "docs").0, "on");

    let invalid = |change: &dyn Fn(&mut Value)| {
        let mut library = library.clone();
        change(&mut library["mcpServers"][0]);
        let revision = test.read()["revision"].clone();
        test.harness.refused(
            "agentLibrary.save",
            json!({ "revision": revision, "library": library }),
        )
    };
    for (change, why) in [
        (
            &(|server: &mut Value| server["pausedAgents"] = json!([AGENT_KEY]))
                as &dyn Fn(&mut Value),
            "only a server switched off has paused agents",
        ),
        (
            &|server: &mut Value| server["icon"] = json!({ "type": "image/jpeg", "data": PNG }),
            "an icon is the type it says",
        ),
        (
            &|server: &mut Value| server["note"] = json!("n".repeat(1025)),
            "a note is at most 1024 characters",
        ),
        (
            &|server: &mut Value| server["startupTimeoutSeconds"] = json!(0),
            "a timeout is at least a second",
        ),
        (
            &|server: &mut Value| server["disabledTools"] = json!(["a", "a"]),
            "a tool is left out once",
        ),
        (
            &|server: &mut Value| server["headers"] = json!([{ "name": "X", "value": "x" }]),
            "a stdio server has no headers",
        ),
    ] {
        assert_eq!(invalid(change), "agentLibrary.invalidLibrary", "{why}");
    }
}

#[test]
fn values_are_kept_by_saves_and_never_answered_or_logged() {
    let test = LibraryTest::with_manifest(
        "library server values",
        CONFIGURATION_GRANTS,
        declared(json!({ "fields": ["environment", "headers"] })),
    );
    let ((), logs) = capture::run(false, || {
        test.save(library_with(
            json!([
                {
                    "name": "docs", "transport": "stdio", "command": "docs-mcp",
                    "environment": [{ "name": "DOCS_TOKEN", "value": SECRET }]
                },
                {
                    "name": "remote", "transport": "http", "url": "https://remote.example.test/mcp",
                    "headers": [{ "name": "Authorization", "value": HEADER_SECRET }]
                }
            ]),
            json!([]),
        ));
        let read = test.read();
        assert_no_values(&read.to_string(), "a read");
        assert_eq!(
            read["library"]["mcpServers"][0]["environment"],
            json!([{ "name": "DOCS_TOKEN", "valueSet": true }])
        );

        // A save of what was read keeps each value; a renamed server names
        // the name it had.
        let mut library = read["library"].clone();
        library["mcpServers"][0]["name"] = json!("docs-renamed");
        library["mcpServers"][0]["renamedFrom"] = json!("docs");
        library["mcpServers"][0]["environment"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "EMPTY" }));
        test.save(library.clone());
        let read = test.read();
        assert_eq!(
            read["library"]["mcpServers"][0]["environment"],
            json!([{ "name": "DOCS_TOKEN", "valueSet": true }, { "name": "EMPTY", "valueSet": false }])
        );
        assert!(read["library"]["mcpServers"][0]
            .get("renamedFrom")
            .is_none());
        assert_eq!(
            test.refused_change(put("docs-renamed")),
            "agentLibrary.valueMissing"
        );
        assert_eq!(
            server_state(&read, "docs-renamed"),
            (
                json!("unsupported"),
                json!({ "reason": "agentLibrary.valueMissing" })
            )
        );
        let mut library = read["library"].clone();
        library["mcpServers"][0]["environment"]
            .as_array_mut()
            .unwrap()
            .pop();
        test.save(library);
        assert!(test.apply(put("docs-renamed")));
        assert_eq!(
            last_edit(&test)["environment"],
            json!([{ "name": "DOCS_TOKEN", "value": SECRET }])
        );
        assert!(test.apply(put("remote")));
        assert_eq!(
            last_edit(&test)["headers"],
            json!([{ "name": "Authorization", "value": HEADER_SECRET }])
        );
        let read = test.read();
        assert_eq!(server_state(&read, "docs-renamed").0, "on");
        assert_eq!(server_state(&read, "remote").0, "on");
        assert_eq!(
            read["agents"][0]["mcpServers"][0]["environment"],
            json!([{ "name": "DOCS_TOKEN", "valueSet": true }])
        );
        assert_no_values(&read.to_string(), "a read of an agent holding values");

        // Refusals never quote a value, whatever the decoder would say.
        let revision = read["revision"].clone();
        for server in [
            json!({
                "name": "x", "transport": "stdio", "command": "x",
                "environment": [{ "name": "T", "value": SECRET }],
                "startupTimeoutSeconds": SECRET
            }),
            json!({
                "name": "x", "transport": "http", "url": "https://x.example.test/mcp",
                "headers": [{ "name": "X", "value": format!("line\n{HEADER_SECRET}") }]
            }),
        ] {
            let refusal = test
                .harness
                .runtime
                .execute(
                    "agentLibrary.save",
                    json!({ "revision": revision, "library": { "mcpServers": [server] } }),
                )
                .unwrap_err();
            assert_no_values(&format!("{refusal:?}"), "a refusal");
        }
        let pasted = test
            .harness
            .runtime
            .execute(
                "agentLibrary.parseServers",
                json!({ "text": 5, "secret": SECRET }),
            )
            .unwrap_err();
        assert_no_values(&format!("{pasted:?}"), "a refused paste");
    });
    assert!(logs
        .iter()
        .any(|log| log.event == "agent.library.change_applied"));
    assert_no_values(&format!("{logs:?}"), "the log");

    let file = test.library.join("library.json");
    let stored = fs::read_to_string(&file).unwrap();
    assert!(
        stored.contains(SECRET) && stored.contains(HEADER_SECRET),
        "the library keeps the values"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode(&file) & 0o077, 0, "the file is the owner's only");
        assert_eq!(mode(&test.library) & 0o077, 0, "so is its directory");
    }
}

#[test]
fn an_agent_server_is_imported_with_its_values() {
    let test = LibraryTest::with_manifest(
        "library server import",
        CONFIGURATION_GRANTS,
        declared(json!({ "fields": ["environment", "headers"] })),
    );
    fs::write(
        test.config_file(),
        serde_json::to_vec(&json!({ "servers": {
            "gh": {
                "transport": "stdio", "command": "gh-mcp",
                "environment": [{ "name": "GH_TOKEN", "value": SECRET }],
                "disabledTools": ["delete_repo"]
            },
            "names-only": { "transport": "stdio", "command": "names-mcp", "environmentNames": ["API_KEY"] },
            "zero": { "transport": "stdio", "command": "zero-mcp", "startupTimeoutSeconds": 0 },
            "plugin-tools": {
                "transport": "http", "url": "https://tools.example.test/mcp",
                "origin": "agent", "provider": "sample-plugin"
            }
        }}))
        .unwrap(),
    )
    .unwrap();
    let read = test.read();
    assert_no_values(&read.to_string(), "a read");
    let rows = &read["agents"][0]["mcpServers"];
    assert_eq!(
        rows[0]["environment"],
        json!([{ "name": "GH_TOKEN", "valueSet": true }])
    );
    assert_eq!(
        rows[1]["environment"],
        json!([{ "name": "API_KEY", "valueSet": false }]),
        "a plugin may still report names alone"
    );
    let found = &read["found"]["mcpServers"];
    assert_eq!(
        found[0],
        json!({
            "name": "gh",
            "copies": [{ "agent": AGENT_KEY, "index": 0, "variant": 0 }],
            "variants": 1, "inLibrary": false, "importable": true, "importFrom": AGENT_KEY
        })
    );
    assert_eq!(found[1]["valuesMissing"], true);
    assert_eq!(
        (found[2]["importable"].clone(), found[2]["reason"].clone()),
        (json!(false), json!("agentLibrary.invalidLibrary"))
    );
    assert_eq!(
        found[3]["importFrom"], AGENT_KEY,
        "what a CLI installed may be imported too"
    );

    let import = |name: &str, revision: &Value| json!({ "category": "mcpServers", "op": "import", "name": name, "revision": revision });
    let answer = test.harness.run(
        "agentLibrary.apply",
        json!({ "agent": AGENT_KEY, "change": import("gh", &read["revision"]) }),
    );
    assert_eq!(answer["changed"], true);
    let read = test.read();
    assert_eq!(answer["revision"], read["revision"]);
    assert_eq!(
        read["library"]["mcpServers"],
        json!([{
            "name": "gh", "transport": "stdio", "command": "gh-mcp",
            "environment": [{ "name": "GH_TOKEN", "valueSet": true }],
            "disabledTools": ["delete_repo"]
        }])
    );
    assert!(fs::read_to_string(test.library.join("library.json"))
        .unwrap()
        .contains(SECRET));
    assert_eq!(
        server_state(&read, "gh"),
        (
            json!("on"),
            json!({ "unsupportedFields": ["disabledTools"] })
        )
    );
    assert!(read["found"]["mcpServers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|group| group["name"] != "gh"));
    assert!(test.harness.link.calls_of("configuration.edit").is_empty());

    let revision = read["revision"].clone();
    assert_eq!(
        test.refused_change(import("gh", &revision)),
        "agentLibrary.serverExists"
    );
    assert_eq!(
        test.refused_change(import("absent", &revision)),
        "agentLibrary.notInAgent"
    );
    assert_eq!(
        test.refused_change(import("zero", &revision)),
        "agentLibrary.invalidLibrary"
    );
    assert_eq!(
        test.refused_change(import("names-only", &json!("stale"))),
        "agentLibrary.revisionChanged"
    );
    assert_eq!(
        test.refused_change(
            json!({ "category": "mcpServers", "op": "import", "name": "names-only" })
        ),
        "agentLibrary.invalidChange"
    );
    assert!(test.apply(import("names-only", &revision)));
    assert_eq!(
        server_state(&test.read(), "names-only"),
        (
            json!("conflict"),
            json!({ "reason": "agentLibrary.valueMissing" })
        ),
        "the user gives the value before the library's server can replace the agent's"
    );

    let full: Vec<Value> = (0..256)
        .map(|index| json!({ "name": format!("s{index}"), "transport": "stdio", "command": "s" }))
        .collect();
    test.save(library_with(json!(full), json!([])));
    let read = test.read();
    assert_eq!(
        read["found"]["mcpServers"][0]["reason"],
        "agentLibrary.libraryFull"
    );
    assert_eq!(
        test.refused_change(import("gh", &read["revision"])),
        "agentLibrary.libraryFull"
    );

    fs::write(
        test.config_file(),
        br#"{"servers":{"both":{"transport":"stdio","command":"x","environment":[{"name":"A"}],"environmentNames":["B"]}}}"#,
    )
    .unwrap();
    assert_eq!(
        test.read()["agents"][0]["readError"],
        "agentLibrary.invalidSnapshot",
        "variables come as one list or the other"
    );
}

/// The configuration plugin with a second agent, `other`, whose files are
/// under `~/.other`.
fn two_agents() -> Value {
    let mut manifest = declared(json!({ "fields": ["environment"] }));
    let mut other = manifest["agents"][0].clone();
    other["id"] = json!("other");
    other["displayName"] = json!("Other Agent");
    other.as_object_mut().unwrap().remove("sessionSources");
    other["configuration"] = json!({
        "skills": { "roots": ["${userHome}/.other/skills"] },
        "files": [{ "id": "main", "roots": ["${userHome}/.other/config.json"] }],
        "read": "configuration.read",
        "edit": "configuration.edit",
        "mcpServers": { "fields": ["environment"] }
    });
    manifest["agents"].as_array_mut().unwrap().push(other);
    manifest["activationEvents"]
        .as_array_mut()
        .unwrap()
        .push(json!("onAgent:other"));
    manifest
}

fn write_skill(directory: &Path, text: &str) {
    fs::create_dir_all(directory).unwrap();
    fs::write(directory.join("SKILL.md"), text).unwrap();
}

#[test]
fn items_outside_the_library_are_grouped_with_their_differences() {
    let test = LibraryTest::with_manifest("library found", CONFIGURATION_GRANTS, two_agents());
    let other = test.home.join(".other");
    fs::create_dir_all(&other).unwrap();
    fs::write(
        test.config_file(),
        serde_json::to_vec(&json!({
            "servers": { "shared": { "transport": "stdio", "command": "shared-mcp", "args": ["--a"] } },
            "extraServers": [{
                "name": "shared", "transport": "stdio", "command": "shared-mcp", "args": ["--b"],
                "origin": "agent", "provider": "sample-plugin"
            }],
            "hooks": [{ "event": "Stop", "command": "notify" }]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        other.join("config.json"),
        serde_json::to_vec(&json!({
            "servers": {
                "shared": { "transport": "stdio", "command": "shared-mcp", "args": ["--a"] },
                "kept": { "transport": "stdio", "command": "agent-kept" }
            },
            "hooks": [
                { "event": "Stop", "command": "notify" },
                { "event": "PreToolUse", "command": "guard", "matcher": "Write" }
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    test.save(library_with(
        json!([{ "name": "kept", "transport": "stdio", "command": "library-kept" }]),
        json!([]),
    ));
    let source = test.harness.dir.path().join("source").join("lint");
    write_skill(&source, "---\nname: lint\n---\nLibrary lint\n");
    test.harness.run(
        "agentLibrary.importSkill",
        json!({ "directory": path_text(&source) }),
    );
    let sample_skills = test.home.join(".sample").join("skills");
    let other_skills = other.join("skills");
    write_skill(
        &sample_skills.join("lint"),
        "---\nname: lint\n---\nLibrary lint\n",
    );
    write_skill(
        &other_skills.join("lint"),
        "---\nname: lint\n---\nOther lint\n",
    );
    write_skill(&sample_skills.join("review"), "---\nname: review\n---\nA\n");
    write_skill(&other_skills.join("review"), "---\nname: review\n---\nB\n");
    // A library skill of the name in another case takes it as well.
    let format = test.harness.dir.path().join("source").join("Format");
    write_skill(&format, "---\nname: Format\n---\nLibrary format\n");
    test.harness.run(
        "agentLibrary.importSkill",
        json!({ "directory": path_text(&format) }),
    );
    write_skill(
        &sample_skills.join("format"),
        "---\nname: format\n---\nOwn\n",
    );

    // Agents come in the catalog's order, `other` before `sample`.
    let found = test.read()["found"].clone();
    assert_eq!(
        found["mcpServers"],
        json!([
            {
                "name": "shared",
                "copies": [
                    { "agent": OTHER_KEY, "index": 0, "variant": 0 },
                    { "agent": AGENT_KEY, "index": 0, "variant": 0 },
                    { "agent": AGENT_KEY, "index": 1, "variant": 1 }
                ],
                "variants": 2, "inLibrary": false, "importable": true, "importFrom": OTHER_KEY
            },
            {
                "name": "kept",
                "copies": [{ "agent": OTHER_KEY, "index": 1, "variant": 0, "differsFromLibrary": true }],
                "variants": 1, "inLibrary": true, "importable": false,
                "reason": "agentLibrary.serverExists"
            }
        ])
    );
    assert_eq!(
        found["hooks"],
        json!([
            {
                "event": "Stop", "command": "notify",
                "copies": [{ "agent": OTHER_KEY, "index": 0 }, { "agent": AGENT_KEY, "index": 0 }],
                "importable": true
            },
            {
                "event": "PreToolUse", "command": "guard", "matcher": "Write",
                "copies": [{ "agent": OTHER_KEY, "index": 1 }],
                "importable": true
            }
        ])
    );
    let skill = |name: &str| {
        found["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["name"] == name)
            .unwrap_or_else(|| panic!("a group for {name}"))
            .clone()
    };
    let without_index = |group: &Value| -> Vec<Value> {
        group["copies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|copy| {
                let mut copy = copy.clone();
                copy.as_object_mut().unwrap().remove("index");
                copy
            })
            .collect()
    };
    let lint = skill("lint");
    assert_eq!(
        without_index(&lint),
        vec![
            json!({ "agent": OTHER_KEY, "source": "skills", "variant": 0, "differsFromLibrary": true }),
            json!({ "agent": AGENT_KEY, "source": "skills", "variant": 1, "differsFromLibrary": false })
        ]
    );
    assert_eq!(
        (lint["inLibrary"].clone(), lint["reason"].clone()),
        (json!(true), json!("agentLibrary.skillExists"))
    );
    let review = skill("review");
    assert_eq!(review["variants"], 2);
    assert_eq!(review["importFrom"], OTHER_KEY);
    let provided = skill("provided-skill");
    assert_eq!(
        without_index(&provided),
        vec![
            json!({ "agent": OTHER_KEY, "source": "providedSkills", "variant": 0 }),
            json!({ "agent": AGENT_KEY, "source": "providedSkills", "variant": 0 })
        ]
    );
    assert_eq!(provided["reason"], "agentLibrary.notOwnSkill");
    let format = skill("format");
    assert_eq!(
        (
            format["inLibrary"].clone(),
            format["importable"].clone(),
            format["reason"].clone()
        ),
        (
            json!(false),
            json!(false),
            json!("agentLibrary.skillExists")
        )
    );
}

#[test]
fn pasted_text_reads_in_the_common_shapes() {
    let test = LibraryTest::new("library paste", CONFIGURATION_GRANTS);
    let parse = |text: &str| {
        test.harness
            .run("agentLibrary.parseServers", json!({ "text": text }))
    };
    let pasted = parse(&format!(
        r#"{{
  // Servers of a desktop client.
  "mcpServers": {{
    "github": {{ "command": "npx", "args": ["-y", "github-mcp"], "env": {{ "GITHUB_TOKEN": "{SECRET}", "PORT": 8080 }}, }},
    /* A remote one. */
    "remote": {{ "type": "http", "url": "https://remote.example.test/mcp", "headers": {{ "Authorization": "{HEADER_SECRET}" }} }},
    "events": {{ "url": "https://events.example.test/sse?x=1" }},
    "off": {{ "command": "off-mcp", "disabled": true, "disabledTools": ["write"] }},
  }},
}}"#
    ));
    assert_eq!(
        pasted,
        json!({
            "servers": [
                {
                    "name": "github", "transport": "stdio", "command": "npx", "args": ["-y", "github-mcp"],
                    "environment": [{ "name": "GITHUB_TOKEN", "value": SECRET }, { "name": "PORT", "value": "8080" }]
                },
                {
                    "name": "remote", "transport": "http", "url": "https://remote.example.test/mcp",
                    "headers": [{ "name": "Authorization", "value": HEADER_SECRET }]
                },
                { "name": "events", "transport": "sse", "url": "https://events.example.test/sse?x=1" },
                { "name": "off", "transport": "stdio", "command": "off-mcp", "enabled": false, "disabledTools": ["write"] }
            ],
            "problems": []
        })
    );
    let shapes = [
        (
            r#"{"servers": {"fs": {"type": "stdio", "command": "fs-mcp"}}}"#,
            json!([{ "name": "fs", "transport": "stdio", "command": "fs-mcp" }]),
        ),
        (
            r#"{"context_servers": {"z": {"command": {"path": "z-mcp", "args": ["--x"], "env": {"A": "1"}}}}}"#,
            json!([{
                "name": "z", "transport": "stdio", "command": "z-mcp", "args": ["--x"],
                "environment": [{ "name": "A", "value": "1" }]
            }]),
        ),
        (
            r#"{"mcp": {"local": {"type": "local", "command": ["l-mcp", "--y"], "environment": {"B": true}, "enabled": false},
                        "far": {"type": "remote", "url": "https://far.example.test/mcp"}}}"#,
            json!([
                {
                    "name": "local", "transport": "stdio", "command": "l-mcp", "args": ["--y"],
                    "environment": [{ "name": "B", "value": "true" }], "enabled": false
                },
                { "name": "far", "transport": "http", "url": "https://far.example.test/mcp" }
            ]),
        ),
        (
            r#"{"mcp": {"servers": {"v": {"url": "https://v.example.test/mcp"}}}}"#,
            json!([{ "name": "v", "transport": "http", "url": "https://v.example.test/mcp" }]),
        ),
        (
            r#"{"mcpServers": {"g": {"httpUrl": "https://g.example.test/sse", "excludeTools": ["t"], "startup_timeout_sec": 9}}}"#,
            json!([{
                "name": "g", "transport": "http", "url": "https://g.example.test/sse",
                "disabledTools": ["t"], "startupTimeoutSeconds": 9
            }]),
        ),
        (
            r#"{"command": "solo-mcp", "description": "One server"}"#,
            json!([{ "transport": "stdio", "command": "solo-mcp", "note": "One server" }]),
        ),
        (
            "\"frag\": {\"command\": \"frag-mcp\"},",
            json!([{ "name": "frag", "transport": "stdio", "command": "frag-mcp" }]),
        ),
        (
            r#"{"ws": {"serverUrl": "https://ws.example.test/mcp"}}"#,
            json!([{ "name": "ws", "transport": "http", "url": "https://ws.example.test/mcp" }]),
        ),
    ];
    for (text, servers) in shapes {
        assert_eq!(
            parse(text),
            json!({ "servers": servers, "problems": [] }),
            "{text}"
        );
    }

    assert_eq!(
        parse(
            r#"{"mcpServers": {"bad": {"args": []}, "neg": {"command": "x", "startupTimeoutSeconds": -1},
               " pad": {"command": "x"}, "a/b": 5, "web": {"url": "ftp://x"}}}"#
        ),
        json!({
            "servers": [],
            "problems": [
                { "reason": "noCommandOrUrl", "path": "/mcpServers/bad" },
                { "reason": "invalidField", "path": "/mcpServers/neg", "field": "startupTimeoutSeconds" },
                { "reason": "invalidName", "path": "/mcpServers/ pad" },
                { "reason": "noCommandOrUrl", "path": "/mcpServers/a~1b" },
                { "reason": "invalidField", "path": "/mcpServers/web", "field": "url" }
            ]
        })
    );
    assert_eq!(
        parse(
            r#"[{"name": "a", "command": "a"}, {"name": "a", "command": "b"}, {"command": "c"}]"#
        ),
        json!({
            "servers": [
                { "name": "a", "transport": "stdio", "command": "a" },
                { "transport": "stdio", "command": "c" }
            ],
            "problems": [{ "reason": "duplicateName", "path": "/1" }]
        })
    );
    // The column counts characters: `é` is one, though two bytes.
    assert_eq!(
        parse("{\n  /* é */ \"mcpServers\": {\n    \"x\": { \"command\": \"é\" \"y\" }\n  }\n}")
            ["problems"],
        json!([{ "reason": "syntax", "line": 3, "column": 27 }])
    );
    assert_eq!(
        parse("{\"mcpServers\": {")["problems"],
        json!([{ "reason": "end", "line": 1, "column": 16 }])
    );
    assert_eq!(
        parse(r#"{"theme": "dark"}"#),
        json!({ "servers": [], "problems": [{ "reason": "noServers" }] })
    );
    let many: serde_json::Map<String, Value> = (0..257)
        .map(|index| (format!("s{index}"), json!({ "command": "s" })))
        .collect();
    let answer = parse(&json!({ "mcpServers": many }).to_string());
    assert_eq!(answer["servers"].as_array().unwrap().len(), 256);
    assert_eq!(answer["problems"], json!([{ "reason": "tooMany" }]));
    assert_eq!(
        test.harness.refused(
            "agentLibrary.parseServers",
            json!({ "text": " ".repeat(256 * 1024 + 1) }),
        ),
        "agentLibrary.textTooLarge"
    );
    assert!(
        !test.library.join("library.json").exists(),
        "parsing saves nothing"
    );
}

#[test]
fn a_library_file_from_before_the_new_fields_reads_and_saves_owner_only() {
    let test = LibraryTest::new("library upgrade", CONFIGURATION_GRANTS);
    fs::create_dir_all(&test.library).unwrap();
    let file = test.library.join("library.json");
    let servers = json!([
        { "name": "docs", "transport": "stdio", "command": "docs-mcp", "args": ["--stdio"] },
        { "name": "web", "transport": "http", "url": "https://web.example.test/mcp" }
    ]);
    fs::write(
        &file,
        serde_json::to_vec(
            &json!({ "version": 0, "library": { "mcpServers": servers, "hooks": [] } }),
        )
        .unwrap(),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let read = test.read();
    assert_eq!(read["library"]["mcpServers"], servers);
    assert_eq!(server_state(&read, "docs").0, "off");
    test.save(read["library"].clone());
    assert_eq!(test.read()["library"]["mcpServers"], servers);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o077,
            0,
            "the first save makes the file the owner's only"
        );
    }

    fs::write(
        &file,
        br#"{"version":0,"library":{"mcpServers":[{"name":"docs","transport":"stdio","command":"x","renamedFrom":"old"}]}}"#,
    )
    .unwrap();
    assert_eq!(
        test.harness.refused("agentLibrary.read", json!({})),
        "agentLibrary.invalidLibraryFile",
        "only a save names a server's old name"
    );
}
