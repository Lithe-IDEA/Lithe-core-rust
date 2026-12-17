//! Conversion is an authorized snapshot operation, not an incremental file read.

use super::*;

mod paged;

fn converted() -> Value {
    let mut manifest = manifest();
    let source = &mut manifest["agents"][0]["sessionSources"][0];
    source["include"] = json!(["**/*.db"]);
    source["convert"] = json!("sessions.convert");
    manifest
}

fn request() -> Value {
    json!({"pluginID":PLUGIN,"agentID":AGENT})
}

fn output(id: &str) -> Value {
    let session = json!({"type":"session","id":id,"at":1});
    let message =
        json!({"type":"user","session":id,"text":"private 你好","span":true,"title":true});
    json!({"files":[{"name":"history.jsonl","content":format!("{session}\n{message}\n")} ]})
}

fn respond(harness: &Harness, answer: Value) {
    harness.link.set_answer(move |function, params| {
        if function == "sessions.convert" {
            return Ok(answer.clone());
        }
        session_backend(function, params)
    });
}

fn setup(name: &str) -> (Harness, PathBuf) {
    let harness = Harness::new(name, ALL_GRANTS);
    configure(&harness, converted(), ALL_GRANTS);
    let path = write_records(&harness, "records.db", &[]);
    fs::write(&path, [0xff, 0, 1]).unwrap();
    respond(&harness, output("first"));
    (harness, path)
}

fn read_request(row: &Value) -> Value {
    json!({"agent":AGENT_KEY,"path":row["path"],"range":{"start":0,"end":row["readBytes"]}})
}

#[test]
fn every_sync_converts_sorted_inputs_and_only_cached_lines_are_read() {
    let (h, raw) = setup("convert");
    let other = write_records(&h, "a.db", &[]);
    write_records(&h, "ignored.jsonl", &[]);
    let before = snapshot(&h.dir.path().join("home"));
    assert_eq!(sync(&h)["filesRead"], 1);
    let row = session_row(&h, "first");
    let path = PathBuf::from(row["path"].as_str().unwrap());
    assert!(path.starts_with(h.dir.path().join("cache/session-snapshots")));
    assert_eq!(path.file_name().unwrap(), "history.jsonl");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        output("first")["files"][0]["content"]
    );
    assert_eq!(h.link.calls_of("sessions.scan")[0]["path"], row["path"]);
    assert_eq!(
        h.run("agentSessions.read", read_request(&row))["messages"][0]["text"],
        "private 你好"
    );
    assert_eq!(
        h.run("agentSessions.list", json!({"titles":true}))["sessions"][0]["title"],
        "private 你好"
    );
    assert_eq!(
        h.run(
            "agentSessions.files",
            json!({"agent":AGENT_KEY,"sessionID":"first"})
        ),
        json!({"files":[],"trashable":false})
    );
    assert_eq!(sync(&h)["filesUnchanged"], 1);
    respond(&h, output("next"));
    sync(&h);
    assert!(session_row(&h, "first").is_null());
    assert!(!path.exists());
    assert_eq!(session_row(&h, "next")["sessionID"], "next");
    let calls = h.link.calls_of("sessions.convert");
    assert_eq!(
        calls,
        vec![json!({"agentID":AGENT,"sourceID":"projects","paths":[other,raw]}); 3]
    );
    assert_eq!(snapshot(&h.dir.path().join("home")), before);
    fs::remove_file(raw).unwrap();
    fs::remove_file(other).unwrap();
    h.link.set_backend(None);
    assert_eq!(sync(&h)["filesRemoved"], 1);
    assert!(session_row(&h, "next").is_null());
    assert_eq!(h.link.calls_of("sessions.convert").len(), 3);
}

