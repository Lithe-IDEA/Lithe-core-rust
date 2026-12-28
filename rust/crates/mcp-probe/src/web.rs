//! Checking an `http` or `sse` server at a loopback address.
//!
//! Lithe reaches the network only to look up CLI versions, list models and
//! test provider connections, so a check reaches nothing but this machine:
//!
//! - The URL's host must be `localhost` (with or without a final dot), an
//!   IPv4 address in `127.0.0.0/8`, `::1`, or an IPv4 address in
//!   `127.0.0.0/8` written as IPv6. `localhost` is not looked up: the check
//!   tries `127.0.0.1`, then `::1`. Any other host answers
//!   [`Unsupported::RemoteAddress`] before anything is sent.
//! - An `https` URL at a loopback address answers
//!   [`Unsupported::SecureConnection`]: Core has no TLS client of its own.
//!
//! Every request opens its own connection (HTTP/1.1, `Connection: close`),
//! with the server's headers from the library added; a header the check sets
//! itself (`Host`, `Accept`, `Content-Type`, `Content-Length`, `Connection`,
//! `Transfer-Encoding`, `Mcp-Session-Id`, `MCP-Protocol-Version`) is not
//! taken from them. Credentials written in the URL are not sent.
//!
//! - `http` (Streamable HTTP): each message is a `POST` to the URL; the
//!   answer comes as the response, a JSON body or an event stream. The
//!   session the server names in `Mcp-Session-Id` is sent back with every
//!   later request and ended with a `DELETE` when the check ends.
//! - `sse` (HTTP with Server-Sent Events): a `GET` to the URL opens the
//!   stream; its `endpoint` event names, on the same scheme, host and port,
//!   where messages are posted; the answers come on the stream.
//!
//! When the check ends, every connection it opened is shut down.

use crate::session::{self, Channel, Stop};
use crate::{Budgets, Outcome, Report, Step, Unsupported};
use serde_json::Value;
use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use url::{Host, Position, Url};

/// Longest response head a check reads.
const MAX_HEAD_BYTES: usize = 64 * 1024;
/// Largest JSON body, and longest line of an event stream, a check reads.
pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
/// How long the `DELETE` that ends a session may take.
const END_SESSION_WAIT: Duration = Duration::from_secs(1);
/// Longest session ID a check sends back.
const MAX_SESSION_ID_BYTES: usize = 1024;

/// The headers a check sets itself and does not take from the library.
const OWN_HEADERS: [&str; 8] = [
    "host",
    "accept",
    "content-type",
    "content-length",
    "connection",
    "transfer-encoding",
    "mcp-session-id",
    "mcp-protocol-version",
];

/// How a server takes messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Streamable HTTP, the library's `http`.
    Http,
    /// HTTP with Server-Sent Events, the library's `sse`.
    Sse,
}

/// An `http` or `sse` server as a check reaches it.
#[derive(Clone, Debug)]
pub struct Server {
    /// The URL as the library keeps it.
    pub url: String,
    /// How the server takes messages.
    pub kind: Kind,
    /// The headers the library sends, values resolved.
    pub headers: Vec<(String, String)>,
}

/// Where a check may connect to reach `url`, or why it may not.
pub fn loopback(url: &str) -> Result<Vec<SocketAddr>, Unsupported> {
    let url = Url::parse(url.trim()).map_err(|_| Unsupported::RemoteAddress)?;
    let port = url
        .port_or_known_default()
        .ok_or(Unsupported::RemoteAddress)?;
    let addresses: Vec<IpAddr> = match url.host() {
        Some(Host::Domain(name))
            if name.eq_ignore_ascii_case("localhost")
                || name.eq_ignore_ascii_case("localhost.") =>
        {
            vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]
        }
        Some(Host::Ipv4(address)) if address.is_loopback() => vec![address.into()],
        Some(Host::Ipv6(address))
            if address.is_loopback()
                || address.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()) =>
        {
            vec![address.into()]
        }
        _ => return Err(Unsupported::RemoteAddress),
    };
    match url.scheme() {
        "http" => Ok(addresses
            .into_iter()
            .map(|address| SocketAddr::new(address, port))
            .collect()),
        "https" => Err(Unsupported::SecureConnection),
        // The library keeps only `http` and `https` URLs.
        _ => Err(Unsupported::RemoteAddress),
    }
}

