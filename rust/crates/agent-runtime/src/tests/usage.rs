//! Usage: the labels and counts a plugin reports on calls, the figures per
//! session, messages per day, how full each call's context was, and the
//! usage features a plugin implements (`agentUsage.*`): rate limits and
//! exchange rates read when the user asks, prices and alerts the user sets,
//! and the rate-limit history.

use super::*;
use crate::events::{RateLimits, RateWindow};
use crate::records::history::{Noted, RateHistory, HISTORY_DAYS, MAX_POINTS_PER_WINDOW};
use crate::records::RateSnapshot;

/// 2026-01-01T00:00:00Z.
const BASE_MS: i64 = 1_767_225_600_000;
const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;

/// The synthetic plugin with `usage` declared for its agent.
fn usage_manifest(usage: Value) -> Value {
    let mut manifest = manifest();
    manifest["agents"][0]["usage"] = usage;
    manifest
}

/// Configures the plugin with every permission it declares granted.
fn configure(harness: &Harness, manifest: Value) {
    let grants = manifest["permissions"].clone();
    let answer = harness.run(
        "agents.configure",
        json!({ "plugins": [{ "manifest": manifest, "grantedPermissions": grants }] }),
    );
    assert_eq!(answer["rejected"], json!([]), "{answer}");
}

fn data_directory(harness: &Harness) -> PathBuf {
    harness.dir.path().join("data")
}

/// Configures the records with a data directory, and with `prices` when
/// given.
fn configure_data(harness: &Harness, prices: Option<&Path>) -> Value {
    let mut payload = json!({
        "cacheDirectory": path_text(&harness.dir.path().join("cache")),
        "userHome": path_text(&harness.dir.path().join("home")),
        "dataDirectory": path_text(&data_directory(harness)),
    });
    if let Some(prices) = prices {
        payload["pricesFile"] = json!(path_text(prices));
    }
    harness.run("agentSessions.configure", payload)
}

fn as_background<T>(action: impl FnOnce() -> T) -> T {
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let result = action();
    trace::replace(previous);
    result
}

/// A scan of the synthetic format that also reports the labels and counts
/// of calls, cache reads and the times of user messages.
fn usage_backend(function: &str, params: &Value) -> Result<Value, AgentCallFailure> {
    match function {
        "sessions.scan" => {
            let mut answer = scan(params);
            let lines = params["lines"].as_array().unwrap();
            let mut calls = Vec::new();
            for line in lines {
                let record: Value = serde_json::from_str(line["text"].as_str().unwrap()).unwrap();
                if record["type"] != "call" {
                    continue;
                }
                let offset = line["offset"].as_u64().unwrap();
                let mut call = json!({
                    "key": record["key"],
                    "sessionID": record["session"],
                    "startedAtMs": record["at"],
                    "model": record["model"],
                    "tokens": {
                        "input": record["input"],
                        "output": record["output"],
                        "cacheRead": record["cacheRead"],
                    },
                    "durationMs": record["duration"],
                    "range": { "start": offset, "end": offset + line["length"].as_u64().unwrap() },
                });
                for field in ["account", "purpose", "cancelled", "toolUses", "provider"] {
                    if !record[field].is_null() {
                        call[field] = record[field].clone();
                    }
                }
                calls.push(call);
            }
            answer["calls"] = json!(calls);
            Ok(answer)
        }
        _ => sample_backend(function, params),
    }
}

