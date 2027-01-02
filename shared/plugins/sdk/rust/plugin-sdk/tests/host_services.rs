//! Host services of the plugin-function protocol, driven by a scripted host
//! and the contract fixture; mirrors `sdk/node/test/host.test.mjs`.

mod common;

use common::{Host, WAIT};
use lithe_plugin_sdk::theme::{Appearance, Theme};
use lithe_plugin_sdk::{
    is_credential_key, Backend, Cancellation, FunctionError, HostPath, ProcessRoot, SdkError,
    WorkspaceContext, HOST_ERROR_CODES,
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const QUIET: Duration = Duration::from_millis(200);

fn fixture() -> Value {
    // Read at run time: the packaged crate has no contract directory.
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../contract/v1/fixtures/backend/function-protocol.json");
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).expect("the fixture is JSON")
}

fn cases(fixture: &Value, key: &str) -> Vec<Value> {
    fixture[key].as_array().expect("fixture cases").clone()
}

fn context() -> WorkspaceContext {
    WorkspaceContext::new("w1", 2).unwrap()
}

/// Runs blocking SDK work off the test thread.
fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(work());
    });
    receiver
}

fn done<T>(receiver: &mpsc::Receiver<T>) -> T {
    receiver
        .recv_timeout(WAIT)
        .expect("the host request to finish in time")
}

fn code<T: std::fmt::Debug>(result: Result<T, SdkError>) -> String {
    match result {
        Ok(value) => panic!("the host request succeeded: {value:?}"),
        Err(error) => error.code().to_string(),
    }
}

/// A host whose session negotiated plugin functions (or did not), and every
/// frame the backend sent.
struct Session {
    host: Host,
    log: Vec<Value>,
    unread: VecDeque<Value>,
}

impl Session {
    /// A session whose host offered `litheFunctions` version 0.
    fn start(backend: Backend) -> Self {
        Self::begin(backend, json!([0]))
    }

    /// A session whose host offered no plugin functions.
    fn without_functions(backend: Backend) -> Self {
        Self::begin(backend, Value::Null)
    }

    fn begin(backend: Backend, offer: Value) -> Self {
        let mut host = Host::start(backend);
        host.initialize(offer);
        Self {
            host,
            log: Vec::new(),
            unread: VecDeque::new(),
        }
    }

    fn pull(&mut self, timeout: Duration) -> Option<Value> {
        let frame = self.host.next_within(timeout)?;
        self.log.push(frame.clone());
        Some(frame)
    }

    /// The next frame the test has not taken that `matches`.
    fn take_where(&mut self, matches: impl Fn(&Value) -> bool) -> Value {
        if let Some(index) = self.unread.iter().position(&matches) {
            return self.unread.remove(index).unwrap();
        }
        loop {
            let frame = self
                .pull(WAIT)
                .unwrap_or_else(|| panic!("no matching frame; unread: {:?}", self.unread));
            if matches(&frame) {
                return frame;
            }
            self.unread.push_back(frame);
        }
    }

    /// The next host request with `method`.
    fn take(&mut self, method: &str) -> Value {
        self.take_where(|frame| frame["method"] == method && frame.get("id").is_some())
    }

    /// The backend's answer to request `id`.
    fn response(&mut self, id: impl Into<Value>) -> Value {
        let id = id.into();
        self.take_where(|frame| frame["id"] == id && frame.get("method").is_none())
    }

    /// Every frame with `method` the backend sent, once it went quiet.
    fn sent(&mut self, method: &str) -> Vec<Value> {
        while let Some(frame) = self.pull(QUIET) {
            self.unread.push_back(frame);
        }
        self.log
            .iter()
            .filter(|frame| frame["method"] == method)
            .cloned()
            .collect()
    }

    fn reply(&mut self, request: &Value, result: Value) {
        self.host
            .send(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }));
    }

    fn refuse(&mut self, request: &Value, error: Value) {
        self.host
            .send(json!({ "jsonrpc": "2.0", "id": request["id"], "error": error }));
    }

    fn close(self) -> i32 {
        self.host.close()
    }
}

#[test]
fn the_sdk_answers_plugin_functions_only_when_the_host_offers_version_zero() {
    for (offered, negotiated) in [
        (json!([0]), true),
        (json!([0, 99]), true),
        (json!([1]), false),
        (json!([99]), false),
        (json!([]), false),
    ] {
        let mut backend = Backend::new("test-backend");
        backend
            .function("query.run", |_, _| Ok(Value::Null))
            .unwrap();
        let handle = backend.handle();
        let mut host = Host::start(backend);
        let result = host.initialize(offered.clone());
        let answer = &result["capabilities"]["experimental"]["litheFunctions"];
        if negotiated {
            assert_eq!(
                answer,
                &json!({ "version": 0, "functions": [{ "id": "query.run" }] })
            );
            assert_eq!(handle.functions_version(), Some(0));
        } else {
            assert_eq!(answer, &Value::Null, "{offered}");
            assert_eq!(handle.functions_version(), None, "{offered}");
        }
        assert_eq!(handle.host().negotiated(), negotiated, "{offered}");
        host.close();
    }
}

#[test]
fn credentials_round_trip_through_the_host_with_the_contract_shapes() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);

    let credentials = host.clone();
    let reading = background(move || credentials.credentials().get("connection.prod"));
    let get = session.take("lithe/host/credentials/get");
    assert_eq!(get["params"], json!({ "key": "connection.prod" }));
    session.reply(&get, json!({ "secret": "s3cret" }));
    assert_eq!(done(&reading).unwrap(), Some("s3cret".to_string()));

    let credentials = host.clone();
    let missing = background(move || credentials.credentials().get("connection.prod"));
    let get = session.take("lithe/host/credentials/get");
    session.reply(&get, Value::Null);
    assert_eq!(done(&missing).unwrap(), None);

    let credentials = host.clone();
    let malformed = background(move || credentials.credentials().get("connection.prod"));
    let get = session.take("lithe/host/credentials/get");
    session.reply(&get, json!({}));
    assert_eq!(code(done(&malformed)), "sdk.host.invalidResult");

    let credentials = host.clone();
    let writing = background(move || {
        credentials
            .credentials()
            .set("connection.prod:password", "s3cret")
    });
    let set = session.take("lithe/host/credentials/set");
    assert_eq!(
        set["params"],
        json!({ "key": "connection.prod:password", "secret": "s3cret" })
    );
    session.reply(&set, Value::Null);
    done(&writing).unwrap();

    let credentials = host.clone();
    let deleting = background(move || credentials.credentials().delete("connection.prod"));
    let delete = session.take("lithe/host/credentials/delete");
    assert_eq!(delete["params"], json!({ "key": "connection.prod" }));
    session.reply(&delete, Value::Null);
    done(&deleting).unwrap();

    // Malformed arguments fail locally and never reach the host.
    let credentials = host.credentials();
    for key in ["", "has space", &"k".repeat(129)] {
        assert_eq!(
            code(credentials.get(key)),
            "sdk.credentials.invalidKey",
            "{key:?}"
        );
    }
    let secret = "x".repeat(16 * 1024 + 1);
    assert_eq!(
        code(credentials.set("key", &secret)),
        "sdk.credentials.invalidSecret"
    );
    session.host.assert_quiet();
    session.close();
}

#[test]
fn local_key_and_context_checks_agree_with_the_fixture_cases_core_refuses_or_forwards() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let (mut keys, mut contexts) = (0, 0);
    for case in cases(&fixture(), "hostRequests") {
        let name = case["name"].as_str().unwrap();
        let method = case["method"].as_str().unwrap();
        if method.starts_with("lithe/host/credentials/") {
            let key = case["params"]["key"].as_str().unwrap();
            if case["expected"].get("forward").is_some() {
                assert!(is_credential_key(key), "{name}");
            } else if name.contains("key") {
                assert_eq!(
                    code(host.credentials().get(key)),
                    "sdk.credentials.invalidKey",
                    "{name}"
                );
                keys += 1;
            }
        }
        if [
            "context without",
            "context ID outside",
            "generation is positive",
        ]
        .iter()
        .any(|pattern| name.contains(pattern))
        {
            let error = WorkspaceContext::from_value(&case["params"]["context"]).unwrap_err();
            assert_eq!(error.code(), "sdk.host.invalidContext", "{name}");
            contexts += 1;
        }
    }
    assert_eq!((keys, contexts), (2, 3));
    session.host.assert_quiet();

    // A full context from listContexts is passed on as its reference.
    let full = json!({ "contextID": "w1", "generation": 2, "name": "orders", "folders": [] });
    let workspace = WorkspaceContext::from_value(&full).unwrap();
    let asking = {
        let host = host.clone();
        background(move || host.workspace().get_folders(&workspace))
    };
    let request = session.take("lithe/host/workspace/getFolders");
    assert_eq!(
        request["params"],
        json!({ "context": { "contextID": "w1", "generation": 2 } })
    );
    session.reply(&request, json!({ "folders": [] }));
    assert_eq!(done(&asking).unwrap(), json!({ "folders": [] }));
    session.close();
}

