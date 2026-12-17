//! Paged conversions publish a whole source, not a succession of deltas.

use super::*;
use lithe_protocol::cancellation;

fn paged() -> Value {
    let mut manifest = converted();
    manifest["agents"][0]["sessionSources"][0]["paged"] = json!(true);
    manifest
}

fn committed(name: &str) -> (Harness, Value) {
    let (h, _) = setup(name);
    sync(&h);
    configure(&h, paged(), ALL_GRANTS);
    let row = session_row(&h, "first");
    (h, row)
}

#[test]
fn pages_reuse_committed_bytes_assemble_lines_and_remove_omissions() {
    let (h, raw) = setup("paged");
    configure(&h, paged(), ALL_GRANTS);
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../../fixtures/agents/record-convert-paged-v1.json"
    ))
    .unwrap();
    respond(&h, fixture["initial"].clone());
    assert_eq!(sync(&h)["filesRead"], 2);
    let original = session_row(&h, "first");
    let removed = session_row(&h, "removed");
    let pages = fixture["pages"].clone();
    h.link.set_answer(move |function, params| match function {
        "sessions.convert" => Ok(pages[usize::from(params.get("cursor").is_some())].clone()),
        _ => session_backend(function, params),
    });
    let report = sync(&h);
    assert_eq!(report["filesRead"], 1);
    assert_eq!(report["filesUnchanged"], 1);
    assert_eq!(report["filesRemoved"], 1);
    assert_eq!(session_row(&h, "first"), original);
    assert!(session_row(&h, "removed").is_null());
    assert!(!Path::new(removed["path"].as_str().unwrap()).exists());
    let row = session_row(&h, "another");
    assert_eq!(
        h.run("agentSessions.read", read_request(&row))["messages"][0]["text"],
        "完成"
    );
    let known = json!({"history.jsonl":fixture["historyHash"],
        "removed.jsonl":"3d372edeb30c8978882a8cedba70c1b6cbbffdba0a7e04d39cefb660b1cbf6a1"});
    assert_eq!(
        h.link.calls_of("sessions.convert"),
        vec![
            json!({"agentID":AGENT,"sourceID":"projects","paths":[raw],"known":{}}),
            json!({"agentID":AGENT,"sourceID":"projects","paths":[raw],"known":known}),
            json!({"agentID":AGENT,"sourceID":"projects","paths":[raw],"cursor":"batch:2"}),
        ]
    );
    respond(
        &h,
        json!({"files":[{"name":"history.jsonl","unchanged":true}]}),
    );
    assert_eq!(sync(&h)["filesUnchanged"], 1);
    assert_eq!(h.link.calls_of("sessions.scan").len(), 3);
    respond(&h, json!({"files":[]}));
    assert_eq!(sync(&h)["filesRemoved"], 1);
}

#[test]
fn false_keeps_the_legacy_wire_shape_and_larger_response_budget() {
    let (h, raw) = setup("paged-false");
    let mut manifest = converted();
    manifest["agents"][0]["sessionSources"][0]["paged"] = json!(false);
    configure(&h, manifest, ALL_GRANTS);
    respond(
        &h,
        json!({"files":[{"name":"big.jsonl","content":format!("\"{}\"\n", "a".repeat(1 << 20))}]}),
    );
    assert_eq!(sync(&h)["filesRead"], 1);
    assert_eq!(
        h.link.calls_of("sessions.convert"),
        vec![json!({"agentID":AGENT,"sourceID":"projects","paths":[raw]})]
    );
    respond(&h, json!({"files":[],"nextCursor":"x"}));
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.invalidConversion"
    );
}

#[test]
fn only_this_sources_indexed_generations_are_offered() {
    let (h, row) = committed("paged-index");
    let path = Path::new(row["path"].as_str().unwrap());
    let root = path.parent().unwrap().parent().unwrap();
    let name = "orphan.jsonl";
    let orphan = root.join(lithe_agent_sessions::snapshot_digest(name, b"{}\n"));
    fs::create_dir(&orphan).unwrap();
    fs::set_permissions(&orphan, root.metadata().unwrap().permissions()).unwrap();
    fs::write(orphan.join(name), b"{}\n").unwrap();
    fs::set_permissions(orphan.join(name), path.metadata().unwrap().permissions()).unwrap();
    let mut manifest = paged();
    let sources = manifest["agents"][0]["sessionSources"]
        .as_array_mut()
        .unwrap();
    let mut second = sources[0].clone();
    second["id"] = json!("second");
    sources.push(second);
    configure(&h, manifest, ALL_GRANTS);
    h.link.set_answer(|function, params| match function {
        "sessions.convert" => Ok(json!({"files":[{"name":"history.jsonl","unchanged":true}]})),
        _ => session_backend(function, params),
    });
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.invalidConversion"
    );
    let calls = h.link.calls_of("sessions.convert");
    assert_eq!(calls[1]["known"].as_object().unwrap().len(), 1);
    assert_eq!(calls[2]["known"], json!({}));
    assert_eq!(session_row(&h, "first"), row);
    assert!(!orphan.exists());
}

