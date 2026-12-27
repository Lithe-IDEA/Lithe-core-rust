//! Mixed live and recorded sessions exercise the same input as the desktop boundary test.
use super::*;

#[test]
fn mixed_history_and_live_rows_share_one_budget() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/agents/session-projection-v1.json"
    ))
    .unwrap();
    let mut p = Projection::new();
    for event in fixture["events"].as_array().unwrap() {
        p.event(event)
    }
    let live = p.rows[0].serial;
    for page in ["later", "earlier"] {
        p.history(fixture[page].as_array().unwrap(), true, false, false);
    }
    assert_eq!(
        json!(p.rows.iter().map(|r| &r.text).collect::<Vec<_>>()),
        fixture["texts"]
    );
    assert_eq!(p.files["session"], fixture["files"]);
    assert_eq!(p.rows[1].output, fixture["output"]);
    assert_eq!(p.rows[3].serial, live);
    // When the file is loaded first, the desktop consumes the same live suffix
    // as sparse row edits, without retransmitting any historical rows.
    let mut resumed = Projection::new();
    for page in ["later", "earlier"] {
        resumed.history(fixture[page].as_array().unwrap(), true, false, false);
    }
    let before = resumed.revision;
    for event in fixture["events"].as_array().unwrap() {
        resumed.event(event)
    }
    let update = resumed.read(before, 0, None);
    let edits = update["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 2);
    for (expected, actual) in fixture["liveEdits"].as_array().unwrap().iter().zip(edits) {
        assert_eq!(expected["at"], actual["at"]);
        if let Some(fields) = expected["row"].as_object() {
            for (key, value) in fields {
                assert_eq!(&actual["row"][key], value, "{key}");
            }
        } else {
            assert_eq!(actual, expected);
        }
    }
    p.clear_history();
    assert_eq!(p.rows.len(), 1);
    assert_eq!(p.rows[0].serial, live);
}

#[test]
fn append_returns_only_the_suffix_and_evicted_cursor_reads_a_window() {
    let mut p = Projection::new();
    p.event(&json!({"kind":"message","messageID":"m","text":"x".repeat(MAX_TEXT-4)}));
    let old = p.revision;
    p.event(&json!({"kind":"message","messageID":"m","text":"é中","delta":true}));
    assert_eq!(p.inline_text(old).unwrap()["text"], "é");
    let change = p.read(old, 0, None);
    assert_eq!(change["edits"][0]["append"], "é");
    assert!(change.to_string().len() < 256);
    for _ in 0..=MAX_ROWS {
        p.event(&json!({"kind":"notice","text":"test"}))
    }
    let snapshot = p.read(old, 0, None);
    assert_eq!(snapshot["reset"], true);
    assert!(snapshot["dropped"].as_u64().unwrap() > 0);
    assert_eq!(snapshot["nextOffset"], 128);
}

#[test]
fn mixed_rows_trim_at_the_shared_byte_limit_and_keep_file_order() {
    let mut p = Projection::new();
    let body = "x".repeat(MAX_TEXT);
    for turn in 1..=10 {
        p.event(&json!({"kind":"message","turn":turn,"text":body,"messageID":turn.to_string()}));
    }
    let live = p.rows.last().unwrap().serial;
    let mut history = vec![json!({"role":"assistant","id":"old","text":"before"})];
    for id in 1..=8 {
        history.push(json!({"role":"assistant","id":id.to_string(),"text":body}));
    }
    p.history(&history, true, false, false);
    assert!(p.trimmed > 0 && p.bytes <= MAX_BYTES);
    assert_eq!(p.rows.last().unwrap().serial, live);
    let tool = |id: &str, kind: &str, path: &str| json!({"kind":"toolCall","turn":10,"toolCallID":id,"toolKind":kind,"locations":[{"path":path}]});
    p.event(&tool("read", "read", "ignored"));
    p.event(&tool("one", "edit", "a"));
    p.event(&tool("two", "move", "b"));
    p.event(&tool("three", "delete", "a"));
    assert_eq!(p.files["session"], json!(["a", "b"]));
    p.event(&tool("one", "edit", "c"));
    assert_eq!(p.files["session"], json!(["c", "b", "a"]));
}

#[test]
fn snapshot_continues_at_a_stable_version_while_output_arrives() {
    let mut p = Projection::new();
    for _ in 0..180 {
        p.event(&json!({"kind":"notice","text":"row"}))
    }
    let first = p.read(0, 0, None);
    let version = first["revision"].as_u64().unwrap();
    p.event(&json!({"kind":"notice","text":"next"}));
    let last = p.read(0, 128, Some(version));
    assert_eq!(last["start"], 128);
    assert_eq!(last["revision"], version);
    assert_eq!(last["rows"].as_array().unwrap().len(), 52);
    assert_eq!(last["more"], true);
    assert_eq!(p.read(version, 0, None)["edits"][0]["row"]["text"], "next");
}