#[test]
fn host_refusals_keep_the_code_number_and_details_core_sent() {
    let fixture = fixture();
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let mut answer = |wire: Value| -> SdkError {
        let pending = {
            let host = host.clone();
            background(move || host.request("lithe/host/workspace/listContexts", Value::Null))
        };
        let request = session.take("lithe/host/workspace/listContexts");
        session.refuse(&request, wire);
        done(&pending).expect_err("a refusal")
    };
    let mut refusals = 0;
    for case in cases(&fixture, "hostRequests") {
        let expected = &case["expected"];
        let Some(expected_code) = expected["code"].as_str() else {
            continue;
        };
        let mut data = json!({ "code": expected_code });
        if !expected["details"].is_null() {
            data["details"] = expected["details"].clone();
        }
        let error =
            answer(json!({ "code": expected["rpcCode"], "message": "Refused.", "data": data }));
        assert_eq!(error.code(), expected_code, "{}", case["name"]);
        assert_eq!(
            error.rpc_code(),
            expected["rpcCode"].as_i64(),
            "{}",
            case["name"]
        );
        assert_eq!(
            error.details(),
            expected["details"].as_object(),
            "{}",
            case["name"]
        );
        assert_eq!(error.message(), "Refused.");
        refusals += 1;
    }
    assert!(refusals > 0);
    let failures = cases(&fixture, "hostFailures");
    assert!(!failures.is_empty());
    for case in failures {
        let expected = &case["expected"];
        let number = expected["rpcCode"].as_i64().unwrap();
        let known = HOST_ERROR_CODES
            .iter()
            .find(|(code, _)| expected["code"] == *code)
            .map(|(_, number)| *number);
        assert_eq!(known, Some(number), "{}", case["name"]);
        // The number alone names the code.
        let error = answer(json!({ "code": number, "message": "Failed." }));
        assert_eq!(error.code(), expected["code"], "{}", case["name"]);
    }
    let later = answer(json!({
        "code": -32050, "message": "Later code.", "data": { "details": ["not", "an", "object"] }
    }));
    assert_eq!(later.code(), "plugin.host.failed");
    assert_eq!(later.details(), None);
    session.close();
}

#[test]
fn without_plugin_functions_the_host_offers_no_service_and_host_requests_stay_within_lithe_host() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let session = Session::without_functions(backend);
    let unavailable = host.credentials().get("connection.prod").unwrap_err();
    assert_eq!(unavailable.code(), "plugin.host.unavailable");
    assert_eq!(unavailable.rpc_code(), Some(-32601));
    assert_eq!(code(host.capabilities()), "plugin.host.unavailable");
    assert!(!host.supports("lithe/host/credentials/get").unwrap());
    // The relay is a host service too, and so is the generic request.
    let call = json!({
        "pluginID": "dev.lithe.fixture.go", "functionID": "languageImport.settings"
    });
    let functions = host.functions();
    let providers = functions.providers("languageImport.settings");
    let invoked = functions.invoke(&context(), call);
    let generic = host.request("lithe/host/functions/invoke", json!({}));
    for result in [providers, invoked, generic] {
        let error = result.unwrap_err();
        assert_eq!(error.code(), "plugin.host.unavailable");
        assert_eq!(error.rpc_code(), Some(-32601));
    }
    assert_eq!(
        code(host.request("lithe/function/invoke", json!({}))),
        "sdk.host.method"
    );
    session.host.assert_quiet();
    session.close();

    let idle = Backend::new("idle").handle().host();
    assert_eq!(code(idle.credentials().get("key")), "sdk.session.notReady");
}

#[test]
fn capabilities_are_asked_for_once_and_supports_reads_them() {
    let answer = cases(&fixture(), "hostRequests")
        .into_iter()
        .find_map(|case| case["expected"].get("answer").cloned())
        .expect("a capabilities answer");
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let first = {
        let host = host.clone();
        background(move || host.supports("lithe/host/workspace/getFolders"))
    };
    let second = {
        let host = host.clone();
        background(move || host.supports("lithe/host/workspace/readFile"))
    };
    let request = session.take("lithe/host/getCapabilities");
    assert!(request.get("params").is_none(), "{request}");
    session.reply(&request, answer);
    assert!(done(&first).unwrap());
    assert!(!done(&second).unwrap());
    assert_eq!(
        host.capabilities().unwrap()["limits"]["pendingHostRequests"],
        16
    );
    assert_eq!(session.sent("lithe/host/getCapabilities").len(), 1);
    session.close();
}

#[test]
fn a_call_carries_its_workspace_context_to_the_handler() {
    let mut checked = 0;
    for case in cases(&fixture(), "invocationContexts") {
        let params = &case["expected"]["params"];
        if params.is_null() {
            continue;
        }
        let (sender, seen) = mpsc::channel();
        let mut backend = Backend::new("test-backend");
        backend
            .function(params["functionID"].as_str().unwrap(), move |_, context| {
                let context = context.workspace_context().map(WorkspaceContext::to_value);
                sender.send(context.unwrap_or(Value::Null)).unwrap();
                Ok(Value::Null)
            })
            .unwrap();
        let mut session = Session::start(backend);
        session
            .host
            .request(9, "lithe/function/invoke", params.clone());
        let response = session.response(9);
        assert!(
            response.get("error").is_none(),
            "{}: {response}",
            case["name"]
        );
        assert_eq!(
            seen.recv_timeout(WAIT).unwrap(),
            params["context"],
            "{}",
            case["name"]
        );
        session.close();
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn cancelling_a_call_cancels_its_host_requests_at_core() {
    let (sender, outcome) = mpsc::channel();
    let mut backend = Backend::new("test-backend");
    backend
        .function("secret.read", move |_, context| {
            let read = context.host().credentials().get("connection.prod");
            let failure = read.as_ref().err().map(|error| error.code().to_string());
            sender.send(failure).unwrap();
            Ok(json!(read?))
        })
        .unwrap();
    let mut session = Session::start(backend);
    session.host.request(
        41,
        "lithe/function/invoke",
        json!({ "functionID": "secret.read", "operationID": "c" }),
    );
    let request = session.take("lithe/host/credentials/get");
    session.host.notify("$/cancelRequest", json!({ "id": 41 }));
    assert_eq!(session.response(41)["error"]["code"], -32800);
    // The host request fails with the call's cancellation.
    assert_eq!(
        outcome.recv_timeout(WAIT).unwrap().as_deref(),
        Some("sdk.call.cancelled")
    );
    let cancels: Vec<_> = session
        .sent("$/cancelRequest")
        .into_iter()
        .map(|frame| frame["params"].clone())
        .collect();
    assert_eq!(cancels, [json!({ "id": request["id"] })]);
    // Core's late answer is dropped; the session continues.
    session.refuse(
        &request,
        json!({ "code": -32800, "message": "Cancelled.", "data": { "code": "plugin.host.cancelled" } }),
    );
    assert_eq!(session.close(), 1);
}

#[test]
fn a_cancelled_token_ends_its_request_which_is_never_sent_again() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let stop = Cancellation::new();
    let cancellable = host.with_cancellation(&stop);
    let edit = json!({ "documentID": "d1", "expectedVersion": 4, "edits": [] });
    let pending = {
        let (cancellable, edit) = (cancellable.clone(), edit.clone());
        background(move || cancellable.editor().apply_edits(&context(), edit))
    };
    let request = session.take("lithe/host/editor/applyEdits");
    let mut with_context = edit;
    with_context["context"] = context().to_value();
    assert_eq!(request["params"], with_context);
    stop.cancel();
    assert_eq!(code(done(&pending)), "sdk.call.cancelled");
    let cancel = session.take_where(|frame| frame["method"] == "$/cancelRequest");
    assert_eq!(cancel["params"], json!({ "id": request["id"] }));
    session.reply(
        &request,
        json!({ "documentID": "d1", "version": 5, "applied": true }),
    );
    assert_eq!(
        code(cancellable.request("lithe/host/editor/applyEdits", json!({}))),
        "sdk.call.cancelled"
    );
    assert_eq!(session.sent("lithe/host/editor/applyEdits").len(), 1);
    session.close();
}

#[test]
fn at_most_sixteen_host_requests_are_unanswered_later_ones_wait_for_a_free_slot() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let calls: Vec<_> = (0..18)
        .map(|_| {
            let host = host.clone();
            background(move || host.workspace().list_contexts())
        })
        .collect();
    let first = session.sent("lithe/host/workspace/listContexts");
    assert_eq!(first.len(), 16);
    let answered = &first[0];
    session.reply(answered, json!({ "revision": 1, "contexts": [] }));
    assert_eq!(session.sent("lithe/host/workspace/listContexts").len(), 17);
    // Ending the session fails the queued request too.
    session.close();
    let mut outcomes: Vec<_> = calls
        .iter()
        .map(|call| match done(call) {
            Ok(result) => result.to_string(),
            Err(error) => error.code().to_string(),
        })
        .collect();
    outcomes.sort();
    let mut expected = vec!["sdk.session.closed".to_string(); 17];
    expected.push(json!({ "revision": 1, "contexts": [] }).to_string());
    expected.sort();
    assert_eq!(outcomes, expected);
}

