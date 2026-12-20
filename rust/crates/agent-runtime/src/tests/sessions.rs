//! Actions on recorded sessions: the resume command, the Markdown export, the
//! subagents with their usage, the folder categories of the list, and the
//! prompt previews of the request table with where to page to each call. None
//! of them may change the agent's session files.

use super::*;

mod conversion;

/// The synthetic agent declaring how its terminal continues a session.
fn resumable_manifest() -> Value {
    let mut manifest = manifest();
    manifest["agents"][0]["terminal"] =
        json!({ "arguments": [], "resumeArguments": ["--resume", "${sessionID}"] });
    manifest
}

fn configure(harness: &Harness, manifest: Value, grants: &[&str]) {
    harness.run(
        "agents.configure",
        json!({ "plugins": [{ "manifest": manifest, "grantedPermissions": grants }] }),
    );
}

/// A backend for a richer synthetic format than the shared one: messages of
/// every role, tool calls with their details, calls in threads, thread
/// descriptions, which it reports only when Core asks for `threads`, and each
/// call's prompt (the last `user` line before it), only when Core asks for
/// `promptRanges`.
fn session_backend(function: &str, params: &Value) -> Result<Value, AgentCallFailure> {
    match function {
        "sessions.scan" => Ok(scan_sessions(params)),
        "sessions.read" => Ok(read_sessions(params)),
        _ => Err(failure("plugin.function.unknown")),
    }
}

fn records(lines: &[Value]) -> impl Iterator<Item = (Value, Value)> + '_ {
    lines.iter().filter_map(|line| {
        let offset = line["offset"].as_u64()?;
        let length = line["length"].as_u64()?;
        let record = serde_json::from_str::<Value>(line["text"].as_str()?).ok()?;
        Some((record, json!({ "start": offset, "end": offset + length })))
    })
}

fn scan_sessions(params: &Value) -> Value {
    let lines = params["lines"].as_array().expect("scan lines");
    let mut sessions = Vec::new();
    let mut calls = Vec::new();
    let mut threads = Vec::new();
    let mut spans = Vec::new();
    let mut prompt = None;
    for (record, range) in records(lines) {
        if record["type"] == "user" {
            prompt = Some(range.clone());
        }
        if record["span"] == true {
            spans.push(json!({
                "sessionID": record["session"],
                "range": range,
                "text": record["text"],
            }));
        }
        match record["type"].as_str() {
            Some("session") => sessions.push(json!({
                "sessionID": record["id"],
                "parentSessionID": record["parent"],
                "cwd": record["cwd"],
                "startedAtMs": record["at"],
                "updatedAtMs": record["at"],
            })),
            Some("user") if record["title"] == true => sessions.push(json!({
                "sessionID": record["session"],
                "titleRange": range,
            })),
            Some("call") => {
                let mut call = json!({
                    "key": record["key"],
                    "sessionID": record["session"],
                    "startedAtMs": record["at"],
                    "model": "sample-model",
                    "tokens": { "input": record["input"], "output": 10 },
                    "range": range,
                });
                if let Some(thread) = record.get("thread") {
                    call["threadID"] = thread.clone();
                }
                if let Some(prompt) = prompt.as_ref().filter(|_| params["promptRanges"] == true) {
                    call["promptRange"] = prompt.clone();
                }
                calls.push(call);
            }
            Some("thread") if params["threads"] == true => {
                let mut thread = json!({
                    "sessionID": record["session"],
                    "threadID": record["id"],
                    "startedAtMs": record["at"],
                    "titleRange": range,
                });
                for field in ["kind", "parentThreadID"] {
                    if let Some(value) = record.get(field) {
                        thread[field] = value.clone();
                    }
                }
                threads.push(thread);
            }
            _ => {}
        }
    }
    let mut answer = json!({ "sessions": sessions, "calls": calls, "spans": spans });
    if !threads.is_empty() {
        answer["threads"] = json!(threads);
    }
    answer
}

fn read_sessions(params: &Value) -> Value {
    let details = params["toolCalls"] == true;
    let items: Vec<Value> = params["items"]
        .as_array()
        .expect("read items")
        .iter()
        .map(|item| {
            let records: Vec<Value> = item["lines"]
                .as_array()
                .expect("item lines")
                .iter()
                .filter_map(|line| serde_json::from_str::<Value>(line.as_str()?).ok())
                .collect();
            if params["mode"] == "titles" {
                let title = records
                    .iter()
                    .find_map(|record| match record["type"].as_str() {
                        Some("user") => record["text"].as_str(),
                        Some("thread") => record["task"].as_str(),
                        _ => None,
                    });
                return json!({ "title": title });
            }
            let messages: Vec<Value> = records
                .iter()
                .filter_map(|record| {
                    let role = match record["type"].as_str()? {
                        "user" => "user",
                        "assistant" => "assistant",
                        "thought" => "thought",
                        "tool" => "tool",
                        _ => return None,
                    };
                    let mut message = json!({ "role": role, "text": record["text"] });
                    if let Some(at) = record.get("at") {
                        message["atMs"] = at.clone();
                    }
                    if let Some(id) = record.get("id").filter(|_| params["messageIDs"] == true) {
                        message["id"] = id.clone();
                    }
                    if role == "tool" {
                        message["toolName"] = record["name"].clone();
                        if details {
                            for field in ["toolCallID", "status", "command", "locations"] {
                                if let Some(value) = record.get(field) {
                                    message[field] = value.clone();
                                }
                            }
                        }
                    }
                    Some(message)
                })
                .collect();
            json!({ "messages": messages })
        })
        .collect();
    json!({ "items": items })
}

/// Writes `records` as a session file of the synthetic agent and syncs it.
fn write_records(harness: &Harness, name: &str, records: &[Value]) -> PathBuf {
    let directory = harness.dir.path().join("home/.sample/sessions/project");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join(name);
    let text: String = records.iter().map(|record| format!("{record}\n")).collect();
    fs::write(&path, text).unwrap();
    path
}

fn sync(harness: &Harness) -> Value {
    let report = harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    assert_eq!(report["filesFailed"], 0, "{report}");
    report
}

fn session_row(harness: &Harness, session_id: &str) -> Value {
    let answer = harness.run("agentSessions.list", json!({ "sessionID": session_id }));
    answer["sessions"][0].clone()
}

/// Bytes and modification time of every file under `root`, by path.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let modified = fs::metadata(&path).unwrap().modified().unwrap();
                files.insert(path.clone(), (fs::read(&path).unwrap(), modified));
            }
        }
    }
    files
}

