//! Channels between two plugins on real sessions. Their rules have unit tests
//! in `lithe_plugin_channels`; these check what each backend receives on the
//! wire, and in which order.

use super::*;

/// Offers `charts.themes`.
const CHARTS: &str = "dev.lithe.fixture.charts";
/// Extends it.
const THEMES: &str = "dev.lithe.fixture.chartthemes";

const PEERS: &str = "lithe/host/channels/peers";
const OPEN: &str = "lithe/host/channels/open";
const SEND: &str = "lithe/host/channels/send";
const CLOSE: &str = "lithe/host/channels/close";
const DID_OPEN: &str = "lithe/host/channels/didOpen";
const DID_RECEIVE: &str = "lithe/host/channels/didReceive";
const DID_CLOSE: &str = "lithe/host/channels/didClose";
const DID_CHANGE_PEERS: &str = "lithe/host/channels/didChangePeers";

fn charts() -> Value {
    json!({
        "pluginID": CHARTS,
        "pluginExtensions": { "points": [{ "id": "charts.themes", "version": 2 }] }
    })
}

fn themes() -> Value {
    json!({
        "pluginID": THEMES,
        "pluginExtensions": { "extensions": [{
            "point": "charts.themes", "version": 2,
            "provider": { "id": CHARTS, "name": "Charts" },
            "data": { "title": "Nord" }
        }] }
    })
}

/// A backend whose plugin declares extension points, as the launch plan grants
/// it the channel service.
fn launch(plugin_id: &'static str) -> Launch {
    let mut launch = Launch::new(plugin_id);
    launch.host_services = vec!["channels".to_string()];
    launch
}

/// Both plugins enabled, with only the backend of Charts running.
fn charts_alone() -> (Fixture, Backend) {
    let fixture = Fixture::new();
    let charts_backend = fixture.start(launch(CHARTS));
    fixture.configure(snapshot(vec![charts(), themes()], "local"));
    (fixture, charts_backend)
}

/// Both backends running and one channel between them: the fixture, Charts,
/// Themes and the channel's ID.
fn connected() -> (Fixture, Backend, Backend, String) {
    let (fixture, charts) = charts_alone();
    let themes = fixture.start(launch(THEMES));
    let channel = charts.open_channel("open-1");
    (fixture, charts, themes, channel)
}

impl Backend {
    fn ask_to_open(&self, id: &str) {
        self.ask(
            id,
            OPEN,
            json!({ "pluginID": THEMES, "point": "charts.themes" }),
        );
    }

    fn open_channel(&self, id: &str) -> String {
        self.ask_to_open(id);
        let reply = self.reply(id);
        let channel = reply["result"]["channelID"].as_str();
        channel
            .unwrap_or_else(|| panic!("the channel did not open: {reply}"))
            .to_string()
    }

    fn send_text(&self, id: &str, channel: &str, text: &str) {
        self.ask(id, SEND, json!({ "channelID": channel, "text": text }));
    }

    /// The params of the `index`-th notification `method` this backend
    /// received.
    fn received(&self, method: &str, index: usize) -> Value {
        let message = self.server.await_notification_at(method, index);
        message.unwrap_or_else(|| panic!("{method} {index} never arrived"))["params"].clone()
    }

    /// The methods and results the engine wrote to this backend about channels,
    /// in order.
    fn channel_messages(&self) -> Vec<String> {
        self.server
            .messages()
            .iter()
            .filter_map(|message| {
                let method = message["method"].as_str()?;
                method.starts_with("lithe/host/channels/").then(|| {
                    let text = message["params"]["text"].as_str().unwrap_or_default();
                    let name = method.rsplit('/').next().unwrap_or_default();
                    format!("{name} {text}").trim_end().to_string()
                })
            })
            .collect()
    }
}