#[test]
fn watching_a_document_delivers_its_changes() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let watching = {
        let host = host.clone();
        background(move || {
            host.documents()
                .watch(&context(), json!({ "documentID": "d1" }))
        })
    };
    let request = session.take("lithe/host/documents/watch");
    assert_eq!(
        request["params"],
        json!({ "documentID": "d1", "context": context().to_value() })
    );
    session.reply(&request, json!({ "subscriptionID": "s1" }));
    let subscription = done(&watching).unwrap();
    let change = json!({ "document": { "documentID": "d1", "version": 4, "isDirty": true } });
    session.host.notify(
        "lithe/host/subscriptions/notify",
        json!({ "subscriptionID": "s1", "sequence": 1, "event": change }),
    );
    let event = subscription.recv_timeout(WAIT).expect("an event");
    assert_eq!(event.event(), &change);
}

#[test]
fn a_download_reports_its_file() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let starting = background(move || {
        host.network().download(
            &context(),
            json!({ "url": "https://example.test/a.zip", "path": "downloads/a.zip" }),
        )
    });
    let request = session.take("lithe/host/network/download");
    assert_eq!(
        request["params"],
        json!({
            "url": "https://example.test/a.zip", "path": "downloads/a.zip",
            "context": context().to_value(),
        })
    );
    session.reply(&request, json!({ "subscriptionID": "s1" }));
    let subscription = done(&starting).unwrap();
    let finished = json!({ "state": "finished", "path": "/state/downloads/a.zip", "bytes": 3 });
    session.host.notify(
        "lithe/host/subscriptions/notify",
        json!({ "subscriptionID": "s1", "sequence": 1, "event": finished }),
    );
    let event = subscription.recv_timeout(WAIT).expect("an event");
    assert_eq!(event.event(), &finished);
}

#[test]
fn themes_are_registered_for_a_context() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let registering = background(move || {
        host.themes()
            .register(&context(), &[Theme::new("dusk", "Dusk", Appearance::Dark)])
    });
    let request = session.take("lithe/host/themes/register");
    assert_eq!(
        request["params"],
        json!({
            "themes": [{ "version": 1, "id": "dusk", "name": "Dusk", "type": "dark" }],
            "context": context().to_value(),
        })
    );
    session.reply(&request, json!({ "subscriptionID": "s1" }));
    done(&registering).unwrap();
}

#[test]
fn editor_providers_are_registered_for_a_context() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let params = json!({
        "id": "coverage", "selector": { "languages": ["sample"] },
        "providers": { "hover": { "function": "sample.hover" } },
    });
    let registering = {
        let params = params.clone();
        background(move || host.editor().register_providers(&context(), params))
    };
    let request = session.take("lithe/host/editor/registerProviders");
    let mut expected = params;
    expected["context"] = context().to_value();
    assert_eq!(request["params"], expected);
    session.reply(&request, json!({ "subscriptionID": "s1" }));
    assert_eq!(done(&registering).unwrap().id(), "s1");
}

#[test]
fn run_ensure_configuration_sends_scoped_request_and_returns_result() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let calling = {
        let host = host.clone();
        background(move || {
            host.run().ensure_configuration(
                &context(),
                json!({
                    "type": "script",
                    "name": "sample",
                    "values": { "entry": "pkg/sample.py" },
                    "matchFields": ["entry"],
                    "select": true,
                    "start": "run"
                }),
            )
        })
    };
    let request = session.take("lithe/host/run/ensureConfiguration");
    assert_eq!(
        request["params"],
        json!({
            "context": context().to_value(),
            "type": "script",
            "name": "sample",
            "values": { "entry": "pkg/sample.py" },
            "matchFields": ["entry"],
            "select": true,
            "start": "run"
        })
    );
    session.reply(
        &request,
        json!({ "configurationID": "user:sample", "created": true }),
    );
    assert_eq!(
        done(&calling).unwrap(),
        json!({ "configurationID": "user:sample", "created": true })
    );
}

#[test]
fn subscription_events_arrive_in_order_also_when_sent_before_the_answer() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let watched = json!({ "resource": { "rootID": "r1", "path": "" }, "recursive": true });
    let watching = {
        let (host, watched) = (host.clone(), watched.clone());
        background(move || host.workspace().watch(&context(), watched))
    };
    let request = session.take("lithe/host/workspace/watch");
    let mut with_context = watched;
    with_context["context"] = context().to_value();
    assert_eq!(request["params"], with_context);
    let notify = |session: &mut Session, sequence: u64| {
        session.host.notify(
            "lithe/host/subscriptions/notify",
            json!({
                "subscriptionID": "s1", "sequence": sequence,
                "event": { "rootID": "r1", "changedPaths": [format!("f{sequence}")], "requiresRescan": false }
            }),
        );
    };
    notify(&mut session, 1);
    session.reply(&request, json!({ "subscriptionID": "s1" }));
    let subscription = Arc::new(done(&watching).unwrap());
    notify(&mut session, 2);
    notify(&mut session, 4);
    let seen: Vec<_> = (0..3)
        .map(|_| {
            let event = subscription.recv_timeout(WAIT).expect("an event");
            json!([
                event.subscription_id(),
                event.sequence(),
                event.gap(),
                event.event()["changedPaths"]
            ])
        })
        .collect();
    assert_eq!(
        seen,
        [
            json!(["s1", 1, false, ["f1"]]),
            json!(["s1", 2, false, ["f2"]]),
            json!(["s1", 4, true, ["f4"]]),
        ]
    );
    assert_eq!(subscription.id(), "s1");
    assert!(!subscription.is_disposed());

    let disposing = {
        let subscription = Arc::clone(&subscription);
        background(move || subscription.dispose())
    };
    let dispose = session.take("lithe/host/subscriptions/dispose");
    assert!(subscription.is_disposed());
    assert_eq!(dispose["params"], json!({ "subscriptionID": "s1" }));
    notify(&mut session, 5);
    session.reply(&dispose, Value::Null);
    done(&disposing).unwrap();
    // Event 5 came after the disposal; it was dropped.
    assert_eq!(
        subscription.recv_timeout(QUIET),
        Err(RecvTimeoutError::Disconnected)
    );
    assert_eq!(subscription.recv(), None);
    session.close();
}