#[test]
fn a_new_parser_revision_refreshes_only_its_routed_files() {
    let harness = Harness::new("parser-revision", ALL_GRANTS);
    let mut manifest = resumable_manifest();
    let sources = manifest["agents"][0]["sessionSources"]
        .as_array_mut()
        .unwrap();
    let mut archive = sources[0].clone();
    archive["id"] = json!("archive");
    archive["roots"] = json!(["${userHome}/archive"]);
    sources.push(archive);
    configure(&harness, manifest.clone(), ALL_GRANTS);
    write_records(
        &harness,
        "sample.jsonl",
        &[
            json!({ "type": "session", "id": "s1", "cwd": "/work", "at": 1 }),
            json!({ "type": "thread", "session": "s1", "id": "t1", "task": "Review", "at": 2 }),
            json!({ "type": "call", "session": "s1", "key": "c", "thread": "t1", "input": 42, "at": 3 }),
        ],
    );
    let archive_dir = harness.dir.path().join("home/archive");
    fs::create_dir(&archive_dir).unwrap();
    fs::write(archive_dir.join("sample.jsonl"), "{}\n").unwrap();
    harness.link.set_answer(|function, params| {
        let mut result = session_backend(function, params)?;
        if function == "sessions.scan" {
            result.as_object_mut().unwrap().remove("threads");
            for call in result["calls"].as_array_mut().unwrap() {
                call["tokens"]["input"] = json!(1);
            }
        }
        Ok(result)
    });
    assert_eq!(sync(&harness)["filesRead"], 2);

    // Whole JSON numbers emitted in decimal notation pass the manifest entry point.
    manifest["agents"][0]["sessionSources"][0]["parserVersion"] = json!(1.0);
    configure(&harness, manifest, ALL_GRANTS);
    harness.link.set_answer(session_backend);
    let report = sync(&harness);
    assert_eq!(report["filesRestarted"], 1);
    assert_eq!(report["filesUnchanged"], 1);
    let answer = harness.run(
        "agentSessions.subagents",
        json!({ "agent": AGENT_KEY, "sessionID": "s1" }),
    );
    let thread = &answer["subagents"][0];
    assert_eq!(thread["title"], "Review");
    assert_eq!(thread["usage"]["tokens"]["input"], 42);
    assert_eq!(thread["usage"]["calls"], 1);
    assert_eq!(sync(&harness)["filesUnchanged"], 2);
}

#[test]
fn resume_follows_the_declaration_and_quotes_for_each_shell() {
    let harness = Harness::new("resume", ALL_GRANTS);
    configure(&harness, resumable_manifest(), ALL_GRANTS);
    harness.link.set_answer(session_backend);
    write_records(
        &harness,
        "safe.jsonl",
        &[json!({ "type": "session", "id": "0a1b-2c.d", "cwd": "/work/my project", "at": 1_000 })],
    );
    write_records(
        &harness,
        "unsafe.jsonl",
        &[
            json!({ "type": "session", "id": "$(id)", "cwd": "/work/x", "at": 2_000 }),
            json!({ "type": "session", "id": "-rf", "cwd": "/work/x", "at": 3_000 }),
        ],
    );
    sync(&harness);
    assert_eq!(session_row(&harness, "0a1b-2c.d")["resumable"], true);
    assert_eq!(session_row(&harness, "$(id)")["resumable"], false);
    assert_eq!(session_row(&harness, "-rf")["resumable"], false);

    let tool = path_text(&harness.tool);
    let request = |shell: &str| json!({ "agent": AGENT_KEY, "sessionID": "0a1b-2c.d", "toolPath": tool, "shell": shell });
    let posix = harness.run("agentSessions.resume", request("posix"));
    assert_eq!(
        posix["arguments"],
        json!(["--resume", "0a1b-2c.d"]),
        "{posix}"
    );
    assert_eq!(posix["executable"], tool);
    assert_eq!(posix["cwd"], "/work/my project");
    assert_eq!(
        (&posix["pluginID"], &posix["agentID"]),
        (&json!(PLUGIN), &json!(AGENT))
    );
    // The test directory's name holds spaces, so the tool path is quoted.
    assert_eq!(
        posix["commandLine"],
        format!("cd '/work/my project' && '{tool}' --resume 0a1b-2c.d")
    );
    let powershell = harness.run("agentSessions.resume", request("powershell"));
    assert_eq!(
        powershell["commandLine"],
        format!("Set-Location -LiteralPath '/work/my project'; & '{tool}' --resume '0a1b-2c.d'")
    );
    let default = harness.run(
        "agentSessions.resume",
        json!({ "agent": AGENT_KEY, "sessionID": "0a1b-2c.d", "toolPath": tool }),
    );
    let host_shell = if cfg!(windows) { "powershell" } else { "posix" };
    assert_eq!(default["shell"], host_shell);

    for (session, details) in [
        ("$(id)", "agentSessions.unsafeResume"),
        ("-rf", "agentSessions.unsafeResume"),
        ("missing", "agentSessions.unknownSession"),
    ] {
        assert_eq!(
            harness.refused(
                "agentSessions.resume",
                json!({ "agent": AGENT_KEY, "sessionID": session, "toolPath": tool }),
            ),
            details,
            "{session}"
        );
    }
    for payload in [
        json!({ "agent": AGENT_KEY, "sessionID": "0a1b-2c.d", "toolPath": "sample-cli" }),
        json!({ "agent": AGENT_KEY, "sessionID": "0a1b-2c.d", "toolPath": path_text(&harness.work) }),
    ] {
        assert_eq!(
            harness.refused("agentSessions.resume", payload),
            "agentSessions.toolNotFound"
        );
    }
    assert_eq!(
        harness.refused("agentSessions.resume", request("cmd")),
        "agents.invalidPayload"
    );

    // Continuing a session runs the agent, so it needs `agents.run`.
    configure(
        &harness,
        resumable_manifest(),
        &["agents.native", "agents.sessions.read", "backend.launch"],
    );
    assert_eq!(
        harness.refused("agentSessions.resume", request("posix")),
        "agentSessions.runNotGranted"
    );

    // An agent that declares no way to continue lists no session as
    // resumable and refuses the command.
    configure(&harness, manifest(), ALL_GRANTS);
    assert_eq!(session_row(&harness, "0a1b-2c.d")["resumable"], false);
    assert_eq!(
        harness.refused("agentSessions.resume", request("posix")),
        "agentSessions.noResume"
    );
}

/// Export labels in a language other than English, so a test sees that every
/// word of the export comes from the host.
fn labels() -> Value {
    json!({
        "untitled": "未命名会话",
        "agent": "代理",
        "session": "会话",
        "directory": "目录",
        "started": "开始时间",
        "lastActive": "最后活动",
        "timeZone": "时区",
        "user": "用户",
        "assistant": "助手",
        "tool": "工具",
        "failed": "失败",
        "earlierOmitted": "更早的消息未导出。",
        "laterOmitted": "更晚的消息未导出。",
    })
}

/// An `agentSessions.export` request for session `s1` with [`labels`] and the
/// fields of `extra`.
fn export_request(extra: Value) -> Value {
    let mut request = json!({ "agent": AGENT_KEY, "sessionID": "s1", "labels": labels() });
    for (key, value) in extra.as_object().expect("an object") {
        request[key] = value.clone();
    }
    request
}