#[test]
fn oversized_unicode_rows_cross_the_boundary_in_bounded_frames() {
    let mut frames = wire::Frames::default();
    let original = json!({"rows":[{"text":"中".repeat(PAGE_BYTES/2)}]});
    let mut part = frames.encode(original.clone());
    let mut joined = String::new();
    loop {
        assert!(part.to_string().len() < PAGE_BYTES);
        joined.push_str(part["chunk"].as_str().unwrap());
        let next = part["nextByte"].as_u64().unwrap();
        if next == 0 {
            break;
        }
        part = frames
            .chunk(part["frame"].as_u64().unwrap(), next as usize)
            .unwrap();
    }
    assert_eq!(serde_json::from_str::<Value>(&joined).unwrap(), original);
    assert!(frames.chunk(part["frame"].as_u64().unwrap(), 0).is_err());
}

#[test]
fn overlapping_user_rows_keep_the_turn_of_replies_already_visible() {
    let mut p = Projection::new();
    let user = |id: &str| json!({"role":"user","id":id,"text":id});
    p.history(
        &[user("same"), json!({"role":"assistant","text":"reply"})],
        true,
        false,
        false,
    );
    let serial = p.rows[0].serial;
    p.history(&[user("earlier"), user("same")], true, false, false);
    assert_eq!(p.rows.len(), 3);
    assert_eq!(p.rows[1].serial, serial);
    assert_eq!(p.rows[1].turn, p.rows[2].turn);
    assert_ne!(p.rows[0].turn, p.rows[1].turn);
}

#[test]
fn tool_diffs_survive_partial_updates_and_share_the_file_and_byte_budgets() {
    let mut p = Projection::new();
    p.cwd = std::env::temp_dir().join("projected-files");
    let file = p.cwd.join("a.txt");
    let huge = "é".repeat(MAX_TEXT);
    p.event(&json!({"kind":"toolCall","toolCallID":"a","turn":1,"diff":{"path":"sub/../a.txt","newText":huge}}));
    p.event(&json!({"kind":"toolCall","toolCallID":"a","turn":1,"status":"completed"}));
    p.event(&json!({"kind":"toolCall","toolCallID":"b","turn":1,"toolKind":"edit","locations":[{"path":file}]}));
    let first = &p.rows[0];
    let diff = first.diff.as_ref().unwrap();
    assert!(diff.old_text.is_none());
    assert_eq!(diff.new_text.len(), MAX_TEXT);
    assert!(first.size(&p.cwd) >= MAX_TEXT);
    assert_eq!(p.files["session"], json!([file]));
    for n in 0..20 {
        p.event(&json!({"kind":"toolCall","toolCallID":n.to_string(),"turn":1,"diff":{"path":"a.txt","oldText":huge,"newText":huge}}));
    }
    assert!(p.bytes <= MAX_BYTES && p.trimmed > 0);
}

#[test]
fn resumed_view_keeps_loaded_rows_with_fresh_live_turn_numbers() {
    let mut source = Projection::new();
    source.history(
        &[json!({"role":"user","text":"recorded","id":"r"})],
        true,
        true,
        false,
    );
    source.event(&json!({"kind":"promptDispatched","turn":1,"content":{"text":"previous"}}));
    let mut next = Projection::new();
    let mut revoked = Projection::new();
    source.event(&json!({"kind":"outputLineDropped"}));
    revoked.resume_rows(&source, false);
    assert_eq!(
        revoked.read(0, 0, None)["dropped"],
        source.read(0, 0, None)["dropped"]
    );
    assert_eq!(revoked.rows.len(), 1);
    assert_eq!(revoked.rows[0].text, "previous");
    next.resume_rows(&source, true);
    let previous = next.rows[1].serial;
    assert_eq!(next.read(0, 0, None)["opening"], previous);
    assert!(next.can_retry(previous, "previous", &[]));
    assert!(!next.can_retry(next.rows[0].serial, "recorded", &[]));
    next.event(&json!({"kind":"promptDispatched","turn":1,"content":{"text":"continued"}}));
    assert!(!next.can_retry(previous, "previous", &[]));
    assert_eq!(next.rows.len(), 3);
    assert_eq!(next.rows[0].serial, source.rows[0].serial);
    assert_eq!(next.rows[1].serial, source.rows[1].serial);
    assert_ne!(next.rows[1].turn, next.rows[0].turn);
    assert!(next.rows[1].turn >= RECORD_FLOOR && !next.rows[0].retryable);
    assert_eq!(next.rows[2].turn, 1);
    assert!(next.rows[2].serial > source.serial);
}

