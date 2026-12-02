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
