//! A small HTTP/1.1 server on loopback for the stand-ins: one thread accepts, one thread serves
//! each connection, one request per connection. Every listener comes from
//! [`crate::loopback_listener`].
//!
//! A stand-in is a handler from a [`ReceivedRequest`] (and, for the stand-ins that read one, the
//! request's body) to an [`Answer`]. The server keeps every request it received so that a test
//! can assert what was sent, without the body, with the value of every credential header
//! ([`CREDENTIAL_HEADERS`]) reduced to its scheme and length, and with every query parameter's
//! value reduced to its length, so that no token or key it was sent is kept or shown (SEC-040).
//! The handler sees the request in that form too, and the body as it arrived.
//!
//! A server started with a [`Fault`] gives no answer a handler could: it plays a network that
//! fails after the connection was made (QA-032), by keeping every connection open without a word,
//! or by ending it in the middle of an answer.

use std::fmt;
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use firecraft_ports::http::CREDENTIAL_HEADERS;

/// The largest request head and body the server reads: above any request FireCraft sends to a
/// stand-in.
const MAX_REQUEST: usize = 1024 * 1024;
/// How long the server waits for a request to arrive in full.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the accepting thread looks whether the server was stopped.
const POLL: Duration = Duration::from_millis(5);

/// A request as a stand-in received it.
#[derive(Clone, PartialEq, Eq)]
pub struct ReceivedRequest {
    /// The method, as sent.
    pub method: String,
    /// The request target: the path and the query, or an absolute URL when a client sent one, as
    /// a client does to a proxy. Each query parameter keeps its name and has its value reduced
    /// to its length ([`reduce_query`]): a value can be a key or a token.
    pub target: String,
    /// The headers, names in lower case, in order. The value of every credential header
    /// ([`CREDENTIAL_HEADERS`]) is reduced to its scheme and length, such as `Bearer <40 bytes>`
    /// ([`reduce_credential`]).
    pub headers: Vec<(String, String)>,
    /// The length of the body.
    pub body_len: usize,
}

impl ReceivedRequest {
    /// The path of the target, without its query.
    #[must_use]
    pub fn path(&self) -> &str {
        let target = self.target.as_str();
        target.split_once('?').map_or(target, |(path, _)| path)
    }

    /// The value of the first header called `name` (lower case).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }
}

impl fmt::Debug for ReceivedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReceivedRequest")
            .field("method", &self.method)
            .field("target", &self.target)
            .field("headers", &self.headers)
            .field("body_len", &self.body_len)
            .finish()
    }
}

/// How a credential header is kept: the scheme and the length of the rest, or only the length
/// when the value has no scheme (an API key).
#[must_use]
pub fn reduce_credential(value: &str) -> String {
    match value.split_once(' ') {
        Some((scheme, rest)) => format!("{scheme} <{} bytes>", rest.len()),
        None => format!("<{} bytes>", value.len()),
    }
}

/// How a request target is kept: the path as it is, and each query parameter, separated by `&`
/// or `;`, with its name and the length of its value, such as `/a?alt=<4 bytes>&key=<39 bytes>`.
#[must_use]
pub fn reduce_query(target: &str) -> String {
    let Some((path, query)) = target.split_once('?') else {
        return target.to_owned();
    };
    let mut kept = format!("{path}?");
    for (index, parameter) in query.split(['&', ';']).enumerate() {
        if index > 0 {
            kept.push('&');
        }
        match parameter.split_once('=') {
            Some((name, value)) => kept.push_str(&format!("{name}=<{} bytes>", value.len())),
            None => kept.push_str(parameter),
        }
    }
    kept
}

/// A recorded answer.
#[derive(Clone, PartialEq, Eq)]
pub struct Answer {
    /// The status code.
    pub status: u16,
    /// Headers besides `content-length` and `connection`, which the server adds.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
    /// How long to wait before answering.
    pub delay: Duration,
    /// The register entry the answer was taken from (QA-057), such as `KC-262`.
    pub source: &'static str,
}

impl Answer {
    /// A JSON answer.
    #[must_use]
    pub fn json(status: u16, body: &str, source: &'static str) -> Self {
        Self {
            status,
            headers: vec![(
                "content-type".into(),
                "application/json; charset=utf-8".into(),
            )],
            body: body.as_bytes().to_vec(),
            delay: Duration::ZERO,
            source,
        }
    }

    /// The same answer with a further header.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// The same answer, given after `delay`.
    #[must_use]
    pub const fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

/// Shows the status, the header names, the body's length and the source: a recorded body can hold
/// a synthetic token.
impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Answer")
            .field("status", &self.status)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .field("body_len", &self.body.len())
            .field("source", &self.source)
            .finish()
    }
}

/// What a stand-in does with a request: it sees the request as recorded and its body, and
/// answers.
pub type Handler = dyn Fn(&ReceivedRequest, &[u8]) -> Answer + Send + Sync;

/// How a faulty server fails each request (QA-032).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// It accepts the connection, reads the request and then says nothing, keeping the
    /// connection open until the server is dropped: the client waits until its own limit.
    Silent,
    /// It reads the request, sends the head of a `200` answer that announces a longer body than
    /// it sends, sends part of that body, and closes the connection.
    EndsMidAnswer,
}

/// What the server does with one accepted connection.
type OnConnection = dyn Fn(TcpStream) + Send + Sync;

/// A running server. Dropping it stops it.
pub struct Server {
    address: SocketAddr,
    received: Arc<Mutex<Vec<ReceivedRequest>>>,
    /// The connections a [`Fault::Silent`] server keeps open, closed when it is dropped.
    held: Arc<Mutex<Vec<TcpStream>>>,
    stop: Arc<AtomicBool>,
    accepting: Option<JoinHandle<()>>,
}

