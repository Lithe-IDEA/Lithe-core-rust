//! What the cache keeps of each call's account, purpose, cancellation and
//! tool uses, the statistics over them, the prices the user sets, the
//! figures per session and the messages per day.

use std::collections::HashMap;
use std::fs;

use serde_json::{json, Value};

use super::{append, session_line, text_line, LinesParser, TempDir};
use crate::pricing::{Price, PriceTable, Rates};
use crate::stats::messages::MessageCounter;
use crate::stats::sessions::SessionTally;
use crate::stats::{rank_speed, CallSelector, GroupBy, GroupKey, OverviewQuery, Summarizer};
use crate::store::{CallEntry, CallFilter, SessionStore};

const AGENT: &str = "test-agent";
const DAY: i64 = 86_400_000;

fn line(value: Value) -> String {
    format!("{value}\n")
}

/// A cache with one session file of the synthetic format, synced.
fn store_with(dir: &TempDir, lines: &str) -> SessionStore {
    let sessions = dir.path().join("sessions");
    fs::create_dir_all(&sessions).expect("create the sessions directory");
    let file = sessions.join("a.jsonl");
    append(&file, lines);
    let mut store = SessionStore::open(&dir.path().join("cache")).expect("open the cache");
    let report = store
        .sync_agent(AGENT, &[file], &mut LinesParser::default())
        .expect("sync");
    assert_eq!(report.files_failed, 0, "{report:?}");
    store
}

fn calls(store: &SessionStore) -> Vec<CallEntry> {
    let mut entries = Vec::new();
    store
        .for_each_call(&CallFilter::default(), |entry| {
            entries.push(entry);
            Ok(())
        })
        .expect("query the calls");
    entries
}

/// Two sessions with labelled calls: s1 has two `main` calls of account
/// `a@x`, one cancelled; s2 has a `title` call of account `b@x`.
fn labelled_lines() -> String {
    session_line("s1", "/w", 0)
        + &line(
            json!({"type": "call", "key": "c1", "at": 1_000, "model": "m",
            "input": 100, "output": 200, "durationMs": 4_000, "firstTokenMs": 1_000,
            "account": "a@x", "purpose": "main", "toolUses": 3}),
        )
        + &line(
            json!({"type": "call", "key": "c2", "at": 10_000, "model": "m",
            "input": 50, "output": 150, "durationMs": 2_000, "firstTokenMs": 500,
            "account": "a@x", "purpose": "main", "cancelled": true}),
        )
        + &session_line("s2", "/v", 20_000)
        + &line(
            json!({"type": "call", "key": "c3", "at": 21_000, "model": "n",
            "input": 10, "output": 5, "account": "b@x", "purpose": "title", "toolUses": 0}),
        )
}

#[test]
fn calls_keep_their_account_purpose_cancellation_and_tool_uses() {
    let dir = TempDir::new("labels-kept");
    let store = store_with(&dir, &labelled_lines());
    let entries = calls(&store);
    let fields: Vec<_> = entries
        .iter()
        .map(|entry| {
            let call = &entry.call;
            (
                call.key.as_str(),
                call.account.as_deref(),
                call.purpose.as_deref(),
                call.cancelled,
                call.tool_uses,
            )
        })
        .collect();
    assert_eq!(
        fields,
        [
            ("c1", Some("a@x"), Some("main"), false, Some(3)),
            ("c2", Some("a@x"), Some("main"), true, None),
            ("c3", Some("b@x"), Some("title"), false, Some(0)),
        ]
    );
    // The location a viewer opens a call at comes with it.
    assert!(entries.iter().all(|entry| entry.read_bytes > 0));
    // An absent cancellation is not serialized, so call rows keep their shape.
    let serialized = serde_json::to_value(&entries[0].call).expect("serialize");
    assert!(serialized.get("cancelled").is_none());
    assert_eq!(serialized["toolUses"], 3);
}