/// Checks `server` as the module describes.
pub fn check(server: &Server, budgets: Budgets) -> Report {
    let started = Instant::now();
    let addresses = match loopback(&server.url) {
        Ok(addresses) => addresses,
        Err(reason) => return Report::stopped(Outcome::Unsupported(reason), started.elapsed()),
    };
    let Ok(url) = Url::parse(server.url.trim()) else {
        return Report::stopped(
            Outcome::Unsupported(Unsupported::RemoteAddress),
            started.elapsed(),
        );
    };
    let peer = Peer {
        addresses,
        host: url[Position::BeforeHost..Position::AfterPort].to_string(),
        headers: server
            .headers
            .iter()
            .filter(|(name, value)| usable_header(name, value))
            .cloned()
            .collect(),
        open: Arc::new(Mutex::new(Vec::new())),
        connected: Cell::new(false),
    };
    let mut channel = WebChannel {
        peer: &peer,
        kind: server.kind,
        target: target(&url),
        session_id: None,
        protocol_version: None,
        queue: VecDeque::new(),
        stream: None,
    };
    let mut report = Report::stopped(Outcome::Ok, Duration::ZERO);
    let opened = match server.kind {
        Kind::Http => Ok(()),
        Kind::Sse => {
            // The stream lives through the whole check.
            let last = started + budgets.startup + budgets.call + END_SESSION_WAIT;
            channel.open_stream(&url, started + budgets.startup, last)
        }
    };
    match opened {
        Ok(()) => {
            let found = session::run(&mut channel, budgets, started);
            report.outcome = found.outcome.unwrap_or(Outcome::Ok);
            report.protocol_version = found.protocol_version;
            report.server_info = found.server_info;
            report.tools = found.tools;
        }
        Err(outcome) => report.outcome = outcome,
    }
    channel.end_session();
    peer.close();
    report.elapsed = started.elapsed();
    report
}

/// The path and query a request names.
fn target(url: &Url) -> String {
    let target = &url[Position::BeforePath..Position::AfterQuery];
    if target.is_empty() {
        "/".to_string()
    } else {
        target.to_string()
    }
}

fn usable_header(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(is_token_byte)
        && !OWN_HEADERS.contains(&name.to_ascii_lowercase().as_str())
        && !value.bytes().any(|byte| matches!(byte, b'\r' | b'\n' | 0))
}

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// The server's addresses, the headers every request carries, and every
/// connection the check opened, for [`Peer::close`].
struct Peer {
    addresses: Vec<SocketAddr>,
    host: String,
    headers: Vec<(String, String)>,
    open: Arc<Mutex<Vec<TcpStream>>>,
    /// Whether a connection was ever made, so a check that never reached
    /// the server stops at [`Step::Connect`].
    connected: Cell<bool>,
}