#[test]
fn conversion_or_scan_failure_does_not_replace_the_last_good_snapshot() {
    let (h, _) = setup("convert-failure");
    sync(&h);
    let row = session_row(&h, "first");
    for invalid in [
        json!({}),
        json!({"files":null}),
        json!({"files":[],"truncated":true}),
        json!({"files":[{"name":"a.jsonl","content":"{}\n"},{"name":"A.jsonl","content":"{}\n"}]}),
        json!({"files":[{"name":"a.jsonl","content":"not-json\n"}]}),
    ] {
        respond(&h, invalid);
        assert_eq!(
            h.refused("agentSessions.sync", request()),
            "agentSessions.invalidConversion"
        );
    }
    for name in [
        "../escape.jsonl",
        "/out.jsonl",
        ".jsonl",
        "dir\\a.jsonl",
        "NUL.jsonl",
        "a:ads.jsonl",
        "a.db",
    ] {
        let mut invalid = output("next");
        invalid["files"][0]["name"] = json!(name);
        respond(&h, invalid);
        assert_eq!(
            h.refused("agentSessions.sync", request()),
            "agentSessions.invalidConversion"
        );
    }
    h.link.set_answer(|function, params| match function {
        "sessions.convert" => Ok(output("next")),
        "sessions.scan" => Err(failure("private")),
        _ => session_backend(function, params),
    });
    let (reason, logs) = capture::run(false, || h.refused("agentSessions.sync", request()));
    assert_eq!(reason, "agentSessions.scanFailed");
    let log = logs
        .iter()
        .find(|l| l.event == "agent.records.sync_failed")
        .unwrap();
    assert_eq!(log.fields["reason"], reason);
    assert!(!format!("{:?}", log.fields).contains("private"));
    assert_eq!(session_row(&h, "first"), row);
    assert_eq!(
        h.run("agentSessions.read", read_request(&row))["messages"][0]["text"],
        "private 你好"
    );
    respond(&h, json!({"files":[]}));
    assert_eq!(sync(&h)["filesRemoved"], 1);
}

#[test]
fn conversion_is_grant_gated_and_forget_never_removes_inputs() {
    let (h, raw) = setup("convert-revoke");
    sync(&h);
    let row = session_row(&h, "first");
    let path = Path::new(row["path"].as_str().unwrap());
    configure(&h, converted(), &["backend.launch", "agents.run"]);
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.readNotGranted"
    );
    assert_eq!(
        h.refused("agentSessions.read", read_request(&row)),
        "agentSessions.readNotGranted"
    );
    assert!(session_row(&h, "first").is_null());
    assert_eq!(h.link.calls_of("sessions.convert").len(), 1);
    assert_eq!(h.run("agentSessions.forget", request())["files"], 1);
    assert!(!path.exists());
    assert_eq!(fs::read(raw).unwrap(), [0xff, 0, 1]);
}

#[test]
fn an_overlapping_direct_glob_cannot_scan_or_trash_raw_files() {
    let (h, raw) = setup("convert-overlap");
    let mut declaration = converted();
    let mut direct = manifest()["agents"][0]["sessionSources"][0].clone();
    direct["id"] = json!("direct");
    direct["include"] = json!(["**/*"]);
    declaration["agents"][0]["sessionSources"]
        .as_array_mut()
        .unwrap()
        .insert(0, direct);
    configure(&h, declaration, ALL_GRANTS);
    let path = write_records(
        &h,
        "direct.jsonl",
        &[json!({"type":"session","id":"direct","at":3})],
    );
    assert_eq!(sync(&h)["filesListed"], 2);
    assert_eq!(session_row(&h, "direct")["path"], path_text(&path));
    assert!(h
        .link
        .calls_of("sessions.scan")
        .iter()
        .all(|call| call["path"] != path_text(&raw)));
    for (id, trashable) in [("direct", true), ("first", false)] {
        let result = h.run(
            "agentSessions.files",
            json!({"agent":AGENT_KEY,"sessionID":id}),
        );
        assert_eq!(result["trashable"], trashable);
        assert!(!result.to_string().contains("records.db"));
    }
}

#[test]
fn repeated_names_are_isolated_and_a_later_source_cannot_publish_a_partial_set() {
    let (h, _) = setup("convert-many");
    let mut manifest = converted();
    let sources = manifest["agents"][0]["sessionSources"]
        .as_array_mut()
        .unwrap();
    let mut second = sources[0].clone();
    second["id"] = json!("another");
    sources.push(second);
    configure(&h, manifest, ALL_GRANTS);
    h.link.set_answer(|function, params| match function {
        "sessions.convert" => Ok(output(params["sourceID"].as_str().unwrap())),
        _ => session_backend(function, params),
    });
    assert_eq!(sync(&h)["filesRead"], 2);
    let a = session_row(&h, "projects");
    let b = session_row(&h, "another");
    assert_ne!(a["path"], b["path"]);
    for row in [&a, &b] {
        h.run("agentSessions.read", read_request(row));
        let calls = h.link.calls_of("sessions.read");
        assert_eq!(calls.last().unwrap()["sourceID"], row["sessionID"]);
    }
    h.link.set_answer(|function, params| match function {
        "sessions.convert" if params["sourceID"] == "projects" => Ok(output("replacement")),
        "sessions.convert" => Err(failure("plugin.function.timeout")),
        _ => session_backend(function, params),
    });
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.conversionTimeout"
    );
    assert_eq!(session_row(&h, "projects"), a);
    assert_eq!(session_row(&h, "another"), b);
    assert!(session_row(&h, "replacement").is_null());
}

