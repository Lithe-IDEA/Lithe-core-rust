use super::*;
use serde_json::json;

fn agent(value: Value) -> AgentDeclaration {
    serde_json::from_value(value).expect("agent declaration decodes")
}

fn sample() -> Value {
    json!({
        "id": "sample",
        "displayName": "Sample Agent",
        "tool": "sample-cli",
        "native": { "function": "agent.launch" },
        "terminal": { "arguments": [] },
        "update": { "arguments": ["update"] },
        "sessionSources": [{
            "id": "projects",
            "roots": ["${env:SAMPLE_HOME}/sessions", "${userHome}/.sample/sessions"],
            "include": ["**/*.jsonl"],
            "format": "jsonLines",
            "scan": "sessions.scan",
            "read": "sessions.read"
        }]
    })
}

fn tools() -> BTreeSet<String> {
    BTreeSet::from(["sample-cli".to_string()])
}

fn check(agents: &mut [AgentDeclaration], has_backend: bool) -> Validation<()> {
    let required_tools = tools();
    validate_declarations(
        agents,
        &DeclarationContext {
            required_tools: &required_tools,
            has_backend,
        },
    )
}

fn rejected_field(value: Value, has_backend: bool) -> String {
    let error = check(&mut [agent(value)], has_backend).expect_err("declaration is refused");
    assert_eq!(error.code, "plugin.manifest.invalid");
    error.field.expect("rejection names a field")
}

#[test]
fn conversion_is_optional_strict_and_visible_before_installation() {
    let mut value = sample();
    let review = |value| {
        programs(&agent(value))
            .into_iter()
            .find(|p| p["kind"] == "agentSessions")
            .unwrap()
    };
    assert!(review(value.clone()).get("convert").is_none());
    for invalid in [json!(null), json!(true), json!({})] {
        value["sessionSources"][0]["convert"] = invalid;
        assert!(serde_json::from_value::<AgentDeclaration>(value.clone()).is_err());
    }
    value["sessionSources"][0]["convert"] = json!("bad..name");
    assert_eq!(
        rejected_field(value.clone(), true),
        "agents[0].sessionSources[0].convert"
    );
    value["sessionSources"][0]["convert"] = json!("sessions.convert");
    check(&mut [agent(value.clone())], true).unwrap();
    assert_eq!(review(value)["convert"], "sessions.convert");
}

#[test]
fn paging_requires_a_converter_and_an_explicit_boolean() {
    let mut value = sample();
    for flag in [false, true] {
        value["sessionSources"][0]["paged"] = json!(flag);
        assert_eq!(
            rejected_field(value.clone(), true),
            "agents[0].sessionSources[0].paged"
        );
    }
    value["sessionSources"][0]["convert"] = json!("sessions.convert");
    for flag in [json!(null), json!(1), json!("true")] {
        value["sessionSources"][0]["paged"] = flag;
        assert!(serde_json::from_value::<AgentDeclaration>(value.clone()).is_err());
    }
    for flag in [false, true] {
        value["sessionSources"][0]["paged"] = json!(flag);
        let mut declaration = agent(value.clone());
        check(std::slice::from_mut(&mut declaration), true).unwrap();
        assert_eq!(declaration.session_sources[0].paged, Some(flag));
        let review = programs(&declaration)
            .into_iter()
            .find(|p| p["kind"] == "agentSessions")
            .unwrap();
        assert_eq!(review.get("paged"), flag.then_some(&Value::Bool(true)));
    }
}

#[test]
fn accepts_a_complete_agent_and_sorts_by_id() {
    let mut second = sample();
    second["id"] = json!("another");
    let mut agents = [agent(sample()), agent(second)];
    check(&mut agents, true).expect("agents validate");
    assert_eq!(agents[0].id, "another");
    assert_eq!(activation_event(&agents[1]), "onAgent:sample");
    assert!(uses_backend(&agents));
    assert!(has_native(&agents));
}

#[test]
fn rejects_unknown_fields() {
    let mut value = sample();
    value["environment"] = json!({});
    assert!(serde_json::from_value::<AgentDeclaration>(value).is_err());
}

#[test]
fn tool_must_be_a_required_tool() {
    let mut value = sample();
    value["tool"] = json!("other-cli");
    assert_eq!(rejected_field(value, true), "agents[0].tool");
}

#[test]
fn an_agent_declares_at_least_one_form() {
    let value = json!({ "id": "sample", "displayName": "Sample", "tool": "sample-cli" });
    assert_eq!(rejected_field(value, true), "agents[0]");
}

#[test]
fn native_sessions_and_sources_need_a_backend() {
    assert_eq!(rejected_field(sample(), false), "agents[0]");
    let terminal_only = json!({
        "id": "sample",
        "displayName": "Sample",
        "tool": "sample-cli",
        "terminal": { "arguments": ["--interactive"] }
    });
    check(&mut [agent(terminal_only)], false).expect("terminal agents need no backend");
}

#[test]
fn duplicate_ids_are_refused() {
    let mut agents = [agent(sample()), agent(sample())];
    let error = check(&mut agents, true).expect_err("duplicate is refused");
    assert_eq!(error.field.as_deref(), Some("agents[1].id"));
}

#[test]
fn launch_timeout_is_bounded() {
    let mut value = sample();
    value["native"]["timeoutMilliseconds"] = json!(500);
    assert_eq!(
        rejected_field(value, true),
        "agents[0].native.timeoutMilliseconds"
    );
    let native: NativeDeclaration =
        serde_json::from_value(json!({ "function": "agent.launch" })).unwrap();
    assert_eq!(
        native.timeout_milliseconds(),
        DEFAULT_LAUNCH_TIMEOUT_MILLISECONDS
    );
}