#[test]
fn text_travels_both_ways_in_order() {
    let (_fixture, charts, themes, channel) = connected();
    assert_eq!(
        themes.received(DID_OPEN, 0),
        json!({
            "channelID": channel, "pluginID": CHARTS, "point": "charts.themes", "version": 2
        })
    );
    // The sender does not wait for its answers, and the order still holds.
    for index in 0..20 {
        charts.send_text(&format!("send-{index}"), &channel, &format!("line {index}"));
    }
    for index in 0..20 {
        let message = themes.received(DID_RECEIVE, index);
        assert_eq!(message["channelID"], channel.as_str());
        assert_eq!(message["text"], format!("line {index}"));
        assert!(charts.reply(&format!("send-{index}"))["result"].is_null());
    }
    themes.send_text("back-1", &channel, "thanks");
    assert_eq!(charts.received(DID_RECEIVE, 0)["text"], "thanks");
}

#[test]
fn close_arrives_behind_the_text_and_is_the_last_message() {
    let (_fixture, charts, themes, channel) = connected();
    charts.send_text("send-1", &channel, "one");
    charts.send_text("send-2", &channel, "two");
    charts.ask("close-1", CLOSE, json!({ "channelID": channel }));

    let ended = themes.received(DID_CLOSE, 0);
    assert_eq!(ended["code"], "plugin.channel.closed");
    assert_eq!(
        themes.channel_messages(),
        ["didOpen", "didReceive one", "didReceive two", "didClose"]
    );
    assert!(charts.reply("close-1")["error"].is_null());
    assert_eq!(
        charts.received(DID_CLOSE, 0)["code"],
        "plugin.channel.closed"
    );

    themes.send_text("late", &channel, "too late");
    assert_error(&themes.reply("late"), "plugin.channel.closed", -32088);
}

#[test]
fn a_backend_lists_its_peers_without_starting_them() {
    let (fixture, charts_backend) = charts_alone();
    charts_backend.ask("peers-1", PEERS, json!({ "point": "charts.themes" }));
    assert_eq!(
        charts_backend.reply("peers-1")["result"],
        json!({ "peers": [{ "pluginID": THEMES, "version": 2, "data": { "title": "Nord" } }] })
    );

    fixture.configure(snapshot(vec![charts()], "local"));
    assert_eq!(
        charts_backend.received(DID_CHANGE_PEERS, 0),
        json!({ "point": "charts.themes" })
    );
}

#[test]
fn opening_starts_the_other_plugins_backend() {
    let (fixture, mut charts) = charts_alone();
    charts.ask_to_open("open-1");
    let notice = charts.await_event("the start request", |event| {
        event.kind == "functionProviderStartRequired"
    });
    assert_eq!(notice.result, Some(json!({ "pluginID": THEMES })));

    let themes = fixture.start(launch(THEMES));
    let channel = charts.reply("open-1")["result"]["channelID"].clone();
    assert_eq!(themes.received(DID_OPEN, 0)["channelID"], channel);
}

#[test]
fn the_host_learns_which_backends_hold_a_channel() {
    let (_fixture, mut charts, mut themes, channel) = connected();
    let open = |backend: &mut Backend, open: usize| {
        backend.await_event("the number of open channels", |event| {
            event.kind == "pluginChannelsChanged" && event.result == Some(json!({ "open": open }))
        });
    };
    open(&mut charts, 1);
    open(&mut themes, 1);
    themes.ask("close-1", CLOSE, json!({ "channelID": channel }));
    open(&mut charts, 0);
    open(&mut themes, 0);
}

#[test]
fn an_open_request_can_be_withdrawn_while_it_waits() {
    let (_fixture, mut charts) = charts_alone();
    charts.ask_to_open("open-1");
    charts.await_event("the start request", |event| {
        event.kind == "functionProviderStartRequired"
    });
    charts.cancel("open-1");
    assert_error(&charts.reply("open-1"), "plugin.host.cancelled", -32800);
}

