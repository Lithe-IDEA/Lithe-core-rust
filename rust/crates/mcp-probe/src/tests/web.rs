use crate::web::{check, loopback, Kind, Server};
use crate::{Budgets, Outcome, Step, Unsupported};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// A request the fake server read.
#[derive(Clone, Debug)]
struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn message(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

type Handler = dyn Fn(&Request, &mut TcpStream, &Shared) + Send + Sync;

/// What every connection of a fake server shares: the requests, and an
/// `sse` server's open stream.
#[derive(Default)]
struct Shared {
    requests: Mutex<Vec<Request>>,
    stream: Mutex<Option<TcpStream>>,
}

/// A server on a loopback port of this test that hands each request to a
/// handler on its own thread.
struct FakeServer {
    address: SocketAddr,
    shared: Arc<Shared>,
    stopping: Arc<AtomicBool>,
    accepting: Option<JoinHandle<()>>,
}

impl FakeServer {
    fn start(handler: impl Fn(&Request, &mut TcpStream, &Shared) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let shared = Arc::new(Shared::default());
        let stopping = Arc::new(AtomicBool::new(false));
        let handler: Arc<Handler> = Arc::new(handler);
        let accepting = {
            let shared = shared.clone();
            let stopping = stopping.clone();
            thread::spawn(move || {
                for stream in listener.incoming() {
                    if stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(mut stream) = stream else { continue };
                    let shared = shared.clone();
                    let handler = handler.clone();
                    thread::spawn(move || {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        if let Some(request) = read_request(&mut stream) {
                            shared.requests.lock().unwrap().push(request.clone());
                            handler(&request, &mut stream, &shared);
                        }
                    });
                }
            })
        };
        Self {
            address,
            shared,
            stopping,
            accepting: Some(accepting),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://localhost:{}{path}", self.address.port())
    }

    fn requests(&self) -> Vec<Request> {
        self.shared.requests.lock().unwrap().clone()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        // Wakes the accepting thread so it sees the flag.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_secs(1));
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':')?;
        headers.push((name.trim().to_string(), value.trim().to_string()));
    }
    let length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        target,
        headers,
        body,
    })
}

fn respond(stream: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &[u8]) {
    let mut head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn answer(request: &Value) -> Option<Value> {
    let result = match request["method"].as_str()? {
        "initialize" => json!({
            "protocolVersion": "2025-06-18",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "web", "version": "0.1" },
        }),
        "tools/list" => json!({ "tools": [ { "name": "fetch" } ] }),
        _ => return None,
    };
    request.get("id")?;
    Some(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }))
}

fn budgets() -> Budgets {
    Budgets {
        startup: Duration::from_secs(10),
        call: Duration::from_secs(10),
    }
}

fn server(url: String, kind: Kind) -> Server {
    Server {
        url,
        kind,
        headers: vec![
            ("Authorization".into(), "Bearer local".into()),
            ("Host".into(), "evil.example".into()),
            ("Bad\nName".into(), "x".into()),
        ],
    }
}

#[test]
fn only_loopback_addresses_are_reached() {
    assert_eq!(loopback("http://localhost:3000/mcp").unwrap().len(), 2);
    assert_eq!(loopback("http://LOCALHOST./mcp").unwrap()[0].port(), 80);
    assert!(loopback("http://127.8.9.10:1/").is_ok());
    assert!(loopback("http://[::1]:1/").is_ok());
    assert!(loopback("http://[::ffff:127.0.0.1]:1/").is_ok());
    for remote in [
        "http://example.com/mcp",
        "http://10.0.0.1/",
        "http://localhost.example.com/",
        "http://[::2]/",
        "http://0.0.0.0:3000/",
        "https://api.example.com/mcp",
        "not a url",
    ] {
        assert_eq!(
            loopback(remote),
            Err(Unsupported::RemoteAddress),
            "{remote}"
        );
    }
    assert_eq!(
        loopback("https://localhost:8443/mcp"),
        Err(Unsupported::SecureConnection)
    );
}

#[test]
fn a_remote_address_is_unsupported_and_nothing_is_sent() {
    // A listener on this machine that a request would show up at, were the
    // check to resolve the name and connect.
    let fake = FakeServer::start(|_, _, _| {});
    let report = check(
        &server("http://203.0.113.9:9/mcp".into(), Kind::Http),
        budgets(),
    );
    assert_eq!(
        report.outcome,
        Outcome::Unsupported(Unsupported::RemoteAddress)
    );
    assert!(report.elapsed < Duration::from_secs(1));
    assert!(fake.requests().is_empty());
}