#[test]
fn update_runs_the_tool_with_arguments() {
    let mut empty = sample();
    empty["update"] = json!({ "arguments": [] });
    assert_eq!(rejected_field(empty, true), "agents[0].update.arguments");

    let mut installer = sample();
    installer["update"] = json!({ "installer": "sample-installer" });
    assert!(serde_json::from_value::<AgentDeclaration>(installer).is_err());
}

#[test]
fn parser_version_is_optional_and_positive() {
    let mut value = sample();
    assert!(agent(value.clone()).session_sources[0]
        .parser_version
        .is_none());
    for invalid in [
        json!(0),
        json!(-1),
        json!(1.5),
        json!(null),
        json!(4294967296u64),
    ] {
        value["sessionSources"][0]["parserVersion"] = invalid;
        assert!(serde_json::from_value::<AgentDeclaration>(value.clone()).is_err());
    }
    for (literal, version) in [
        ("2", 2),
        ("1.0", 1),
        ("2e1", 20),
        ("4294967295.0", u32::MAX),
    ] {
        value["sessionSources"][0]["parserVersion"] = serde_json::from_str(literal).unwrap();
        let mut declaration = agent(value.clone());
        check(std::slice::from_mut(&mut declaration), true).unwrap();
        assert_eq!(
            declaration.session_sources[0].parser_version.unwrap().get(),
            version
        );
    }
}

#[test]
fn roots_start_with_a_variable_and_stay_relative() {
    for root in [
        "/etc/sessions",
        "${userHome}/../other",
        "${env:lower}/x",
        "${userHome}x",
        "${userHome}/${env:HOME}",
        "~/sessions",
    ] {
        let mut value = sample();
        value["sessionSources"][0]["roots"] = json!([root]);
        assert_eq!(
            rejected_field(value, true),
            "agents[0].sessionSources[0].roots[0]",
            "{root} is refused"
        );
    }
}

#[test]
fn include_patterns_are_relative_globs() {
    for pattern in ["/abs/*.jsonl", "../*.jsonl", "a[", ""] {
        let mut value = sample();
        value["sessionSources"][0]["include"] = json!([pattern]);
        assert_eq!(
            rejected_field(value, true),
            "agents[0].sessionSources[0].include[0]",
            "{pattern} is refused"
        );
    }
}

#[test]
fn resolves_the_first_root_with_a_value() {
    let source = &agent(sample()).session_sources[0];
    let unset = BTreeMap::new();
    assert_eq!(
        resolve_root(&source.roots, "/home/user", &unset),
        Some(PathBuf::from("/home/user/.sample/sessions"))
    );
    let set = BTreeMap::from([("SAMPLE_HOME".to_string(), "/data/sample".to_string())]);
    assert_eq!(
        resolve_root(&source.roots, "/home/user", &set),
        Some(PathBuf::from("/data/sample/sessions"))
    );
    let relative = BTreeMap::from([("SAMPLE_HOME".to_string(), "relative".to_string())]);
    assert_eq!(
        resolve_root(&source.roots, "/home/user", &relative),
        Some(PathBuf::from("/home/user/.sample/sessions"))
    );
    assert_eq!(
        root_variables(&agent(sample())),
        BTreeSet::from(["SAMPLE_HOME".to_string()])
    );
}

#[test]
fn launch_answer_runs_only_the_agent_tool() {
    let declaration = agent(sample());
    let launch = decode_native_launch(
        &declaration,
        json!({ "executable": { "kind": "tool", "tool": "sample-cli" }, "arguments": ["-p"] }),
    )
    .expect("own tool is accepted");
    assert_eq!(launch.arguments, vec!["-p".to_string()]);

    let other = decode_native_launch(
        &declaration,
        json!({ "executable": { "kind": "tool", "tool": "other" } }),
    )
    .expect_err("another tool is refused");
    assert_eq!(other.code, "plugin.agents.undeclaredTool");

    let packaged = decode_native_launch(
        &declaration,
        json!({ "executable": { "kind": "packaged", "path": "bin/cli" } }),
    )
    .expect_err("packaged executables are refused");
    assert_eq!(packaged.code, "plugin.agents.invalidLaunch");

    let environment = decode_native_launch(
        &declaration,
        json!({
            "executable": { "kind": "tool", "tool": "sample-cli" },
            "environment": { "ANTHROPIC_BASE_URL": "http://proxy" }
        }),
    )
    .expect_err("environment is refused");
    assert_eq!(environment.code, "plugin.agents.launchEnvironment");

    let oversized = decode_native_launch(
        &declaration,
        json!({
            "executable": { "kind": "tool", "tool": "sample-cli" },
            "arguments": ["x".repeat(MAX_LAUNCH_ARGUMENT_BYTES + 1)]
        }),
    )
    .expect_err("oversized argument is refused");
    assert_eq!(oversized.code, "plugin.agents.invalidLaunch");
}

#[test]
fn catalog_entry_hides_session_functions() {
    let entry = catalog_entry("dev.lithe.test.agents", &agent(sample()), &[]);
    assert_eq!(entry["modes"], json!(["native"]));
    assert_eq!(entry["forms"], json!(["conversation", "terminal"]));
    assert_eq!(entry["readsSessions"], json!(true));
    assert_eq!(entry["sessionRootVariables"], json!(["SAMPLE_HOME"]));
    assert!(entry.get("sessionSources").is_none());
    assert!(entry.get("native").is_none());
    assert!(entry.get("imageTypes").is_none());
}

