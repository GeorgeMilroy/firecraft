//! The web smoke test harness (QA-053): the finished web build served from loopback, and a
//! browser driven through a WebDriver that is already installed.
//!
//! `cargo xtask wasm smoke` runs the tests in `tests/web.rs` with the `web` nextest profile. It
//! verifies the build first, finds the driver (from `CHROMEWEBDRIVER`, `EDGEWEBDRIVER`,
//! `GECKOWEBDRIVER` or `PATH`; none is ever downloaded) and passes both to the tests through
//! [`DIST_VARIABLE`] and [`DRIVER_VARIABLE`]. Without a driver it reports that the tests did not
//! run, and does not start them.
//!
//! The server sends the page's own policy as a header too, with a `report-uri` that points back
//! to it: a violation is then reported to the test, with no script in the page, which is the one
//! channel that reports every violation (KC-207). The header carries no `frame-ancestors`, so
//! that the framing test shows the app's own refusal (SEC-075) rather than the browser's.
//!
//! WebDriver is JSON over HTTP, and the driver listens on loopback, so the client here is a few
//! requests written with the standard library: the commands used are new session, navigate,
//! execute script, switch to frame and delete session.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256, Sha384};

/// The texts the page shows, as the app writes them, so that a test compares the page with them.
pub use firecraft_ui::app::page as texts;

/// The finished build directory (`apps/firecraft-web/dist`), as an absolute path.
pub const DIST_VARIABLE: &str = "FIRECRAFT_WEB_DIST";
/// The WebDriver program to start.
pub const DRIVER_VARIABLE: &str = "FIRECRAFT_WEBDRIVER";

/// The path the policy's violation reports are sent to.
pub const REPORT_PATH: &str = "/csp-report";
/// The start mark the app sets on the root element (`crates/platform-web/src/page.rs`).
pub const STARTED: &str = "data-fc-started";
/// The marks of a page that did not start: refused in a frame, failed, or crashed.
pub const REFUSED: &str = "data-fc-refused";
pub const NOT_STARTED: &[&str] = &[REFUSED, "data-fc-failed", "data-fc-crashed"];

/// How long the app may take to start: a software renderer on a shared runner is slow.
pub const START_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a test waits after the start for reports and requests that come late.
pub const SETTLE: Duration = Duration::from_secs(2);

const POLICY_ELEMENT: &str = "<meta http-equiv=\"Content-Security-Policy\" content=\"";
const MAX_REQUEST: usize = 1024 * 1024;

/// The build directory and the driver, from the environment `cargo xtask wasm smoke` sets.
pub fn environment() -> Result<(PathBuf, PathBuf), String> {
    let read = |name: &str| {
        std::env::var_os(name).map(PathBuf::from).ok_or_else(|| {
            format!(
                "{name} is not set: run the web smoke tests with `cargo xtask wasm smoke`, which \
                 finds an installed WebDriver and the finished build"
            )
        })
    };
    Ok((read(DIST_VARIABLE)?, read(DRIVER_VARIABLE)?))
}

/// A request the server answered, with what it sent.
#[derive(Debug, Clone)]
pub struct Served {
    pub method: String,
    pub path: String,
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Default)]
struct Log {
    served: Vec<Served>,
    reports: Vec<String>,
}

/// What a server answers.
#[derive(Clone)]
enum Content {
    /// The build directory's files, with the policy header.
    Build {
        files: Arc<BTreeMap<String, Vec<u8>>>,
        policy: String,
    },
    /// One page that frames `url`.
    Framer { url: String },
}

/// A static server on `127.0.0.1` and a free port, stopped when dropped.
pub struct Server {
    address: SocketAddr,
    log: Arc<Mutex<Log>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Serves the build directory `dist`.
    pub fn build(dist: &Path) -> Result<Self, String> {
        let mut files = BTreeMap::new();
        let entries = std::fs::read_dir(dist)
            .map_err(|error| format!("cannot read {}: {error}", dist.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("cannot read the build: {error}"))?;
            let bytes = std::fs::read(entry.path())
                .map_err(|error| format!("cannot read {}: {error}", entry.path().display()))?;
            files.insert(entry.file_name().to_string_lossy().into_owned(), bytes);
        }
        let page = files
            .get("index.html")
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .ok_or("the build has no index.html")?;
        let policy = page
            .split_once(POLICY_ELEMENT)
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(policy, _)| policy.to_owned())
            .ok_or("the page has no content security policy")?;
        Self::start(Content::Build {
            files: Arc::new(files),
            policy: format!("{policy}; report-uri {REPORT_PATH}"),
        })
    }

    /// Serves one page that frames `url`.
    pub fn framer(url: &str) -> Result<Self, String> {
        Self::start(Content::Framer {
            url: url.to_owned(),
        })
    }

    fn start(content: Content) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|error| format!("cannot listen on loopback: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("cannot read the server's address: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("cannot configure the server: {error}"))?;
        let log = Arc::new(Mutex::new(Log::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (log, stop) = (Arc::clone(&log), Arc::clone(&stop));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let (log, content) = (Arc::clone(&log), content.clone());
                            std::thread::spawn(move || answer(stream, &content, &log));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
            })
        };
        Ok(Self {
            address,
            log,
            stop,
            thread: Some(thread),
        })
    }

    /// `http://127.0.0.1:<port>/`.
    pub fn url(&self) -> String {
        format!("http://{}/", self.address)
    }

    /// `http://127.0.0.1:<port>`, as the page's `location.origin` gives it.
    pub fn origin(&self) -> String {
        format!("http://{}", self.address)
    }

    pub fn served(&self) -> Vec<Served> {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .served
            .clone()
    }

    /// The violation reports received, as their bodies.
    pub fn reports(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reports
            .clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reads one HTTP request: the method, the path and the body.
fn read_request(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 8192];
    let header_end = loop {
        if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        let read = stream.read(&mut chunk).ok().filter(|read| *read > 0)?;
        buffer.extend_from_slice(chunk.get(..read)?);
        if buffer.len() > MAX_REQUEST {
            return None;
        }
    };
    let head = String::from_utf8_lossy(buffer.get(..header_end)?).into_owned();
    let mut lines = head.lines();
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_owned();
    let path = request_line.next()?.to_owned();
    let length: usize = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or(0)
        .min(MAX_REQUEST);
    let mut body = buffer.get(header_end.saturating_add(4)..)?.to_vec();
    while body.len() < length {
        let read = stream.read(&mut chunk).ok().filter(|read| *read > 0)?;
        body.extend_from_slice(chunk.get(..read)?);
    }
    Some((method, path, body))
}