/// A conversation with every kind of message: a thought, a tool call whose
/// result arrives later, and a user message mirrored on a later line.
fn conversation() -> Vec<Value> {
    vec![
        json!({ "type": "session", "id": "s1", "cwd": "/work/project", "at": 946_684_800_000_i64 }),
        json!({ "type": "user", "session": "s1", "id": "u1", "text": "First question", "title": true, "span": true, "at": 946_684_800_000_i64 }),
        json!({ "type": "thought", "id": "h1", "text": "private reasoning" }),
        json!({ "type": "assistant", "id": "a1", "text": "First answer", "at": 946_684_860_000_i64 }),
        json!({ "type": "tool", "name": "shell", "text": "running", "toolCallID": "t1", "status": "inProgress",
                "command": "ls -la", "locations": [{ "path": "/work/project/src" }] }),
        json!({ "type": "tool", "name": "shell", "text": "a long listing", "toolCallID": "t1", "status": "failed" }),
        json!({ "type": "user", "id": "u1", "text": "First question" }),
        json!({ "type": "user", "id": "u2", "text": "Second question" }),
        json!({ "type": "assistant", "id": "a2", "text": "Second answer" }),
    ]
}

#[test]
fn compressed_history_uses_the_existing_scan_read_and_page_protocol() {
    let harness = Harness::new("compressed-history", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    let path = write_records(&harness, "s1.jsonl.zst", &conversation());
    let decoded = fs::read(&path).unwrap();
    fs::write(&path, zstd::encode_all(decoded.as_slice(), 1).unwrap()).unwrap();
    assert_eq!(sync(&harness)["filesRead"], 1);
    let row = session_row(&harness, "s1");
    assert_eq!(row["path"], path_text(&path));
    assert_eq!(row["readBytes"], decoded.len());
    let page = harness.run(
        "agentSessions.page",
        json!({
            "agent": AGENT_KEY, "path": row["path"], "size": row["readBytes"],
            "generation": row["generation"], "cursor": row["readBytes"], "direction": "before"
        }),
    );
    assert_eq!(page["changed"], false);
    assert_eq!(page["messages"][0]["text"], "First question");
    let answer = harness.run("agentSessions.export", export_request(json!({})));
    assert!(answer["markdown"]
        .as_str()
        .unwrap()
        .contains("Second answer"));
    assert_eq!(sync(&harness)["filesUnchanged"], 1);
}

#[test]
fn export_keeps_the_order_summarizes_tools_and_leaves_out_thoughts() {
    let harness = Harness::new("export", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    write_records(&harness, "s1.jsonl", &conversation());
    sync(&harness);

    let answer = harness.run(
        "agentSessions.export",
        export_request(json!({ "utcOffsetSeconds": 8 * 3600 })),
    );
    assert_eq!(
        (
            &answer["changed"],
            &answer["truncated"],
            &answer["messages"]
        ),
        (&json!(false), &json!(false), &json!(5)),
        "{answer}"
    );
    let markdown = answer["markdown"].as_str().expect("markdown");
    let expected = "# First question\n\
        \n\
        - 代理: Sample Agent (`dev.lithe.test.agents/sample`)\n\
        - 会话: `s1`\n\
        - 目录: `/work/project`\n\
        - 开始时间: 2000-01-01 08:00\n\
        - 最后活动: 2000-01-01 08:00\n\
        - 时区: UTC+08:00\n\
        \n\
        ## 用户 · 2000-01-01 08:00\n\
        \n\
        First question\n\
        \n\
        ## 助手 · 2000-01-01 08:01\n\
        \n\
        First answer\n\
        \n\
        - 工具: `shell` `ls -la` `/work/project/src` (失败)\n\
        \n\
        ## 用户\n\
        \n\
        Second question\n\
        \n\
        ## 助手\n\
        \n\
        Second answer\n";
    assert_eq!(markdown, expected);
    // The page request's flags reach the plugin, so mirrors and tool
    // details can be folded.
    let reads = harness.link.calls_of("sessions.read");
    assert!(reads
        .iter()
        .any(|read| read["messageIDs"] == true && read["toolCalls"] == true));

    // Core has no words of its own: every label is required and checked.
    let with_label = |name: &str, value: Value| {
        let mut labels = labels();
        labels[name] = value;
        export_request(json!({ "labels": labels }))
    };
    let mut no_user = labels();
    no_user.as_object_mut().unwrap().remove("user");
    for payload in [
        export_request(json!({ "maxBytes": 100 })),
        export_request(json!({ "maxBytes": 5 * 1024 * 1024 })),
        export_request(json!({ "utcOffsetSeconds": 15 * 3600 })),
        json!({ "agent": AGENT_KEY, "sessionID": "s1" }),
        export_request(json!({ "labels": null })),
        export_request(json!({ "labels": no_user })),
        with_label("extra", json!("多余")),
        with_label("user", json!("")),
        with_label("user", json!("  ")),
        with_label("tool", json!("工具\n")),
        with_label("failed", json!(1)),
        with_label("assistant", json!("长".repeat(100))),
    ] {
        assert_eq!(
            harness.refused("agentSessions.export", payload.clone()),
            "agentSessions.invalidExport",
            "{payload}"
        );
    }
    assert_eq!(
        harness.refused(
            "agentSessions.export",
            export_request(json!({ "sessionID": "missing" }))
        ),
        "agentSessions.unknownSession"
    );
    assert_eq!(
        harness.refused(
            "agentSessions.export",
            export_request(json!({ "keep": "middle" }))
        ),
        "agents.invalidPayload"
    );
}

#[test]
fn export_keeps_whole_messages_within_its_bound_and_stops_reading() {
    let harness = Harness::new("export-bound", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    let mut records =
        vec![json!({ "type": "session", "id": "s1", "cwd": "/work/project", "at": 1_000 })];
    // About 1.2 MiB of messages, far beyond the 4 KiB asked for.
    for index in 0..3_000 {
        records.push(json!({
            "type": if index % 2 == 0 { "user" } else { "assistant" },
            "id": format!("m{index}"),
            "text": format!("message {index:04} {}", "x".repeat(380)),
        }));
    }
    write_records(&harness, "s1.jsonl", &records);
    sync(&harness);

    let start = harness.run(
        "agentSessions.export",
        export_request(json!({ "maxBytes": 4096 })),
    );
    let markdown = start["markdown"].as_str().expect("markdown");
    assert!(markdown.len() <= 4096, "{}", markdown.len());
    assert_eq!(start["truncated"], true);
    // No message is marked as the title, so the host's word stands in.
    assert!(markdown.starts_with("# 未命名会话\n"), "{markdown}");
    assert!(markdown.contains("message 0000"));
    assert!(!markdown.contains("message 2999"));
    assert!(markdown.ends_with("\n*更晚的消息未导出。*\n"));
    let kept = start["messages"].as_u64().expect("count");
    assert!((1..20).contains(&kept), "{kept}");
    for index in 0..kept {
        assert!(markdown.contains(&format!("message {index:04}")), "{index}");
    }
    // Reading stopped after the first window instead of the whole file.
    let lines_read: usize = harness
        .link
        .calls_of("sessions.read")
        .iter()
        .map(|read| read["items"][0]["lines"].as_array().map_or(0, Vec::len))
        .sum();
    assert!(lines_read < 1_000, "{lines_read}");

    let end = harness.run(
        "agentSessions.export",
        export_request(json!({ "maxBytes": 4096, "keep": "end" })),
    );
    let markdown = end["markdown"].as_str().expect("markdown");
    assert!(markdown.len() <= 4096, "{}", markdown.len());
    assert_eq!(end["truncated"], true);
    assert!(markdown.contains("message 2999"));
    assert!(!markdown.contains("message 0000"));
    assert!(markdown.contains("\n*更早的消息未导出。*\n"));
    // The kept messages are the last ones, still in file order.
    let at_2998 = markdown.find("message 2998").expect("message 2998");
    let at_2999 = markdown.find("message 2999").expect("message 2999");
    assert!(at_2998 < at_2999);
}

#[test]
fn subagents_join_the_plugin_threads_with_their_calls() {
    let harness = Harness::new("subagents", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    write_records(
        &harness,
        "s1.jsonl",
        &[
            json!({ "type": "session", "id": "s1", "cwd": "/work/project", "at": 1_000 }),
            json!({ "type": "call", "session": "s1", "key": "main", "at": 1_100, "input": 1 }),
            json!({ "type": "thread", "session": "s1", "id": "t1", "kind": "reviewer", "task": "Check the diff", "at": 1_200 }),
            json!({ "type": "call", "session": "s1", "key": "c1", "thread": "t1", "at": 1_300, "input": 100 }),
            json!({ "type": "call", "session": "s1", "key": "c2", "thread": "t1", "at": 1_400, "input": 50 }),
            json!({ "type": "call", "session": "s1", "key": "c3", "thread": "t2", "at": 1_250, "input": 7 }),
            json!({ "type": "thread", "session": "s1", "id": "t3", "parentThreadID": "t1", "task": "Look deeper", "at": 1_500 }),
        ],
    );
    sync(&harness);
    assert!(harness
        .link
        .calls_of("sessions.scan")
        .iter()
        .all(|scan| scan["threads"] == true));

    let answer = harness.run(
        "agentSessions.subagents",
        json!({ "agent": AGENT_KEY, "sessionID": "s1" }),
    );
    assert_eq!(answer["subagentsTruncated"], false, "{answer}");
    let subagents = answer["subagents"].as_array().expect("subagents");
    let ids: Vec<&str> = subagents
        .iter()
        .map(|subagent| subagent["threadID"].as_str().unwrap())
        .collect();
    // Earliest first: t1 started at 1200, t2's first call at 1250, t3 at 1500.
    assert_eq!(ids, ["t1", "t2", "t3"], "{answer}");

    let reviewer = &subagents[0];
    assert_eq!(reviewer["kind"], "reviewer");
    assert_eq!(reviewer["title"], "Check the diff");
    assert_eq!(reviewer["startedAtMs"], 1_200);
    assert_eq!(reviewer["usage"]["calls"], 2);
    assert_eq!(reviewer["usage"]["tokens"]["input"], 150);
    assert!(reviewer["usage"].get("key").is_none());
    let keys: Vec<&str> = reviewer["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["call"]["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["c1", "c2"]);
    assert_eq!(reviewer["callsTruncated"], false);

    // A thread only calls name has no description, only its usage.
    let unnamed = &subagents[1];
    assert!(unnamed.get("kind").is_none() && unnamed.get("title").is_none());
    assert_eq!(unnamed["usage"]["calls"], 1);

    let nested = &subagents[2];
    assert_eq!(nested["parentThreadID"], "t1");
    assert_eq!(nested["title"], "Look deeper");
    assert!(nested.get("usage").is_none());
    assert_eq!(nested["calls"], json!([]));

    assert_eq!(
        harness.refused(
            "agentSessions.subagents",
            json!({ "agent": AGENT_KEY, "sessionID": "missing" })
        ),
        "agentSessions.unknownSession"
    );
}

#[test]
fn subagents_are_empty_when_the_plugin_reports_none() {
    let harness = Harness::new("no-subagents", ALL_GRANTS);
    let now = crate::now_ms();
    write_session_file(&harness, now);
    sync(&harness);
    let answer = harness.run(
        "agentSessions.subagents",
        json!({ "agent": AGENT_KEY, "sessionID": "s1" }),
    );
    assert_eq!(
        answer,
        json!({ "subagents": [], "subagentsTruncated": false })
    );
}

#[test]
fn listed_groups_mark_root_temporary_and_hidden_folders() {
    let harness = Harness::new("categories", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    // The test directory is itself temporary, so the user's home is one
    // outside it; the files are found through the other session root.
    let (home, hidden) = if cfg!(windows) {
        ("C:\\Users\\me", "C:\\Users\\me\\.agent\\run")
    } else {
        ("/Users/me", "/Users/me/.agent/run")
    };
    harness.run(
        "agentSessions.configure",
        json!({
            "cacheDirectory": path_text(&harness.dir.path().join("cache")),
            "userHome": home,
            "environment": { "SAMPLE_HOME": path_text(&harness.dir.path().join("home").join(".sample")) },
        }),
    );
    write_records(
        &harness,
        "s.jsonl",
        &[
            json!({ "type": "session", "id": "a", "cwd": "/work/project", "at": 4_000 }),
            json!({ "type": "session", "id": "b", "cwd": "/tmp/scratch", "at": 3_000 }),
            json!({ "type": "session", "id": "c", "cwd": "/", "at": 2_000 }),
            json!({ "type": "session", "id": "d", "cwd": hidden, "at": 1_000 }),
            json!({ "type": "session", "id": "e", "cwd": "C:\\Users\\Me\\AppData\\Local\\Temp\\x", "at": 500 }),
        ],
    );
    sync(&harness);
    let answer = harness.run("agentSessions.list", json!({ "counts": true }));
    let categories: Vec<(String, Value)> = answer["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .map(|group| {
            (
                group["cwd"].as_str().unwrap().to_owned(),
                group.get("category").cloned().unwrap_or(Value::Null),
            )
        })
        .collect();
    assert_eq!(
        categories,
        [
            ("/work/project".to_owned(), Value::Null),
            ("/tmp/scratch".to_owned(), json!("temporary")),
            ("/".to_owned(), json!("root")),
            (hidden.to_owned(), json!("hidden")),
            (
                "C:\\Users\\Me\\AppData\\Local\\Temp\\x".to_owned(),
                json!("temporary")
            ),
        ]
    );
}

#[test]
fn session_actions_never_change_the_session_files() {
    let harness = Harness::new("read-only", ALL_GRANTS);
    configure(&harness, resumable_manifest(), ALL_GRANTS);
    harness.link.set_answer(session_backend);
    let mut records = conversation();
    records.push(
        json!({ "type": "thread", "session": "s1", "id": "t1", "task": "Sub task", "at": 1 }),
    );
    records.push(json!({ "type": "call", "session": "s1", "key": "c1", "thread": "t1", "at": 2, "input": 3 }));
    write_records(&harness, "s1.jsonl", &records);
    let sessions = harness.dir.path().join("home").join(".sample");
    let before = snapshot(&sessions);
    sync(&harness);

    let tool = path_text(&harness.tool);
    harness.run(
        "agentSessions.list",
        json!({ "counts": true, "titles": true }),
    );
    harness.run(
        "agentSessions.resume",
        json!({ "agent": AGENT_KEY, "sessionID": "s1", "toolPath": tool }),
    );
    for keep in ["start", "end"] {
        harness.run(
            "agentSessions.export",
            export_request(json!({ "keep": keep, "maxBytes": 4096 })),
        );
    }
    harness.run(
        "agentSessions.subagents",
        json!({ "agent": AGENT_KEY, "sessionID": "s1" }),
    );
    let found = harness.run(
        "agentSessions.search",
        json!({ "text": "question", "snippets": true }),
    );
    assert_eq!(found["hits"][0]["snippet"], "First question", "{found}");
    assert_eq!(snapshot(&sessions), before);
}

#[test]
fn search_hits_carry_snippets_with_the_words_marked_when_asked() {
    let harness = Harness::new("snippets", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    // Larger than a snippet may read: the hit stays, without a snippet.
    let huge = format!("connect 数据库 {}", "z ".repeat(150 * 1024));
    write_records(
        &harness,
        "s1.jsonl",
        &[
            json!({ "type": "session", "id": "s1", "cwd": "/work/project", "at": 1_000 }),
            json!({ "type": "user", "session": "s1", "span": true, "text": "Please Connect the 数据库 now" }),
            json!({ "type": "assistant", "session": "s1", "span": true, "text": huge }),
        ],
    );
    sync(&harness);

    let plain = harness.run("agentSessions.search", json!({ "text": "CONNECT 数据库" }));
    assert_eq!(plain["hits"].as_array().map(Vec::len), Some(2), "{plain}");
    assert!(plain["hits"][0].get("snippet").is_none());
    assert!(harness.link.calls_of("sessions.read").is_empty());

    let answer = harness.run(
        "agentSessions.search",
        json!({ "text": "CONNECT 数据库", "snippets": true }),
    );
    let hits = answer["hits"].as_array().expect("hits");
    let small = hits
        .iter()
        .find(|hit| hit["range"]["end"].as_u64() < Some(1_000))
        .expect("the short hit");
    assert_eq!(small["snippet"], "Please Connect the 数据库 now");
    // UTF-8 byte offsets: "Connect", then the three CJK characters, three
    // bytes each.
    assert_eq!(small["snippetMatches"], json!([[7, 14], [19, 28]]));
    let large = hits
        .iter()
        .find(|hit| hit["range"]["end"].as_u64() > Some(1_000))
        .expect("the long hit");
    assert!(large.get("snippet").is_none() && large.get("snippetMatches").is_none());
    // Only the short hit was read.
    let reads = harness.link.calls_of("sessions.read");
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0]["items"].as_array().map(Vec::len), Some(1));
}

#[test]
fn session_commands_refuse_an_agent_no_plugin_declares_with_one_code() {
    let harness = Harness::new("unknown-agent", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    write_records(&harness, "s1.jsonl", &conversation());
    sync(&harness);
    let tool = path_text(&harness.tool);
    // A key that does not split and one no plugin declares refuse alike.
    for agent in ["no-slash", "dev.lithe.test.agents/missing"] {
        for (command, payload) in [
            (
                "agentSessions.read",
                json!({ "agent": agent, "path": "/work/s1.jsonl", "range": { "start": 0, "end": 1 } }),
            ),
            (
                "agentSessions.page",
                json!({ "agent": agent, "path": "/work/s1.jsonl", "size": 10, "generation": 1, "cursor": 0, "direction": "after" }),
            ),
            (
                "agentSessions.resume",
                json!({ "agent": agent, "sessionID": "s1", "toolPath": tool }),
            ),
            (
                "agentSessions.export",
                json!({ "agent": agent, "sessionID": "s1", "labels": labels() }),
            ),
            (
                "agentSessions.subagents",
                json!({ "agent": agent, "sessionID": "s1" }),
            ),
        ] {
            let error = harness
                .runtime
                .execute(command, payload)
                .expect_err(command);
            assert_eq!(
                error.details.as_deref(),
                Some("agentSessions.unknownAgent"),
                "{command} {agent}"
            );
            assert!(
                matches!(error.code, ErrorCode::EntryNotFound),
                "{command} {agent}: {:?}",
                error.code
            );
        }
    }
}

/// The shared scan example: Core asks for prompt ranges, a backend that
/// ignores the flag keeps working, and a reported range comes back as the
/// call's preview.
#[test]
fn scan_prompt_ranges_follow_the_contract_example() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../shared/plugins/contract/v1/fixtures/agents/record-scan.json"
    ))
    .unwrap();
    let request = &fixture["request"];
    let text: String = request["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| format!("{}\n", line["text"].as_str().unwrap()))
        .collect();
    for mode in ["withoutPromptRanges", "withPromptRanges"] {
        let harness = Harness::new(mode, ALL_GRANTS);
        let result = fixture[mode]["result"].clone();
        harness
            .link
            .set_answer(move |function, params| match function {
                "sessions.scan" => Ok(result.clone()),
                _ => sample_backend(function, params),
            });
        let directory = harness.dir.path().join("home/.sample/sessions/project");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("s1.jsonl"), &text).unwrap();
        sync(&harness);
        let mut sent = harness.link.calls_of("sessions.scan")[0].clone();
        sent["path"] = request["path"].clone();
        assert_eq!(&sent, request, "{mode}");

        let calls = harness.run(
            "agentSessions.calls",
            json!({ "limit": 10, "previews": true }),
        );
        let row = &calls["calls"][0];
        let reported = &fixture[mode]["result"]["calls"][0];
        assert_eq!(
            row["call"].get("promptRange"),
            reported.get("promptRange"),
            "{mode}"
        );
        assert_eq!(
            row.get("promptPreview"),
            fixture[mode].get("promptPreview"),
            "{mode}"
        );
        // Without a prompt range nothing is read.
        let reads = harness.link.calls_of("sessions.read").len();
        assert_eq!(reads, usize::from(mode == "withPromptRanges"), "{mode}");
    }
}

/// A row says where its call is, so the host pages to it, and with
/// `previews` the start of its prompt: read once for the calls of a turn,
/// never for a prompt over the read bound, and never without `previews`.
#[test]
fn calls_carry_prompt_previews_and_where_to_page_to_them() {
    let harness = Harness::new("call-previews", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    let huge = "z ".repeat(150 * 1024);
    let path = write_records(
        &harness,
        "s1.jsonl",
        &[
            json!({ "type": "session", "id": "s1", "cwd": "/work/project", "at": 1_000 }),
            json!({ "type": "user", "session": "s1", "text": "  Fix the\n build  please ", "at": 1_010 }),
            json!({ "type": "assistant", "session": "s1", "text": "On it.", "at": 1_020 }),
            json!({ "type": "call", "session": "s1", "key": "c1", "at": 1_100, "input": 1 }),
            json!({ "type": "call", "session": "s1", "key": "c2", "at": 1_200, "input": 2 }),
            json!({ "type": "user", "session": "s1", "text": huge, "at": 1_300 }),
            json!({ "type": "call", "session": "s1", "key": "c3", "at": 1_400, "input": 3 }),
        ],
    );
    sync(&harness);
    assert!(harness
        .link
        .calls_of("sessions.scan")
        .iter()
        .all(|scan| scan["promptRanges"] == true));
    let size = fs::metadata(&path).unwrap().len();
    let listed = session_row(&harness, "s1");

    let plain = harness.run("agentSessions.calls", json!({ "limit": 10 }));
    let rows = plain["calls"].as_array().expect("rows");
    let keys: Vec<&str> = rows
        .iter()
        .map(|row| row["call"]["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["c3", "c2", "c1"]);
    for row in rows {
        assert_eq!(row["readBytes"], size, "{row}");
        assert_eq!(row["generation"], listed["generation"], "{row}");
        assert!(row.get("promptPreview").is_none(), "{row}");
    }
    assert_eq!(
        rows[1]["call"]["promptRange"],
        rows[2]["call"]["promptRange"]
    );
    assert_ne!(
        rows[0]["call"]["promptRange"],
        rows[1]["call"]["promptRange"]
    );
    assert!(harness.link.calls_of("sessions.read").is_empty());

    let previewed = harness.run(
        "agentSessions.calls",
        json!({ "limit": 10, "previews": true }),
    );
    let rows = previewed["calls"].as_array().expect("rows");
    // Over the read bound: the row stays, without a preview.
    assert!(rows[0].get("promptPreview").is_none(), "{previewed}");
    assert_eq!(rows[1]["promptPreview"], "Fix the build please");
    assert_eq!(rows[2]["promptPreview"], "Fix the build please");
    // The two calls of one turn read their prompt once.
    let reads = harness.link.calls_of("sessions.read");
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0]["items"].as_array().map(Vec::len), Some(1));

    // The page before the call's end ends with the call's own lines, and
    // the page from its prompt starts with the prompt.
    let c1 = &rows[2];
    let page = |cursor: &Value, direction: &str| {
        harness.run(
            "agentSessions.page",
            json!({
                "agent": c1["agent"], "path": c1["path"], "size": c1["readBytes"],
                "generation": c1["generation"], "cursor": cursor, "direction": direction
            }),
        )
    };
    let before = page(&c1["call"]["range"]["end"], "before");
    assert_eq!(before["end"], c1["call"]["range"]["end"], "{before}");
    let last = before["messages"]
        .as_array()
        .and_then(|m| m.last())
        .cloned();
    assert_eq!(last.map(|m| m["text"].clone()), Some(json!("On it.")));
    let after = page(&c1["call"]["promptRange"]["start"], "after");
    assert_eq!(
        after["start"], c1["call"]["promptRange"]["start"],
        "{after}"
    );
    assert_eq!(after["messages"][0]["role"], "user", "{after}");

    // A plugin that cannot read leaves the previews out and is logged once
    // for the prompt it could not read; the page still answers.
    harness.link.set_answer(|function, params| match function {
        "sessions.read" => Err(failure("plugin.function.failed")),
        _ => session_backend(function, params),
    });
    let (failed, logs) = capture::run(false, || {
        harness.run(
            "agentSessions.calls",
            json!({ "limit": 10, "previews": true }),
        )
    });
    assert_eq!(failed["total"], 3);
    assert!(failed["calls"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row.get("promptPreview").is_none()));
    let logged: Vec<_> = logs
        .iter()
        .filter(|log| log.event == "agent.records.excerpts_failed")
        .collect();
    assert_eq!(logged.len(), 1, "{logs:?}");
    let fields = &logged[0].fields;
    assert_eq!(fields["plugin"], PLUGIN);
    assert_eq!(fields["agent"], AGENT);
    assert_eq!(fields["purpose"], "previews");
    assert_eq!(fields["reason"], "agentSessions.readFailed");
    assert_eq!(fields["ranges"], 1);
    assert!(!format!("{logs:?}").contains("Fix the"));
}

#[test]
fn archived_sessions_hide_from_the_list_only_when_asked_and_keep_their_files() {
    let harness = Harness::new("archive", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    let configure_records = |data: bool| {
        let mut payload = json!({
            "cacheDirectory": path_text(&harness.dir.path().join("cache")),
            "userHome": path_text(&harness.dir.path().join("home")),
        });
        if data {
            payload["dataDirectory"] = json!(path_text(&harness.dir.path().join("data")));
        }
        harness.run("agentSessions.configure", payload);
    };
    configure_records(false);
    write_records(
        &harness,
        "s.jsonl",
        &[
            json!({ "type": "session", "id": "a", "cwd": "/work/project", "at": 3_000 }),
            json!({ "type": "session", "id": "b", "cwd": "/work/project", "at": 2_000 }),
            json!({ "type": "session", "id": "c", "cwd": "/work/other", "at": 1_000 }),
        ],
    );
    let sessions = harness.dir.path().join("home").join(".sample");
    let before = snapshot(&sessions);
    sync(&harness);
    let archive = |session: &str, archived: bool| json!({ "agent": AGENT_KEY, "sessionID": session, "archived": archived });
    assert_eq!(
        harness.refused("agentSessions.archive", archive("b", true)),
        "agentSessions.noDataDirectory"
    );

    configure_records(true);
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let background = harness.refused("agentSessions.archive", archive("b", true));
    trace::replace(previous);
    assert_eq!(background, "agentSessions.userActionRequired");
    harness.run("agentSessions.archive", archive("b", true));
    harness.run("agentSessions.archive", archive("b", true));
    let listed = |archived: Option<&str>| {
        let mut payload = json!({ "counts": true });
        if let Some(archived) = archived {
            payload["archived"] = json!(archived);
        }
        let answer = harness.run("agentSessions.list", payload);
        let ids: Vec<(String, bool)> = answer["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .map(|session| {
                (
                    session["sessionID"].as_str().unwrap().to_owned(),
                    session["archived"] == json!(true),
                )
            })
            .collect();
        (ids, answer["total"].clone())
    };
    let row = |id: &str, archived: bool| (id.to_owned(), archived);
    assert_eq!(
        listed(None),
        (
            vec![row("a", false), row("b", true), row("c", false)],
            json!(3)
        )
    );
    assert_eq!(
        listed(Some("hide")),
        (vec![row("a", false), row("c", false)], json!(2))
    );
    assert_eq!(listed(Some("only")), (vec![row("b", true)], json!(1)));

    // The mark is user data: it outlives the cache and a new configure.
    configure_records(true);
    assert_eq!(listed(Some("only")), (vec![row("b", true)], json!(1)));

    harness.run("agentSessions.archive", archive("b", false));
    assert_eq!(listed(Some("only")), (vec![], json!(0)));
    harness.run("agentSessions.archive", archive("c", true));
    harness.run(
        "agentSessions.forget",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    sync(&harness);
    assert_eq!(listed(Some("only")), (vec![], json!(0)));

    assert_eq!(
        harness.refused(
            "agentSessions.archive",
            json!({ "agent": "nokey", "sessionID": "a", "archived": true })
        ),
        "agentSessions.unknownAgent"
    );
    assert_eq!(
        harness.refused("agentSessions.archive", archive("", true)),
        "agentSessions.invalidSession"
    );
    assert_eq!(
        snapshot(&sessions),
        before,
        "archiving never changes the session files"
    );
}

fn history_fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../fixtures/agents/session-history-v1.json"
    ))
    .unwrap()
}