#[test]
fn image_types_are_distinct_known_types_and_reach_the_catalog() {
    let mut value = sample();
    value["native"]["imageTypes"] = json!(["image/png", "image/webp"]);
    let mut agents = [agent(value.clone())];
    check(&mut agents, true).expect("image types validate");
    let entry = catalog_entry("dev.lithe.test.agents", &agents[0], &[]);
    assert_eq!(entry["imageTypes"], json!(["image/png", "image/webp"]));

    for types in [
        json!(["image/png", "image/png"]),
        json!(["image/svg+xml"]),
        json!(["IMAGE/PNG"]),
    ] {
        let mut refused = value.clone();
        refused["native"]["imageTypes"] = types;
        assert_eq!(rejected_field(refused, true), "agents[0].native.imageTypes");
    }
}

#[test]
fn launch_params_carry_resume_only_when_given() {
    assert_eq!(
        launch_params("sample", "/work", None),
        json!({ "agentID": "sample", "cwd": "/work" })
    );
    assert_eq!(
        launch_params("sample", "/work", Some("abc"))["resume"],
        json!("abc")
    );
}

fn configured() -> Value {
    let mut value = sample();
    value["configuration"] = json!({
        "instructions": { "roots": ["${userHome}/.sample/INSTRUCTIONS.md"] },
        "skills": { "roots": ["${env:SAMPLE_CONFIG}/skills", "${userHome}/.sample/skills"] },
        "files": [
            { "id": "settings", "roots": ["${userHome}/.sample/settings.json"] },
            { "id": "servers", "roots": ["${userHome}/.sample.json"] }
        ],
        "read": "configuration.read",
        "edit": "configuration.edit"
    });
    value
}

#[test]
fn accepts_configuration_and_reports_it() {
    let mut agents = [agent(configured())];
    check(&mut agents, true).expect("configuration validates");
    assert!(has_configuration(&agents));
    assert!(!has_configuration(&[agent(sample())]));
    assert_eq!(
        root_variables(&agents[0]),
        BTreeSet::from(["SAMPLE_CONFIG".to_string(), "SAMPLE_HOME".to_string()])
    );

    let entry = catalog_entry("dev.lithe.test.agents", &agents[0], &[]);
    assert_eq!(
        entry["configuration"],
        json!({
            "instructions": true,
            "skills": true,
            "files": true,
            "editable": true,
            "mcpServers": { "transports": ["stdio", "http", "sse"], "fields": [] }
        })
    );
    assert!(entry["configuration"].get("read").is_none());

    let programs = programs(&agents[0]);
    let program = programs
        .iter()
        .find(|program| program["kind"] == "agentConfiguration")
        .expect("configuration is in the install review");
    assert_eq!(program["files"][0]["id"], "settings");
    assert_eq!(program["editable"], true);
    assert_eq!(program["skills"][1], "${userHome}/.sample/skills");
}

#[test]
fn configuration_files_need_a_backend() {
    let mut value = configured();
    value.as_object_mut().unwrap().remove("native");
    value.as_object_mut().unwrap().remove("sessionSources");
    assert!(agent(value.clone()).needs_backend());
    assert_eq!(rejected_field(value.clone(), false), "agents[0]");

    let configuration = value["configuration"].as_object_mut().unwrap();
    for field in ["files", "read", "edit"] {
        configuration.remove(field);
    }
    assert!(!agent(value.clone()).needs_backend());
    check(&mut [agent(value)], false).expect("instructions and skills need no backend");
}

#[test]
fn configuration_is_bounded_and_consistent() {
    let cases: [(&str, Value, &str); 9] = [
        ("empty", json!({}), "agents[0].configuration"),
        (
            "a root without a file name",
            json!({ "instructions": { "roots": ["${userHome}"] } }),
            "agents[0].configuration.instructions.roots[0]",
        ),
        (
            "a root leaving the base",
            json!({ "skills": { "roots": ["${userHome}/../skills"] } }),
            "agents[0].configuration.skills.roots[0]",
        ),
        (
            "too many candidates",
            json!({ "skills": { "roots": [
                "${userHome}/a", "${userHome}/b", "${userHome}/c", "${userHome}/d", "${userHome}/e"
            ] } }),
            "agents[0].configuration.skills.roots",
        ),
        (
            "files without read",
            json!({ "files": [{ "id": "settings", "roots": ["${userHome}/s.json"] }] }),
            "agents[0].configuration.read",
        ),
        (
            "read without files",
            json!({ "instructions": { "roots": ["${userHome}/A.md"] }, "read": "configuration.read" }),
            "agents[0].configuration.read",
        ),
        (
            "edit without read",
            json!({ "instructions": { "roots": ["${userHome}/A.md"] }, "edit": "configuration.edit" }),
            "agents[0].configuration.edit",
        ),
        (
            "a duplicate file",
            json!({
                "files": [
                    { "id": "settings", "roots": ["${userHome}/a.json"] },
                    { "id": "settings", "roots": ["${userHome}/b.json"] }
                ],
                "read": "configuration.read"
            }),
            "agents[0].configuration.files[1].id",
        ),
        (
            "an invalid function ID",
            json!({
                "files": [{ "id": "settings", "roots": ["${userHome}/a.json"] }],
                "read": "Configuration Read"
            }),
            "agents[0].configuration.read",
        ),
    ];
    for (name, configuration, field) in cases {
        let mut value = sample();
        value["configuration"] = configuration;
        assert_eq!(rejected_field(value, true), field, "{name}");
    }

    let mut many = sample();
    let files: Vec<Value> = (0..=MAX_CONFIGURATION_FILES)
        .map(|index| json!({ "id": format!("file-{index}"), "roots": [format!("${{userHome}}/{index}.json")] }))
        .collect();
    many["configuration"] = json!({ "files": files, "read": "configuration.read" });
    assert_eq!(rejected_field(many, true), "agents[0].configuration.files");

    let mut unknown = configured();
    unknown["configuration"]["environment"] = json!({});
    assert!(serde_json::from_value::<AgentDeclaration>(unknown).is_err());
}