#[test]
fn commands_context_changes_and_later_host_notifications_reach_their_handlers() {
    let delivered: Vec<_> = cases(&fixture(), "hostNotifications")
        .into_iter()
        .filter(|case| {
            case["expected"]["delivered"] == true
                && case["method"] != "lithe/host/subscriptions/notify"
        })
        .collect();
    let mut expected: BTreeSet<String> = delivered
        .iter()
        .map(|case| {
            let params = &case["params"];
            let entry = match case["method"].as_str().unwrap() {
                "lithe/host/commands/didRun" => {
                    json!(["command", params["commandID"], params["context"]])
                }
                "lithe/host/workspace/didChangeContexts" => json!(["contexts", params]),
                method => json!(["notification", method, params]),
            };
            entry.to_string()
        })
        .collect();
    expected.insert(json!(["later", { "value": 1 }]).to_string());
    // Every delivered case is told apart by its method and params.
    assert_eq!(expected.len(), delivered.len() + 1);

    let (sender, seen) = mpsc::channel::<Value>();
    let mut backend = Backend::new("test-backend");
    let (commands, contexts, later) = (sender.clone(), sender.clone(), sender.clone());
    backend
        .on_command("db.refresh", move |command_id, context| {
            let context = context.map_or(Value::Null, |context| context.to_value());
            commands
                .send(json!(["command", command_id, context]))
                .unwrap();
            Ok(())
        })
        .unwrap()
        .on_contexts_changed(move |params| {
            contexts.send(json!(["contexts", params])).unwrap();
            Ok(())
        })
        .on_host_notification("lithe/host/later/didSomething", move |params| {
            later.send(json!(["later", params])).unwrap();
            Ok(())
        })
        .unwrap();
    // The other delivered methods (run exits, language server changes and
    // forwarded notifications) use the generic registration, once each.
    let settings = sender.clone();
    backend
        .on_settings_changed(move |params| {
            settings
                .send(json!([
                    "notification",
                    "lithe/host/settings/didChange",
                    params
                ]))
                .unwrap();
            Ok(())
        })
        .unwrap();
    let routed = [
        "lithe/host/settings/didChange",
        "lithe/host/commands/didRun",
        "lithe/host/workspace/didChangeContexts",
    ];
    let generic: BTreeSet<&str> = delivered
        .iter()
        .filter_map(|case| case["method"].as_str())
        .filter(|method| !routed.contains(method))
        .collect();
    assert_eq!(generic.len(), 3);
    for method in generic {
        let sender = sender.clone();
        let method_name = method.to_string();
        backend
            .on_host_notification(method, move |params| {
                sender
                    .send(json!(["notification", method_name, params]))
                    .unwrap();
                Ok(())
            })
            .unwrap();
    }
    let refused = |result: Result<&mut Backend, SdkError>| {
        result.err().expect("a refusal").code().to_string()
    };
    let reserved = backend.on_host_notification("lithe/host/commands/didRun", |_| Ok(()));
    assert_eq!(refused(reserved), "sdk.method.reserved");
    let invalid = backend.on_host_notification("workspace/didChange", |_| Ok(()));
    assert_eq!(refused(invalid), "sdk.method.invalid");
    let command = backend.on_command("DB_Refresh", |_, _| Err(FunctionError::Cancelled));
    assert_eq!(refused(command), "sdk.command.invalidID");

    let mut session = Session::start(backend);
    for case in &delivered {
        session
            .host
            .notify(case["method"].as_str().unwrap(), case["params"].clone());
    }
    // A notification this SDK does not know is ignored, as the contract asks.
    session
        .host
        .notify("lithe/host/unknown/ignored", json!({ "anything": true }));
    session
        .host
        .notify("lithe/host/later/didSomething", json!({ "value": 1 }));
    // Handlers run on their own threads, so only the set is fixed.
    let received: BTreeSet<String> = (0..expected.len())
        .map(|_| seen.recv_timeout(WAIT).expect("a notification").to_string())
        .collect();
    assert_eq!(received, expected);
    assert!(seen.recv_timeout(QUIET).is_err());
    session.host.assert_quiet();
    session.close();
}

#[test]
fn native_terminal_methods_keep_context_and_literal_arguments() {
    let backend = Backend::new("terminal-test");
    let handle = backend.handle();
    let mut session = Session::start(backend);
    let host = handle.host();
    let creating = background(move || {
        host.terminal().create(
            &context(),
            json!({
                "executable": "example-client", "arguments": ["literal;$(value)", "space value"]
            }),
        )
    });
    let create = session.take("lithe/host/terminal/create");
    assert_eq!(create["params"]["context"], context().to_value());
    assert_eq!(
        create["params"]["arguments"],
        json!(["literal;$(value)", "space value"])
    );
    session.reply(&create, json!({ "terminalID": "owned" }));
    assert_eq!(done(&creating).unwrap()["terminalID"], "owned");
    for method in ["show", "close", "reopen", "dispose"] {
        let host = handle.host();
        let operation = background(move || match method {
            "show" => host.terminal().show(&context(), "owned"),
            "close" => host.terminal().close(&context(), "owned", Some(4096)),
            "reopen" => host.terminal().reopen(&context(), "owned"),
            _ => host.terminal().dispose(&context(), "owned"),
        });
        let request = session.take(&format!("lithe/host/terminal/{method}"));
        assert_eq!(request["params"]["terminalID"], "owned");
        session.reply(&request, Value::Null);
        assert_eq!(done(&operation).unwrap(), Value::Null);
    }
    session.close();
}

#[test]
fn save_and_file_change_methods_carry_their_params_with_the_context() {
    let backend = Backend::new("file-changes-test");
    let handle = backend.handle();
    let mut session = Session::start(backend);
    let resource = json!({ "rootID": "r1", "path": "src/a.txt" });
    let target = json!({ "rootID": "r1", "path": "src/b.txt" });
    let calls = [
        (
            "documents/save",
            json!({ "documentID": "d1", "expectedVersion": 3 }),
        ),
        (
            "documents/saveAs",
            json!({ "documentID": "d1", "target": target }),
        ),
        ("documents/close", json!({ "documentID": "d1" })),
        (
            "workspace/create",
            json!({ "resource": resource, "kind": "file", "text": "x" }),
        ),
        (
            "workspace/rename",
            json!({ "resource": resource, "target": target }),
        ),
        (
            "workspace/copy",
            json!({ "resource": resource, "target": target }),
        ),
        ("workspace/trash", json!({ "resource": resource })),
    ];
    for (method, params) in calls {
        let host = handle.host();
        let sent = params.clone();
        let operation = background(move || match method {
            "documents/save" => host.documents().save(&context(), sent),
            "documents/saveAs" => host.documents().save_as(&context(), sent),
            "documents/close" => host.documents().close(&context(), sent),
            "workspace/create" => host.workspace().create(&context(), sent),
            "workspace/rename" => host.workspace().rename(&context(), sent),
            "workspace/copy" => host.workspace().copy(&context(), sent),
            _ => host.workspace().trash(&context(), sent),
        });
        let request = session.take(&format!("lithe/host/{method}"));
        assert_eq!(request["params"]["context"], context().to_value());
        for (key, value) in params.as_object().unwrap() {
            assert_eq!(&request["params"][key], value, "{method} {key}");
        }
        session.reply(&request, Value::Null);
        assert_eq!(done(&operation).unwrap(), Value::Null);
    }
    session.close();
}

#[test]
fn workspace_actions_preserve_context_and_cancellation() {
    let backend = Backend::new("test-backend");
    let handle = backend.handle();
    let mut session = Session::start(backend);
    for (method, params, answer) in [
        (
            "workspace/requestTrust",
            json!({}),
            json!({"trusted":false}),
        ),
        (
            "workspace/openFolder",
            json!({"path":"/projects/notes"}),
            json!({"opened":false}),
        ),
        (
            "window/openSettings",
            json!({"target":"plugin","pluginID":"dev.lithe.test.notes"}),
            json!({"opened":true}),
        ),
        (
            "editor/showWorkspaceChanges",
            json!({}),
            json!({"opened":true}),
        ),
        (
            "window/setViewBadge",
            json!({"target":"editorTab","viewID":"notes","key":"one","visible":false}),
            Value::Null,
        ),
        (
            "settings/watch",
            json!({}),
            json!({"revision":1,"values":{}}),
        ),
    ] {
        let host = handle.host();
        let sent = params.clone();
        let pending = background(move || match method {
            "workspace/requestTrust" => host.workspace().request_trust(&context()),
            "workspace/openFolder" => host.workspace().open_folder(&context(), sent),
            "window/openSettings" => host.window().open_settings(&context(), sent),
            "editor/showWorkspaceChanges" => host.editor().show_workspace_changes(&context()),
            "window/setViewBadge" => host.window().set_view_badge(&context(), sent),
            "settings/watch" => host.workspace().watch_settings(&context()),
            _ => unreachable!(),
        });
        let request = session.take(&format!("lithe/host/{method}"));
        let mut expected = params;
        expected["context"] = context().to_value();
        assert_eq!(request["params"], expected);
        session.reply(&request, answer.clone());
        assert_eq!(done(&pending).unwrap(), answer);
    }
    session.close();
}