#[test]
fn a_call_that_breaks_the_label_rules_fails_its_file() {
    for (case, call) in [
        (
            "cancelled and failed",
            json!({"type": "call", "key": "c", "at": 1, "cancelled": true, "error": "overloaded"}),
        ),
        (
            "a sentence as an account",
            json!({"type": "call", "key": "c", "at": 1, "account": "my work account"}),
        ),
        (
            "too many tool uses",
            json!({"type": "call", "key": "c", "at": 1, "toolUses": 1_000_001}),
        ),
    ] {
        let dir = TempDir::new("labels-refused");
        let sessions = dir.path().join("sessions");
        fs::create_dir_all(&sessions).expect("create the sessions directory");
        let file = sessions.join("a.jsonl");
        append(&file, &(session_line("s", "/w", 0) + &line(call)));
        let mut store = SessionStore::open(&dir.path().join("cache")).expect("open the cache");
        let report = store
            .sync_agent(AGENT, &[file], &mut LinesParser::default())
            .expect("sync");
        assert_eq!(report.files_failed, 1, "{case}");
        assert!(calls(&store).is_empty(), "{case}");
    }
}

#[test]
fn summaries_count_cancellations_and_tool_uses_and_group_by_account_and_purpose() {
    let dir = TempDir::new("labels-grouped");
    let store = store_with(&dir, &labelled_lines());
    let entries = calls(&store);

    let mut by_account = Summarizer::new(GroupBy::Account, None)
        .split_by(GroupBy::Purpose)
        .detailed();
    entries.iter().for_each(|entry| by_account.add(entry));
    let summaries = by_account.finish();
    let rows: Vec<_> = summaries
        .iter()
        .map(|summary| {
            (
                summary.key.clone(),
                summary.split.clone(),
                summary.calls,
                summary.cancelled_calls,
                summary.failed_calls,
                summary.tool_uses,
            )
        })
        .collect();
    let account = |name: &str| GroupKey::Account {
        account: Some(name.to_string()),
    };
    let purpose = |name: &str| {
        Some(GroupKey::Purpose {
            purpose: Some(name.to_string()),
        })
    };
    assert_eq!(
        rows,
        [
            (account("a@x"), purpose("main"), 2, 1, 0, 3),
            (account("b@x"), purpose("title"), 1, 0, 0, 0),
        ]
    );
    // A cancelled call has no speed and no first-token time: only c1 counts.
    let main = &summaries[0];
    assert_eq!(main.speed.as_ref().map(|speed| speed.calls), Some(1));
    assert_eq!(
        main.first_token.as_ref().map(|first| first.average_ms),
        Some(1_000.0)
    );
    let serialized = serde_json::to_value(main).expect("serialize");
    assert_eq!(
        serialized["key"],
        json!({"kind": "account", "account": "a@x"})
    );
    assert_eq!(serialized["cancelledCalls"], 1);
    assert_eq!(serialized["toolUses"], 3);
}

#[test]
fn selectors_keep_accounts_purposes_and_cancellations_and_search_their_names() {
    let dir = TempDir::new("labels-selected");
    let store = store_with(&dir, &labelled_lines());
    let entries = calls(&store);
    let kept = |selector: CallSelector| -> Vec<String> {
        entries
            .iter()
            .filter(|entry| selector.keeps(entry))
            .map(|entry| entry.call.key.clone())
            .collect()
    };
    assert_eq!(
        kept(CallSelector {
            accounts: vec!["b@x".into()],
            ..CallSelector::default()
        }),
        ["c3"]
    );
    assert_eq!(
        kept(CallSelector {
            purposes: vec!["main".into()],
            cancelled: Some(false),
            ..CallSelector::default()
        }),
        ["c1"]
    );
    assert_eq!(
        kept(CallSelector {
            cancelled: Some(true),
            ..CallSelector::default()
        }),
        ["c2"]
    );
    // The empty name stands for calls that name none.
    assert!(kept(CallSelector {
        purposes: vec![String::new()],
        ..CallSelector::default()
    })
    .is_empty());
    assert_eq!(kept(CallSelector::default().with_search("TITLE")), ["c3"]);
}