fn with_providers(providers: Value) -> Value {
    let mut value = configured();
    value["configuration"]["providers"] = providers;
    value
}

#[test]
fn accepts_providers_and_reports_their_operations() {
    let mut agents = [agent(with_providers(json!({
        "read": "configuration.providers.read",
        "edit": "configuration.providers.edit",
        "operations": ["addProvider", "setModel"]
    })))];
    check(&mut agents, true).expect("providers validate");
    let entry = catalog_entry("dev.lithe.test.agents", &agents[0], &[]);
    assert_eq!(
        entry["configuration"]["providers"],
        json!({ "operations": ["addProvider", "setModel"] })
    );
    let programs = programs(&agents[0]);
    let program = programs
        .iter()
        .find(|program| program["kind"] == "agentConfiguration")
        .expect("configuration is in the install review");
    assert_eq!(
        program["providers"],
        json!({ "operations": ["addProvider", "setModel"] })
    );

    // A read-only providers function needs no edit and no operations, and
    // serves the files even without a library read function.
    let mut value = with_providers(json!({ "read": "configuration.providers.read" }));
    let configuration = value["configuration"].as_object_mut().unwrap();
    configuration.remove("read");
    configuration.remove("edit");
    let mut agents = [agent(value)];
    check(&mut agents, true).expect("providers alone read the files");
    assert!(agents[0].needs_backend());
    assert_eq!(
        catalog_entry("dev.lithe.test.agents", &agents[0], &[])["configuration"]["providers"],
        json!({ "operations": [] })
    );
}

#[test]
fn providers_are_consistent_with_files_and_operations() {
    let cases: [(&str, Value, &str); 6] = [
        (
            "without files",
            json!({
                "instructions": { "roots": ["${userHome}/A.md"] },
                "providers": { "read": "configuration.providers.read" }
            }),
            "agents[0].configuration.providers",
        ),
        (
            "an invalid read ID",
            json!({
                "files": [{ "id": "settings", "roots": ["${userHome}/a.json"] }],
                "providers": { "read": "Providers Read" }
            }),
            "agents[0].configuration.providers.read",
        ),
        (
            "edit without operations",
            json!({
                "files": [{ "id": "settings", "roots": ["${userHome}/a.json"] }],
                "providers": { "read": "providers.read", "edit": "providers.edit" }
            }),
            "agents[0].configuration.providers.operations",
        ),
        (
            "operations without edit",
            json!({
                "files": [{ "id": "settings", "roots": ["${userHome}/a.json"] }],
                "providers": { "read": "providers.read", "operations": ["setModel"] }
            }),
            "agents[0].configuration.providers.edit",
        ),
        (
            "an unknown operation",
            json!({
                "files": [{ "id": "settings", "roots": ["${userHome}/a.json"] }],
                "providers": { "read": "providers.read", "edit": "providers.edit", "operations": ["setKey"] }
            }),
            "agents[0].configuration.providers.operations[0]",
        ),
        (
            "a repeated operation",
            json!({
                "files": [{ "id": "settings", "roots": ["${userHome}/a.json"] }],
                "providers": { "read": "providers.read", "edit": "providers.edit", "operations": ["setModel", "setModel"] }
            }),
            "agents[0].configuration.providers.operations[1]",
        ),
    ];
    for (name, configuration, field) in cases {
        let mut value = sample();
        value["configuration"] = configuration;
        assert_eq!(rejected_field(value, true), field, "{name}");
    }

    let unknown = with_providers(json!({ "read": "providers.read", "secrets": true }));
    assert!(serde_json::from_value::<AgentDeclaration>(unknown).is_err());
}

/// The probe function and the header switch reach the catalog and the
/// install review without the function ID; both are left out when not
/// declared, so a review without them reads as before.
#[test]
fn accepts_probes_and_headers_and_reports_them() {
    let mut agents = [agent(with_providers(json!({
        "read": "configuration.providers.read",
        "edit": "configuration.providers.edit",
        "operations": ["addProvider", "updateProvider"],
        "editsHeaders": true,
        "probe": "configuration.providers.probe",
        "probes": ["fetchModels", "testConnection"]
    })))];
    check(&mut agents, true).expect("probes and headers validate");
    let summary = json!({
        "operations": ["addProvider", "updateProvider"],
        "probes": ["fetchModels", "testConnection"],
        "editsHeaders": true
    });
    assert_eq!(
        catalog_entry("dev.lithe.test.agents", &agents[0], &[])["configuration"]["providers"],
        summary
    );
    let programs = programs(&agents[0]);
    let program = programs
        .iter()
        .find(|program| program["kind"] == "agentConfiguration")
        .expect("configuration is in the install review");
    assert_eq!(program["providers"], summary);

    // A probe needs no edit function: a read-only agent can still be probed.
    let mut agents = [agent(with_providers(json!({
        "read": "providers.read",
        "probe": "providers.probe",
        "probes": ["testConnection"]
    })))];
    check(&mut agents, true).expect("a probe without edit validates");
}