impl Peer {
    /// Sends one request and reads the head of its response.
    fn request(
        &self,
        method: &str,
        target: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        until: Instant,
    ) -> Result<Response, Stop> {
        let stream = self.connect(until)?;
        let mut head = format!(
            "{method} {target} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: lithe/{}\r\n",
            self.host,
            env!("CARGO_PKG_VERSION")
        );
        for (name, value) in headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        for (name, value) in &self.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if !body.is_empty() || method == "POST" {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("\r\n");
        let mut writer = Timed {
            stream: stream.try_clone().map_err(|_| Stop::Unreachable)?,
            until,
        };
        writer
            .write_all(head.as_bytes())
            .and_then(|()| writer.write_all(body))
            .and_then(|()| writer.flush())
            .map_err(stop)?;
        let mut reader = BufReader::new(Timed { stream, until });
        loop {
            let (status, headers) = read_head(&mut reader)?;
            // An interim answer such as `100 Continue` precedes the real one.
            if (100..200).contains(&status) {
                continue;
            }
            let framing = framing(method, status, &headers)?;
            return Ok(Response {
                status,
                headers,
                body: Body {
                    reader,
                    framing,
                    chunk_left: 0,
                    done: false,
                },
            });
        }
    }

    /// A connection to the first address that takes one.
    fn connect(&self, until: Instant) -> Result<TcpStream, Stop> {
        let mut timed_out = false;
        for address in &self.addresses {
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Stop::TimedOut);
            }
            match TcpStream::connect_timeout(address, remaining) {
                Ok(stream) => {
                    self.connected.set(true);
                    let _ = stream.set_nodelay(true);
                    if let Ok(kept) = stream.try_clone() {
                        self.open
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push(kept);
                    }
                    return Ok(stream);
                }
                Err(error) if is_timeout(&error) => timed_out = true,
                Err(_) => {}
            }
        }
        Err(if timed_out {
            Stop::TimedOut
        } else {
            Stop::Unreachable
        })
    }

    /// Shuts down every connection the check opened, which also ends the
    /// thread that reads an `sse` stream.
    fn close(&self) {
        for stream in self
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Body,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }

    /// The media type, lowercase, without parameters.
    fn media_type(&self) -> String {
        self.header("content-type")
            .and_then(|value| value.split(';').next())
            .map(|value| value.trim().to_ascii_lowercase())
            .unwrap_or_default()
    }
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// The connection's reads and writes, each waiting at most until `until`.
struct Timed {
    stream: TcpStream,
    until: Instant,
}

impl Timed {
    fn remaining(&self) -> io::Result<Duration> {
        let remaining = self.until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            Err(io::ErrorKind::TimedOut.into())
        } else {
            Ok(remaining)
        }
    }
}

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.remaining()?))?;
        self.stream.read(buffer)
    }
}

impl Write for Timed {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.remaining()?))?;
        self.stream.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn is_timeout(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

fn stop(error: io::Error) -> Stop {
    if is_timeout(&error) {
        Stop::TimedOut
    } else if error.kind() == io::ErrorKind::InvalidData {
        Stop::Invalid
    } else {
        Stop::Unreachable
    }
}

/// One line ending in `\n`, without its line break, at most `limit` bytes.
/// `None` at the end of the input.
fn read_line(reader: &mut impl BufRead, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let available = match reader.fill_buf() {
            Ok(available) => available,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if available.is_empty() {
            return Ok((!line.is_empty()).then_some(line));
        }
        let (taken, ended) = match available.iter().position(|byte| *byte == b'\n') {
            Some(at) => (at + 1, true),
            None => (available.len(), false),
        };
        line.extend_from_slice(&available[..taken]);
        reader.consume(taken);
        if line.len() > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if ended {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Some(line));
        }
    }
}

/// The status and headers of a response.
fn read_head(reader: &mut impl BufRead) -> Result<(u16, Vec<(String, String)>), Stop> {
    let mut read = 0;
    let mut next = |reader: &mut _| -> Result<String, Stop> {
        let line = read_line(reader, MAX_HEAD_BYTES)
            .map_err(stop)?
            .ok_or(Stop::Unreachable)?;
        read += line.len() + 2;
        if read > MAX_HEAD_BYTES {
            return Err(Stop::Invalid);
        }
        String::from_utf8(line).map_err(|_| Stop::Invalid)
    };
    let status_line = next(reader)?;
    let mut parts = status_line.split_whitespace();
    let status = match (parts.next(), parts.next()) {
        (Some(version), Some(code)) if version.starts_with("HTTP/1.") => {
            code.parse::<u16>().map_err(|_| Stop::Invalid)?
        }
        _ => return Err(Stop::Invalid),
    };
    let mut headers = Vec::new();
    loop {
        let line = next(reader)?;
        if line.is_empty() {
            return Ok((status, headers));
        }
        let (name, value) = line.split_once(':').ok_or(Stop::Invalid)?;
        headers.push((name.trim().to_string(), value.trim().to_string()));
    }
}

/// How a response's body ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Framing {
    Length(u64),
    Chunked,
    Close,
}