#[test]
fn the_overview_filters_and_splits_saved_days_by_the_new_labels_like_exact_reads() {
    let dir = TempDir::new("labels-overview");
    let mut lines = session_line("s1", "/w", 0);
    for (index, (account, purpose, cancelled)) in [
        ("a@x", "main", false),
        ("a@x", "subagent", true),
        ("b@x", "main", false),
        ("b@x", "title", false),
    ]
    .into_iter()
    .enumerate()
    {
        let at = (index as i64 % 2) * DAY + 1_000 + index as i64;
        lines += &line(json!({"type": "call", "key": format!("c{index}"), "at": at,
            "model": "m", "input": 100, "output": 300, "durationMs": 3_000,
            "firstTokenMs": 500, "account": account, "purpose": purpose,
            "cancelled": cancelled, "toolUses": index}));
    }
    let store = store_with(&dir, &lines);
    let filter = CallFilter {
        agents: vec![AGENT.into()],
        ..CallFilter::default()
    };
    let calendar = OverviewQuery {
        today_ms: 5 * DAY,
        initial_offset: 0,
        offsets: vec![],
        speeds: false,
    };
    for (selector, split) in [
        (CallSelector::default(), GroupBy::Account),
        (
            CallSelector {
                accounts: vec!["a@x".into()],
                ..CallSelector::default()
            },
            GroupBy::Purpose,
        ),
        (
            CallSelector {
                purposes: vec!["main".into()],
                cancelled: Some(false),
                ..CallSelector::default()
            },
            GroupBy::Account,
        ),
    ] {
        // The second read answers finished days from the saved rows.
        for _ in 0..2 {
            let overview = store
                .usage_overview(
                    &filter,
                    &selector,
                    None,
                    GroupBy::Day {
                        utc_offset_seconds: 0,
                    },
                    split,
                    &calendar,
                )
                .expect("overview");
            let mut groups = Summarizer::new(split, None).detailed();
            let mut series = Summarizer::new(
                GroupBy::Day {
                    utc_offset_seconds: 0,
                },
                None,
            )
            .split_by(split)
            .detailed();
            for entry in calls(&store).iter().filter(|entry| selector.keeps(entry)) {
                groups.add(entry);
                series.add(entry);
            }
            assert_eq!(overview.groups, groups.finish());
            assert_eq!(overview.series, series.finish());
        }
    }
}

/// Sessions in `/work/atlas`, a sibling `/work/atlas-2`, a child
/// `/work/atlas/sub` and one that records no directory, each with a call on
/// day 0 and day 1 at its own speed.
fn directory_lines() -> String {
    let mut lines = String::new();
    for (index, cwd) in [
        Some("/work/atlas"),
        Some("/work/atlas-2"),
        Some("/work/atlas/sub"),
        None,
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("s{index}");
        let start = index as i64 * 10_000;
        lines += &match cwd {
            Some(cwd) => session_line(&id, cwd, start),
            None => line(json!({"type": "session", "id": id, "at": start})),
        };
        for day in 0..2 {
            let model = if index % 2 == 0 { "m" } else { "n" };
            lines += &line(json!({"type": "call", "key": format!("{id}-{day}"),
                "at": day * DAY + start + 1_000, "model": model, "input": 100,
                "output": 400 + index * 100 + day as usize * 50, "durationMs": 3_000 + day * 500,
                "firstTokenMs": 500}));
        }
    }
    lines
}