#[test]
fn probes_and_headers_are_consistent_with_their_declaration() {
    let files = json!([{ "id": "settings", "roots": ["${userHome}/a.json"] }]);
    let cases: [(&str, Value, &str); 7] = [
        (
            "a probe without probes",
            json!({ "read": "providers.read", "probe": "providers.probe" }),
            "agents[0].configuration.providers.probes",
        ),
        (
            "probes without a probe",
            json!({ "read": "providers.read", "probes": ["fetchModels"] }),
            "agents[0].configuration.providers.probe",
        ),
        (
            "an invalid probe ID",
            json!({ "read": "providers.read", "probe": "Probe It", "probes": ["fetchModels"] }),
            "agents[0].configuration.providers.probe",
        ),
        (
            "an unknown probe",
            json!({ "read": "providers.read", "probe": "providers.probe", "probes": ["ping"] }),
            "agents[0].configuration.providers.probes[0]",
        ),
        (
            "a repeated probe",
            json!({
                "read": "providers.read", "probe": "providers.probe",
                "probes": ["fetchModels", "fetchModels"]
            }),
            "agents[0].configuration.providers.probes[1]",
        ),
        (
            "headers without a change that saves a provider",
            json!({
                "read": "providers.read", "edit": "providers.edit",
                "operations": ["setModel"], "editsHeaders": true
            }),
            "agents[0].configuration.providers.editsHeaders",
        ),
        (
            "headers where Lithe keeps the list",
            json!({
                "read": "providers.read", "edit": "providers.edit",
                "operations": ["addProvider", "setProvider"], "listKeptBy": "lithe",
                "editsHeaders": true
            }),
            "agents[0].configuration.providers.editsHeaders",
        ),
    ];
    for (name, providers, field) in cases {
        let mut value = sample();
        value["configuration"] = json!({ "files": files, "providers": providers });
        assert_eq!(rejected_field(value, true), field, "{name}");
    }
}

/// `terminal.resumeArguments` names the session once with the only template
/// it takes; the review lists it with the placeholder, and Core substitutes
/// only IDs that are safe as one argument.
#[test]
fn resume_arguments_name_the_session_and_reach_the_review() {
    let mut value = sample();
    value["terminal"]["resumeArguments"] =
        json!(["--resume", "${sessionID}", "--session=${sessionID}"]);
    let mut agents = [agent(value.clone())];
    check(&mut agents, true).expect("resume arguments validate");
    let terminal = programs(&agents[0])
        .into_iter()
        .find(|program| program["form"] == "terminal")
        .expect("the terminal form is reviewed");
    assert_eq!(
        terminal["resumeArguments"],
        json!(["--resume", "${sessionID}", "--session=${sessionID}"])
    );
    assert_eq!(
        resume_arguments(&agents[0], "0a1b-2c:3d.e_f"),
        Some(vec![
            "--resume".to_string(),
            "0a1b-2c:3d.e_f".to_string(),
            "--session=0a1b-2c:3d.e_f".to_string()
        ])
    );
    // An ID that a shell would split or expand, or a CLI would read as an
    // option, is never put on a command line.
    for unsafe_id in [
        "",
        "-rf",
        "a b",
        "a;b",
        "$(id)",
        "a'b",
        "a\"b",
        "a\nb",
        "a%PATH%",
        "a`b",
        "é",
        &"a".repeat(257),
    ] {
        assert_eq!(
            resume_arguments(&agents[0], unsafe_id),
            None,
            "{unsafe_id:?}"
        );
    }

    // Without the declaration nothing is resumable, and the review has no
    // resume arguments.
    let plain = [agent(sample())];
    assert_eq!(resume_arguments(&plain[0], "s1"), None);
    assert!(programs(&plain[0])
        .iter()
        .all(|program| program.get("resumeArguments").is_none()));

    for (arguments, why) in [
        (json!(["--resume"]), "no placeholder"),
        (
            json!(["--resume", "${sessionId}"]),
            "a misspelt placeholder",
        ),
        (
            json!(["--cwd", "${cwd}", "${sessionID}"]),
            "another template",
        ),
        (json!(["${sessionID}", "a\u{0}b"]), "NUL"),
        (json!(vec!["${sessionID}"; 65]), "too many arguments"),
        (json!([]), "empty"),
    ] {
        let mut value = sample();
        value["terminal"]["resumeArguments"] = arguments;
        assert_eq!(
            rejected_field(value, true),
            "agents[0].terminal.resumeArguments",
            "{why}"
        );
    }
}

#[test]
fn mcp_server_support_defaults_to_every_transport_and_no_field() {
    let mut agents = [agent(configured())];
    check(&mut agents, true).expect("configuration validates");
    let configuration = agents[0].configuration.as_ref().unwrap();
    let support = configuration.mcp_server_support();
    assert_eq!(support.transports, ["stdio", "http", "sse"]);
    assert!(support.fields.is_empty());
    assert_eq!(
        catalog_entry("dev.lithe.test.agents", &agents[0], &[])["configuration"]["mcpServers"],
        json!({ "transports": ["stdio", "http", "sse"], "fields": [] })
    );

    let mut value = configured();
    value["configuration"]["mcpServers"] = json!({
        "transports": ["stdio", "http"],
        "fields": ["environment", "enabled", "callTimeout"]
    });
    let mut agents = [agent(value)];
    check(&mut agents, true).expect("MCP server support validates");
    let support = agents[0]
        .configuration
        .as_ref()
        .unwrap()
        .mcp_server_support();
    assert!(support.takes_transport("http"));
    assert!(!support.takes_transport("sse"));
    assert!(support.keeps("enabled"));
    assert!(!support.keeps("headers"));
    let programs = programs(&agents[0]);
    let program = programs
        .iter()
        .find(|program| program["kind"] == "agentConfiguration")
        .expect("configuration is in the install review");
    assert_eq!(program["mcpServers"]["fields"][0], "environment");
}