fn framing(method: &str, status: u16, headers: &[(String, String)]) -> Result<Framing, Stop> {
    if method == "HEAD" || status == 204 || status == 304 {
        return Ok(Framing::Length(0));
    }
    if header(headers, "transfer-encoding").is_some_and(|value| {
        value
            .rsplit(',')
            .next()
            .is_some_and(|last| last.trim().eq_ignore_ascii_case("chunked"))
    }) {
        return Ok(Framing::Chunked);
    }
    match header(headers, "content-length") {
        Some(length) => length
            .trim()
            .parse()
            .map(Framing::Length)
            .map_err(|_| Stop::Invalid),
        None => Ok(Framing::Close),
    }
}

/// A response's body, read as its framing says.
struct Body {
    reader: BufReader<Timed>,
    framing: Framing,
    chunk_left: u64,
    done: bool,
}

impl Read for Body {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.done || buffer.is_empty() {
            return Ok(0);
        }
        match self.framing {
            Framing::Close => self.reader.read(buffer),
            Framing::Length(left) => {
                if left == 0 {
                    self.done = true;
                    return Ok(0);
                }
                let wanted = buffer
                    .len()
                    .min(usize::try_from(left).unwrap_or(usize::MAX));
                let count = self.reader.read(&mut buffer[..wanted])?;
                if count == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                self.framing = Framing::Length(left - count as u64);
                Ok(count)
            }
            Framing::Chunked => {
                if self.chunk_left == 0 {
                    let line =
                        read_line(&mut self.reader, 1024)?.ok_or(io::ErrorKind::UnexpectedEof)?;
                    let line = String::from_utf8_lossy(&line);
                    let size = line.split(';').next().unwrap_or_default().trim();
                    let size = u64::from_str_radix(size, 16)
                        .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
                    if size == 0 {
                        // Trailers, then the empty line that ends the body.
                        while read_line(&mut self.reader, MAX_HEAD_BYTES)?
                            .is_some_and(|line| !line.is_empty())
                        {}
                        self.done = true;
                        return Ok(0);
                    }
                    self.chunk_left = size;
                }
                let wanted = buffer
                    .len()
                    .min(usize::try_from(self.chunk_left).unwrap_or(usize::MAX));
                let count = self.reader.read(&mut buffer[..wanted])?;
                if count == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                self.chunk_left -= count as u64;
                if self.chunk_left == 0 {
                    read_line(&mut self.reader, 2)?;
                }
                Ok(count)
            }
        }
    }
}

/// One event of a Server-Sent Events stream.
#[derive(Debug, PartialEq, Eq)]
struct Event {
    kind: String,
    data: String,
}