impl Server {
    /// Starts a server on a loopback port of its own that answers every request with `handler`.
    ///
    /// # Errors
    ///
    /// The operating system's error when no loopback port can be bound.
    pub fn start(handler: Arc<Handler>) -> std::io::Result<Self> {
        Self::serve_on(crate::loopback_listener()?, handler)
    }

    /// Starts a server on a port of its own at `address`, an address of the loopback range other
    /// than `127.0.0.1` ([`crate::loopback_listener_at`]), which plays a host of another machine.
    ///
    /// # Errors
    ///
    /// As [`crate::loopback_listener_at`].
    pub fn start_at(address: std::net::Ipv4Addr, handler: Arc<Handler>) -> std::io::Result<Self> {
        Self::serve_on(crate::loopback_listener_at(address)?, handler)
    }

    /// Starts a server on a loopback port of its own that fails every request as `fault` says.
    ///
    /// # Errors
    ///
    /// The operating system's error when no loopback port can be bound.
    pub fn start_faulty(fault: Fault) -> std::io::Result<Self> {
        let received = Arc::new(Mutex::new(Vec::new()));
        let held = Arc::new(Mutex::new(Vec::new()));
        let on_connection: Arc<OnConnection> = {
            let received = Arc::clone(&received);
            let held = Arc::clone(&held);
            Arc::new(move |stream| fail(stream, fault, &received, &held))
        };
        Self::accept_on(crate::loopback_listener()?, received, held, on_connection)
    }

    fn serve_on(listener: std::net::TcpListener, handler: Arc<Handler>) -> std::io::Result<Self> {
        let received = Arc::new(Mutex::new(Vec::new()));
        let on_connection: Arc<OnConnection> = {
            let received = Arc::clone(&received);
            Arc::new(move |stream| serve(stream, &*handler, &received))
        };
        Self::accept_on(
            listener,
            received,
            Arc::new(Mutex::new(Vec::new())),
            on_connection,
        )
    }

    fn accept_on(
        listener: std::net::TcpListener,
        received: Arc<Mutex<Vec<ReceivedRequest>>>,
        held: Arc<Mutex<Vec<TcpStream>>>,
        on_connection: Arc<OnConnection>,
    ) -> std::io::Result<Self> {
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let accepting = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let on_connection = Arc::clone(&on_connection);
                            std::thread::spawn(move || on_connection(stream));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(POLL);
                        }
                        Err(_) => return,
                    }
                }
            })
        };
        Ok(Self {
            address,
            received,
            held,
            stop,
            accepting: Some(accepting),
        })
    }

    /// The loopback address the server listens on.
    #[must_use]
    pub const fn address(&self) -> SocketAddr {
        self.address
    }

    /// Every request received so far, in the order they were read.
    #[must_use]
    pub fn received(&self) -> Vec<ReceivedRequest> {
        self.received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Server")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

/// Reads one request, records it, answers it and closes the connection.
fn serve(mut stream: TcpStream, handler: &Handler, received: &Mutex<Vec<ReceivedRequest>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let Some((request, body)) = read_request(&mut stream) else {
        return;
    };
    received
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(request.clone());
    let answer = handler(&request, &body);
    if !answer.delay.is_zero() {
        std::thread::sleep(answer.delay);
    }
    let mut head = format!("HTTP/1.1 {} Stand-in\r\n", answer.status);
    for (name, value) in &answer.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "content-length: {}\r\nconnection: close\r\n\r\n",
        answer.body.len()
    ));
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&answer.body);
    let _ = stream.flush();
}

/// Reads one request, records it, and fails it as `fault` says.
fn fail(
    mut stream: TcpStream,
    fault: Fault,
    received: &Mutex<Vec<ReceivedRequest>>,
    held: &Mutex<Vec<TcpStream>>,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let Some((request, _)) = read_request(&mut stream) else {
        return;
    };
    received
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(request);
    match fault {
        Fault::Silent => held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(stream),
        Fault::EndsMidAnswer => {
            let body = b"{\"results\": [{\"projectId\": \"demo-";
            let head = "HTTP/1.1 200 Stand-in\r\ncontent-type: application/json; charset=utf-8\r\n\
                        content-length: 4096\r\nconnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body);
            let _ = stream.flush();
            // Dropped here: the connection ends with most of the announced body missing.
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<(ReceivedRequest, Vec<u8>)> {
    let mut raw = Vec::new();
    let mut buffer = [0_u8; 8192];
    let end = loop {
        if let Some(at) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
            break at.checked_add(4)?;
        }
        if raw.len() > MAX_REQUEST {
            return None;
        }
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        raw.extend_from_slice(buffer.get(..read)?);
    };
    let head = std::str::from_utf8(raw.get(..end)?).ok()?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let target = reduce_query(first.next()?);
    let mut headers = Vec::new();
    let mut length = 0_usize;
    for line in lines.filter(|line| !line.is_empty()) {
        let (name, value) = line.split_once(':')?;
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if name == "content-length" {
            length = value.parse().ok()?;
        }
        let kept = if CREDENTIAL_HEADERS.contains(&name.as_str()) {
            reduce_credential(value)
        } else {
            value.to_owned()
        };
        headers.push((name, kept));
    }
    if length > MAX_REQUEST {
        return None;
    }
    let mut body = raw.get(end..)?.to_vec();
    while body.len() < length {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(buffer.get(..read)?);
    }
    body.truncate(length);
    let request = ReceivedRequest {
        method,
        target,
        headers,
        body_len: body.len(),
    };
    Some((request, body))
}