/// Two sessions in one file on two days: `s1` with three calls, `s2` with
/// one, and three user messages.
fn write_usage_file(harness: &Harness) {
    let directory = harness
        .dir
        .path()
        .join("home")
        .join(".sample")
        .join("sessions");
    fs::create_dir_all(&directory).unwrap();
    let day2 = BASE_MS + DAY_MS;
    let lines = [
        json!({ "type": "session", "id": "s1", "cwd": "/tmp/scratch", "at": BASE_MS }),
        json!({ "type": "user", "session": "s1", "text": "first question", "at": BASE_MS }),
        json!({ "type": "call", "session": "s1", "key": "c1", "model": "sample-model", "input": 100, "output": 300, "cacheRead": 600, "duration": 2000, "at": BASE_MS, "account": "work", "purpose": "main", "toolUses": 2 }),
        json!({ "type": "call", "session": "s1", "key": "c2", "model": "sample-model", "input": 200, "output": 100, "duration": 1000, "at": BASE_MS + 10_000, "account": "work", "purpose": "title", "cancelled": true }),
        json!({ "type": "user", "session": "s1", "text": "second question", "at": BASE_MS + 20_000 }),
        json!({ "type": "call", "session": "s1", "key": "c3", "model": "other-model", "input": 50, "output": 50, "duration": 500, "at": BASE_MS + 30_000, "account": "home", "purpose": "main" }),
        json!({ "type": "session", "id": "s2", "cwd": "/work/project", "at": day2 }),
        json!({ "type": "user", "session": "s2", "text": "next day", "at": day2 }),
        json!({ "type": "call", "session": "s2", "key": "c4", "model": "sample-model", "input": 1000, "output": 1000, "duration": 4000, "at": day2 }),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(directory.join("usage.jsonl"), text).unwrap();
}

fn synced_harness(name: &str, manifest: Value) -> Harness {
    let harness = Harness::new(name, ALL_GRANTS);
    configure(&harness, manifest);
    harness.link.set_answer(usage_backend);
    write_usage_file(&harness);
    configure_data(&harness, None);
    let report = harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    assert_eq!(report["filesRead"], 1, "{report}");
    harness
}

fn group_counts(summaries: &Value, field: &str) -> BTreeMap<String, (u64, u64, u64)> {
    summaries
        .as_array()
        .unwrap()
        .iter()
        .map(|summary| {
            (
                summary["key"][field].as_str().unwrap_or("").to_string(),
                (
                    summary["calls"].as_u64().unwrap(),
                    summary["cancelledCalls"].as_u64().unwrap(),
                    summary["toolUses"].as_u64().unwrap(),
                ),
            )
        })
        .collect()
}

#[test]
fn calls_are_grouped_and_filtered_by_their_labels() {
    let harness = synced_harness("usage labels", manifest());
    let by_account = harness.run("agentSessions.stats", json!({ "groupBy": "account" }));
    assert_eq!(
        group_counts(&by_account["summaries"], "account"),
        BTreeMap::from([
            (String::new(), (1, 0, 0)),
            ("home".to_string(), (1, 0, 0)),
            ("work".to_string(), (2, 1, 2)),
        ])
    );
    let by_purpose = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "purpose", "accounts": ["work"], "cancelled": false }),
    );
    assert_eq!(
        group_counts(&by_purpose["summaries"], "purpose"),
        BTreeMap::from([("main".to_string(), (1, 0, 2))])
    );
    let split = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "all", "splitBy": "purpose", "purposes": ["title"] }),
    );
    assert_eq!(
        split["summaries"][0]["split"]["purpose"], "title",
        "{split}"
    );

    let calls = harness.run(
        "agentSessions.calls",
        json!({ "limit": 10, "accounts": ["work"], "search": "title" }),
    );
    assert_eq!(calls["total"], 1, "{calls}");
    let row = &calls["calls"][0];
    assert_eq!(row["call"]["key"], "c2");
    assert_eq!(row["call"]["cancelled"], true);
    assert_eq!(row["call"]["purpose"], "title");

    let by_cwd = harness.run("agentSessions.stats", json!({ "groupBy": "cwd" }));
    let scratch = by_cwd["summaries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|summary| summary["key"]["cwd"] == "/tmp/scratch")
        .expect("the scratch folder is a group");
    assert_eq!(scratch["key"]["category"], "temporary", "{by_cwd}");

    let too_many: Vec<String> = (0..65).map(|index| format!("a{index}")).collect();
    assert_eq!(
        harness.refused(
            "agentSessions.stats",
            json!({ "groupBy": "all", "accounts": too_many })
        ),
        "agentSessions.invalidFilter"
    );
}