#[test]
fn open_view_and_ai_generate_carry_their_params_with_the_context() {
    let backend = Backend::new("editor-view-ai-test");
    let handle = backend.handle();
    let mut session = Session::start(backend);
    for (method, params, answer) in [
        (
            "editor/openView",
            json!({ "viewID": "dev.example.notes.panel", "title": "Notes", "key": "today" }),
            json!({ "opened": true }),
        ),
        (
            "ai/generate",
            json!({ "prompt": "Summarize the selection.", "system": "Be brief." }),
            json!({ "text": "The selection sorts the list." }),
        ),
    ] {
        let host = handle.host();
        let sent = params.clone();
        let operation = background(move || match method {
            "editor/openView" => host.editor().open_view(&context(), sent),
            _ => host.ai().generate(&context(), sent),
        });
        let request = session.take(&format!("lithe/host/{method}"));
        assert_eq!(request["params"]["context"], context().to_value());
        for (key, value) in params.as_object().unwrap() {
            assert_eq!(&request["params"][key], value, "{method} {key}");
        }
        session.reply(&request, answer.clone());
        assert_eq!(done(&operation).unwrap(), answer, "{method}");
    }
    session.close();
}

#[test]
fn host_path_root_ids_core_refuses_fail_locally_and_the_answer_holds_host_paths() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let mut checked = 0;
    for case in cases(&fixture(), "hostRequests") {
        let params = &case["params"];
        if case["method"] != "lithe/host/workspace/getHostPaths"
            || params["context"].is_null()
            || !params["path"].is_null()
        {
            continue;
        }
        let name = case["name"].as_str().unwrap().to_string();
        let workspace = WorkspaceContext::from_value(&params["context"]).unwrap();
        let root_ids: Option<Vec<String>> = params["rootIDs"].as_array().map(|ids| {
            ids.iter()
                .map(|id| id.as_str().unwrap().to_string())
                .collect()
        });
        let expected = &case["expected"];
        if expected.get("forward").is_some() {
            let asking = {
                let (host, workspace, root_ids) =
                    (host.clone(), workspace.clone(), root_ids.clone());
                background(move || {
                    let ids: Option<Vec<&str>> = root_ids
                        .as_ref()
                        .map(|ids| ids.iter().map(String::as_str).collect());
                    host.workspace().get_host_paths(&workspace, ids.as_deref())
                })
            };
            let request = session.take("lithe/host/workspace/getHostPaths");
            assert_eq!(&request["params"], params, "{name}");
            let roots = root_ids.unwrap_or_else(|| vec!["r0c1d2e3f4a5b6c7d".to_string()]);
            let folders: Vec<Value> = roots
                .iter()
                .enumerate()
                .map(|(index, id)| json!({ "rootID": id, "hostPath": format!("/srv/root{index}") }))
                .collect();
            session.reply(&request, json!({ "folders": folders }));
            let answer = done(&asking).unwrap();
            assert_eq!(answer.len(), roots.len(), "{name}");
            assert_eq!(answer[0].root_id(), roots[0], "{name}");
            assert_eq!(answer[0].host_path().as_str(), "/srv/root0", "{name}");
            checked += 1;
        } else if expected["code"] == "plugin.host.invalidParams" {
            let ids: Vec<&str> = root_ids
                .as_ref()
                .expect("an invalid case names root IDs")
                .iter()
                .map(String::as_str)
                .collect();
            assert_eq!(
                code(host.workspace().get_host_paths(&workspace, Some(&ids))),
                "sdk.host.invalidParams",
                "{name}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 5);
    let too_many: Vec<String> = (0..257).map(|index| format!("r{index}")).collect();
    let too_many: Vec<&str> = too_many.iter().map(String::as_str).collect();
    assert_eq!(
        code(host.workspace().get_host_paths(&context(), Some(&too_many))),
        "sdk.host.invalidParams"
    );
    session.host.assert_quiet();

    // An answer that is not root IDs with absolute paths is refused.
    for answer in [
        json!({}),
        json!({ "folders": [{ "rootID": "r0", "hostPath": "srv/root0" }] }),
        json!({ "folders": [{ "hostPath": "/srv/root0" }] }),
    ] {
        let asking = {
            let host = host.clone();
            background(move || host.workspace().get_host_paths(&context(), None))
        };
        let request = session.take("lithe/host/workspace/getHostPaths");
        session.reply(&request, answer.clone());
        assert_eq!(code(done(&asking)), "sdk.host.invalidResult", "{answer}");
    }
    session.close();
}

#[test]
fn recent_projects_methods_round_trip_and_keep_their_bounds() {
    use lithe_plugin_sdk::{RecentProjectEntry, RecentProjectsOperation};
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);

    // list: a remote entry carries only its display name.
    let asking = {
        let host = host.clone();
        background(move || host.workspace().recent_projects_list())
    };
    let request = session.take("lithe/host/workspace/recentProjects.list");
    assert_eq!(&request["params"], &json!({}));
    session.reply(
        &request,
        json!({ "capacity": 20, "defaultCapacity": 20, "entries": [
            { "path": "/projects/atlas", "lastOpenedAt": 3, "pinned": true, "tags": ["work"] },
            { "path": "remote:ssh:1:abc", "lastOpenedAt": 2, "pinned": false, "tags": [],
              "remote": { "name": "dev-box" } }
        ]}),
    );
    let list = done(&asking).unwrap();
    assert_eq!(list.capacity(), 20);
    assert_eq!(list.default_capacity(), 20);
    assert_eq!(list.entries().len(), 2);
    assert_eq!(list.entries()[0].tags(), ["work"]);
    assert_eq!(list.entries()[1].remote_name(), Some("dev-box"));

    // edit: the operations and dryRun reach the host; the answer is added/removed.
    let operations = vec![RecentProjectsOperation::Upsert(vec![
        RecentProjectEntry::new("/projects/atlas", 3).unwrap(),
    ])];
    let asking = {
        let (host, operations) = (host.clone(), operations.clone());
        background(move || host.workspace().recent_projects_edit(&operations, true))
    };
    let request = session.take("lithe/host/workspace/recentProjects.edit");
    assert_eq!(
        &request["params"],
        &json!({
            "operations": [{"op": "upsert", "entries": [{"path": "/projects/atlas", "lastOpenedAt": 3}]}],
            "dryRun": true
        })
    );
    session.reply(
        &request,
        json!({ "added": ["/projects/atlas"], "removed": [] }),
    );
    let change = done(&asking).unwrap();
    assert_eq!(change.added(), ["/projects/atlas"]);

    // An empty batch and an out-of-range capacity fail locally.
    assert_eq!(
        code(host.workspace().recent_projects_edit(&[], false)),
        "sdk.host.invalidParams"
    );
    assert_eq!(
        code(host.workspace().recent_projects_set_capacity(0, false)),
        "sdk.host.invalidParams"
    );
    assert_eq!(
        code(host.workspace().recent_projects_set_capacity(201, false)),
        "sdk.host.invalidParams"
    );
    session.host.assert_quiet();

    // setCapacity: capacity and removed round-trip.
    let asking = {
        let host = host.clone();
        background(move || host.workspace().recent_projects_set_capacity(5, true))
    };
    let request = session.take("lithe/host/workspace/recentProjects.setCapacity");
    assert_eq!(
        &request["params"],
        &json!({ "capacity": 5, "dryRun": true })
    );
    session.reply(
        &request,
        json!({ "capacity": 5, "removed": ["/projects/gone"] }),
    );
    let capacity = done(&asking).unwrap();
    assert_eq!(capacity.capacity(), 5);
    assert_eq!(capacity.removed(), ["/projects/gone"]);

    // A malformed answer is refused.
    let asking = {
        let host = host.clone();
        background(move || host.workspace().recent_projects_list())
    };
    let request = session.take("lithe/host/workspace/recentProjects.list");
    session.reply(&request, json!({}));
    assert_eq!(code(done(&asking)), "sdk.host.invalidResult");
    session.close();
}

#[test]
fn process_roots_reads_a_local_context_and_asks_the_host_only_for_a_remote_one() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let local = host
        .workspace()
        .process_roots(&json!({
            "contextID": "w1", "generation": 2, "name": "orders", "authority": { "kind": "local" },
            "folders": [{ "rootID": "r0", "name": "orders", "path": "/Users/me/orders" }]
        }))
        .unwrap();
    assert_eq!(
        local,
        [ProcessRoot::Local {
            root_id: "r0".into(),
            path: PathBuf::from("/Users/me/orders")
        }]
    );
    session.host.assert_quiet();

    let asking = {
        let host = host.clone();
        background(move || {
            host.workspace().process_roots(&json!({
                "contextID": "w1", "generation": 2, "name": "orders",
                "authority": { "kind": "remote", "id": "c-7d41", "platform": { "os": "linux", "arch": "x86_64" } },
                "folders": [{ "rootID": "r0", "name": "orders" }]
            }))
        })
    };
    let request = session.take("lithe/host/workspace/getHostPaths");
    assert_eq!(
        request["params"],
        json!({ "context": { "contextID": "w1", "generation": 2 } })
    );
    session.reply(
        &request,
        json!({ "folders": [{ "rootID": "r0", "hostPath": "/home/me/orders" }] }),
    );
    let remote = done(&asking).unwrap();
    let host_path = HostPath::new("/home/me/orders").unwrap();
    assert_eq!(
        remote,
        [ProcessRoot::Remote {
            root_id: "r0".into(),
            host_path: host_path.clone()
        }]
    );
    assert_eq!(remote[0].root_id(), "r0");
    // It is written as the path, for what runs on the remote host.
    assert_eq!(
        json!({ "cwd": host_path }),
        json!({ "cwd": "/home/me/orders" })
    );
    assert_eq!(host_path.to_string(), "/home/me/orders");
    assert_eq!(HostPath::new("home/me/orders"), None);

    // A reference alone does not say the authority, and a local folder names its path.
    for context in [
        context().to_value(),
        json!({
            "contextID": "w1", "generation": 2, "authority": { "kind": "local" },
            "folders": [{ "rootID": "r0" }]
        }),
    ] {
        assert_eq!(
            code(host.workspace().process_roots(&context)),
            "sdk.host.invalidContext",
            "{context}"
        );
    }
    session.host.assert_quiet();
    session.close();
}