#[test]
fn revoked_disk_history_does_not_remove_retained_live_turns() {
    let mut original = Projection::new();
    original.history(&[json!({"role":"user","text":"disk"})], true, false, false);
    original.event(&json!({"kind":"promptDispatched","turn":1,"content":{"text":"first live"}}));
    let mut resumed = Projection::new();
    resumed.resume_rows(&original, false);
    let serial = resumed.rows[0].serial;
    resumed.clear_history();
    let mut again = Projection::new();
    again.resume_rows(&resumed, false);
    assert_eq!(again.rows.len(), 1);
    assert_eq!(
        (again.rows[0].text.as_str(), again.rows[0].serial),
        ("first live", serial)
    );
}

#[test]
fn a_viewer_reopens_on_the_requested_page_before_trimming_it() {
    let mut view = Projection::new();
    let page = |start: usize| {
        (start..start + 1100)
            .map(|n| json!({"role":"user","text":n.to_string()}))
            .collect::<Vec<_>>()
    };
    view.history(&page(1100), true, true, false);
    assert!(view.history(&page(0), true, true, false));
    assert_eq!(view.rows.len(), 1100);
    assert_eq!(view.rows[0].text, "0");
    assert_eq!(view.rows.last().unwrap().text, "1099");
}

#[test]
fn mirrored_tool_messages_and_call_ids_have_separate_keys() {
    let mirror = json!({"role":"tool","id":"s","toolName":"Read","text":"mirror"});
    let call = json!({"role":"tool","toolCallID":"s","text":"call"});
    let mut view = Projection::new();
    view.history(&[mirror.clone(), call], true, true, false);
    let serial = view.rows[0].serial;
    view.history(&[mirror.clone(), mirror], true, true, false);
    assert_eq!(view.rows.len(), 2);
    assert_eq!(view.rows[0].serial, serial);
    assert_eq!(view.rows[1].output, "call");
}

#[test]
fn only_fully_retained_utf8_prompts_can_be_retried() {
    let mut p = Projection::new();
    let kept = "a".repeat(MAX_TEXT - 1);
    p.event(&json!({"kind":"promptDispatched","turn":1,"content":{"text":format!("{kept}界")}}));
    assert_eq!(p.rows[0].text, kept);
    assert!(!p.can_retry(p.rows[0].serial, &kept, &[]));
    let exact = "a".repeat(MAX_TEXT);
    p.event(&json!({"kind":"promptDispatched","turn":2,"content":{"text":exact}}));
    assert!(p.can_retry(p.rows[1].serial, &exact, &[]));
}

#[test]
fn failed_exit_keeps_the_cli_diagnostic_in_the_projection_header() {
    let mut p = Projection::new();
    p.event(&json!({"kind":"exited","reason":"failed","exitCode":1,"stderrTail":"agent error"}));
    assert_eq!(
        p.read(0, 0, None)["header"]["exit"]["stderrTail"],
        "agent error"
    );
}

#[test]
fn tool_location_bytes_are_bounded_and_paths_remain_whole() {
    let mut p = Projection::new();
    let path = "a".repeat(32768);
    let locations = (0..64)
        .map(|i| json!({"path":format!("{path}{i}")}))
        .collect::<Vec<_>>();
    for n in 0..22 {
        p.event(&json!({"kind":"toolCall","toolKind":"edit","turn":1,"toolCallID":n.to_string(),"locations":locations}));
    }
    assert!(p.trimmed > 0 && p.bytes <= MAX_BYTES);
    let row = p.rows.last().unwrap();
    assert!(!row.locations.is_empty() && row.locations.len() < locations.len());
    for loc in &row.locations {
        assert!(locations.iter().any(|v| v["path"] == loc.path));
    }
}

#[test]
fn messages_with_the_same_id_remain_distinct_by_role() {
    let mut p = Projection::new();
    for (role, data, delta) in [
        ("thought", "think", false),
        ("assistant", "answer", false),
        ("thought", "!", true),
        ("assistant", ".", true),
    ] {
        p.event(&json!({"kind":"message","turn":1,"role":role,"messageID":"same","text":data,"delta":delta}));
    }
    let page = [
        json!({"role":"thought","id":"same","text":"old thought"}),
        json!({"role":"assistant","id":"same","text":"old reply"}),
    ];
    p.history(&page, true, false, false);
    p.history(&page, true, false, false);
    assert_eq!(
        p.rows
            .iter()
            .map(|r| (r.kind, r.text.as_str()))
            .collect::<Vec<_>>(),
        [
            (THOUGHT, "old thought"),
            (ASSISTANT, "old reply"),
            (THOUGHT, "think!"),
            (ASSISTANT, "answer.")
        ]
    );
}
