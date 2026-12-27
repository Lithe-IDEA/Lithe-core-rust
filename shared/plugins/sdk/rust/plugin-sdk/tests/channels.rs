//! Channels to other plugins against a scripted host.

mod common;

use common::{Host, WAIT};
use lithe_plugin_sdk::{Backend, Cancellation, FunctionError, PluginChannel, PluginError};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::thread;

const THEMES: &str = "dev.lithe.fixture.chartthemes";
const POINT: &str = "charts.themes";

/// The next request of the backend, which must be `method`.
fn take(host: &Host, method: &str) -> Value {
    let request = host.next();
    assert_eq!(request["method"], method, "{request}");
    request
}

fn answer(host: &mut Host, request: &Value, result: Value) {
    host.send(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }));
}

fn receive(host: &mut Host, channel: &str, text: &str) {
    host.notify(
        "lithe/host/channels/didReceive",
        json!({ "channelID": channel, "text": text }),
    );
}

fn end(host: &mut Host, channel: &str, code: &str) {
    host.notify(
        "lithe/host/channels/didClose",
        json!({ "channelID": channel, "code": code, "message": "It ended." }),
    );
}

fn start(backend: Backend) -> Host {
    let mut host = Host::start(backend);
    host.initialize(json!([0]));
    host.notify("initialized", json!({}));
    host
}

/// A session and one channel its backend opened.
fn opened() -> (Host, PluginChannel) {
    let backend = Backend::new("test-backend");
    let services = backend.handle().host();
    let mut host = start(backend);
    let opening = thread::spawn(move || services.channels().open(THEMES, POINT));
    let request = take(&host, "lithe/host/channels/open");
    assert_eq!(
        request["params"],
        json!({ "pluginID": THEMES, "point": POINT })
    );
    answer(
        &mut host,
        &request,
        json!({ "channelID": "channel-1", "version": 2 }),
    );
    // Text right behind the answer waits for the thread that opened it.
    receive(&mut host, "channel-1", "early");
    let channel = opening.join().unwrap().expect("the channel opens");
    (host, channel)
}

#[test]
fn an_opened_channel_sends_and_receives_in_order() {
    let (mut host, channel) = opened();
    assert_eq!((channel.plugin_id(), channel.point()), (THEMES, POINT));
    assert_eq!(channel.version(), 2);
    receive(&mut host, "channel-1", "second");
    assert_eq!(channel.recv().as_deref(), Some("early"));
    assert_eq!(channel.recv().as_deref(), Some("second"));

    let sending = {
        let channel = channel.clone();
        thread::spawn(move || channel.send("hello"))
    };
    let request = take(&host, "lithe/host/channels/send");
    assert_eq!(
        request["params"],
        json!({ "channelID": "channel-1", "text": "hello" })
    );
    answer(&mut host, &request, Value::Null);
    sending.join().unwrap().expect("the text was taken");
}

#[test]
fn everything_sent_before_the_end_is_read_first() {
    let (mut host, channel) = opened();
    receive(&mut host, "channel-1", "last");
    end(&mut host, "channel-1", "plugin.channel.peerUnavailable");
    assert_eq!(channel.recv().as_deref(), Some("early"));
    assert_eq!(channel.recv().as_deref(), Some("last"));
    assert_eq!(channel.recv(), None);
    let reason = channel.closed().expect("the channel ended");
    assert_eq!(reason.code(), "plugin.channel.peerUnavailable");
    assert_eq!(reason.message(), "It ended.");
    // It is over, so dropping it asks for nothing.
    drop(channel);
    host.assert_quiet();
}

#[test]
fn a_channel_that_ended_at_once_still_reports_it() {
    let backend = Backend::new("test-backend");
    let services = backend.handle().host();
    let mut host = start(backend);
    let opening = thread::spawn(move || services.channels().open(THEMES, POINT));
    let request = take(&host, "lithe/host/channels/open");
    answer(
        &mut host,
        &request,
        json!({ "channelID": "channel-1", "version": 2 }),
    );
    end(&mut host, "channel-1", "plugin.channel.closed");
    let channel = opening.join().unwrap().expect("the channel opened");
    assert_eq!(channel.recv(), None);
    assert_eq!(channel.closed().unwrap().code(), "plugin.channel.closed");
}

#[test]
fn dropping_the_last_clone_closes_once() {
    let (mut host, channel) = opened();
    let clone = channel.clone();
    drop(channel);
    host.assert_quiet();
    clone.close();
    let request = take(&host, "lithe/host/channels/close");
    assert_eq!(request["params"], json!({ "channelID": "channel-1" }));
    answer(&mut host, &request, Value::Null);
    drop(clone);
    host.assert_quiet();
}

#[test]
fn the_end_of_the_session_ends_its_channels() {
    let (host, channel) = opened();
    host.close();
    assert_eq!(channel.recv().as_deref(), Some("early"));
    assert_eq!(channel.recv(), None);
    assert_eq!(channel.closed().unwrap().code(), "sdk.session.closed");
}