/// The next event of an event stream, `None` at its end.
fn next_event(reader: &mut impl BufRead) -> io::Result<Option<Event>> {
    let mut kind = String::new();
    let mut data: Option<String> = None;
    loop {
        let Some(line) = read_line(reader, MAX_BODY_BYTES)? else {
            return Ok(None);
        };
        let line = String::from_utf8_lossy(&line);
        if line.is_empty() {
            if let Some(data) = data.take() {
                let kind = if kind.is_empty() {
                    "message".to_string()
                } else {
                    std::mem::take(&mut kind)
                };
                return Ok(Some(Event { kind, data }));
            }
            kind.clear();
            continue;
        }
        if line.starts_with(':') {
            continue;
        }
        let (field, value) = line.split_once(':').unwrap_or((&line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => kind = value.to_string(),
            "data" => {
                let data = data.get_or_insert_with(String::new);
                if !data.is_empty() {
                    data.push('\n');
                }
                if data.len() + value.len() > MAX_BODY_BYTES {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                data.push_str(value);
            }
            _ => {}
        }
    }
}

/// The messages a JSON text holds: one, or each of a batch.
fn parse_messages(text: &[u8]) -> Result<Vec<Value>, Stop> {
    match serde_json::from_slice::<Value>(text) {
        Ok(Value::Array(batch)) => Ok(batch),
        Ok(message) => Ok(vec![message]),
        Err(_) => Err(Stop::Invalid),
    }
}

/// What the thread that reads an `sse` stream hands the check.
enum Item {
    Endpoint(String),
    Message(Value),
    Invalid,
    Closed,
}

fn forward(mut reader: BufReader<Body>, sender: Sender<Item>) {
    loop {
        let items = match next_event(&mut reader) {
            Ok(Some(event)) if event.kind == "endpoint" => vec![Item::Endpoint(event.data)],
            Ok(Some(event)) if event.kind == "message" => {
                match parse_messages(event.data.as_bytes()) {
                    Ok(messages) => messages.into_iter().map(Item::Message).collect(),
                    Err(_) => vec![Item::Invalid],
                }
            }
            Ok(Some(_)) => continue,
            Ok(None) | Err(_) => {
                let _ = sender.send(Item::Closed);
                return;
            }
        };
        for item in items {
            if sender.send(item).is_err() {
                return;
            }
        }
    }
}

struct WebChannel<'a> {
    peer: &'a Peer,
    kind: Kind,
    /// Where messages are posted: the URL's path and query, or an `sse`
    /// server's endpoint.
    target: String,
    session_id: Option<String>,
    protocol_version: Option<String>,
    queue: VecDeque<Value>,
    /// The messages of an `sse` server's stream.
    stream: Option<Receiver<Item>>,
}

impl WebChannel<'_> {
    /// Opens an `sse` server's stream and waits until `until` for its
    /// endpoint; the stream is read until `last` at most.
    fn open_stream(&mut self, url: &Url, until: Instant, last: Instant) -> Result<(), Outcome> {
        let mut response = self
            .peer
            .request(
                "GET",
                &target(url),
                &[
                    ("Accept", "text/event-stream"),
                    ("Cache-Control", "no-cache"),
                ],
                &[],
                until,
            )
            .map_err(|stop| session::outcome(stop, Step::Connect))?;
        if !(200..300).contains(&response.status) {
            return Err(session::outcome(
                Stop::Status(response.status),
                Step::Connect,
            ));
        }
        if response.media_type() != "text/event-stream" {
            return Err(session::outcome(Stop::Invalid, Step::Endpoint));
        }
        response.body.reader.get_mut().until = last;
        let (sender, receiver) = mpsc::channel();
        let body = BufReader::new(response.body);
        thread::Builder::new()
            .name("mcp-check-sse".into())
            .spawn(move || forward(body, sender))
            .map_err(|_| Outcome::Unreachable {
                step: Step::Endpoint,
            })?;
        loop {
            let remaining = until.saturating_duration_since(Instant::now());
            let item = receiver
                .recv_timeout(remaining)
                .map_err(|error| match error {
                    RecvTimeoutError::Timeout => Outcome::TimedOut {
                        step: Step::Endpoint,
                    },
                    RecvTimeoutError::Disconnected => Outcome::Unreachable {
                        step: Step::Endpoint,
                    },
                })?;
            match item {
                Item::Endpoint(endpoint) => {
                    let Some(target) = endpoint_target(url, &endpoint) else {
                        return Err(session::outcome(Stop::Invalid, Step::Endpoint));
                    };
                    self.target = target;
                    self.stream = Some(receiver);
                    return Ok(());
                }
                Item::Message(message) => self.queue.push_back(message),
                Item::Invalid => return Err(session::outcome(Stop::Invalid, Step::Endpoint)),
                Item::Closed => {
                    return Err(Outcome::Unreachable {
                        step: Step::Endpoint,
                    })
                }
            }
        }
    }

    /// Ends an `http` server's session, if it named one, without waiting
    /// long for the answer.
    fn end_session(&mut self) {
        let Some(session_id) = self.session_id.take() else {
            return;
        };
        let mut headers = vec![("Mcp-Session-Id", session_id.as_str())];
        if let Some(version) = &self.protocol_version {
            headers.push(("MCP-Protocol-Version", version.as_str()));
        }
        let _ = self.peer.request(
            "DELETE",
            &self.target,
            &headers,
            &[],
            Instant::now() + END_SESSION_WAIT,
        );
    }
}