#[test]
fn mcp_server_support_is_known_distinct_and_read() {
    let cases: [(&str, Value, &str); 5] = [
        (
            "no transport",
            json!({ "transports": [] }),
            "agents[0].configuration.mcpServers.transports",
        ),
        (
            "an unknown transport",
            json!({ "transports": ["websocket"] }),
            "agents[0].configuration.mcpServers.transports[0]",
        ),
        (
            "a repeated transport",
            json!({ "transports": ["stdio", "stdio"] }),
            "agents[0].configuration.mcpServers.transports[1]",
        ),
        (
            "an unknown field",
            json!({ "fields": ["environment", "secrets"] }),
            "agents[0].configuration.mcpServers.fields[1]",
        ),
        (
            "a repeated field",
            json!({ "fields": ["headers", "headers"] }),
            "agents[0].configuration.mcpServers.fields[1]",
        ),
    ];
    for (name, servers, field) in cases {
        let mut value = configured();
        value["configuration"]["mcpServers"] = servers;
        assert_eq!(rejected_field(value, true), field, "{name}");
    }

    // Without a read function no server is ever reported or written.
    let mut value = configured();
    let configuration = value["configuration"].as_object_mut().unwrap();
    configuration.remove("files");
    configuration.remove("read");
    configuration.remove("edit");
    configuration.insert("mcpServers".into(), json!({ "fields": ["headers"] }));
    assert_eq!(
        rejected_field(value, true),
        "agents[0].configuration.mcpServers"
    );
}

/// `latestVersion` is a backend function: the agent needs the backend and
/// its activation event, the catalog says the agent checks versions, and the
/// review lists the function that reaches the network.
#[test]
fn latest_version_is_a_reviewed_backend_function() {
    let terminal_only = json!({
        "id": "sample",
        "displayName": "Sample",
        "tool": "sample-cli",
        "terminal": { "arguments": [] },
        "latestVersion": { "function": "sample.latestVersion" }
    });
    let mut agents = [agent(terminal_only.clone())];
    check(&mut agents, true).expect("a latest-version function validates");
    assert!(agents[0].needs_backend());
    assert_eq!(
        catalog_entry("dev.lithe.test.agents", &agents[0], &[])["checksLatestVersion"],
        json!(true)
    );
    assert_eq!(
        programs(&agents[0])
            .into_iter()
            .filter(|program| program["kind"] == "agentLatestVersion")
            .collect::<Vec<_>>(),
        vec![json!({
            "kind": "agentLatestVersion",
            "agentID": "sample",
            "tool": "sample-cli",
            "function": "sample.latestVersion"
        })]
    );
    assert_eq!(rejected_field(terminal_only.clone(), false), "agents[0]");

    let mut misnamed = terminal_only.clone();
    misnamed["latestVersion"]["function"] = json!("Sample Latest");
    assert_eq!(
        rejected_field(misnamed, true),
        "agents[0].latestVersion.function"
    );
    let mut extra = terminal_only;
    extra["latestVersion"]["url"] = json!("https://example.com/latest");
    assert!(serde_json::from_value::<AgentDeclaration>(extra).is_err());

    let plain = catalog_entry("dev.lithe.test.agents", &agent(sample()), &[]);
    assert_eq!(plain["checksLatestVersion"], json!(false));
    assert!(plain.get("install").is_none());
}

/// The install page is an https page the host may open on a click; the
/// catalog lists it with the installers the manifest has for the tool.
#[test]
fn install_pages_are_https_pages_and_reach_the_catalog() {
    let mut value = sample();
    value["install"] = json!({ "url": "https://example.com/docs/install?channel=stable" });
    let mut agents = [agent(value.clone())];
    check(&mut agents, true).expect("an install page validates");
    let installers = ["sample-cli".to_string()];
    assert_eq!(
        catalog_entry("dev.lithe.test.agents", &agents[0], &installers)["install"],
        json!({
            "installers": ["sample-cli"],
            "url": "https://example.com/docs/install?channel=stable"
        })
    );
    // Installers alone are enough for an install section.
    assert_eq!(
        catalog_entry("dev.lithe.test.agents", &agent(sample()), &installers)["install"],
        json!({ "installers": ["sample-cli"] })
    );

    for url in [
        "http://example.com/install",
        "https://",
        "https:///install",
        "https://user@example.com/install",
        "https://user:secret@example.com/install",
        "https://example.com/install#steps",
        "https://example.com/in stall",
        "https://example.com/\u{7}",
        "file:///etc/passwd",
        "javascript:alert(1)",
        &format!("https://example.com/{}", "a".repeat(MAX_PAGE_URL_BYTES)),
    ] {
        let mut refused = value.clone();
        refused["install"]["url"] = json!(url);
        assert_eq!(
            rejected_field(refused, true),
            "agents[0].install.url",
            "{url}"
        );
    }
    for url in [
        "https://example.com",
        "https://example.com:8443/install",
        "https://[2001:db8::1]/install",
        "https://example.com?step=1",
    ] {
        assert!(is_page_url(url), "{url}");
    }
}

fn with_usage(usage: Value) -> Value {
    let mut value = sample();
    value["usage"] = usage;
    value
}

#[test]
fn accepts_usage_and_reports_its_features() {
    let mut agents = [agent(with_usage(json!({
        "rateLimits": "usage.rateLimits",
        "customPrices": true
    })))];
    check(&mut agents, true).expect("usage validates");
    let entry = catalog_entry("dev.lithe.test.agents", &agents[0], &[]);
    assert_eq!(
        entry["usage"],
        json!({
            "rateLimits": true,
            "exchangeRates": false,
            "customPrices": true,
            "rateLimitAlerts": false
        })
    );
    assert!(entry["usage"].get("function").is_none());
    assert!(
        catalog_entry("dev.lithe.test.agents", &agent(sample()), &[])
            .get("usage")
            .is_none()
    );
}