fn answer(mut stream: TcpStream, content: &Content, log: &Mutex<Log>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Some((method, path, body)) = read_request(&mut stream) else {
        return;
    };
    let path_only = path.split(['?', '#']).next().unwrap_or("/").to_owned();
    let mut headers: Vec<(&str, String)> = vec![("Cache-Control", String::from("no-store"))];
    let (status, response) = match content {
        Content::Build { files, policy } => {
            headers.push(("Content-Security-Policy", policy.clone()));
            if method == "POST" && path_only == REPORT_PATH {
                log.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .reports
                    .push(String::from_utf8_lossy(&body).into_owned());
                (204, Vec::new())
            } else {
                let name = match path_only.trim_start_matches('/') {
                    "" => "index.html",
                    name => name,
                };
                match files.get(name).filter(|_| method == "GET") {
                    Some(bytes) => {
                        let kind = match name.rsplit_once('.').map(|(_, extension)| extension) {
                            Some("html") => "text/html; charset=utf-8",
                            Some("js") => "text/javascript",
                            Some("wasm") => "application/wasm",
                            _ => "application/octet-stream",
                        };
                        headers.push(("Content-Type", String::from(kind)));
                        (200, bytes.clone())
                    }
                    None => (404, Vec::new()),
                }
            }
        }
        Content::Framer { url } => {
            headers.push(("Content-Type", String::from("text/html; charset=utf-8")));
            let page = format!(
                "<!DOCTYPE html><html><head><title>frame</title></head><body>\
                 <iframe src=\"{url}\" width=\"800\" height=\"600\"></iframe></body></html>"
            );
            (200, page.into_bytes())
        }
    };
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        if status == 200 { "OK" } else { "Other" },
        response.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&response);
    log.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .served
        .push(Served {
            method,
            path,
            status,
            body: response,
        });
}

/// SHA-256 in base64, as a policy source names it.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `sha384-<base64>`, as an integrity attribute holds it.
pub fn integrity(bytes: &[u8]) -> String {
    format!("sha384-{}", BASE64.encode(Sha384::digest(bytes)))
}

/// The browser a driver drives, from the driver's program name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Chrome,
    Edge,
    Firefox,
}

impl Kind {
    fn of(driver: &Path) -> Self {
        let name = driver
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if name.starts_with("geckodriver") {
            Self::Firefox
        } else if name.starts_with("msedgedriver") {
            Self::Edge
        } else {
            Self::Chrome
        }
    }

    fn capabilities(self) -> Value {
        // Headless, with the software renderer allowed: a runner has no GPU, and Chromium no
        // longer falls back to it for WebGL unless told to.
        let chromium = json!({
            "args": [
                "--headless=new",
                "--enable-unsafe-swiftshader",
                "--window-size=1024,768",
                "--no-first-run",
            ]
        });
        match self {
            Self::Chrome => json!({ "browserName": "chrome", "goog:chromeOptions": chromium }),
            Self::Edge => json!({ "browserName": "MicrosoftEdge", "ms:edgeOptions": chromium }),
            Self::Firefox => json!({
                "browserName": "firefox",
                "moz:firefoxOptions": { "args": ["-headless"] }
            }),
        }
    }
}

/// A WebDriver process started by the test, and one browser session in it. Dropping it ends the
/// session and stops the driver, by its process handle.
pub struct Browser {
    driver: Child,
    port: u16,
    session: String,
}

