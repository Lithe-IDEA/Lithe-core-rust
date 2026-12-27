use super::*;
use lithe_plugin_rpc::{CHANNELS_DID_CLOSE, CHANNELS_DID_OPEN, MAX_CHANNEL_MESSAGE_BYTES};
use serde_json::json;
use std::time::Instant;

/// Offers `charts.themes` in version 2.
const CHARTS: &str = "dev.lithe.fixture.charts";
/// Extends it in version 2, with data.
const THEMES: &str = "dev.lithe.fixture.chartthemes";
const POINT: &str = "charts.themes";

const CHARTS_SESSION: &str = "session-charts";
const THEMES_SESSION: &str = "session-themes";

fn offering(version: u32) -> PluginExtensionsDeclaration {
    let section = json!({ "points": [{ "id": POINT, "version": version }] });
    serde_json::from_value(section).expect("the section decodes")
}

fn extending(version: u32) -> PluginExtensionsDeclaration {
    let section = json!({ "extensions": [{
        "point": POINT, "version": version,
        "provider": { "id": CHARTS, "name": "Charts" },
        "data": { "title": "Nord" },
    }] });
    serde_json::from_value(section).expect("the section decodes")
}

fn declarations(entries: &[(&str, PluginExtensionsDeclaration)]) -> Declarations {
    entries
        .iter()
        .map(|(id, section)| (id.to_string(), section.clone()))
        .collect()
}

fn table() -> ChannelTable {
    let mut table = ChannelTable::default();
    table.configure(declarations(&[
        (CHARTS, offering(2)),
        (THEMES, extending(2)),
    ]));
    table
}

fn request(rpc_id: i64) -> OpenRequest {
    OpenRequest {
        session_id: CHARTS_SESSION.to_string(),
        plugin_id: CHARTS.to_string(),
        rpc_id: json!(rpc_id),
        peer_plugin: THEMES.to_string(),
        point: POINT.to_string(),
    }
}

/// Starts opening a channel from Charts to Themes and returns its ID.
fn opening(table: &mut ChannelTable) -> String {
    let actions = table
        .open(request(1), Instant::now())
        .expect("the point connects them");
    match actions.as_slice() {
        [ChannelAction::Connect { channel_id }] => channel_id.clone(),
        other => panic!("expected one connect, got {other:?}"),
    }
}

/// A channel both backends have.
fn open(table: &mut ChannelTable) -> String {
    let channel_id = opening(table);
    table.connect(&channel_id, THEMES_SESSION);
    channel_id
}

fn send(table: &mut ChannelTable, session: &str, channel: &str, text: &str) -> Delivery {
    let actions = table
        .send(session, json!(7), channel, text)
        .expect("the channel takes the text");
    match actions.as_slice() {
        [ChannelAction::Deliver(delivery)] => delivery.clone(),
        other => panic!("expected one delivery, got {other:?}"),
    }
}

/// The sessions told that the channel ended, with the code they got.
fn closed(actions: &[ChannelAction]) -> Vec<(&str, &str)> {
    actions
        .iter()
        .filter_map(|action| match action {
            ChannelAction::Notify {
                session_id,
                method: CHANNELS_DID_CLOSE,
                params,
            } => Some((
                session_id.as_str(),
                params["code"].as_str().unwrap_or_default(),
            )),
            _ => None,
        })
        .collect()
}