#[test]
fn usage_functions_need_a_backend_and_settings_do_not() {
    let mut value = with_usage(json!({ "exchangeRates": "usage.exchangeRates" }));
    value.as_object_mut().unwrap().remove("native");
    value.as_object_mut().unwrap().remove("sessionSources");
    assert!(agent(value.clone()).needs_backend());
    assert_eq!(rejected_field(value.clone(), false), "agents[0]");

    value["usage"] = json!({ "customPrices": true, "rateLimitAlerts": true });
    assert!(!agent(value.clone()).needs_backend());
    check(&mut [agent(value)], false).expect("settings alone need no backend");
}

#[test]
fn usage_is_not_empty_and_names_functions_correctly() {
    let cases: [(Value, &str); 4] = [
        (json!({}), "agents[0].usage"),
        (json!({ "customPrices": false }), "agents[0].usage"),
        (
            json!({ "rateLimits": "Usage.Rates" }),
            "agents[0].usage.rateLimits",
        ),
        (
            json!({ "exchangeRates": "usage.exchange-rates" }),
            "agents[0].usage.exchangeRates",
        ),
    ];
    for (usage, field) in cases {
        assert_eq!(
            rejected_field(with_usage(usage.clone()), true),
            field,
            "{usage}"
        );
    }
    assert!(
        serde_json::from_value::<AgentDeclaration>(with_usage(json!({ "clear": true }))).is_err()
    );
}

fn with_hooks(hooks: Value) -> Value {
    let mut value = configured();
    value["configuration"]["hooks"] = hooks;
    value
}

fn sample_hooks() -> Value {
    json!({
        "events": {
            "turn-end": { "event": "Stop" },
            "before-tool": { "event": "PreToolUse", "matchers": { "shell": "Bash", "edit": "Edit|Write" } },
            "session-start": { "event": "SessionStart", "matchers": { "startup": "startup", "resume": "resume" } }
        }
    })
}

/// A hooks declaration reaches the catalog entry and the install review as
/// declared, and translates both ways: each portable event and matcher has
/// one CLI name, and each CLI name reads back as one portable event.
#[test]
fn hook_events_are_declared_per_portable_event_and_translate_both_ways() {
    let mut agents = [agent(with_hooks(sample_hooks()))];
    check(&mut agents, true).expect("hook events validate");
    let entry = catalog_entry("dev.lithe.test.agents", &agents[0], &[]);
    assert_eq!(entry["configuration"]["hooks"], sample_hooks());
    let programs = programs(&agents[0]);
    let program = programs
        .iter()
        .find(|program| program["kind"] == "agentConfiguration")
        .expect("configuration is in the install review");
    assert_eq!(program["hooks"], sample_hooks());

    let hooks = agents[0]
        .configuration
        .as_ref()
        .unwrap()
        .hooks
        .as_ref()
        .unwrap();
    let tool = hooks.event("before-tool").expect("before-tool is declared");
    assert_eq!(tool.event, "PreToolUse");
    assert_eq!(tool.matchers["edit"], "Edit|Write");
    assert!(hooks.event("after-tool").is_none());
    let (portable, declared) = hooks.portable("PreToolUse").expect("reads back");
    assert_eq!(portable, "before-tool");
    assert_eq!(declared.portable_matcher("Bash"), Some("shell"));
    assert_eq!(declared.portable_matcher("Read"), None);
    assert!(hooks.portable("PostToolUse").is_none());

    // Without the declaration the catalog says nothing of hook events.
    let plain = [agent(configured())];
    assert!(
        catalog_entry("dev.lithe.test.agents", &plain[0], &[])["configuration"]
            .get("hooks")
            .is_none()
    );
    assert_eq!(
        hook_event_matchers("after-tool"),
        Some(&["shell", "edit"][..])
    );
    assert_eq!(hook_event_matchers("Stop"), None);
    assert!(HOOK_EVENTS
        .iter()
        .all(|(event, _)| !is_cli_hook_event(event)));
}

#[test]
fn hook_events_are_known_distinct_and_read() {
    let cases: [(&str, Value, &str); 9] = [
        (
            "no event",
            json!({ "events": {} }),
            "agents[0].configuration.hooks.events",
        ),
        (
            "an unknown portable event",
            json!({ "events": { "turn-start": { "event": "Start" } } }),
            "agents[0].configuration.hooks.events",
        ),
        (
            "a CLI event with a space",
            json!({ "events": { "turn-end": { "event": "On Stop" } } }),
            "agents[0].configuration.hooks.events.turn-end.event",
        ),
        (
            "a CLI event too long",
            json!({ "events": { "turn-end": { "event": "S".repeat(65) } } }),
            "agents[0].configuration.hooks.events.turn-end.event",
        ),
        (
            "two portable events under one CLI event",
            json!({ "events": {
                "after-tool": { "event": "Tool" },
                "before-tool": { "event": "Tool" }
            } }),
            "agents[0].configuration.hooks.events.before-tool.event",
        ),
        (
            "a matcher of an event that takes none",
            json!({ "events": { "turn-end": { "event": "Stop", "matchers": { "shell": "Bash" } } } }),
            "agents[0].configuration.hooks.events.turn-end.matchers",
        ),
        (
            "a matcher of another event",
            json!({ "events": { "before-tool": { "event": "PreToolUse", "matchers": { "resume": "resume" } } } }),
            "agents[0].configuration.hooks.events.before-tool.matchers",
        ),
        (
            "two matchers under one CLI matcher",
            json!({ "events": { "before-tool": { "event": "PreToolUse", "matchers": { "edit": "Bash", "shell": "Bash" } } } }),
            "agents[0].configuration.hooks.events.before-tool.matchers.shell",
        ),
        (
            "a blank CLI matcher",
            json!({ "events": { "before-tool": { "event": "PreToolUse", "matchers": { "shell": " " } } } }),
            "agents[0].configuration.hooks.events.before-tool.matchers.shell",
        ),
    ];
    for (name, hooks, field) in cases {
        assert_eq!(rejected_field(with_hooks(hooks), true), field, "{name}");
    }

    let unknown =
        with_hooks(json!({ "events": { "turn-end": { "event": "Stop" } }, "timeouts": true }));
    assert!(serde_json::from_value::<AgentDeclaration>(unknown).is_err());

    // Without a read function no hook is ever reported or written.
    let mut value = with_hooks(json!({ "events": { "turn-end": { "event": "Stop" } } }));
    let configuration = value["configuration"].as_object_mut().unwrap();
    configuration.remove("files");
    configuration.remove("read");
    configuration.remove("edit");
    assert_eq!(rejected_field(value, true), "agents[0].configuration.hooks");
}