impl Browser {
    pub fn start(driver_path: &Path) -> Result<Self, String> {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.local_addr())
            .map(|address| address.port())
            .map_err(|error| format!("cannot find a free port: {error}"))?;
        let kind = Kind::of(driver_path);
        let mut command = Command::new(driver_path);
        match kind {
            Kind::Firefox => command.args(["--host", "127.0.0.1", "--port", &port.to_string()]),
            Kind::Chrome | Kind::Edge => command.arg(format!("--port={port}")),
        };
        let driver = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("cannot start {}: {error}", driver_path.display()))?;
        let mut browser = Self {
            driver,
            port,
            session: String::new(),
        };
        let deadline = Instant::now().checked_add(Duration::from_secs(30));
        loop {
            let ready = browser
                .call("GET", "/status", None)
                .is_ok_and(|status| status.get("ready").and_then(Value::as_bool) != Some(false));
            if ready {
                break;
            }
            if deadline.is_none_or(|deadline| Instant::now() > deadline) {
                return Err(format!("{} did not become ready", driver_path.display()));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let created = browser.call(
            "POST",
            "/session",
            Some(json!({ "capabilities": { "alwaysMatch": kind.capabilities() } })),
        )?;
        browser.session = created
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or("the driver returned no session")?
            .to_owned();
        Ok(browser)
    }

    pub fn goto(&self, url: &str) -> Result<(), String> {
        self.command("POST", "url", Some(json!({ "url": url })))
            .map(|_| ())
    }

    /// Runs `script` (a function body) in the current frame and returns its result.
    pub fn execute(&self, script: &str) -> Result<Value, String> {
        self.command(
            "POST",
            "execute/sync",
            Some(json!({ "script": script, "args": [] })),
        )
    }

    /// Switches to the first frame of the page, or back to the top with `None`.
    pub fn frame(&self, index: Option<u16>) -> Result<(), String> {
        self.command("POST", "frame", Some(json!({ "id": index })))
            .map(|_| ())
    }

    /// The attributes of the root element.
    pub fn marks(&self) -> Result<Vec<String>, String> {
        let value = self.execute("return document.documentElement.getAttributeNames();")?;
        Ok(value
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Waits until the root element carries the start mark or a mark that it did not start, and
    /// returns its marks.
    pub fn wait_for_outcome(&self, timeout: Duration) -> Result<Vec<String>, String> {
        let deadline = Instant::now().checked_add(timeout);
        loop {
            let marks = self.marks()?;
            let decided = marks
                .iter()
                .any(|mark| mark == STARTED || NOT_STARTED.contains(&mark.as_str()));
            if decided || deadline.is_none_or(|deadline| Instant::now() > deadline) {
                return Ok(marks);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn command(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        self.call(method, &format!("/session/{}/{path}", self.session), body)
    }

    /// One WebDriver request; the `value` of the answer, or the driver's error.
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        #[expect(
            clippy::disallowed_methods,
            reason = "the WebDriver this test started listens on loopback; this is test \
                      tooling, not an egress path of the app"
        )]
        let mut stream = TcpStream::connect(address)
            .map_err(|error| format!("cannot reach the WebDriver: {error}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
        let body = body.map(|body| body.to_string()).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json; \
             charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.port,
            body.len()
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|error| format!("cannot write to the WebDriver: {error}"))?;
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .map_err(|error| format!("cannot read from the WebDriver: {error}"))?;
        let split = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .ok_or("the WebDriver's answer has no header end")?;
        let head = String::from_utf8_lossy(response.get(..split).unwrap_or_default());
        let raw = response.get(split.saturating_add(4)..).unwrap_or_default();
        let chunked = head.lines().any(|line| {
            line.to_ascii_lowercase()
                .starts_with("transfer-encoding: chunked")
        });
        let payload = if chunked { dechunk(raw) } else { raw.to_vec() };
        let answer: Value = serde_json::from_slice(&payload)
            .map_err(|error| format!("the WebDriver's answer is not JSON: {error}"))?;
        let value = answer.get("value").cloned().unwrap_or(Value::Null);
        match value.get("error").and_then(Value::as_str) {
            Some(error) => Err(format!(
                "WebDriver {method} {path}: {error}: {}",
                value.get("message").and_then(Value::as_str).unwrap_or("")
            )),
            None => Ok(value),
        }
    }
}

/// Decodes a chunked HTTP body.
fn dechunk(mut raw: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    while let Some(line_end) = raw.windows(2).position(|window| window == b"\r\n") {
        let size = std::str::from_utf8(raw.get(..line_end).unwrap_or_default())
            .ok()
            .and_then(|line| usize::from_str_radix(line.split(';').next()?.trim(), 16).ok())
            .unwrap_or(0);
        let start = line_end.saturating_add(2);
        let end = start.saturating_add(size);
        if size == 0 {
            break;
        }
        body.extend_from_slice(raw.get(start..end).unwrap_or_default());
        raw = raw.get(end.saturating_add(2)..).unwrap_or_default();
    }
    body
}

impl Drop for Browser {
    fn drop(&mut self) {
        if !self.session.is_empty() {
            let _ = self.call("DELETE", &format!("/session/{}", self.session), None);
        }
        let _ = self.driver.kill();
        let _ = self.driver.wait();
    }
}