#[test]
fn stats_and_calls_keep_whole_directories_and_the_overview_ranks_speeds() {
    let harness = Harness::new("usage directories", ALL_GRANTS);
    configure(&harness, manifest());
    harness.link.set_answer(usage_backend);
    write_usage_file(&harness);
    // A sibling directory that shares the project's path as a prefix.
    let sibling = [
        json!({ "type": "session", "id": "s3", "cwd": "/work/project-2", "at": BASE_MS + DAY_MS }),
        json!({ "type": "call", "session": "s3", "key": "c5", "model": "sample-model", "input": 10, "output": 2000, "duration": 2000, "at": BASE_MS + DAY_MS + 1_000 }),
    ];
    let text: String = sibling.iter().map(|line| format!("{line}\n")).collect();
    let sessions = harness
        .dir
        .path()
        .join("home")
        .join(".sample")
        .join("sessions");
    fs::write(sessions.join("sibling.jsonl"), text).unwrap();
    configure_data(&harness, None);
    let report = harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    assert_eq!(report["filesRead"], 2, "{report}");

    let project = json!(["/work/project"]);
    let exact = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "all", "cwds": project }),
    );
    assert_eq!(exact["summaries"][0]["calls"], 1, "{exact}");
    let searched = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "all", "search": "/work/project" }),
    );
    assert_eq!(searched["summaries"][0]["calls"], 2, "{searched}");
    let calls = harness.run(
        "agentSessions.calls",
        json!({ "limit": 10, "cwds": ["/work/project", "/tmp/scratch"] }),
    );
    assert_eq!(calls["total"], 4, "{calls}");
    assert!(calls["calls"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["call"]["key"] != "c5"));

    // The overview ranks the same calls the plain statistics rank, when asked.
    let calendar = json!({ "todayMs": BASE_MS + 5 * DAY_MS, "initialOffset": 0 });
    let overview = |speeds: bool| {
        let mut calendar = calendar.clone();
        if speeds {
            calendar["speeds"] = json!(true);
        }
        harness.run(
            "agentSessions.stats",
            json!({ "groupBy": "day", "splitBy": "model", "detail": true,
                "overview": calendar, "cwds": ["/work/project", "/work/project-2"] }),
        )
    };
    assert!(overview(false).get("speeds").is_none());
    let ranked = overview(true);
    let plain = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "all", "cwds": ["/work/project", "/work/project-2"] }),
    );
    assert_eq!(ranked["speeds"], plain["speeds"], "{ranked}");
    assert_eq!(ranked["speeds"][0]["calls"], 2, "{ranked}");

    let too_many: Vec<String> = (0..65).map(|index| format!("/work/{index}")).collect();
    let too_long = format!("/{}", "a".repeat(4096));
    for (command, payload) in [
        (
            "agentSessions.stats",
            json!({ "groupBy": "all", "cwds": too_many }),
        ),
        (
            "agentSessions.calls",
            json!({ "limit": 10, "cwds": [too_long] }),
        ),
    ] {
        assert_eq!(
            harness.refused(command, payload),
            "agentSessions.invalidFilter"
        );
    }
}

#[test]
fn stats_give_figures_per_session_and_messages_per_day() {
    let harness = synced_harness("usage sessions", manifest());
    let stats = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "day", "sessions": { "top": 1 }, "messages": true }),
    );
    let sessions = &stats["sessions"];
    assert_eq!(sessions["count"], 2, "{stats}");
    assert_eq!(sessions["calls"]["max"], 3.0);
    assert_eq!(sessions["calls"]["p50"], 1.0);
    // s1: 100 + 300 + 600 + 200 + 100 + 50 + 50 tokens; s2: 2000.
    assert_eq!(sessions["tokens"]["max"], 2000.0);
    assert_eq!(sessions["tokens"]["p50"], 1400.0);
    assert_eq!(sessions["uncachedTokens"]["p50"], 800.0);
    // s1 runs from its first start to its last call's end: 30 s + 0.5 s.
    assert_eq!(sessions["durationMs"]["p50"], 4000.0);
    assert_eq!(sessions["durationMs"]["max"], 30_500.0);
    // Without prices nothing is ranked by cost.
    assert!(sessions.get("costUSD").is_none());
    assert_eq!(sessions["costliest"], json!([]));

    let messages = stats["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2, "{stats}");
    assert_eq!(messages[0]["key"]["date"], "2026-01-01");
    assert_eq!(messages[0]["messages"], 2);
    assert_eq!(messages[1]["key"]["date"], "2026-01-02");
    assert_eq!(messages[1]["messages"], 1);

    assert_eq!(
        harness.refused(
            "agentSessions.stats",
            json!({ "groupBy": "agent", "messages": true })
        ),
        "agentSessions.invalidMessagesGroup"
    );
}

#[test]
fn call_rows_locate_the_call_and_tell_how_full_its_context_was() {
    let mut manifest = usage_manifest(json!({ "customPrices": true }));
    manifest["permissions"]
        .as_array_mut()
        .unwrap()
        .push(json!("agents.configuration"));
    manifest["agents"][0]["configuration"] = json!({
        "files": [{ "id": "main", "roots": ["${userHome}/.sample/config.json"] }],
        "providers": { "read": "providers.read" }
    });
    let harness = synced_harness("usage context", manifest);
    let calls = harness.run(
        "agentSessions.calls",
        json!({ "limit": 1, "sessionID": "s1" }),
    );
    let row = &calls["calls"][0];
    assert_eq!(row["call"]["key"], "c3");
    assert_eq!(row["context"], json!({ "tokens": 50 }), "{row}");
    assert!(row["generation"].is_i64());
    assert!(row["size"].as_u64().unwrap() > row["call"]["range"]["end"].as_u64().unwrap());

    // Once the plugin's model list is read, the window of a listed model is
    // known.
    harness.link.set_answer(|function, params| match function {
        "providers.read" => Ok(json!({
            "format": "litheAgentProviders",
            "version": 0,
            "models": [{ "id": "sample-model", "contextWindow": 4000 }]
        })),
        _ => usage_backend(function, params),
    });
    harness.run(
        "agentLibrary.configure",
        json!({
            "directory": path_text(&harness.dir.path().join("library")),
            "userHome": path_text(&harness.dir.path().join("home")),
        }),
    );
    harness.run("agentProviders.read", json!({}));
    let calls = harness.run(
        "agentSessions.calls",
        json!({ "limit": 10, "sessionID": "s1", "models": ["sample-model"] }),
    );
    let first = &calls["calls"][1];
    assert_eq!(first["call"]["key"], "c1");
    assert_eq!(
        first["context"],
        json!({ "tokens": 700, "window": 4000, "share": 0.175 }),
        "{first}"
    );
}