#[test]
fn archived_search_filters_before_the_hit_limit() {
    let harness = Harness::new("archive-search", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    harness.run(
        "agentSessions.configure",
        json!({
            "cacheDirectory": harness.dir.path().join("cache"),
            "userHome": harness.dir.path().join("home"),
            "dataDirectory": harness.dir.path().join("data")
        }),
    );
    write_records(
        &harness,
        "history.jsonl",
        &[
            json!({"type":"user", "session":"a", "span":true, "text":"history"}),
            json!({"type":"user", "session":"b", "span":true, "text":"history"}),
        ],
    );
    sync(&harness);
    let fixture = history_fixture();
    harness.run("agentSessions.archive", fixture["archive"].clone());
    for case in fixture["search"].as_array().unwrap() {
        let answer = harness.run("agentSessions.search", case["request"].clone());
        let ids: Vec<_> = answer["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| &hit["sessionID"])
            .collect();
        assert_eq!(json!(ids), case["sessionIDs"], "{case}");
    }
    assert_eq!(
        harness.refused(
            "agentSessions.search",
            json!({"text":"history", "archived":"invalid"})
        ),
        "agents.invalidPayload"
    );
}

#[cfg(unix)]
#[test]
fn preflight_rejects_a_link_even_when_it_resolves_to_the_original_file() {
    let harness = Harness::new("preflight-links", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    harness.run(
        "agentSessions.configure",
        json!({
            "cacheDirectory": harness.dir.path().join("cache"),
            "userHome": harness.dir.path().join("home")
        }),
    );
    let path = write_records(
        &harness,
        "own.jsonl",
        &[json!({"type":"session", "id":"c", "at":1})],
    );
    sync(&harness);
    let check = || {
        harness.run(
            "agentSessions.files",
            history_fixture()["files"]["request"].clone(),
        )
    };
    assert_eq!(check()["trashable"], true);
    for part in [
        &*path,
        path.parent().unwrap(),
        path.parent().unwrap().parent().unwrap(),
    ] {
        let moved = part.with_extension("moved");
        fs::rename(part, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, part).unwrap();
        assert_eq!(check()["trashable"], false);
        fs::remove_file(part).unwrap();
        fs::rename(moved, part).unwrap();
    }
}

#[test]
fn session_files_say_which_other_sessions_share_them() {
    let harness = Harness::new("session-files", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    harness.run(
        "agentSessions.configure",
        json!({
            "cacheDirectory": path_text(&harness.dir.path().join("cache")),
            "userHome": path_text(&harness.dir.path().join("home")),
        }),
    );
    write_records(
        &harness,
        "shared.jsonl",
        &[
            json!({ "type": "session", "id": "a", "cwd": "/work", "at": 2_000 }),
            json!({ "type": "session", "id": "b", "cwd": "/work", "at": 1_000 }),
        ],
    );
    write_records(
        &harness,
        "family.jsonl",
        &[
            json!({"type":"session", "id":"parent", "at":1}),
            json!({"type":"session", "id":"child", "parent":"parent", "at":2}),
        ],
    );
    write_records(
        &harness,
        "punctuation.jsonl",
        &[
            json!({"type":"session", "id":"main", "at":1}),
            json!({"type":"user", "session":"other", "span":true, "text":"..."}),
        ],
    );
    let own = write_records(
        &harness,
        "own.jsonl",
        &[json!({ "type": "session", "id": "c", "cwd": "/work", "at": 3_000 })],
    );
    sync(&harness);
    let files = |session: &str| {
        harness.run(
            "agentSessions.files",
            json!({ "agent": AGENT_KEY, "sessionID": session }),
        )["files"]
            .as_array()
            .expect("files")
            .iter()
            .map(|file| {
                let path = file["path"].as_str().expect("path");
                let name = path.rsplit(['/', '\\']).next().unwrap().to_owned();
                (name, file["otherSessions"].as_u64().expect("count"))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(files("a"), vec![("shared.jsonl".to_owned(), 1)]);
    assert_eq!(files("c"), vec![("own.jsonl".to_owned(), 0)]);
    let fixture = history_fixture();
    let request = &fixture["files"]["request"];
    let check = || harness.run("agentSessions.files", request.clone());
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let background = harness.refused("agentSessions.files", request.clone());
    trace::replace(previous);
    assert_eq!(background, "agentSessions.userActionRequired");
    for id in ["parent", "a", "main"] {
        let answer = harness.run(
            "agentSessions.files",
            json!({"agent":AGENT_KEY,"sessionID":id}),
        );
        assert_eq!(answer["trashable"], false);
    }
    assert_eq!(files("parent"), vec![("family.jsonl".to_owned(), 0)]);
    let first = check();
    let metadata = fs::metadata(&own).unwrap();
    let mut expected = fixture["files"]["response"].clone();
    let row = &mut expected["files"][0];
    row["path"] = json!(own);
    row["size"] = json!(metadata.len());
    row["modifiedMs"] = json!(metadata
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64);
    row["generation"] = session_row(&harness, "c")["generation"].clone();
    assert_eq!(first, expected);
    assert_eq!(check(), first);
    let mut excluded = manifest();
    excluded["agents"][0]["sessionSources"][0]["include"] = json!(["**/*.other"]);
    configure(&harness, excluded, ALL_GRANTS);
    assert_eq!(check()["trashable"], false);
    configure(&harness, manifest(), ALL_GRANTS);
    let alias = own.with_extension("alias");
    fs::hard_link(&own, &alias).unwrap();
    assert_eq!(check()["trashable"], false);
    fs::remove_file(&alias).unwrap();
    assert_eq!(check(), first);
    fs::write(&own, "changed").unwrap();
    assert_eq!(check()["trashable"], false);
    fs::remove_file(&own).unwrap();
    assert_eq!(check()["trashable"], false);
    assert_eq!(
        harness.refused(
            "agentSessions.files",
            json!({ "agent": AGENT_KEY, "sessionID": "missing" })
        ),
        "agentSessions.unknownSession"
    );
    assert_eq!(
        harness.refused(
            "agentSessions.files",
            json!({ "agent": "nokey", "sessionID": "a" })
        ),
        "agentSessions.unknownAgent"
    );
}

#[test]
fn sync_skips_backend_when_all_files_are_unchanged_and_refuses_when_new_or_changed() {
    let harness = Harness::new("lazy-backend-sync", ALL_GRANTS);
    harness.link.set_answer(session_backend);
    let path = write_records(
        &harness,
        "already-indexed.jsonl",
        &[
            json!({ "type": "session", "id": "s1", "cwd": "/work", "at": 1_000 }),
            json!({ "type": "call", "session": "s1", "key": "c1", "input": 12, "at": 1_100 }),
        ],
    );
    let first = sync(&harness);
    assert_eq!(first["filesRead"], 1);
    assert_eq!(harness.link.calls_of("sessions.scan").len(), 1);

    // Stop the backend: re-syncing unchanged files succeeds without calling the backend.
    harness.link.set_backend(None);
    let second = sync(&harness);
    assert_eq!(second["filesRead"], 0);
    assert_eq!(second["filesUnchanged"], 1);
    assert_eq!(harness.link.calls_of("sessions.scan").len(), 1);

    // Adding a new file while the backend is stopped reports backendUnavailable cleanly
    // without losing already-indexed sessions.
    let second_path = write_records(
        &harness,
        "new-session.jsonl",
        &[
            json!({ "type": "session", "id": "s2", "cwd": "/work", "at": 2_000 }),
            json!({ "type": "call", "session": "s2", "key": "c2", "input": 34, "at": 2_100 }),
        ],
    );
    assert_eq!(
        harness.refused(
            "agentSessions.sync",
            json!({ "pluginID": PLUGIN, "agentID": AGENT })
        ),
        "agentSessions.backendUnavailable"
    );
    assert_eq!(session_row(&harness, "s1")["sessionID"], "s1");

    // Once the backend starts, the pending new file is indexed cleanly.
    harness.link.set_backend(Some(BACKEND));
    let third = sync(&harness);
    assert_eq!(third["filesRead"], 1);
    assert_eq!(third["filesUnchanged"], 1);
    assert_eq!(session_row(&harness, "s2")["sessionID"], "s2");

    // Removing a file while the backend is stopped also succeeds without starting it.
    fs::remove_file(second_path).unwrap();
    harness.link.set_backend(None);
    let fourth = sync(&harness);
    assert_eq!(fourth["filesRemoved"], 1);
    assert_eq!(fourth["filesUnchanged"], 1);
    assert!(session_row(&harness, "s2").is_null());
    assert!(path.exists());
}

#[test]
fn sync_preserves_committed_rate_limits_on_partial_abort_without_publishing_uncommitted_snapshots()
{
    let harness = Harness::new("partial-abort-rate-limits", ALL_GRANTS);
    let mut dual = manifest();
    dual["agents"][0]["sessionSources"] = json!([
        {
            "id": "source-a",
            "roots": ["${userHome}/.sample/sessions/a"],
            "include": ["**/*.jsonl"],
            "format": "jsonLines",
            "scan": "sessions.scanA",
            "read": "sessions.read"
        },
        {
            "id": "source-b",
            "roots": ["${userHome}/.sample/sessions/b"],
            "include": ["**/*.jsonl"],
            "format": "jsonLines",
            "scan": "sessions.scanB",
            "read": "sessions.read"
        }
    ]);
    configure(&harness, dual, ALL_GRANTS);
    harness.run(
        "agentSessions.configure",
        json!({
            "cacheDirectory": path_text(&harness.dir.path().join("cache")),
            "dataDirectory": path_text(&harness.dir.path().join("data")),
            "userHome": path_text(&harness.dir.path().join("home")),
        }),
    );
    harness.link.set_answer(|function, params| match function {
        "sessions.scanA" | "sessions.scanB" => Ok(scan(params)),
        _ => session_backend(function, params),
    });

    let write_under = |h: &Harness, rel: &str, records: &[Value]| -> PathBuf {
        let path = h.dir.path().join("home/.sample/sessions").join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text: String = records.iter().map(|record| format!("{record}\n")).collect();
        fs::write(&path, text).unwrap();
        path
    };

    write_under(
        &harness,
        "a/one.jsonl",
        &[
            json!({ "type": "session", "id": "sa", "cwd": "/work", "at": 1_000 }),
            json!({ "type": "call", "session": "sa", "key": "ca", "input": 10, "at": 1_100 }),
            json!({ "type": "limits", "used": 42.0, "at": 5_000 }),
        ],
    );
    write_under(
        &harness,
        "b/two.jsonl",
        &[
            json!({ "type": "session", "id": "sb", "cwd": "/work", "at": 2_000 }),
            json!({ "type": "call", "session": "sb", "key": "cb", "input": 20, "at": 2_100 }),
        ],
    );

    // First sync scans source-a (committing its cursor + rate limit) and aborts on source-b.
    harness
        .link
        .unavailable_functions
        .lock()
        .unwrap()
        .insert("sessions.scanB".to_string());
    assert_eq!(
        harness.refused(
            "agentSessions.sync",
            json!({ "pluginID": PLUGIN, "agentID": AGENT })
        ),
        "agentSessions.backendUnavailable"
    );

    // Register scanB and retry: a/one.jsonl is already indexed (unchanged) and b/two.jsonl
    // carries no rate limits, yet the committed rate limit from source-a must be preserved.
    harness.link.unavailable_functions.lock().unwrap().clear();
    let retried = sync(&harness);
    assert_eq!(retried["filesUnchanged"], 1);
    assert_eq!(retried["filesRead"], 1);
    let stats = harness.run("agentSessions.stats", json!({ "groupBy": "agent" }));
    assert_eq!(stats["rateLimits"][0]["windows"][0]["usedPercent"], 42.0);
    let history = harness.run(
        "agentUsage.rateLimitHistory",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    assert_eq!(history["windows"][0]["points"][0]["usedPercent"], 42.0);

    // Uncommitted converted snapshots must NOT publish their rate limits if snapshot sync aborts.
    let snap = Harness::new("uncommitted-snapshot-rate-limits", ALL_GRANTS);
    let mut mixed = manifest();
    mixed["agents"][0]["sessionSources"] = json!([
        {
            "id": "converted",
            "roots": ["${userHome}/.sample/sessions/raw"],
            "include": ["**/*.db"],
            "format": "jsonLines",
            "convert": "sessions.convert",
            "scan": "sessions.scanConverted",
            "read": "sessions.read"
        },
        {
            "id": "ordinary",
            "roots": ["${userHome}/.sample/sessions/plain"],
            "include": ["**/*.jsonl"],
            "format": "jsonLines",
            "scan": "sessions.scanPlain",
            "read": "sessions.read"
        }
    ]);
    configure(&snap, mixed, ALL_GRANTS);
    let converted_line = format!(
        "{}\n{}\n",
        json!({ "type": "session", "id": "sc", "cwd": "/work", "at": 1_000 }),
        json!({ "type": "limits", "used": 88.0, "at": 9_000 })
    );
    snap.link
        .set_answer(move |function, params| match function {
            "sessions.convert" => Ok(json!({
                "files": [{ "name": "history.jsonl", "content": converted_line }]
            })),
            "sessions.scanConverted" | "sessions.scanPlain" => Ok(scan(params)),
            _ => session_backend(function, params),
        });
    let raw_db = write_under(&snap, "raw/records.db", &[]);
    fs::write(&raw_db, [0xff, 0, 1]).unwrap();
    write_under(
        &snap,
        "plain/p.jsonl",
        &[json!({ "type": "session", "id": "sp", "cwd": "/work", "at": 2_000 })],
    );
    snap.link
        .unavailable_functions
        .lock()
        .unwrap()
        .insert("sessions.scanPlain".to_string());
    assert_eq!(
        snap.refused(
            "agentSessions.sync",
            json!({ "pluginID": PLUGIN, "agentID": AGENT })
        ),
        "agentSessions.backendUnavailable"
    );
    let snap_stats = snap.run("agentSessions.stats", json!({ "groupBy": "agent" }));
    assert!(
        snap_stats["rateLimits"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "uncommitted conversion snapshot must not publish rate limits: {snap_stats}"
    );
}