#[test]
fn a_backend_that_never_starts_fails_the_open_request() {
    let (fixture, mut charts) = charts_alone();
    charts.ask_to_open("open-1");
    charts.await_event("the start request", |event| {
        event.kind == "functionProviderStartRequired"
    });
    let late = Instant::now() + Duration::from_secs(31);
    fixture.engine.relay.expire(late);
    assert_error(
        &charts.reply("open-1"),
        "plugin.channel.peerUnavailable",
        -32087,
    );
}

#[test]
fn the_other_end_learns_why_the_channel_ended() {
    let (_fixture, charts, themes, _channel) = connected();
    themes.received(DID_OPEN, 0);
    themes.server.exit(Some(1));
    assert_eq!(
        charts.received(DID_CLOSE, 0)["code"],
        "plugin.channel.peerUnavailable"
    );

    let (fixture, charts, themes, _channel) = connected();
    fixture.configure(snapshot(vec![self::charts()], "local"));
    for backend in [&charts, &themes] {
        assert_eq!(
            backend.received(DID_CLOSE, 0)["code"],
            "plugin.channel.peerDisabled"
        );
    }
}

#[test]
fn a_refused_request_names_its_reason() {
    let (fixture, charts) = charts_alone();
    let point = "charts.themes";
    for (id, method, params, code, rpc_code) in [
        (
            "undeclared",
            OPEN,
            json!({ "pluginID": THEMES, "point": "tables.sources" }),
            "plugin.channel.notDeclared",
            -32084,
        ),
        (
            "disabled",
            OPEN,
            json!({ "pluginID": ALPHA, "point": point }),
            "plugin.channel.peerDisabled",
            -32085,
        ),
        (
            "unknown",
            SEND,
            json!({ "channelID": "channel-99", "text": "x" }),
            "plugin.channel.closed",
            -32088,
        ),
        (
            "extra",
            OPEN,
            json!({ "pluginID": THEMES, "point": point, "caller": "x" }),
            "plugin.host.unsupportedOption",
            -32018,
        ),
    ] {
        charts.ask(id, method, params);
        assert_error(&charts.reply(id), code, rpc_code);
    }

    let mut older = themes();
    older["pluginExtensions"]["extensions"][0]["version"] = json!(1);
    fixture.configure(snapshot(vec![self::charts(), older], "local"));
    charts.ask_to_open("version");
    assert_error(
        &charts.reply("version"),
        "plugin.channel.versionMismatch",
        -32086,
    );

    // Without extension points in its manifest a plugin has no channel service.
    let python = fixture.start(Launch::new(PYTHON));
    python.ask_to_open("ungranted");
    assert_error(
        &python.reply("ungranted"),
        "plugin.host.permissionDenied",
        -32010,
    );
}

/// A receiver that stops reading holds back only the answers to what was sent
/// to it, so its sender pauses, and other backends go on.
#[test]
fn a_receiver_that_stops_reading_pauses_its_sender() {
    let (_fixture, charts, themes, channel) = connected();
    themes.received(DID_OPEN, 0);
    let _release = KillOnDrop(themes.session.clone());
    themes.server.pause_input();
    charts.send_text("send-1", &channel, "held");
    assert!(
        themes.server.await_input_pause(),
        "the text should reach the blocked write"
    );
    // The answer to a later request overtakes the send that is still held.
    charts.ask("peers-1", PEERS, json!({ "point": "charts.themes" }));
    charts.reply("peers-1");
    let answered = |id: &str| {
        let messages = charts.server.messages();
        messages.iter().any(|message| message["id"] == id)
    };
    assert!(!answered("send-1"));

    themes.session.lock_state().unwrap().relay_write_deadline = Some(Instant::now());
    themes.session.expire_deadlines_at(Instant::now());
    assert_error(&charts.reply("send-1"), "plugin.channel.closed", -32088);
    assert_eq!(
        charts.received(DID_CLOSE, 0)["code"],
        "plugin.channel.peerUnavailable"
    );
}