#[test]
fn a_relayed_call_names_the_plugin_that_called_it_and_a_host_call_names_none() {
    let mut checked = 0;
    for case in cases(&fixture(), "invocationCallers") {
        let params = &case["expected"]["params"];
        let (sender, seen) = mpsc::channel::<Option<String>>();
        let mut backend = Backend::new("test-backend");
        backend
            .function(params["functionID"].as_str().unwrap(), move |_, context| {
                let caller = context.caller().map(|caller| caller.plugin_id().into());
                sender.send(caller).unwrap();
                Ok(Value::Null)
            })
            .unwrap();
        let mut session = Session::start(backend);
        session
            .host
            .request(9, "lithe/function/invoke", params.clone());
        let response = session.response(9);
        assert!(
            response.get("error").is_none(),
            "{}: {response}",
            case["name"]
        );
        assert_eq!(
            seen.recv_timeout(WAIT).unwrap(),
            params["caller"]["pluginID"].as_str().map(str::to_string),
            "{}",
            case["name"]
        );
        session.close();
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn a_caller_that_is_not_exactly_a_plugin_id_is_not_reported() {
    let (sender, seen) = mpsc::channel::<Option<String>>();
    let mut backend = Backend::new("test-backend");
    backend
        .function("languageImport.settings", move |_, context| {
            let caller = context.caller().map(|caller| caller.plugin_id().into());
            sender.send(caller).unwrap();
            Ok(Value::Null)
        })
        .unwrap();
    let mut session = Session::start(backend);
    let python = "dev.lithe.fixture.python";
    let attempts = [
        (json!({ "pluginID": python }), Some(python)),
        (json!({ "pluginID": "" }), None),
        (json!({ "pluginID": 7 }), None),
        (json!({}), None),
        (json!({ "pluginID": python, "extra": true }), None),
        (json!(python), None),
        (Value::Null, None),
    ];
    for (id, (caller, expected)) in (10..).zip(attempts) {
        let extra = json!({ "caller": caller });
        session
            .host
            .invoke_with(id, "languageImport.settings", json!({}), extra);
        assert_eq!(session.response(id)["result"], Value::Null);
        let reported = seen.recv_timeout(WAIT).unwrap();
        assert_eq!(reported.as_deref(), expected, "{caller}");
    }
    session.close();
}

#[test]
fn relay_requests_carry_the_fixture_params_and_only_the_fields_the_methods_define() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let mut forwarded = 0;
    for case in cases(&fixture(), "hostRequests") {
        let method = case["method"].as_str().unwrap().to_string();
        // Channels have tests of their own.
        if case["expected"]["relay"] != true || !method.starts_with("lithe/host/functions/") {
            continue;
        }
        let answer = if method.ends_with("/providers") {
            json!({ "providers": [{ "pluginID": "dev.lithe.fixture.go", "version": 1 }] })
        } else {
            json!({ "value": { "settings": [] } })
        };
        let sending = {
            let host = host.clone();
            let (method, params) = (method.clone(), case["params"].clone());
            background(move || {
                if method.ends_with("/providers") {
                    let function_id = params["functionID"].as_str().unwrap();
                    host.functions().providers(function_id)
                } else {
                    let context = WorkspaceContext::from_value(&params["context"]).unwrap();
                    host.functions().invoke(&context, params)
                }
            })
        };
        let request = session.take(&method);
        assert_eq!(request["params"], case["params"], "{}", case["name"]);
        session.reply(&request, answer.clone());
        assert_eq!(done(&sending).unwrap(), answer, "{}", case["name"]);
        forwarded += 1;
    }
    assert_eq!(forwarded, 3);

    // Fields the method does not define are not sent: Core would refuse a
    // top-level `caller`, and the call's context is the argument.
    let call = json!({
        "pluginID": "dev.lithe.fixture.go", "functionID": "languageImport.settings",
        "caller": { "pluginID": "dev.lithe.fixture.other" },
        "context": { "contextID": "other", "generation": 9 }, "extra": true
    });
    let sending = {
        let host = host.clone();
        background(move || host.functions().invoke(&context(), call))
    };
    let request = session.take("lithe/host/functions/invoke");
    let expected = json!({
        "pluginID": "dev.lithe.fixture.go", "functionID": "languageImport.settings",
        "context": context().to_value()
    });
    assert_eq!(request["params"], expected);
    session.reply(&request, json!({ "value": null }));
    done(&sending).unwrap();
    session.close();
}

#[test]
fn a_relayed_call_from_a_handler_belongs_to_the_call_it_serves_unless_it_names_another() {
    let mut backend = Backend::new("test-backend");
    backend
        .function("project.collect", |params, served| {
            let value = served.host().functions().invoke(&context(), params)?;
            Ok(value)
        })
        .unwrap();
    let mut session = Session::start(backend);
    let call = json!({
        "pluginID": "dev.lithe.fixture.go", "functionID": "languageImport.settings"
    });

    session.host.invoke(5, "project.collect", call.clone());
    let request = session.take("lithe/host/functions/invoke");
    assert_eq!(request["params"]["parentOperationID"], "op-5");
    session.reply(&request, json!({ "value": { "files": 3 } }));
    let response = session.response(5);
    assert_eq!(response["result"], json!({ "value": { "files": 3 } }));

    let mut named = call.clone();
    named["parentOperationID"] = json!("op-elsewhere");
    session.host.invoke(6, "project.collect", named);
    let request = session.take("lithe/host/functions/invoke");
    assert_eq!(request["params"]["parentOperationID"], "op-elsewhere");
    session.reply(&request, json!({ "value": null }));
    let response = session.response(6);
    assert_eq!(response["result"], json!({ "value": null }));

    // A parent the contract would refuse never leaves the SDK.
    let mut invalid = call;
    invalid["parentOperationID"] = json!("");
    session.host.invoke(7, "project.collect", invalid);
    assert!(session.response(7).get("error").is_some());
    assert_eq!(session.sent("lithe/host/functions/invoke").len(), 2);
    session.close();
}

#[test]
fn relay_refusals_keep_the_code_number_and_the_providers_own_code() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let call = json!({
        "pluginID": "dev.lithe.fixture.go", "functionID": "languageImport.settings"
    });
    let mut refused = |wire: Value| -> SdkError {
        let pending = {
            let (host, call) = (host.clone(), call.clone());
            background(move || host.functions().invoke(&context(), call))
        };
        let request = session.take("lithe/host/functions/invoke");
        session.refuse(&request, wire);
        done(&pending).expect_err("a refusal")
    };
    let relay_errors = cases(&fixture(), "relayErrors");
    assert_eq!(relay_errors.len(), 14);
    for case in relay_errors {
        let expected = case["code"].as_str().unwrap();
        let number = case["rpcCode"].as_i64().unwrap();
        let data = json!({ "code": expected });
        let named = refused(json!({ "code": number, "message": "Refused.", "data": data }));
        assert_eq!(named.code(), expected, "{}", case["name"]);
        assert_eq!(named.rpc_code(), Some(number), "{}", case["name"]);
        // The number alone names the code.
        let numbered = refused(json!({ "code": number, "message": "Refused." }));
        assert_eq!(numbered.code(), expected, "{}", case["name"]);
        assert_eq!(numbered.rpc_code(), Some(number), "{}", case["name"]);
    }
    let failed = refused(json!({
        "code": -32070, "message": "The provider failed.",
        "data": {
            "code": "plugin.function.failed", "details": { "pluginErrorCode": "db.locked" }
        }
    }));
    assert_eq!(failed.code(), "plugin.function.failed");
    assert_eq!(failed.details().unwrap()["pluginErrorCode"], "db.locked");
    session.close();
}