#[test]
fn a_grant_withdrawn_during_conversion_discards_the_result() {
    let (h, _) = setup("convert-in-flight");
    sync(&h);
    let original = session_row(&h, "first");
    let runtime = Arc::downgrade(&h.runtime);
    h.link.set_answer(move |function, params| {
        if function == "sessions.convert" {
            runtime.upgrade().unwrap().execute("agents.configure",json!({"plugins": [{"manifest":converted(),"grantedPermissions":["backend.launch"]}]})).unwrap();
            return Ok(output("revoked"));
        }
        session_backend(function, params)
    });
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.readNotGranted"
    );
    assert_eq!(h.link.calls_of("sessions.scan").len(), 1);
    configure(&h, converted(), ALL_GRANTS);
    assert_eq!(session_row(&h, "first"), original);
}

#[test]
fn competing_writer_cannot_publish_or_remove_an_in_flight_snapshot() {
    let (h, _) = setup("convert-lock");
    sync(&h);
    let previous = session_row(&h, "first");
    let other = Runtime::new(h.link.clone());
    other
        .execute(
            "agents.configure",
            json!({"plugins":[{"manifest":converted(),"grantedPermissions":ALL_GRANTS}]}),
        )
        .unwrap();
    other.execute("agentSessions.configure",json!({"cacheDirectory":h.dir.path().join("cache"),"userHome":h.dir.path().join("home")})).unwrap();
    h.link.set_answer(move |function, params| {
        if function == "sessions.convert" {
            for op in ["agentSessions.sync", "agentSessions.forget"] {
                let err = other.execute(op, request()).unwrap_err();
                assert_eq!(err.details.as_deref(), Some("agentSessions.conversionBusy"));
            }
            return Ok(output("new"));
        }
        session_backend(function, params)
    });
    sync(&h);
    h.link.set_answer(session_backend);
    assert!(!Path::new(previous["path"].as_str().unwrap()).exists());
    assert_eq!(session_row(&h, "new")["sessionID"], "new");
}

#[test]
fn invalid_sizes_and_missing_lf_never_truncate_a_snapshot() {
    let (h, _) = setup("convert-budget");
    sync(&h);
    let row = session_row(&h, "first");
    let large = format!("\"{}\"\n", "a".repeat((8 << 20) - 3));
    for invalid in [
        json!({"files":[{"name":format!("{}.jsonl","x".repeat(123)),"content":"{}\n"}]}),
        json!({"files":vec![json!({"name":"a.jsonl","content":"{}\n"});4097]}),
        json!({"files":[{"name":"a.jsonl","content":format!(" {large}")}]}),
        json!({"files":[{"name":"a.jsonl","content":large},{"name":"b.jsonl","content":large},{"name":"c.jsonl","content":"0\n"}]}),
    ] {
        respond(&h, invalid);
        assert_eq!(
            h.refused("agentSessions.sync", request()),
            "agentSessions.conversionLimit"
        );
    }
    respond(&h, json!({"files":[{"name":"a.jsonl","content":"{}"}]}));
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.invalidConversion"
    );
    assert_eq!(session_row(&h, "first"), row);
}

#[cfg(unix)]
#[test]
fn raw_and_private_links_are_rejected_without_following_them() {
    let (h, raw) = setup("convert-links");
    sync(&h);
    let row = session_row(&h, "first");
    let cache = Path::new(row["path"].as_str().unwrap());
    for path in [
        raw.as_path(),
        raw.parent().unwrap().parent().unwrap(),
        cache,
        cache.parent().unwrap(),
    ] {
        let moved = path.with_extension("moved");
        fs::rename(path, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, path).unwrap();
        if path.starts_with(h.dir.path().join("cache")) {
            assert_eq!(
                h.refused("agentSessions.read", read_request(&row)),
                "agentSessions.conversionCacheFailed"
            );
        } else {
            assert_eq!(
                h.refused("agentSessions.sync", request()),
                "agentSessions.discoveryFailed"
            );
        }
        fs::remove_file(path).unwrap();
        fs::rename(moved, path).unwrap();
    }
    assert_eq!(h.link.calls_of("sessions.convert").len(), 1);
}