#[test]
fn a_changed_copy_is_not_offered_or_accepted_after_the_last_page() {
    let (h, row) = committed("paged-tamper");
    let path = PathBuf::from(row["path"].as_str().unwrap());
    let bytes = fs::read(&path).unwrap();
    let target = path.clone();
    h.link.set_answer(move |function, params| match function {
        "sessions.convert" if params.get("cursor").is_none() => Ok(json!({
            "files":[{"name":"history.jsonl","unchanged":true}],"nextCursor":"last"})),
        "sessions.convert" => {
            fs::write(&target, b"{}\n").unwrap();
            Ok(json!({"files":[]}))
        }
        _ => session_backend(function, params),
    });
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.conversionCacheFailed"
    );
    respond(
        &h,
        json!({"files":[{"name":"history.jsonl","unchanged":true}]}),
    );
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.invalidConversion"
    );
    assert_eq!(
        h.link.calls_of("sessions.convert").last().unwrap()["known"],
        json!({})
    );
    fs::write(path, bytes).unwrap();
    assert_eq!(session_row(&h, "first"), row);
}

#[test]
fn a_scan_cannot_invalidate_a_reused_file_before_commit() {
    let (h, row) = committed("paged-scan-tamper");
    let path = PathBuf::from(row["path"].as_str().unwrap());
    let original = fs::read(&path).unwrap();
    let target = path.clone();
    h.link.set_answer(move |function, params| match function {
        "sessions.convert" => {
            let mut next = output("new");
            next["files"][0]["name"] = json!("new.jsonl");
            next["files"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name":"history.jsonl","unchanged":true}));
            Ok(next)
        }
        "sessions.scan" => {
            fs::write(&target, b"{}\n").unwrap();
            session_backend(function, params)
        }
        _ => session_backend(function, params),
    });
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.conversionCacheFailed"
    );
    fs::write(path, original).unwrap();
    assert!(session_row(&h, "new").is_null());
    assert_eq!(session_row(&h, "first"), row);
}

#[test]
fn malformed_entries_and_cursors_cannot_publish_a_partial_snapshot() {
    let (h, row) = committed("paged-invalid");
    let part = json!({"name":"part.jsonl","content":"{}\n","more":true});
    for invalid in [
        json!({"files":[],"nextCursor":null}),
        json!({"files":[],"nextCursor":""}),
        json!({"files":[],"nextCursor":"é"}),
        json!({"files":[],"nextCursor":"x".repeat(129)}),
        json!({"files":[],"extra":true}),
        json!({"files":[part]}),
        json!({"files":[part,{"name":"other.jsonl","content":"{}\n"}]}),
        json!({"files":[{"name":"a.jsonl","content":"{}","more":true}]}),
        json!({"files":[{"name":"a.jsonl","content":"{}\n","more":false}]}),
        json!({"files":[{"name":"a.jsonl","content":"{}\n","more":null}]}),
        json!({"files":[{"name":"a.jsonl","content":"not JSON\n"}]}),
        json!({"files":[{"name":"../escape.jsonl","content":"{}\n"}]}),
        json!({"files":[{"name":"history.jsonl","unchanged":false}]}),
        json!({"files":[{"name":"history.jsonl","unchanged":true,"content":"{}\n"}]}),
        json!({"files":[{"name":"history.jsonl","unchanged":true,"more":true}]}),
        json!({"files":[{"name":"history.jsonl","unchanged":true},{"name":"History.jsonl","content":"{}\n"}]}),
    ] {
        respond(&h, invalid);
        assert_eq!(
            h.refused("agentSessions.sync", request()),
            "agentSessions.invalidConversion"
        );
    }
    h.link.set_answer(|function, params| match function {
        "sessions.convert" => {
            let next = if params["cursor"] == "a" { "b" } else { "a" };
            Ok(json!({"files":[],"nextCursor":next}))
        }
        _ => session_backend(function, params),
    });
    assert_eq!(
        h.refused("agentSessions.sync", request()),
        "agentSessions.invalidConversion"
    );
    assert_eq!(session_row(&h, "first"), row);
    assert_eq!(h.link.calls_of("sessions.scan").len(), 1);
}