#[test]
fn an_invalid_relayed_call_fails_locally_and_nothing_is_sent() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let session = Session::start(backend);
    let functions = host.functions();
    let valid = json!({
        "pluginID": "dev.lithe.fixture.go", "functionID": "languageImport.settings"
    });
    let attempts = [
        ("pluginID", json!("")),
        ("pluginID", json!(7)),
        ("functionID", json!("Not-Valid")),
        ("params", json!([1])),
        ("timeoutMilliseconds", json!(0)),
        ("timeoutMilliseconds", json!(-5)),
        ("timeoutMilliseconds", json!(1.5)),
        ("timeoutMilliseconds", json!("5")),
        ("parentOperationID", json!(17)),
        ("parentOperationID", json!("")),
        ("parentOperationID", json!("p".repeat(129))),
    ];
    for (field, bad) in attempts {
        let label = format!("{field}: {bad}");
        let mut call = valid.clone();
        call[field] = bad;
        let result = functions.invoke(&context(), call);
        assert_eq!(code(result), "sdk.functions.invalidCall", "{label}");
    }
    let incomplete = [
        json!([]),
        json!({ "functionID": "languageImport.settings" }),
        json!({ "pluginID": "dev.lithe.fixture.go" }),
    ];
    for call in incomplete {
        let label = call.to_string();
        let result = functions.invoke(&context(), call);
        assert_eq!(code(result), "sdk.functions.invalidCall", "{label}");
    }
    for bad in ["", "Not-Valid", "UPPER", "a..b"] {
        let result = functions.providers(bad);
        assert_eq!(code(result), "sdk.functions.invalidCall", "{bad:?}");
    }

    // The fixture's cases Core refuses as invalid params agree with these
    // checks, whenever the call names a context.
    let mut refused = 0;
    for case in cases(&fixture(), "hostRequests") {
        let params = &case["params"];
        if case["method"] != "lithe/host/functions/invoke"
            || case["expected"]["code"] != "plugin.host.invalidParams"
            || params.get("context").is_none()
        {
            continue;
        }
        let workspace = WorkspaceContext::from_value(&params["context"]).unwrap();
        let result = functions.invoke(&workspace, params.clone());
        assert_eq!(
            code(result),
            "sdk.functions.invalidCall",
            "{}",
            case["name"]
        );
        refused += 1;
    }
    assert_eq!(refused, 4);
    session.host.assert_quiet();
    session.close();
}

#[test]
fn relay_answers_are_the_hosts_objects_and_a_null_value_stays_inside_value() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let listing = {
        let host = host.clone();
        background(move || host.functions().providers("languageImport.settings"))
    };
    let request = session.take("lithe/host/functions/providers");
    let answer = json!({
        "providers": [{ "pluginID": "dev.lithe.fixture.go", "version": 1 }]
    });
    session.reply(&request, answer.clone());
    assert_eq!(done(&listing).unwrap(), answer);

    let call = json!({
        "pluginID": "dev.lithe.fixture.go", "functionID": "languageImport.settings"
    });
    let calling = {
        let host = host.clone();
        background(move || host.functions().invoke(&context(), call))
    };
    let request = session.take("lithe/host/functions/invoke");
    session.reply(&request, json!({ "value": null }));
    assert_eq!(done(&calling).unwrap(), json!({ "value": null }));

    // An answer that is not an object is the host's mistake, not a value.
    let broken = {
        let host = host.clone();
        background(move || host.functions().providers("languageImport.settings"))
    };
    let request = session.take("lithe/host/functions/providers");
    session.reply(&request, json!([]));
    assert_eq!(code(done(&broken)), "sdk.host.invalidResult");
    session.close();
}

#[test]
fn cancelling_a_call_cancels_the_relayed_call_it_waits_on() {
    let (sender, outcome) = mpsc::channel();
    let mut backend = Backend::new("test-backend");
    backend
        .function("project.collect", move |params, served| {
            let relay = served.host().functions().invoke(&context(), params);
            let failure = relay.as_ref().err().map(|error| error.code().to_string());
            sender.send(failure).unwrap();
            Ok(relay?)
        })
        .unwrap();
    let mut session = Session::start(backend);
    let call = json!({
        "pluginID": "dev.lithe.fixture.go", "functionID": "languageImport.settings"
    });
    session.host.invoke(41, "project.collect", call);
    let request = session.take("lithe/host/functions/invoke");
    session.host.notify("$/cancelRequest", json!({ "id": 41 }));
    assert_eq!(session.response(41)["error"]["code"], -32800);
    // The relayed request fails with the call's cancellation, and Core is told.
    assert_eq!(
        outcome.recv_timeout(WAIT).unwrap().as_deref(),
        Some("sdk.call.cancelled")
    );
    let cancels: Vec<_> = session
        .sent("$/cancelRequest")
        .into_iter()
        .map(|frame| frame["params"].clone())
        .collect();
    assert_eq!(cancels, [json!({ "id": request["id"] })]);
    session.close();
}

#[test]
fn progress_cancellation_and_end_release_the_subscription() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let creating = {
        let host = host.clone();
        background(move || {
            host.progress()
                .create(&context(), json!({"title":"Index","cancellable":true}))
        })
    };
    let create = session.take("lithe/host/progress/create");
    assert_eq!(
        create["params"],
        json!({"context":context().to_value(),"title":"Index","cancellable":true})
    );
    session.reply(&create, json!({"progressID":"p1","subscriptionID":"p1"}));
    let subscription = done(&creating).unwrap();
    session.host.notify(
        "lithe/host/subscriptions/notify",
        json!({"subscriptionID":"p1","sequence":1,"event":{"cancelled":true}}),
    );
    assert_eq!(
        subscription.recv_timeout(WAIT).unwrap().event(),
        &json!({"cancelled":true})
    );
    let ending = background(move || host.progress().end(&context(), json!({"progressID":"p1"})));
    let end = session.take("lithe/host/progress/end");
    assert_eq!(
        end["params"],
        json!({"context":context().to_value(),"progressID":"p1"})
    );
    session.reply(&end, Value::Null);
    let dispose = session.take("lithe/host/subscriptions/dispose");
    assert_eq!(dispose["params"], json!({"subscriptionID":"p1"}));
    assert!(subscription.is_disposed());
    session.reply(&dispose, Value::Null);
    done(&ending).unwrap();
    assert_eq!(
        subscription.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected)
    );
    session.close();
}

#[test]
fn workspace_register_search_provider_sends_params_and_disposes_subscription() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let registering = {
        let host = host.clone();
        background(move || {
            host.workspace().register_search_provider(
                &context(),
                json!({
                    "id": "endpoints",
                    "title": "Endpoints",
                    "function": "search.endpoints",
                    "icon": "services",
                    "includeInAll": true,
                }),
            )
        })
    };
    let req = session.take("lithe/host/workspace/registerSearchProvider");
    assert_eq!(
        req["params"],
        json!({
            "context": context().to_value(),
            "id": "endpoints",
            "title": "Endpoints",
            "function": "search.endpoints",
            "icon": "services",
            "includeInAll": true,
        })
    );
    session.reply(&req, json!({ "subscriptionID": "sp-1" }));
    let subscription = done(&registering).unwrap();
    let disposing = background(move || subscription.dispose());
    let dispose = session.take("lithe/host/subscriptions/dispose");
    assert_eq!(dispose["params"], json!({ "subscriptionID": "sp-1" }));
    session.reply(&dispose, Value::Null);
    done(&disposing).unwrap();
    session.close();
}