#[test]
fn a_channel_that_opens_after_its_caller_gave_up_is_closed() {
    let backend = Backend::new("test-backend");
    let cancellation = Cancellation::new();
    let services = backend.handle().host().with_cancellation(&cancellation);
    let mut host = start(backend);
    let opening = thread::spawn(move || services.channels().open(THEMES, POINT));
    let request = take(&host, "lithe/host/channels/open");
    cancellation.cancel();
    let refused = opening.join().unwrap().err().expect("it was cancelled");
    assert_eq!(refused.code(), "sdk.call.cancelled");
    let cancel = host.next();
    assert_eq!(cancel["method"], "$/cancelRequest");
    assert_eq!(cancel["params"]["id"], request["id"]);
    // Lithe had connected it before it read the cancellation.
    let opened = json!({ "channelID": "channel-1", "version": 2 });
    answer(&mut host, &request, opened);
    let close = take(&host, "lithe/host/channels/close");
    assert_eq!(close["params"], json!({ "channelID": "channel-1" }));
}

fn announce(host: &mut Host, channel: &str) {
    host.notify(
        "lithe/host/channels/didOpen",
        json!({
            "channelID": channel, "pluginID": THEMES, "point": POINT, "version": 1
        }),
    );
}

#[test]
fn a_channel_another_plugin_opens_reaches_the_handler() {
    let (seen, received) = mpsc::channel();
    let mut backend = Backend::new("test-backend");
    backend.on_channel(move |channel| {
        let text = channel.recv().unwrap_or_default();
        let from = (channel.plugin_id().to_string(), channel.version(), text);
        seen.send(from).expect("the test listens");
        Err(FunctionError::from(PluginError::new(
            "example.done",
            "Done.",
        )))
    });
    let mut host = start(backend);
    announce(&mut host, "channel-7");
    receive(&mut host, "channel-7", "hello");
    let (plugin, version, text) = received.recv_timeout(WAIT).expect("the handler ran");
    assert_eq!(
        (plugin.as_str(), version, text.as_str()),
        (THEMES, 1, "hello")
    );
    // The handler has let go of the channel, which closes it.
    let request = take(&host, "lithe/host/channels/close");
    assert_eq!(request["params"], json!({ "channelID": "channel-7" }));
}

#[test]
fn without_a_handler_a_channel_is_closed() {
    let mut host = start(Backend::new("test-backend"));
    announce(&mut host, "channel-7");
    let mut frames = vec![host.next(), host.next()];
    frames.retain(|frame| frame["method"] == "lithe/host/channels/close");
    assert_eq!(frames.len(), 1);
}

#[test]
fn peers_are_listed_with_their_data_and_changes_announced() {
    let (seen, changed) = mpsc::channel();
    let mut backend = Backend::new("test-backend");
    backend.on_channel_peers_changed(move |point| {
        seen.send(point.to_string()).expect("the test listens");
        Ok(())
    });
    let services = backend.handle().host();
    let mut host = start(backend);
    let listing = {
        let services = services.clone();
        thread::spawn(move || services.channels().peers(POINT))
    };
    let request = take(&host, "lithe/host/channels/peers");
    assert_eq!(request["params"], json!({ "point": POINT }));
    answer(
        &mut host,
        &request,
        json!({ "peers": [
            { "pluginID": THEMES, "version": 2, "data": { "title": "Nord" } },
            { "pluginID": "dev.lithe.fixture.plain", "version": 1 },
        ] }),
    );
    let peers = listing.join().unwrap().expect("the peers");
    assert_eq!((peers[0].plugin_id(), peers[0].version()), (THEMES, 2));
    assert_eq!(peers[0].data().unwrap()["title"], "Nord");
    assert!(peers[1].data().is_none());

    host.notify(
        "lithe/host/channels/didChangePeers",
        json!({ "point": POINT }),
    );
    assert_eq!(changed.recv_timeout(WAIT).as_deref(), Ok(POINT));
}

#[test]
fn a_refused_channel_keeps_its_code() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../contract/v1/fixtures/backend/function-protocol.json"
    ))
    .unwrap();
    let backend = Backend::new("test-backend");
    let services = backend.handle().host();
    let mut host = start(backend);
    for case in fixture["channelErrors"].as_array().unwrap() {
        let opening = {
            let services = services.clone();
            thread::spawn(move || services.channels().open(THEMES, POINT))
        };
        let request = take(&host, "lithe/host/channels/open");
        // The number alone names the code.
        let error = json!({ "code": case["rpcCode"], "message": "Refused." });
        host.send(json!({ "jsonrpc": "2.0", "id": request["id"], "error": error }));
        let refused = opening.join().unwrap().err().expect("a refusal");
        assert_eq!(refused.code(), case["code"], "{}", case["name"]);
    }
}