#[test]
fn usage_features_a_plugin_leaves_out_are_refused() {
    let harness = Harness::new("usage undeclared", ALL_GRANTS);
    let target = json!({ "pluginID": PLUGIN, "agentID": AGENT });
    assert_eq!(
        harness.refused("agentUsage.read", json!({})),
        "agentUsage.notConfigured"
    );
    configure_data(&harness, None);
    let mut price = target.clone();
    price["model"] = json!("sample-model");
    price["price"] = json!({ "input": 1.0, "output": 2.0 });
    let mut alert = target.clone();
    alert["window"] = json!("5h");
    alert["thresholds"] = json!([80]);
    let mut rates = target.clone();
    rates["currencies"] = json!(["EUR"]);
    for (command, payload) in [
        ("agentUsage.setPrice", price),
        ("agentUsage.setAlert", alert),
        ("agentUsage.refreshRateLimits", target.clone()),
        ("agentUsage.refreshExchangeRates", rates),
    ] {
        assert_eq!(
            harness.refused(command, payload),
            "agentUsage.notDeclared",
            "{command}"
        );
    }
    assert!(harness.link.calls_of("usage.rateLimits").is_empty());
    let unknown = json!({ "pluginID": PLUGIN, "agentID": "missing" });
    assert_eq!(
        harness.refused("agentUsage.refreshRateLimits", unknown),
        "agentUsage.unknownAgent"
    );
    assert_eq!(
        harness.run("agentUsage.read", json!({})),
        json!({ "exchangeRates": [], "agents": [], "gateways": [] })
    );
}

#[test]
fn prices_the_user_sets_cost_the_agent_calls_before_the_table() {
    let harness = synced_harness(
        "usage prices",
        usage_manifest(json!({ "customPrices": true })),
    );
    let set = |price: Value| {
        harness.run(
            "agentUsage.setPrice",
            json!({ "pluginID": PLUGIN, "agentID": AGENT, "model": "sample-model", "price": price }),
        )
    };
    let all = || {
        harness.run(
            "agentSessions.stats",
            json!({ "groupBy": "all", "sessions": { "top": 5 } }),
        )
    };
    assert!(all()["summaries"][0].get("cost").is_none());

    // A table that prices the model differently is overruled.
    let table = harness.dir.path().join("api.json");
    fs::write(
        &table,
        json!({ "sample": { "models": { "sample-model": { "cost": { "input": 50.0, "output": 50.0 } } } } })
            .to_string(),
    )
    .unwrap();
    configure_data(&harness, Some(&table));
    set(json!({ "input": 1.0, "output": 2.0, "cacheRead": 0.5 }));
    let stats = all();
    let cost = &stats["summaries"][0]["cost"];
    // c1: 100 + 600 + 300 × 2 → 0.00103; c2: 200 + 200 → 0.0004; c4: 1000 + 2000 → 0.003.
    let expected =
        (100.0 + 600.0 * 0.5 + 300.0 * 2.0 + 200.0 + 100.0 * 2.0 + 1000.0 + 2000.0) / 1e6;
    assert!(
        (cost["usd"].as_f64().unwrap() - expected).abs() < 1e-12,
        "{stats}"
    );
    assert_eq!(cost["pricedCalls"], 3);
    assert_eq!(cost["unpricedCalls"], 1);
    let costliest = &stats["sessions"]["costliest"];
    assert_eq!(costliest[0]["sessionID"], "s2", "{stats}");
    assert_eq!(costliest[0]["pluginID"], PLUGIN);
    assert_eq!(costliest[1]["sessionID"], "s1");
    let calls = harness.run("agentSessions.calls", json!({ "limit": 1 }));
    assert!((calls["calls"][0]["cost"]["usd"].as_f64().unwrap() - 0.003).abs() < 1e-12);

    let read = harness.run("agentUsage.read", json!({}));
    assert_eq!(
        read["agents"][0]["prices"][0]["model"], "sample-model",
        "{read}"
    );
    assert_eq!(read["agents"][0]["prices"][0]["cacheRead"], 0.5);

    // Removing it leaves the table's price.
    set(Value::Null);
    let cost = all()["summaries"][0]["cost"]["usd"].as_f64().unwrap();
    assert!(
        (cost - (100.0 + 600.0 + 300.0 + 200.0 + 100.0 + 1000.0 + 1000.0) * 50.0 / 1e6).abs()
            < 1e-9
    );

    let refused = |price: Value| {
        harness.refused(
            "agentUsage.setPrice",
            json!({ "pluginID": PLUGIN, "agentID": AGENT, "model": "sample-model", "price": price }),
        )
    };
    assert_eq!(
        refused(json!({ "input": -1.0, "output": 1.0 })),
        "agentUsage.invalidPrice"
    );
    assert_eq!(
        refused(json!({ "input": 1.0, "output": 100_001.0 })),
        "agentUsage.invalidPrice"
    );
    assert_eq!(
        as_background(|| refused(json!({ "input": 1.0, "output": 1.0 }))),
        "agentUsage.userActionRequired"
    );
}