#[test]
fn a_streamable_http_server_answers_with_json_and_its_session_ends() {
    let fake = FakeServer::start(|request, stream, _| match request.method.as_str() {
        "POST" => match answer(&request.message()) {
            Some(reply) => respond(
                stream,
                "200 OK",
                &[
                    ("Content-Type", "application/json; charset=utf-8"),
                    ("Mcp-Session-Id", "session-1"),
                ],
                reply.to_string().as_bytes(),
            ),
            None => respond(stream, "202 Accepted", &[], b""),
        },
        _ => respond(stream, "200 OK", &[], b""),
    });
    let report = check(&server(fake.url("/mcp?x=1"), Kind::Http), budgets());
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(report.tools.listed[0].name, "fetch");
    let requests = fake.requests();
    let methods: Vec<&str> = requests
        .iter()
        .map(|request| request.method.as_str())
        .collect();
    assert_eq!(methods, vec!["POST", "POST", "POST", "DELETE"]);
    assert!(requests.iter().all(|request| request.target == "/mcp?x=1"));
    let first = &requests[0];
    assert_eq!(first.header("Authorization"), Some("Bearer local"));
    assert_eq!(
        first.header("Host"),
        Some(format!("localhost:{}", fake.address.port()).as_str())
    );
    assert!(first.header("Mcp-Session-Id").is_none());
    for later in &requests[1..] {
        assert_eq!(later.header("Mcp-Session-Id"), Some("session-1"));
        assert_eq!(later.header("MCP-Protocol-Version"), Some("2025-06-18"));
    }
}

#[test]
fn a_streamable_http_server_may_answer_with_an_event_stream() {
    let fake = FakeServer::start(|request, stream, _| {
        let message = request.message();
        match answer(&message) {
            Some(reply) => {
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
                let events = format!(
                    ": comment\r\nevent: message\r\ndata: {}\r\n\r\ndata: {reply}\r\n\r\n",
                    json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": {} })
                );
                // Split across chunks to cross the framing.
                let (one, two) = events.split_at(events.len() / 2);
                let body = format!(
                    "{:x}\r\n{one}\r\n{:x}\r\n{two}\r\n0\r\n\r\n",
                    one.len(),
                    two.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body.as_bytes());
            }
            None => respond(stream, "202 Accepted", &[], b""),
        }
    });
    let report = check(&server(fake.url("/mcp"), Kind::Http), budgets());
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(report.tools.count, 1);
}

#[test]
fn an_http_error_status_on_initialize_is_a_failed_handshake() {
    let fake = FakeServer::start(|_, stream, _| respond(stream, "401 Unauthorized", &[], b"no"));
    let report = check(&server(fake.url("/mcp"), Kind::Http), budgets());
    assert_eq!(
        report.outcome,
        Outcome::HandshakeFailed {
            step: Step::Initialize,
            rpc_code: None,
            http_status: Some(401),
        }
    );
}

#[test]
fn nothing_listening_is_unreachable() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let report = check(
        &server(format!("http://127.0.0.1:{port}/mcp"), Kind::Http),
        budgets(),
    );
    assert_eq!(
        report.outcome,
        Outcome::Unreachable {
            step: Step::Connect
        }
    );
}

#[test]
fn an_sse_server_answers_on_its_stream_at_its_endpoint() {
    let fake = FakeServer::start(|request, stream, shared| match request.method.as_str() {
        "GET" => {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\nevent: endpoint\ndata: /messages?session=7\n\n",
            );
            *shared.stream.lock().unwrap() = stream.try_clone().ok();
        }
        _ => {
            if let Some(reply) = answer(&request.message()) {
                if let Some(events) = shared.stream.lock().unwrap().as_mut() {
                    let _ = write!(events, "event: message\ndata: {reply}\n\n");
                }
            }
            respond(stream, "202 Accepted", &[], b"Accepted");
        }
    });
    let report = check(&server(fake.url("/sse"), Kind::Sse), budgets());
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(
        report.server_info.and_then(|info| info.name),
        Some("web".to_string())
    );
    let requests = fake.requests();
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].target, "/sse");
    assert!(requests[1..]
        .iter()
        .all(|request| request.method == "POST" && request.target == "/messages?session=7"));
}

#[test]
fn an_sse_endpoint_elsewhere_is_a_protocol_error() {
    let fake = FakeServer::start(|_, stream, shared| {
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\nevent: endpoint\ndata: http://example.com/messages\n\n",
        );
        *shared.stream.lock().unwrap() = stream.try_clone().ok();
    });
    let report = check(&server(fake.url("/sse"), Kind::Sse), budgets());
    assert_eq!(
        report.outcome,
        Outcome::ProtocolError {
            step: Step::Endpoint,
            rpc_code: None,
            http_status: None,
        }
    );
    assert_eq!(fake.requests().len(), 1);
}

#[test]
fn an_sse_server_without_an_endpoint_times_out_at_that_step() {
    let fake = FakeServer::start(|_, stream, shared| {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n");
        *shared.stream.lock().unwrap() = stream.try_clone().ok();
    });
    let report = check(
        &server(fake.url("/sse"), Kind::Sse),
        Budgets {
            startup: Duration::from_millis(100),
            call: Duration::from_secs(5),
        },
    );
    assert_eq!(
        report.outcome,
        Outcome::TimedOut {
            step: Step::Endpoint
        }
    );
}