#[test]
fn directory_filters_match_whole_directories_in_selectors_and_the_overview() {
    let dir = TempDir::new("directory-filter");
    let store = store_with(&dir, &directory_lines());
    let entries = calls(&store);
    let kept = |selector: &CallSelector| -> Vec<String> {
        entries
            .iter()
            .filter(|entry| selector.keeps(entry))
            .map(|entry| entry.call.key.clone())
            .collect()
    };
    let only = |cwds: &[&str]| CallSelector {
        cwds: cwds.iter().map(|cwd| cwd.to_string()).collect(),
        ..CallSelector::default()
    };
    // Neither the sibling that shares the prefix nor the child is kept.
    assert_eq!(kept(&only(&["/work/atlas"])), ["s0-0", "s0-1"]);
    assert_eq!(
        kept(&only(&["/work/atlas", "/work/atlas-2"])),
        ["s0-0", "s1-0", "s0-1", "s1-1"]
    );
    // The empty name stands for sessions that record no directory.
    assert_eq!(kept(&only(&[""])), ["s3-0", "s3-1"]);
    assert!(!only(&["/work/atlas"]).is_open());
    // A search for the path finds the sibling too, which the filter leaves out.
    assert_eq!(
        kept(&CallSelector::default().with_search("/work/atlas")).len(),
        6
    );

    let filter = CallFilter {
        agents: vec![AGENT.into()],
        ..CallFilter::default()
    };
    let calendar = OverviewQuery {
        today_ms: 5 * DAY,
        initial_offset: 0,
        offsets: vec![],
        speeds: true,
    };
    let day = GroupBy::Day {
        utc_offset_seconds: 0,
    };
    let selector = only(&["/work/atlas", ""]);
    // Warm the saved days first, so the filtered reads cannot answer from them.
    store
        .usage_overview(
            &filter,
            &CallSelector::default(),
            None,
            day,
            GroupBy::Model,
            &calendar,
        )
        .expect("warm the days");
    for _ in 0..2 {
        let overview = store
            .usage_overview(&filter, &selector, None, day, GroupBy::Model, &calendar)
            .expect("overview");
        let mut groups = Summarizer::new(GroupBy::Model, None).detailed();
        for entry in entries.iter().filter(|entry| selector.keeps(entry)) {
            groups.add(entry);
        }
        assert_eq!(overview.groups, groups.finish());
        assert_eq!(overview.summaries[0].calls, 4);
    }
}

#[test]
fn the_overview_ranks_speeds_like_a_full_read_when_asked() {
    let dir = TempDir::new("overview-speeds");
    let store = store_with(&dir, &directory_lines());
    let entries = calls(&store);
    let filter = CallFilter {
        agents: vec![AGENT.into()],
        ..CallFilter::default()
    };
    let calendar = |speeds| OverviewQuery {
        today_ms: 5 * DAY,
        initial_offset: 0,
        offsets: vec![],
        speeds,
    };
    let day = GroupBy::Day {
        utc_offset_seconds: 0,
    };
    let hour = GroupBy::Hour { anchor_ms: 0 };
    let unasked = store
        .usage_overview(
            &filter,
            &CallSelector::default(),
            None,
            day,
            GroupBy::Agent,
            &calendar(false),
        )
        .expect("overview");
    assert!(unasked.speeds.is_empty());
    for (selector, series) in [
        (CallSelector::default(), day),
        (CallSelector::default(), hour),
        (CallSelector::default().with_search("atlas-2"), day),
        (
            CallSelector {
                models: vec!["m".into()],
                ..CallSelector::default()
            },
            day,
        ),
    ] {
        let expected = rank_speed(
            entries
                .iter()
                .filter(|entry| selector.keeps(entry))
                .map(|entry| &entry.call),
        );
        assert!(!expected.is_empty());
        // The second day read answers finished days from the saved rows.
        for _ in 0..2 {
            let overview = store
                .usage_overview(
                    &filter,
                    &selector,
                    None,
                    series,
                    GroupBy::Agent,
                    &calendar(true),
                )
                .expect("overview");
            assert_eq!(overview.speeds, expected);
        }
    }
}