#[test]
fn settings_survive_a_restart_and_an_unreadable_file_is_set_aside() {
    let harness = Harness::new("usage restart", ALL_GRANTS);
    configure(&harness, usage_manifest(json!({ "rateLimitAlerts": true })));
    configure_data(&harness, None);
    harness.run(
        "agentUsage.setAlert",
        json!({ "pluginID": PLUGIN, "agentID": AGENT, "window": "5h", "thresholds": [90, 50, 90] }),
    );
    let settings = data_directory(&harness).join("usage-settings.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&settings).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let restarted = Runtime::new(harness.link.clone());
    restarted
        .execute(
            "agents.configure",
            json!({ "plugins": [{ "manifest": usage_manifest(json!({ "rateLimitAlerts": true })), "grantedPermissions": ALL_GRANTS }] }),
        )
        .unwrap();
    let configure = json!({
        "cacheDirectory": path_text(&harness.dir.path().join("cache-2")),
        "userHome": path_text(&harness.dir.path().join("home")),
        "dataDirectory": path_text(&data_directory(&harness)),
    });
    restarted
        .execute("agentSessions.configure", configure.clone())
        .unwrap();
    let read = restarted.execute("agentUsage.read", json!({})).unwrap();
    assert_eq!(
        read["agents"][0]["alerts"],
        json!([{ "window": "5h", "thresholds": [50, 90] }]),
        "{read}"
    );
    drop(restarted);

    fs::write(&settings, b"{ not json").unwrap();
    let again = Runtime::new(harness.link.clone());
    again.execute("agentSessions.configure", configure).unwrap();
    let read = again.execute("agentUsage.read", json!({})).unwrap();
    assert_eq!(read["agents"], json!([]));
    assert_eq!(
        fs::read(data_directory(&harness).join("usage-settings.unreadable.json")).unwrap(),
        b"{ not json"
    );
    drop(again);

    assert_eq!(
        harness.refused(
            "agentSessions.configure",
            json!({
                "cacheDirectory": path_text(&harness.dir.path().join("cache")),
                "userHome": path_text(&harness.dir.path().join("home")),
                "dataDirectory": path_text(&harness.dir.path().join("cache")),
            })
        ),
        "agentSessions.invalidDirectory"
    );
}

#[test]
fn rate_limits_refresh_through_the_plugin_with_alerts_and_history() {
    let harness = Harness::new("usage refresh", ALL_GRANTS);
    configure(
        &harness,
        usage_manifest(json!({ "rateLimits": "usage.rateLimits", "rateLimitAlerts": true })),
    );
    configure_data(&harness, None);
    let used = Arc::new(Mutex::new(json!(40.0)));
    let answer = used.clone();
    harness.link.set_answer(move |function, params| match function {
        "usage.rateLimits" => Ok(json!({
            "windows": [{ "id": "5h", "label": "5 hours", "usedPercent": answer.lock().unwrap().clone(), "windowMinutes": 300 }],
            "plan": "pro"
        })),
        _ => sample_backend(function, params),
    });
    let target = json!({ "pluginID": PLUGIN, "agentID": AGENT });
    let mut alert = target.clone();
    alert["window"] = json!("5h");
    for thresholds in [json!([0]), json!([101]), json!([10, 20, 30, 40, 50])] {
        alert["thresholds"] = thresholds;
        assert_eq!(
            harness.refused("agentUsage.setAlert", alert.clone()),
            "agentUsage.invalidAlert"
        );
    }
    alert["thresholds"] = json!([50, 90]);
    harness.run("agentUsage.setAlert", alert);

    let refreshed = harness.run("agentUsage.refreshRateLimits", target.clone());
    let window = &refreshed["rateLimits"]["windows"][0];
    assert_eq!(window["usedPercent"], 40.0, "{refreshed}");
    assert_eq!(window["alert"], json!({ "thresholds": [50, 90] }));
    assert_eq!(
        harness.link.calls_of("usage.rateLimits")[0],
        json!({ "agentID": AGENT })
    );

    *used.lock().unwrap() = json!(60.0);
    let (refreshed, logs) = capture::run(false, || {
        harness.run("agentUsage.refreshRateLimits", target.clone())
    });
    assert_eq!(
        refreshed["rateLimits"]["windows"][0]["alert"],
        json!({ "thresholds": [50, 90], "reached": 50 })
    );
    let reached = logs
        .iter()
        .find(|log| log.event == "agent.usage.alert_hit")
        .expect("the reached threshold is logged");
    assert_eq!(reached.fields["threshold"], 50);
    assert_eq!(reached.fields["plugin"], PLUGIN);
    let stats = harness.run("agentSessions.stats", json!({ "groupBy": "agent" }));
    assert_eq!(stats["rateLimits"][0]["windows"][0]["alert"]["reached"], 50);

    // Both readings are within five minutes, so the history holds one point
    // with the later value.
    let history = harness.run("agentUsage.rateLimitHistory", target.clone());
    let windows = history["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1, "{history}");
    assert_eq!(windows[0]["window"], "5h");
    assert_eq!(windows[0]["label"], "5 hours");
    assert_eq!(windows[0]["windowMinutes"], 300);
    assert_eq!(windows[0]["points"].as_array().map(Vec::len), Some(1));
    assert_eq!(windows[0]["points"][0]["usedPercent"], 60.0);

    *used.lock().unwrap() = json!(120.0);
    assert_eq!(
        harness.refused("agentUsage.refreshRateLimits", target.clone()),
        "agentUsage.invalidAnswer"
    );
    harness
        .link
        .set_answer(|_, _| Err(failure("plugin.function.failed")));
    assert_eq!(
        harness.refused("agentUsage.refreshRateLimits", target.clone()),
        "agentUsage.pluginFailed"
    );
    harness.link.set_backend(None);
    assert_eq!(
        harness.refused("agentUsage.refreshRateLimits", target.clone()),
        "agentUsage.backendUnavailable"
    );
    assert_eq!(
        as_background(|| harness.refused("agentUsage.refreshRateLimits", target.clone())),
        "agentUsage.userActionRequired"
    );
    let mut range = target.clone();
    range["sinceMs"] = json!(10);
    range["untilMs"] = json!(10);
    assert_eq!(
        harness.refused("agentUsage.rateLimitHistory", range),
        "agentUsage.invalidRange"
    );

    harness.run("agentSessions.forget", target.clone());
    let history = harness.run("agentUsage.rateLimitHistory", target);
    assert_eq!(history["windows"], json!([]));
}

#[test]
fn exchange_rates_come_from_the_plugin_and_choose_the_currency() {
    let harness = Harness::new("usage currency", ALL_GRANTS);
    configure(
        &harness,
        usage_manifest(json!({ "exchangeRates": "usage.exchangeRates" })),
    );
    configure_data(&harness, None);
    let rates = Arc::new(Mutex::new(json!({ "rates": { "EUR": 0.9, "JPY": 150.0 } })));
    let answer = rates.clone();
    harness
        .link
        .set_answer(move |function, params| match function {
            "usage.exchangeRates" => Ok(answer.lock().unwrap().clone()),
            _ => sample_backend(function, params),
        });
    let currency =
        |code: Value| harness.refused("agentUsage.setCurrency", json!({ "currency": code }));
    assert_eq!(currency(json!("EUR")), "agentUsage.noExchangeRate");
    assert_eq!(currency(json!("eur")), "agentUsage.invalidCurrency");

    let ask = |currencies: Value| json!({ "pluginID": PLUGIN, "agentID": AGENT, "currencies": currencies });
    for currencies in [json!([]), json!(["USD"]), json!(["EURO"])] {
        assert_eq!(
            harness.refused("agentUsage.refreshExchangeRates", ask(currencies)),
            "agentUsage.invalidCurrency"
        );
    }
    let refreshed = harness.run(
        "agentUsage.refreshExchangeRates",
        ask(json!(["JPY", "EUR"])),
    );
    assert_eq!(
        harness.link.calls_of("usage.exchangeRates")[0],
        json!({ "agentID": AGENT, "base": "USD", "currencies": ["EUR", "JPY"] })
    );
    let entries = refreshed["exchangeRates"].as_array().unwrap();
    assert_eq!(entries.len(), 2, "{refreshed}");
    assert_eq!(entries[0]["currency"], "EUR");
    assert_eq!(entries[0]["perUSD"], 0.9);
    assert_eq!(entries[0]["pluginID"], PLUGIN);

    harness.run("agentUsage.setCurrency", json!({ "currency": "EUR" }));
    let stats = harness.run("agentSessions.stats", json!({ "groupBy": "agent" }));
    assert_eq!(stats["currency"]["code"], "EUR", "{stats}");
    assert_eq!(stats["currency"]["perUSD"], 0.9);
    assert_eq!(harness.run("agentUsage.read", json!({}))["currency"], "EUR");
    harness.run("agentUsage.setCurrency", json!({ "currency": "USD" }));
    let stats = harness.run("agentSessions.stats", json!({ "groupBy": "agent" }));
    assert!(stats.get("currency").is_none());

    // A rate for a currency not asked for, or not positive, is refused.
    for answer in [
        json!({ "rates": { "GBP": 0.8 } }),
        json!({ "rates": { "EUR": 0.0 } }),
        json!({ "rates": { "EUR": 1.0 }, "extra": true }),
    ] {
        *rates.lock().unwrap() = answer;
        assert_eq!(
            harness.refused("agentUsage.refreshExchangeRates", ask(json!(["EUR"]))),
            "agentUsage.invalidAnswer"
        );
    }
}

#[test]
fn calls_through_a_marked_gateway_count_under_the_provider_the_model_names() {
    let harness = Harness::new("usage gateways", ALL_GRANTS);
    configure(&harness, manifest());
    harness.link.set_answer(usage_backend);
    let directory = harness
        .dir
        .path()
        .join("home")
        .join(".sample")
        .join("sessions");
    fs::create_dir_all(&directory).unwrap();
    let lines = [
        json!({ "type": "session", "id": "g1", "cwd": "/work/project", "at": BASE_MS }),
        json!({ "type": "call", "session": "g1", "key": "c1", "provider": "magpie", "model": "workbuddy-ai/deepseek-v4", "input": 10, "output": 10, "duration": 100, "at": BASE_MS }),
        json!({ "type": "call", "session": "g1", "key": "c2", "provider": "magpie", "model": "deepseek-kimi/deepseek/deepseek-v4", "input": 10, "output": 10, "duration": 100, "at": BASE_MS + 1_000 }),
        json!({ "type": "call", "session": "g1", "key": "c3", "provider": "magpie", "model": "plain-model", "input": 10, "output": 10, "duration": 100, "at": BASE_MS + 2_000 }),
        json!({ "type": "call", "session": "g1", "key": "c4", "provider": "openai", "model": "team/model", "input": 10, "output": 10, "duration": 100, "at": BASE_MS + 3_000 }),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(directory.join("gateway.jsonl"), text).unwrap();
    configure_data(&harness, None);
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let groups = |group: &str| -> Vec<(String, String)> {
        let stats = harness.run("agentSessions.stats", json!({ "groupBy": group }));
        let mut keys: Vec<(String, String)> = stats["summaries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|summary| {
                let text = |field: &str| summary["key"][field].as_str().unwrap_or("").to_string();
                (text("provider"), text("model"))
            })
            .collect();
        keys.sort();
        keys
    };
    let overview = || {
        harness
            .run(
                "agentSessions.stats",
                json!({ "groupBy": "day", "splitBy": "provider", "detail": true,
                    "overview": { "todayMs": BASE_MS + 5 * DAY_MS, "initialOffset": 0 } }),
            )
            .to_string()
    };
    let pair = |provider: &str, model: &str| (provider.to_string(), model.to_string());
    assert_eq!(
        groups("modelProvider"),
        vec![
            pair("magpie", "deepseek-kimi/deepseek/deepseek-v4"),
            pair("magpie", "plain-model"),
            pair("magpie", "workbuddy-ai/deepseek-v4"),
            pair("openai", "team/model"),
        ]
    );
    assert!(!overview().contains("workbuddy-ai"));

    // Only the user marks a gateway, and only by a name without a slash.
    assert_eq!(
        as_background(|| harness.refused(
            "agentUsage.setGateway",
            json!({ "provider": "magpie", "gateway": true })
        )),
        "agentUsage.userActionRequired"
    );
    for provider in ["", "a/b"] {
        assert_eq!(
            harness.refused(
                "agentUsage.setGateway",
                json!({ "provider": provider, "gateway": true })
            ),
            "agentUsage.invalidGateway"
        );
    }

    harness.run(
        "agentUsage.setGateway",
        json!({ "provider": "magpie", "gateway": true }),
    );
    assert_eq!(
        harness.run("agentUsage.read", json!({}))["gateways"],
        json!(["magpie"])
    );
    // The prefix before the first slash is the provider; the gateway's name
    // is not kept, except for a model with no prefix. Other providers keep
    // their model IDs whole.
    assert_eq!(
        groups("modelProvider"),
        vec![
            pair("deepseek-kimi", "deepseek/deepseek-v4"),
            pair("magpie", "plain-model"),
            pair("openai", "team/model"),
            pair("workbuddy-ai", "deepseek-v4"),
        ]
    );
    // The overview's cached days are rebuilt under the new mark.
    assert!(overview().contains("workbuddy-ai"));
    let calls = harness.run(
        "agentSessions.calls",
        json!({ "limit": 10, "providers": ["workbuddy-ai"] }),
    );
    assert_eq!(calls["total"], 1, "{calls}");

    // The mark is kept with the usage settings and can be taken back.
    let settings =
        fs::read_to_string(data_directory(&harness).join("usage-settings.json")).unwrap();
    assert!(settings.contains("magpie"), "{settings}");
    harness.run(
        "agentUsage.setGateway",
        json!({ "provider": "magpie", "gateway": false }),
    );
    assert_eq!(
        harness.run("agentUsage.read", json!({}))["gateways"],
        json!([])
    );
    assert!(!overview().contains("workbuddy-ai"));
}

fn snapshot(at_ms: i64, used_percent: f64, resets_at_ms: Option<i64>) -> RateSnapshot {
    RateSnapshot::new(
        RateLimits {
            windows: vec![RateWindow {
                id: "5h".to_string(),
                label: None,
                used_percent,
                window_minutes: Some(300),
                resets_at_ms,
            }],
            plan: None,
        },
        at_ms,
    )
}

fn points(history: &RateHistory) -> Vec<(i64, f64)> {
    history.query(AGENT_KEY, Some("5h"), None, None)[0]["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|point| {
            (
                point["atMs"].as_i64().unwrap(),
                point["usedPercent"].as_f64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn the_history_keeps_points_apart_and_starts_a_point_per_cycle() {
    let mut history = RateHistory::default();
    let reset = Some(BASE_MS + 300 * MINUTE_MS);
    assert_eq!(
        history.note(AGENT_KEY, &snapshot(BASE_MS, 10.0, reset)),
        Noted::Added
    );
    // Same reading: nothing.
    assert_eq!(
        history.note(AGENT_KEY, &snapshot(BASE_MS + MINUTE_MS, 10.0, reset)),
        Noted::Unchanged
    );
    // Closer than five minutes: replaces the value, keeps the time.
    assert_eq!(
        history.note(AGENT_KEY, &snapshot(BASE_MS + 2 * MINUTE_MS, 12.0, reset)),
        Noted::Replaced
    );
    // The reset time moving by under a minute is the same cycle.
    assert_eq!(
        history.note(
            AGENT_KEY,
            &snapshot(BASE_MS + 5 * MINUTE_MS, 15.0, reset.map(|at| at + 30_000))
        ),
        Noted::Added
    );
    // A drop starts a cycle even within five minutes.
    assert_eq!(
        history.note(AGENT_KEY, &snapshot(BASE_MS + 6 * MINUTE_MS, 1.0, reset)),
        Noted::Added
    );
    // An older reading is ignored.
    assert_eq!(
        history.note(AGENT_KEY, &snapshot(BASE_MS, 50.0, reset)),
        Noted::Unchanged
    );
    assert_eq!(
        points(&history),
        vec![
            (BASE_MS, 12.0),
            (BASE_MS + 5 * MINUTE_MS, 15.0),
            (BASE_MS + 6 * MINUTE_MS, 1.0)
        ]
    );
    let since = history.query(
        AGENT_KEY,
        None,
        Some(BASE_MS + 5 * MINUTE_MS),
        Some(BASE_MS + 6 * MINUTE_MS),
    );
    assert_eq!(since[0]["points"].as_array().map(Vec::len), Some(1));
    assert!(history
        .query(AGENT_KEY, Some("weekly"), None, None)
        .is_empty());
    assert!(history.forget(AGENT_KEY));
    assert!(history.query(AGENT_KEY, None, None, None).is_empty());
}

#[test]
fn the_history_drops_old_points_and_caps_each_window() {
    let mut history = RateHistory::default();
    history.note(AGENT_KEY, &snapshot(BASE_MS, 1.0, None));
    let later = BASE_MS + (HISTORY_DAYS + 1) * DAY_MS;
    history.note(AGENT_KEY, &snapshot(later, 2.0, None));
    assert_eq!(points(&history), vec![(later, 2.0)]);

    let mut history = RateHistory::default();
    let count = MAX_POINTS_PER_WINDOW + 10;
    for index in 0..count {
        // Each point starts a cycle, so none replaces another.
        let at = BASE_MS + index as i64 * 5 * MINUTE_MS;
        history.note(
            AGENT_KEY,
            &snapshot(at, (index % 2) as f64 * 50.0, Some(at)),
        );
    }
    let kept = points(&history);
    assert_eq!(kept.len(), MAX_POINTS_PER_WINDOW);
    assert_eq!(kept[0].0, BASE_MS + 10 * 5 * MINUTE_MS);
}