/// The code each answered request failed with, or `ok`.
fn replies(actions: &[ChannelAction]) -> Vec<(&str, &'static str)> {
    actions
        .iter()
        .filter_map(|action| match action {
            ChannelAction::Reply {
                session_id,
                outcome,
                ..
            } => Some((
                session_id.as_str(),
                outcome
                    .as_ref()
                    .map_or_else(|failure| failure.code, |_| "ok"),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn each_side_lists_the_plugins_at_the_other() {
    let table = table();
    assert_eq!(
        table.peers(CHARTS, POINT).unwrap(),
        json!({ "peers": [{ "pluginID": THEMES, "version": 2, "data": { "title": "Nord" } }] })
    );
    assert_eq!(
        table.peers(THEMES, POINT).unwrap(),
        json!({ "peers": [{ "pluginID": CHARTS, "version": 2 }] })
    );
    let failure = table.peers(CHARTS, "tables.sources").unwrap_err();
    assert_eq!(failure.code, codes::CHANNEL_NOT_DECLARED);
}

#[test]
fn only_a_shared_extension_point_connects_two_plugins() {
    let other = "dev.lithe.fixture.other";
    let refused = |entries: &[(&str, PluginExtensionsDeclaration)], point: &str| {
        let mut table = ChannelTable::default();
        table.configure(declarations(entries));
        let mut request = request(1);
        request.point = point.to_string();
        table.open(request, Instant::now()).unwrap_err().code
    };
    let both = [(CHARTS, offering(2)), (THEMES, extending(2))];
    assert_eq!(
        refused(&both, "tables.sources"),
        codes::CHANNEL_NOT_DECLARED
    );
    assert_eq!(
        refused(&[(CHARTS, offering(2)), (other, extending(2))], POINT),
        codes::CHANNEL_PEER_DISABLED
    );
    assert_eq!(
        refused(&[(CHARTS, offering(2)), (THEMES, extending(1))], POINT),
        codes::CHANNEL_VERSION_MISMATCH
    );
    // Two plugins that extend the same point have nothing to say to each other.
    assert_eq!(
        refused(&[(CHARTS, extending(2)), (THEMES, extending(2))], POINT),
        codes::CHANNEL_NOT_DECLARED
    );
}

#[test]
fn the_opener_is_answered_before_the_peer_can_send() {
    let mut table = table();
    let channel_id = opening(&mut table);
    assert_eq!(table.opening(&channel_id).as_deref(), Some(THEMES));
    let actions = table.connect(&channel_id, THEMES_SESSION);
    assert_eq!(
        actions,
        [
            ChannelAction::Reply {
                session_id: CHARTS_SESSION.to_string(),
                rpc_id: json!(1),
                outcome: Ok(json!({ "channelID": channel_id, "version": 2 })),
            },
            ChannelAction::Notify {
                session_id: THEMES_SESSION.to_string(),
                method: CHANNELS_DID_OPEN,
                params: json!({
                    "channelID": channel_id, "pluginID": CHARTS, "point": POINT, "version": 2,
                }),
            },
            ChannelAction::ReportOpen {
                session_id: CHARTS_SESSION.to_string(),
            },
            ChannelAction::ReportOpen {
                session_id: THEMES_SESSION.to_string(),
            },
        ]
    );
    assert!(table.opening(&channel_id).is_none());
}

#[test]
fn text_goes_to_the_other_end_and_only_an_end_can_send() {
    let mut table = table();
    let channel_id = open(&mut table);
    let there = send(&mut table, CHARTS_SESSION, &channel_id, "hello");
    assert_eq!(there.receiver, THEMES_SESSION);
    assert_eq!(there.notification().1["text"], "hello");
    let back = send(&mut table, THEMES_SESSION, &channel_id, "hi");
    assert_eq!(back.receiver, CHARTS_SESSION);
    assert_eq!(
        replies(&table.delivered(there, true)),
        [(CHARTS_SESSION, "ok")]
    );

    let stranger = table.send("session-other", json!(1), &channel_id, "x");
    assert_eq!(stranger.unwrap_err(), NOT_OPEN);
    let stranger = table.close("session-other", json!(1), &channel_id);
    assert_eq!(stranger.unwrap_err(), NOT_OPEN);
}

#[test]
fn a_sender_that_does_not_wait_is_refused_until_the_receiver_catches_up() {
    let mut table = table();
    let channel_id = open(&mut table);
    let refused = |table: &mut ChannelTable, text: &str| {
        table
            .send(CHARTS_SESSION, json!(8), &channel_id, text)
            .err()
            .map(|failure| failure.code)
    };
    // The largest message is taken alone, and nothing more until it arrived.
    let large = "x".repeat(MAX_CHANNEL_MESSAGE_BYTES);
    let delivery = send(&mut table, CHARTS_SESSION, &channel_id, &large);
    assert_eq!(refused(&mut table, "x"), Some(codes::HOST_LIMIT_EXCEEDED));
    // The other direction has a bound of its own.
    send(&mut table, THEMES_SESSION, &channel_id, "x");
    table.delivered(delivery, true);

    for _ in 0..MAX_PENDING_MESSAGES {
        send(&mut table, CHARTS_SESSION, &channel_id, "");
    }
    assert_eq!(refused(&mut table, ""), Some(codes::HOST_LIMIT_EXCEEDED));
}

#[test]
fn closing_tells_both_ends_once() {
    let mut table = table();
    let channel_id = open(&mut table);
    let on_its_way = send(&mut table, THEMES_SESSION, &channel_id, "last words");
    let actions = table
        .close(CHARTS_SESSION, json!(2), &channel_id)
        .expect("the channel is open");
    assert_eq!(replies(&actions), [(CHARTS_SESSION, "ok")]);
    assert_eq!(
        closed(&actions),
        [
            (CHARTS_SESSION, codes::CHANNEL_CLOSED),
            (THEMES_SESSION, codes::CHANNEL_CLOSED)
        ]
    );
    // Text accepted before the close was still written, so it succeeded.
    let actions = table.delivered(on_its_way, true);
    assert_eq!(replies(&actions), [(THEMES_SESSION, "ok")]);
    assert!(closed(&actions).is_empty());
    let again = table.close(THEMES_SESSION, json!(3), &channel_id);
    assert_eq!(again.unwrap_err().code, codes::CHANNEL_CLOSED);
}

#[test]
fn the_end_that_lives_learns_that_the_other_process_ended() {
    let mut table = table();
    open(&mut table);
    let actions = table.session_ended(THEMES_SESSION);
    assert_eq!(
        closed(&actions),
        [(CHARTS_SESSION, codes::CHANNEL_PEER_UNAVAILABLE)]
    );
    assert!(table.session_ended(CHARTS_SESSION).is_empty());

    let channel_id = open(&mut table);
    let delivery = send(&mut table, CHARTS_SESSION, &channel_id, "lost");
    let actions = table.delivered(delivery, false);
    assert_eq!(replies(&actions), [(CHARTS_SESSION, codes::CHANNEL_CLOSED)]);
    assert_eq!(
        closed(&actions),
        [(CHARTS_SESSION, codes::CHANNEL_PEER_UNAVAILABLE)]
    );
}

#[test]
fn the_host_learns_how_many_channels_each_session_holds() {
    let reported = |actions: &[ChannelAction]| -> Vec<String> {
        let sessions = actions.iter().filter_map(|action| match action {
            ChannelAction::ReportOpen { session_id } => Some(session_id.clone()),
            _ => None,
        });
        sessions.collect()
    };
    let mut table = table();
    let first = opening(&mut table);
    assert_eq!(table.open_channels(CHARTS_SESSION), 0, "nothing is open");
    let actions = table.connect(&first, THEMES_SESSION);
    assert_eq!(reported(&actions), [CHARTS_SESSION, THEMES_SESSION]);
    open(&mut table);
    assert_eq!(table.open_channels(CHARTS_SESSION), 2);
    assert_eq!(table.open_channels(THEMES_SESSION), 2);

    let actions = table.close(THEMES_SESSION, json!(2), &first).unwrap();
    assert_eq!(reported(&actions), [CHARTS_SESSION, THEMES_SESSION]);
    assert_eq!(table.open_channels(THEMES_SESSION), 1);
    // A session that ended has nothing left to report.
    let actions = table.session_ended(THEMES_SESSION);
    assert_eq!(reported(&actions), [CHARTS_SESSION]);
    assert_eq!(table.open_channels(CHARTS_SESSION), 0);
}

#[test]
fn a_channel_waits_for_the_backend_and_gives_up_in_time() {
    let mut table = table();
    let now = Instant::now();
    let channel_id = opening(&mut table);
    let notice = table.wait_for_peer(&channel_id).expect("the host is asked");
    assert_eq!(notice.session_id, CHARTS_SESSION);
    assert_eq!(notice.peer_plugin, THEMES);
    assert!(table.wait_for_peer(&channel_id).is_none(), "asked once");
    assert_eq!(
        table.backend_ready(THEMES),
        [ChannelAction::Connect {
            channel_id: channel_id.clone()
        }]
    );
    assert!(table.backend_ready(CHARTS).is_empty());

    assert!(table.expire(now).is_empty());
    let late = Instant::now() + PEER_START_TIMEOUT;
    assert_eq!(
        replies(&table.expire(late)),
        [(CHARTS_SESSION, codes::CHANNEL_PEER_UNAVAILABLE)]
    );
    // A backend that shows up afterwards finds nothing to take.
    assert!(table.connect(&channel_id, THEMES_SESSION).is_empty());
}

#[test]
fn an_opener_can_withdraw_until_the_channel_is_open() {
    let mut table = table();
    opening(&mut table);
    assert!(table.cancel_open(THEMES_SESSION, &json!(1)).is_none());
    let actions = table.cancel_open(CHARTS_SESSION, &json!(1)).unwrap();
    assert_eq!(replies(&actions), [(CHARTS_SESSION, codes::HOST_CANCELLED)]);
    open(&mut table);
    assert!(table.cancel_open(CHARTS_SESSION, &json!(1)).is_none());
}

#[test]
fn one_backend_holds_a_bounded_number_of_channels() {
    let mut table = table();
    for _ in 0..MAX_CHANNELS_PER_BACKEND {
        open(&mut table);
    }
    let refused = table.open(request(1), Instant::now()).unwrap_err();
    assert_eq!(refused.code, codes::HOST_LIMIT_EXCEEDED);
    // Another backend of the opener's plugin has room, but the peer has none.
    let mut second = request(1);
    second.session_id = "session-charts-2".to_string();
    let actions = table
        .open(second, Instant::now())
        .expect("the opener has room");
    let [ChannelAction::Connect { channel_id }] = actions.as_slice() else {
        panic!("expected one connect, got {actions:?}");
    };
    assert_eq!(
        replies(&table.connect(channel_id, THEMES_SESSION)),
        [("session-charts-2", codes::HOST_LIMIT_EXCEEDED)]
    );
}

#[test]
fn disabling_a_plugin_ends_its_channels_and_tells_its_peers() {
    let mut table = table();
    open(&mut table);
    opening(&mut table);
    let actions = table.configure(declarations(&[(CHARTS, offering(2))]));
    assert_eq!(
        closed(&actions),
        [
            (CHARTS_SESSION, codes::CHANNEL_PEER_DISABLED),
            (THEMES_SESSION, codes::CHANNEL_PEER_DISABLED)
        ]
    );
    assert_eq!(
        replies(&actions),
        [(CHARTS_SESSION, codes::CHANNEL_PEER_DISABLED)]
    );
    assert_eq!(actions.last(), Some(&charts_peers_changed()));

    // Enabling it again changes only what Charts sees.
    let actions = table.configure(declarations(&[
        (CHARTS, offering(2)),
        (THEMES, extending(2)),
    ]));
    assert_eq!(actions, [charts_peers_changed()]);
    // The same plugins again change nothing.
    let actions = table.configure(declarations(&[
        (CHARTS, offering(2)),
        (THEMES, extending(2)),
    ]));
    assert!(actions.is_empty());
}

fn charts_peers_changed() -> ChannelAction {
    ChannelAction::PeersChanged {
        plugin_id: CHARTS.to_string(),
        point: POINT.to_string(),
    }
}