/// The path and query of an `sse` server's endpoint, when it is on the
/// stream's scheme, host and port.
fn endpoint_target(url: &Url, endpoint: &str) -> Option<String> {
    let endpoint = url.join(endpoint.trim()).ok()?;
    (endpoint.scheme() == url.scheme()
        && endpoint.host() == url.host()
        && endpoint.port_or_known_default() == url.port_or_known_default())
    .then(|| target(&endpoint))
}

impl Channel for WebChannel<'_> {
    fn send(&mut self, message: &Value, until: Instant) -> Result<(), Stop> {
        let body = serde_json::to_vec(message).map_err(|_| Stop::Invalid)?;
        let mut headers = vec![
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ];
        if let Some(session_id) = &self.session_id {
            headers.push(("Mcp-Session-Id", session_id.as_str()));
        }
        if let Some(version) = &self.protocol_version {
            headers.push(("MCP-Protocol-Version", version.as_str()));
        }
        let response = self
            .peer
            .request("POST", &self.target, &headers, &body, until)?;
        if !(200..300).contains(&response.status) {
            return Err(Stop::Status(response.status));
        }
        if self.kind == Kind::Sse {
            // The answer comes on the stream.
            return Ok(());
        }
        if self.session_id.is_none() {
            self.session_id = response
                .header("mcp-session-id")
                .filter(|id| {
                    !id.is_empty()
                        && id.len() <= MAX_SESSION_ID_BYTES
                        && id.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
                })
                .map(str::to_string);
        }
        let media_type = response.media_type();
        let mut body = response.body;
        match media_type.as_str() {
            "application/json" => {
                let mut text = Vec::new();
                (&mut body)
                    .take(MAX_BODY_BYTES as u64 + 1)
                    .read_to_end(&mut text)
                    .map_err(stop)?;
                if text.len() > MAX_BODY_BYTES {
                    return Err(Stop::Invalid);
                }
                if !text.trim_ascii().is_empty() {
                    self.queue.extend(parse_messages(&text)?);
                }
                Ok(())
            }
            "text/event-stream" => {
                // A request's stream ends with its answer; the stream is read
                // until then.
                let id = message.get("method").and(message.get("id"));
                let mut reader = BufReader::new(body);
                loop {
                    let Some(event) = next_event(&mut reader).map_err(stop)? else {
                        return match id {
                            Some(_) => Err(Stop::Invalid),
                            None => Ok(()),
                        };
                    };
                    if event.kind != "message" {
                        continue;
                    }
                    for received in parse_messages(event.data.as_bytes())? {
                        let answers = id.is_some()
                            && received.get("method").is_none()
                            && received.get("id") == id;
                        self.queue.push_back(received);
                        if answers {
                            return Ok(());
                        }
                    }
                }
            }
            _ => Ok(()),
        }
    }

    fn receive(&mut self, until: Instant) -> Result<Value, Stop> {
        loop {
            if let Some(message) = self.queue.pop_front() {
                return Ok(message);
            }
            let Some(stream) = &self.stream else {
                // An `http` server answers with the response to the request;
                // one that did not answer never will.
                return Err(Stop::Invalid);
            };
            let remaining = until.saturating_duration_since(Instant::now());
            match stream.recv_timeout(remaining) {
                Ok(Item::Message(message)) => self.queue.push_back(message),
                Ok(Item::Endpoint(_)) => {}
                Ok(Item::Invalid) => return Err(Stop::Invalid),
                Ok(Item::Closed) | Err(RecvTimeoutError::Disconnected) => {
                    return Err(Stop::Unreachable)
                }
                Err(RecvTimeoutError::Timeout) => return Err(Stop::TimedOut),
            }
        }
    }

    fn outcome(&mut self, stop: Stop, step: Step) -> Outcome {
        let reached = self.peer.connected.get();
        if !reached && matches!(stop, Stop::Unreachable | Stop::TimedOut) {
            return session::outcome(stop, Step::Connect);
        }
        session::outcome(stop, step)
    }

    fn opened(&mut self, protocol_version: &str) {
        if protocol_version
            .bytes()
            .all(|byte| (0x21..=0x7e).contains(&byte))
        {
            self.protocol_version = Some(protocol_version.to_string());
        }
    }
}