#[test]
fn page_count_and_serialized_size_are_inclusive_limits() {
    let (h, row) = committed("paged-bounds");
    for pages in [257, 256] {
        h.link.set_answer(move |function, params| {
            if function != "sessions.convert" {
                return session_backend(function, params);
            }
            let number = params["cursor"]
                .as_str()
                .map_or(1, |s| s.parse::<usize>().unwrap());
            if number == pages {
                return Ok(json!({"files":[{"name":"history.jsonl","unchanged":true}]}));
            }
            Ok(json!({"files":[],"nextCursor":format!("{:0128}", number + 1)}))
        });
        if pages == 257 {
            assert_eq!(
                h.refused("agentSessions.sync", request()),
                "agentSessions.conversionLimit"
            );
        } else {
            assert_eq!(sync(&h)["filesUnchanged"], 1);
        }
        assert_eq!(session_row(&h, "first"), row);
    }
    assert_eq!(h.link.calls_of("sessions.convert").len(), 513);
    for size in [(1 << 20) + 1, 1 << 20] {
        let mut answer = json!({"files":[{"name":"large.jsonl","content":"\"你好\"\n"}]});
        let padding = size - answer.to_string().len();
        answer["files"][0]["content"] = json!(format!("\"你好{}\"\n", "a".repeat(padding)));
        assert_eq!(answer.to_string().len(), size);
        respond(&h, answer);
        if size > 1 << 20 {
            assert_eq!(
                h.refused("agentSessions.sync", request()),
                "agentSessions.conversionLimit"
            );
            assert_eq!(session_row(&h, "first"), row);
        } else {
            assert_eq!(sync(&h)["filesRead"], 1);
        }
    }
}

#[test]
fn aggregates_file_count_and_fragment_bytes_across_pages_including_reuse() {
    let (h, row) = committed("paged-aggregate");
    for scenario in ["count", "file", "total"] {
        h.link.set_answer(move |function, params| {
            if function != "sessions.convert" {
                return session_backend(function, params);
            }
            let index = params["cursor"]
                .as_str()
                .map_or(0, |s| s.parse::<usize>().unwrap());
            let mut answer = json!({"files":[],"nextCursor":(index + 1).to_string()});
            if scenario == "count" {
                if index == 1 {
                    return Ok(json!({"files":[{"name":"history.jsonl","unchanged":true}]}));
                }
                answer["files"] = Value::Array(
                    (0..4096)
                        .map(|i| json!({"name":format!("{i}.jsonl"),"content":"0\n"}))
                        .collect(),
                );
                return Ok(answer);
            }
            // Sixteen fragments fill one 8 MiB file exactly. The next bytes
            // either overflow that file or exceed 16 MiB with the reused copy.
            if scenario == "file" && index == 16 {
                return Ok(json!({"files":[{"name":"a.jsonl","content":"0\n"}]}));
            }
            if index == 32 {
                return Ok(json!({"files":[{"name":"history.jsonl","unchanged":true}]}));
            }
            let name = if index < 16 { "a.jsonl" } else { "b.jsonl" };
            let mut part =
                json!({"name":name,"content":format!("\"{}\"\n", "a".repeat((1 << 19) - 3))});
            if scenario == "file" || index % 16 != 15 {
                part["more"] = json!(true);
            }
            answer["files"] = Value::Array(vec![part]);
            Ok(answer)
        });
        assert_eq!(
            h.refused("agentSessions.sync", request()),
            "agentSessions.conversionLimit"
        );
        assert_eq!(session_row(&h, "first"), row);
    }
    assert_eq!(h.link.calls_of("sessions.scan").len(), 1);
}

#[test]
fn cancellation_timeout_and_revocation_on_page_two_keep_the_commit() {
    let (h, row) = committed("paged-interrupt");
    const OP: &str = "test-paged-conversion-cancel";
    for reason in ["cancel", "timeout", "revoke"] {
        let runtime = Arc::downgrade(&h.runtime);
        h.link.set_answer(move |function, params| {
            if function != "sessions.convert" {
                return session_backend(function, params);
            }
            if params.get("cursor").is_none() {
                let mut answer = output("partial");
                answer["nextCursor"] = json!("last");
                return Ok(answer);
            }
            match reason {
                "timeout" => return Err(failure("plugin.function.timeout")),
                "cancel" => assert!(cancellation::cancel(OP)),
                _ => {
                    runtime.upgrade().unwrap().execute("agents.configure", json!({"plugins":[{"manifest":paged(),"grantedPermissions":["backend.launch"]}]})).unwrap();
                }
            }
            Ok(json!({"files":[],"nextCursor":"forbidden"}))
        });
        let scope = cancellation::Scope::begin(Some(OP.into()), None);
        let error = h
            .runtime
            .execute("agentSessions.sync", request())
            .unwrap_err();
        drop(scope);
        match reason {
            "cancel" => assert!(matches!(error.code, ErrorCode::Cancelled)),
            "timeout" => assert_eq!(
                error.details.as_deref(),
                Some("agentSessions.conversionTimeout")
            ),
            _ => assert_eq!(
                error.details.as_deref(),
                Some("agentSessions.readNotGranted")
            ),
        }
        configure(&h, paged(), ALL_GRANTS);
        assert_eq!(session_row(&h, "first"), row);
        assert!(session_row(&h, "partial").is_null());
    }
    assert_eq!(h.link.calls_of("sessions.convert").len(), 7);
    assert_eq!(h.link.calls_of("sessions.scan").len(), 1);
}