fn with_documents() -> Value {
    let mut value = configured();
    value["configuration"]["subagents"] = json!({
        "roots": ["${env:SAMPLE_AGENTS}/agents", "${userHome}/.sample/agents"],
        "extension": "md",
        "fields": ["model", "tools"]
    });
    value["configuration"]["commands"] =
        json!({ "roots": ["${userHome}/.sample/commands"], "extension": "md" });
    value["configuration"]["rules"] = json!({
        "roots": ["${userHome}/.sample/rules"], "extension": "rule.md", "fields": ["paths"]
    });
    value
}

/// Each document category names its directory, file extension and kept
/// fields; the catalog shows the fields, the install review the
/// directories, and the roots' variables are the agent's.
#[test]
fn document_directories_are_declared_per_category_and_reported() {
    let mut agents = [agent(with_documents())];
    check(&mut agents, true).expect("document directories validate");
    let configuration = agents[0].configuration.as_ref().unwrap();
    assert_eq!(
        configuration
            .declared_documents()
            .into_iter()
            .map(|(category, _)| category)
            .collect::<Vec<_>>(),
        ["subagents", "commands", "rules"]
    );
    let subagents = configuration.documents("subagents").unwrap();
    assert!(subagents.keeps("tools") && !subagents.keeps("effort"));
    assert!(configuration.documents("skills").is_none());
    assert_eq!(document_fields("rules"), Some(&["paths"][..]));
    assert_eq!(document_fields("hooks"), None);
    assert!(root_variables(&agents[0]).contains("SAMPLE_AGENTS"));

    let entry = catalog_entry("dev.lithe.test.agents", &agents[0], &[]);
    assert_eq!(
        entry["configuration"]["subagents"],
        json!({ "fields": ["model", "tools"] })
    );
    assert_eq!(entry["configuration"]["commands"], json!({ "fields": [] }));
    let programs = programs(&agents[0]);
    let program = programs
        .iter()
        .find(|program| program["kind"] == "agentConfiguration")
        .expect("configuration is in the install review");
    assert_eq!(
        program["rules"],
        json!({ "roots": ["${userHome}/.sample/rules"], "extension": "rule.md" })
    );

    // Documents alone are configuration, read without declared files.
    let mut value = sample();
    value["configuration"] = json!({
        "commands": { "roots": ["${userHome}/.sample/commands"], "extension": "md" },
        "read": "configuration.read",
        "edit": "configuration.edit"
    });
    check(&mut [agent(value)], true).expect("commands alone validate");
}

#[test]
fn document_directories_are_read_bounded_and_known() {
    let cases: [(&str, Value, &str); 8] = [
        (
            "no roots",
            json!({ "roots": [], "extension": "md" }),
            "agents[0].configuration.subagents.roots",
        ),
        (
            "a root leaving the base",
            json!({ "roots": ["${userHome}/../agents"], "extension": "md" }),
            "agents[0].configuration.subagents.roots[0]",
        ),
        (
            "an empty extension",
            json!({ "roots": ["${userHome}/agents"], "extension": "" }),
            "agents[0].configuration.subagents.extension",
        ),
        (
            "a leading dot",
            json!({ "roots": ["${userHome}/agents"], "extension": ".md" }),
            "agents[0].configuration.subagents.extension",
        ),
        (
            "an uppercase extension",
            json!({ "roots": ["${userHome}/agents"], "extension": "MD" }),
            "agents[0].configuration.subagents.extension",
        ),
        (
            "an empty part",
            json!({ "roots": ["${userHome}/agents"], "extension": "agent..md" }),
            "agents[0].configuration.subagents.extension",
        ),
        (
            "a field of another category",
            json!({ "roots": ["${userHome}/agents"], "extension": "md", "fields": ["model", "paths"] }),
            "agents[0].configuration.subagents.fields[1]",
        ),
        (
            "a repeated field",
            json!({ "roots": ["${userHome}/agents"], "extension": "md", "fields": ["tools", "tools"] }),
            "agents[0].configuration.subagents.fields[1]",
        ),
    ];
    for (name, subagents, field) in cases {
        let mut value = configured();
        value["configuration"]["subagents"] = subagents;
        assert_eq!(rejected_field(value, true), field, "{name}");
    }

    let mut unknown = configured();
    unknown["configuration"]["rules"] =
        json!({ "roots": ["${userHome}/rules"], "extension": "md", "recursive": true });
    assert!(serde_json::from_value::<AgentDeclaration>(unknown).is_err());

    // Without a read function no document is ever reported or written.
    let mut value = configured();
    let configuration = value["configuration"].as_object_mut().unwrap();
    configuration.remove("files");
    configuration.remove("read");
    configuration.remove("edit");
    configuration.insert(
        "rules".into(),
        json!({ "roots": ["${userHome}/rules"], "extension": "md" }),
    );
    assert_eq!(rejected_field(value, true), "agents[0].configuration.rules");
}