fn flat(input: f64, output: f64) -> Price {
    Price {
        base: Rates {
            input,
            output,
            reasoning: None,
            cache_read: None,
            cache_write: None,
        },
        tiers: Vec::new(),
    }
}

#[test]
fn a_price_the_user_sets_applies_to_its_agents_calls_before_the_table() {
    let mut table = PriceTable::from_models_dev(
        br#"{"vendor":{"models":{"m":{"cost":{"input":1,"output":2}}}}}"#,
    )
    .expect("read the table");
    assert!(!table.has_overrides());
    table.set_overrides(HashMap::from([(
        AGENT.to_string(),
        HashMap::from([
            ("m".to_string(), flat(10.0, 20.0)),
            ("n".to_string(), flat(1.0, 1.0)),
        ]),
    )]));
    assert!(table.has_overrides());
    assert_eq!(table.lookup_for(AGENT, None, "m"), Some(&flat(10.0, 20.0)));
    // Another agent's call of the same model keeps the table's price, and a
    // model the table lacks is priced only for the agent the user set it for.
    assert_eq!(table.lookup_for("other", None, "m"), Some(&flat(1.0, 2.0)));
    assert_eq!(table.lookup_for("other", None, "n"), None);
    // The user's prices are not counted as the table's.
    assert_eq!(table.len(), 1);
}

#[test]
fn saved_days_are_priced_again_when_the_user_changes_a_price() {
    let dir = TempDir::new("labels-repriced");
    let store = store_with(&dir, &labelled_lines());
    let filter = CallFilter {
        agents: vec![AGENT.into()],
        ..CallFilter::default()
    };
    let calendar = OverviewQuery {
        today_ms: 5 * DAY,
        initial_offset: 0,
        offsets: vec![],
        speeds: false,
    };
    let mut table = PriceTable::default();
    let cost = |table: &PriceTable| {
        store
            .usage_overview(
                &filter,
                &CallSelector::default(),
                Some(table),
                GroupBy::Day {
                    utc_offset_seconds: 0,
                },
                GroupBy::Model,
                &calendar,
            )
            .expect("overview")
            .summaries[0]
            .cost
            .expect("a cost")
    };
    assert_eq!(cost(&table).priced_calls, 0);
    for rate in [1.0, 2.0] {
        table.set_overrides(HashMap::from([(
            AGENT.to_string(),
            HashMap::from([("m".to_string(), flat(rate * 1e6, 0.0))]),
        )]));
        let total = cost(&table);
        assert_eq!((total.priced_calls, total.unpriced_calls), (2, 1));
        // c1 and c2 read 150 input tokens.
        assert!((total.usd - 150.0 * rate).abs() < 1e-9, "{total:?}");
    }
}