#[test]
fn workspace_retain_sends_context_and_disposes_subscription() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let retaining = {
        let host = host.clone();
        background(move || host.workspace().retain(&context()))
    };
    let req = session.take("lithe/host/workspace/retain");
    assert_eq!(req["params"], json!({ "context": context().to_value() }));
    session.reply(&req, json!({ "subscriptionID": "lease-1" }));
    let subscription = done(&retaining).unwrap();
    let disposing = background(move || subscription.dispose());
    let dispose = session.take("lithe/host/subscriptions/dispose");
    assert_eq!(dispose["params"], json!({ "subscriptionID": "lease-1" }));
    session.reply(&dispose, Value::Null);
    done(&disposing).unwrap();
    session.close();
}

/// A backend that starts a required tool itself asks where it is, for a
/// workspace or for the machine.
#[test]
fn a_required_tool_resolves_for_a_workspace_or_the_machine() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let mut resolve = |context: Option<WorkspaceContext>, answer: Value| {
        let asking = {
            let host = host.clone();
            background(move || host.tools().resolve("interpreter", context.as_ref()))
        };
        let request = session.take("lithe/host/tools/resolve");
        session.reply(&request, answer);
        (request["params"].clone(), done(&asking))
    };

    let (params, resolved) = resolve(
        Some(context()),
        json!({
            "executable": "/opt/interpreter/bin/interpreter",
            "home": "/opt/interpreter",
            "version": "3.2.1",
            "environment": { "PATH": "/opt/interpreter/bin:/usr/bin" },
        }),
    );
    assert_eq!(
        params,
        json!({ "tool": "interpreter", "context": context().to_value() })
    );
    let resolved = resolved.unwrap();
    assert_eq!(
        resolved.executable,
        Path::new("/opt/interpreter/bin/interpreter")
    );
    assert_eq!(
        resolved.home.as_deref(),
        Some(Path::new("/opt/interpreter"))
    );
    assert_eq!(resolved.version.as_deref(), Some("3.2.1"));
    assert_eq!(
        resolved.environment["PATH"],
        "/opt/interpreter/bin:/usr/bin"
    );

    // Without a workspace the machine's choice counts, and an installation
    // may have neither a home nor a version.
    let (params, resolved) = resolve(
        None,
        json!({ "executable": "/usr/bin/interpreter", "environment": {} }),
    );
    assert_eq!(params, json!({ "tool": "interpreter" }));
    let resolved = resolved.unwrap();
    assert_eq!((resolved.home, resolved.version), (None, None));
    assert!(resolved.environment.is_empty());

    let (_, resolved) = resolve(None, json!({}));
    assert_eq!(code(resolved), "sdk.host.invalidResult");
    session.close();
}

/// A tool window opens in the workspace the backend names; an application
/// window belongs to none.
#[test]
fn show_view_names_a_context_only_for_a_tool_window() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    for (view_id, context, params) in [
        (
            "dev.example.notes.panel",
            Some(context()),
            json!({ "viewID": "dev.example.notes.panel", "context": context().to_value() }),
        ),
        (
            "dev.example.notes.manager",
            None,
            json!({ "viewID": "dev.example.notes.manager" }),
        ),
    ] {
        let showing = {
            let host = host.clone();
            background(move || host.window().show_view(view_id, context.as_ref()))
        };
        let request = session.take("lithe/host/window/showView");
        assert_eq!(request["params"], params);
        session.reply(&request, json!({ "shown": true }));
        done(&showing).unwrap();
    }
}

/// A backend broadcasts a topic notification globally or to one workspace.
#[test]
fn views_notify_sends_optional_payload_and_optional_context() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    for (topic, payload, context, params, notified) in [
        (
            "account.changed",
            Some(json!({ "revision": 2 })),
            None,
            json!({ "topic": "account.changed", "payload": { "revision": 2 } }),
            2,
        ),
        (
            "preferences",
            None,
            Some(context()),
            json!({ "topic": "preferences", "context": context().to_value() }),
            1,
        ),
    ] {
        let notifying = {
            let host = host.clone();
            background(move || host.views().notify(topic, payload, context.as_ref()))
        };
        let request = session.take("lithe/host/views/notify");
        assert_eq!(request["params"], params);
        session.reply(&request, json!({ "notified": notified }));
        assert_eq!(done(&notifying).unwrap(), json!({ "notified": notified }));
    }
}

/// A plugin finds the other checkouts of the workspace's repository.
#[test]
fn repositories_list_their_branch_and_worktrees() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let mut ask = |answer: Value| {
        let asking = {
            let host = host.clone();
            background(move || host.git().repositories(&context()))
        };
        let request = session.take("lithe/host/git/repositories");
        assert_eq!(
            request["params"],
            json!({ "context": context().to_value() })
        );
        session.reply(&request, answer);
        done(&asking)
    };

    let found = ask(json!({ "repositories": [{
        "root": "/work/orders", "branch": "main", "worktrees": [
            { "root": "/work/orders", "branch": "main" },
            { "root": "/work/orders-bisect" },
        ],
    }] }))
    .unwrap();
    let [repository] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(repository.root, Path::new("/work/orders"));
    assert_eq!(repository.branch.as_deref(), Some("main"));
    let worktrees: Vec<_> = repository
        .worktrees
        .iter()
        .map(|worktree| (worktree.root.as_path(), worktree.branch.as_deref()))
        .collect();
    assert_eq!(
        worktrees,
        [
            (Path::new("/work/orders"), Some("main")),
            (Path::new("/work/orders-bisect"), None),
        ]
    );

    assert_eq!(ask(json!({ "repositories": [] })).unwrap(), []);
    assert_eq!(code(ask(json!({}))), "sdk.host.invalidResult");
    session.close();
}

/// A commit action reads what is staged and says which state it read.
#[test]
fn staged_changes_list_the_next_commit() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let mut ask = |characters: Option<usize>, answer: Value| {
        let asking = {
            let host = host.clone();
            background(move || host.git().staged_changes(&context(), characters))
        };
        let request = session.take("lithe/host/git/stagedChanges");
        session.reply(&request, answer);
        (request["params"].clone(), done(&asking))
    };

    let (params, changes) = ask(
        Some(60_000),
        json!({
            "token": "token-1",
            "repositories": [{ "root": "/work/orders", "branch": "main", "files": [
                { "path": ".env", "changeKind": "added", "omitted": "sensitive" },
                { "path": "b.txt", "originalPath": "a.txt", "changeKind": "renamed",
                  "diff": "@@", "originalCharacters": 40, "truncated": true },
            ] }],
        }),
    );
    assert_eq!(
        params,
        json!({ "context": context().to_value(), "maximumCharacters": 60_000 })
    );
    let changes = changes.unwrap();
    assert_eq!(changes.token, "token-1");
    let repository = &changes.repositories[0];
    assert_eq!(repository.branch.as_deref(), Some("main"));
    let [secret, renamed] = &repository.files[..] else {
        panic!("{repository:?}");
    };
    assert_eq!(
        (secret.omitted.as_deref(), &secret.diff),
        (Some("sensitive"), &None)
    );
    assert_eq!(renamed.original_path.as_deref(), Some("a.txt"));
    assert_eq!(
        (renamed.diff.as_deref(), renamed.truncated),
        (Some("@@"), true)
    );

    // Without a bound the host picks one; an answer without a token is none.
    let (params, changes) = ask(None, json!({ "repositories": [] }));
    assert_eq!(params, json!({ "context": context().to_value() }));
    assert_eq!(code(changes), "sdk.host.invalidResult");
    session.close();
}

#[test]
fn diagnostics_read_by_operation_id_uses_current_context() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let calling = background(move || {
        host.diagnostics()
            .read(&context(), json!({"operationID":"op-1","severity":"error"}))
    });
    let request = session.take("lithe/host/diagnostics/read");
    assert_eq!(
        request["params"],
        json!({"context":context().to_value(),"operationID":"op-1","severity":"error"})
    );
    session.reply(&request, json!({"operationID":"op-1","errorCount":1}));
    assert_eq!(
        done(&calling).unwrap(),
        json!({"operationID":"op-1","errorCount":1})
    );
}

#[test]
fn document_check_uses_current_context() {
    let backend = Backend::new("test-backend");
    let host = backend.handle().host();
    let mut session = Session::start(backend);
    let calling = background(move || {
        host.diagnostics()
            .check_document(&context(), json!({"path":"src/a.c"}))
    });
    let request = session.take("lithe/host/diagnostics/checkDocument");
    assert_eq!(
        request["params"],
        json!({"context":context().to_value(),"path":"src/a.c"})
    );
    session.reply(&request, json!({"verified": false}));
    assert_eq!(done(&calling).unwrap(), json!({"verified": false}));
}