#[test]
fn session_figures_give_nearest_rank_quantiles_and_the_costliest_sessions() {
    let dir = TempDir::new("session-figures");
    let mut lines = String::new();
    // Ten sessions; session k has k calls of 100 input tokens each, the
    // first at k seconds and lasting a second.
    for session in 1..=10i64 {
        lines += &session_line(&format!("s{session:02}"), "/w", session * 1_000);
        for call in 0..session {
            lines += &line(json!({"type": "call", "key": format!("s{session}c{call}"),
                "at": session * 1_000 + call * 10, "model": if session == 10 { "free" } else { "m" },
                "input": 100, "output": 0, "cacheRead": 10, "durationMs": 1_000}));
        }
    }
    let store = store_with(&dir, &lines);
    let table = PriceTable::from_models_dev(
        br#"{"vendor":{"models":{"m":{"cost":{"input":1000000,"output":0,"cache_read":0}}}}}"#,
    )
    .expect("read the table");
    let mut tally = SessionTally::new(Some(&table));
    calls(&store).iter().for_each(|entry| tally.add(entry));
    let figures = tally.finish(3);
    assert_eq!(figures.count, 10);
    let calls_per_session = figures.calls.clone().expect("calls");
    // Ranks: p50 of 10 is the 5th, p90 the 9th, p99 the 10th.
    assert_eq!(
        (
            calls_per_session.p50,
            calls_per_session.p90,
            calls_per_session.p99,
            calls_per_session.max,
            calls_per_session.mean
        ),
        (5.0, 9.0, 10.0, 10.0, 5.5)
    );
    // Tokens count cache reads; the uncached figure leaves them out.
    assert_eq!(figures.tokens.clone().expect("tokens").p50, 550.0);
    assert_eq!(figures.uncached_tokens.clone().expect("tokens").p50, 500.0);
    // Session 10 calls an unpriced model, so nine sessions have a cost.
    let cost = figures.cost_usd.clone().expect("cost");
    assert_eq!((cost.sessions, cost.max), (9, 900.0));
    // A session lasts from its first call's start to its last call's end.
    assert_eq!(figures.duration_ms.clone().expect("duration").p50, 1_040.0);
    let costliest: Vec<_> = figures
        .costliest
        .iter()
        .map(|session| session.session_id.as_str())
        .collect();
    assert_eq!(costliest, ["s09", "s08", "s07"]);
    let serialized = serde_json::to_value(&figures).expect("serialize");
    assert_eq!(serialized["costUSD"]["p90"], 900.0);
    assert_eq!(serialized["costliest"][0]["sessionID"], "s09");

    let empty = SessionTally::new(None).finish(10);
    assert_eq!(
        serde_json::to_value(&empty).expect("serialize"),
        json!({"count": 0, "costliest": []})
    );
}

#[test]
fn messages_are_counted_per_day_of_each_sessions_own_file() {
    let dir = TempDir::new("messages-by-day");
    let sessions = dir.path().join("sessions");
    fs::create_dir_all(&sessions).expect("create the sessions directory");
    let own = sessions.join("a.jsonl");
    let copy = sessions.join("b.jsonl");
    append(
        &own,
        &(session_line("s1", "/w", 0)
            + &text_line(1_000, "first prompt")
            + &text_line(DAY + 1_000, "next day")
            + &text_line(DAY + 2_000, "and again")),
    );
    // A file that only carries the session on, as a resumed copy does, is
    // not the session's own file: its spans are not counted again.
    append(
        &copy,
        &(line(json!({"type": "use", "id": "s1"})) + &text_line(1_500, "copied prompt")),
    );
    let mut store = SessionStore::open(&dir.path().join("cache")).expect("open the cache");
    store
        .sync_agent(AGENT, &[own, copy], &mut LinesParser::default())
        .expect("sync");
    let calendar = OverviewQuery {
        today_ms: 5 * DAY,
        initial_offset: 0,
        offsets: vec![],
        speeds: false,
    };
    let mut counter = MessageCounter::new(
        GroupBy::Day {
            utc_offset_seconds: 0,
        },
        Some(&calendar),
    )
    .expect("a day counter");
    let visited = store
        .for_each_message_time(&CallFilter::default(), |at| counter.add(at))
        .expect("count");
    assert_eq!(visited, 3);
    assert_eq!(
        serde_json::to_value(counter.finish()).expect("serialize"),
        json!([
            {"key": {"kind": "day", "date": "1970-01-01"}, "messages": 1},
            {"key": {"kind": "day", "date": "1970-01-02"}, "messages": 2},
        ])
    );
    // Hours, and a time range that ends before the second day.
    let mut hours = MessageCounter::new(GroupBy::Hour { anchor_ms: 0 }, None).expect("hours");
    store
        .for_each_message_time(
            &CallFilter {
                until_ms: Some(DAY),
                ..CallFilter::default()
            },
            |at| hours.add(at),
        )
        .expect("count");
    assert_eq!(
        serde_json::to_value(hours.finish()).expect("serialize"),
        json!([{"key": {"kind": "hour", "startMs": 0}, "messages": 1}])
    );
    assert!(MessageCounter::new(GroupBy::Model, None).is_none());
}
