//! The web smoke test harness (QA-053): the finished web build served from loopback, and a
//! browser driven through a WebDriver that is already installed.
//!
//! `cargo xtask wasm smoke` runs the tests in `tests/web.rs` with the `web` nextest profile. It
//! verifies the build first, finds the driver (from `CHROMEWEBDRIVER`, `EDGEWEBDRIVER`,
//! `GECKOWEBDRIVER` or `PATH`, or for the browser `--browser` names; none is ever downloaded) and
//! passes the build directory, the driver, its browser and the page's policy to the tests (see
//! [`Environment`]). Without a driver it reports that the tests did not run, and does not start
//! them.
//!
//! ## The server
//!
//! The page's policy is enforced by the page alone: the server sends it again only as a
//! report-only header, with a `report-uri` that points back to the server, so that a violation is
//! reported to the test with no script in the page, the one channel that reports every violation
//! (KC-207). The policy comes from `cargo xtask wasm`, which reads it from the page with the same
//! tokenizer that verified it; the server never looks for it in the page itself. The header
//! carries no `frame-ancestors`, so that the framing test shows the app's own refusal (SEC-075).
//! A test can also have the build served with the enforced header policy of the web archive's
//! samples, which admits the app's script and its tab icon by their exact URLs (KC-107); with
//! every header those samples carry, for each path as they give it ([`crate::hosting`], the code
//! the samples are written from); with a changed module or script; with the page's preload link
//! taken out, so that only the import map checks the script; or with extra files. A request for
//! anything else, such as the `/favicon.ico` a browser asks for when a page links no icon, is
//! answered 404 and recorded with the rest (see [`Server::served`]).
//!
//! The server reads at most [`MAX_REQUEST`] bytes of a request, answers each connection on a
//! thread of its own up to [`MAX_CONNECTIONS`] at a time (the rest one by one on the accepting
//! thread), and closes every connection after one answer.
//!
//! ## The browser
//!
//! WebDriver is JSON over HTTP on loopback, so the client here is a few requests written with the
//! standard library. The browser starts headless, or with a window when [`HEADED_VARIABLE`] says
//! the tests run on a display (as under `xvfb-run`, which Firefox on Linux needs for WebGL). A
//! test can also withhold every graphics interface ([`Graphics::Withheld`]). Each answer is read by its `Content-Length` or its chunks, never by waiting
//! for the driver to close the connection. Every wait is bounded, and a test's waits together by
//! [`TEST_BUDGET`], which stays under the four minutes after which nextest ends a test of the
//! `web` profile. A Chromium driver passes on the browser's own log (`--enable-chrome-logs`);
//! the driver's standard output and error are read through pipes into memory (the last
//! [`OUTPUT_TAIL`] bytes), which needs no temporary directory, and a driver that exits is noticed
//! at once. Every error starts with the step that failed and its cause (connection refused, time
//! out, or the answer's first bytes), then the driver's state (running, or its exit status, and
//! how often it was started) and its last [`OUTPUT_LINES`] lines, so that a failure in continuous
//! integration names its cause in its first lines.
//!
//! ## Safari
//!
//! Safari is driven only when `--browser safari` names it, through `safaridriver`, which macOS
//! ships at `/usr/bin/safaridriver` and which the runner image has enabled; no variable names its
//! directory. What is known of it, and what the first run in continuous integration is to show:
//!
//! - It takes its port as `--port <n>` ([`Kind::driver_arguments`]); a driver that refuses the
//!   argument exits, and the failure shows its command line and its last output.
//! - It admits one WebDriver session at a time, so `cargo xtask wasm smoke` runs the Safari tests
//!   one after another, and each test ends its session and its driver when it ends
//!   ([`Kind::one_session_at_a_time`]). A refused session says that a session may still be open.
//! - It has no headless mode and takes no browser arguments or preferences through WebDriver, so
//!   its window is always shown and graphics cannot be withheld from it ([`cannot`]): a test that
//!   needs that is not applicable there, refuses to pass, and is left out of the Safari run by
//!   name, with a notice that says so.
//! - Its user agent gives its version after `Version/` ([`major_version`]).
//! - The form of its violation reports is read by [`violation`], which names the form it found.
//!
//! What each run saw (the browser and its version from the session, the user agent, and whether
//! a WebGL 2 context was made) is written to the file [`OBSERVED_VARIABLE`] names, which `cargo
//! xtask wasm smoke` repeats as a notice, so that a passing run leaves a public record too.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256, Sha384};

use crate::hosting::{self, Origin, Rule};

/// The texts the page shows, as the app writes them, so that a test compares the page with them.
pub use firecraft_ui_core::app::page as texts;

/// The finished build directory (`apps/firecraft-web/dist`), as an absolute path.
pub const DIST_VARIABLE: &str = "FIRECRAFT_WEB_DIST";
/// The WebDriver program to start.
pub const DRIVER_VARIABLE: &str = "FIRECRAFT_WEBDRIVER";
/// The browser the driver drives: `chrome`, `edge`, `firefox` or `safari`.
pub const BROWSER_VARIABLE: &str = "FIRECRAFT_WEB_BROWSER";
/// A file to which the tests append what they observed of the browser, one line each, for
/// `cargo xtask wasm smoke` to repeat as a public notice. Unset, nothing is written.
pub const OBSERVED_VARIABLE: &str = "FIRECRAFT_WEB_OBSERVED";
/// The page's content security policy, as `cargo xtask wasm` read it from the verified page.
pub const POLICY_VARIABLE: &str = "FIRECRAFT_WEB_POLICY";
/// Set to `1` when the tests run on a display (such as `xvfb-run`): the browser then starts with
/// a window instead of headless. Headless Firefox on Linux offers no WebGL (Mozilla bug 1375585:
/// its graphics probe needs an X display, and without one WebGL 2 is blocked).
pub const HEADED_VARIABLE: &str = "FIRECRAFT_WEB_HEADED";

/// The path the policy's violation reports are sent to.
pub const REPORT_PATH: &str = "/csp-report";
/// The start mark the app sets on the root element (`crates/platform-web/src/page.rs`).
pub const STARTED: &str = "data-fc-started";
/// The marks of a page that did not start: refused in a frame, failed, or crashed. The loader
/// sets the failed mark too, when the app's files cannot be loaded (`xtask/src/web/dist.rs`).
pub const REFUSED: &str = "data-fc-refused";
pub const FAILED: &str = "data-fc-failed";
pub const NOT_STARTED: &[&str] = &[REFUSED, FAILED, "data-fc-crashed"];
/// The `id` of the page's static message, shown when the app's files cannot be loaded.
pub const UNAVAILABLE_ID: &str = "fc-unavailable";
/// The `id` of the status paragraph, which holds the app's own message when it cannot start.
pub const STATUS_ID: &str = "fc-status";
/// Where the loader keeps why loading failed (`xtask/src/web/dist.rs`).
pub const LOAD_ERROR: &str = "data-fc-load-error";

/// What one test may spend waiting, in all: under the 240 s after which nextest's `web` profile
/// ends a test (`.config/nextest.toml`), with room for the server and the test's own work.
pub const TEST_BUDGET: Duration = Duration::from_secs(200);
/// How long the app may take to start: a software renderer on a shared runner is slow.
pub const START_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a test waits after the start for reports and requests that come late.
pub const SETTLE: Duration = Duration::from_secs(2);
/// How long the driver may take to answer its status after it starts.
const DRIVER_READY: Duration = Duration::from_secs(20);
/// How long one request for the driver's status may take.
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the driver may take to start the browser: the first start on a runner is slow.
const SESSION_TIMEOUT: Duration = Duration::from_secs(60);
/// How long any other WebDriver command may take. The page load and script timeouts the session
/// is given are shorter, so that the driver answers first.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(40);
const PAGE_LOAD_MS: u64 = 30_000;
const SCRIPT_MS: u64 = 20_000;
/// How long ending the session may take before the driver is stopped anyway.
const DELETE_TIMEOUT: Duration = Duration::from_secs(5);
/// The same for Safari, which admits one session at a time: a session left open would refuse the
/// next test's, so ending it may take longer.
const SAFARI_DELETE_TIMEOUT: Duration = Duration::from_secs(15);
/// How often a driver is started on a new port when it exits at once (a port taken between
/// choosing it and the driver's start).
const DRIVER_ATTEMPTS: usize = 3;

/// The most the server reads of one request, head and body.
pub const MAX_REQUEST: usize = 1024 * 1024;
/// The most the client reads of one WebDriver answer.
pub const MAX_ANSWER: usize = 16 * 1024 * 1024;
/// The most read of the head of a request or an answer.
const MAX_HEAD: usize = 64 * 1024;
/// How many connections the server answers on threads of their own at once.
pub const MAX_CONNECTIONS: usize = 32;
/// How many requests the server records.
const MAX_RECORDED: usize = 10_000;
/// How much of the driver's output is kept.
pub const OUTPUT_TAIL: usize = 64 * 1024;
/// How many of its last lines a failure shows.
pub const OUTPUT_LINES: usize = 20;

/// What `cargo xtask wasm smoke` passes to the tests.
#[derive(Debug, Clone)]
pub struct Environment {
    pub dist: PathBuf,
    pub driver: PathBuf,
    pub kind: Kind,
    pub policy: String,
    /// Whether the browser has a display to start on ([`HEADED_VARIABLE`]).
    pub headed: bool,
}

/// The environment `cargo xtask wasm smoke` sets.
pub fn environment() -> Result<Environment, String> {
    let read = |name: &str| {
        std::env::var_os(name).ok_or_else(|| {
            format!(
                "{name} is not set: run the web smoke tests with `cargo xtask wasm smoke`, which \
                 finds an installed WebDriver and the finished build"
            )
        })
    };
    let dist = PathBuf::from(read(DIST_VARIABLE)?);
    let driver = PathBuf::from(read(DRIVER_VARIABLE)?);
    let kind = match std::env::var(BROWSER_VARIABLE) {
        Ok(name) => Kind::named(&name)?,
        Err(_) => Kind::of(&driver),
    };
    let policy = read(POLICY_VARIABLE)?
        .into_string()
        .map_err(|_| format!("{POLICY_VARIABLE} is not UTF-8"))?;
    let headed = std::env::var(HEADED_VARIABLE).is_ok_and(|value| value == "1");
    Ok(Environment {
        dist,
        driver,
        kind,
        policy,
        headed,
    })
}

/// Appends `line` to the file [`OBSERVED_VARIABLE`] names, if it is set: what a test saw of the
/// browser, for the public notice of the run. Line breaks in `line` become spaces.
pub fn observe(line: &str) -> Result<(), String> {
    let Some(path) = std::env::var_os(OBSERVED_VARIABLE) else {
        return Ok(());
    };
    let path = PathBuf::from(path);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    // One write per line, so that tests running side by side do not interleave within a line.
    let text = format!("{}\n", line.replace(['\r', '\n'], " "));
    file.write_all(text.as_bytes())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// A request the server answered, with what it sent.
#[derive(Debug, Clone)]
pub struct Served {
    pub method: String,
    pub path: String,
    pub status: u16,
    pub body: Vec<u8>,
}

/// A violation report the server received: the content type it was sent with, and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub content_type: String,
    pub body: String,
}

#[derive(Default)]
struct Log {
    served: Vec<Served>,
    reports: Vec<Report>,
}

/// How the server serves the build.
#[derive(Debug, Clone, Default)]
pub struct Setup {
    /// Also send the enforced policy of the archive's samples, made by the same code for the
    /// server's origin: it admits the app's script and its icon by their exact URLs, has no
    /// `'self'` in `script-src` or `img-src` (KC-107), and has `frame-ancestors 'none'`. Violations
    /// of it are reported to the server.
    pub strict_header: bool,
    /// Send every header the archive's samples give each path, as they give them: the policy
    /// above (enforced exactly as written there, with a report-only copy that reports to the
    /// server), the other headers of REL-032, the caching, and the module's content type.
    pub hosted: bool,
    /// Serve the page without its modulepreload link, so that only the import map gives the
    /// script its integrity value. Nothing inline changes, so the policy's hashes still match.
    pub without_preload: bool,
    /// Serve the module with a custom section appended: still a valid module, with other bytes.
    pub tampered_module: bool,
    /// Serve the script with a line appended: still valid JavaScript, with other bytes.
    pub tampered_script: bool,
    /// More files, by path without the leading `/`.
    pub extra: Vec<(String, Vec<u8>)>,
}

/// What a server answers.
#[derive(Clone)]
enum Content {
    /// The build directory's files, with the policy headers for every answer, and the header
    /// rules of the archive's samples.
    Build {
        files: Arc<BTreeMap<String, Vec<u8>>>,
        headers: Vec<(String, String)>,
        rules: Vec<Rule>,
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

/// The name of the build's one file whose name ends with `suffix`: its script (`.js`) or its
/// tab icon (`.png`).
pub fn only_file(files: &BTreeMap<String, Vec<u8>>, suffix: &str) -> Result<String, String> {
    let found: Vec<&String> = files.keys().filter(|name| name.ends_with(suffix)).collect();
    match found.as_slice() {
        [name] => Ok((*name).clone()),
        _ => Err(format!(
            "the build must hold one file named `*{suffix}`; it holds {found:?}"
        )),
    }
}

/// `module` with a custom section appended (id 0, 4 bytes: the name `fcx`), which a browser
/// still compiles: a change only an integrity check can catch.
pub fn tampered(module: &[u8]) -> Vec<u8> {
    let mut changed = module.to_vec();
    changed.extend_from_slice(&[0, 4, 3, b'f', b'c', b'x']);
    changed
}

/// `script` with a comment line appended: still valid JavaScript, which only an integrity check
/// can tell from the original.
pub fn tampered_script(script: &[u8]) -> Vec<u8> {
    let mut changed = script.to_vec();
    changed.extend_from_slice(b"\n// changed\n");
    changed
}

/// `page` without the modulepreload link of `script`, and the line it stands on: the one link
/// that gives the script its integrity value besides the import map. Fails unless the page holds
/// that link exactly once, as `cargo xtask wasm` writes it.
pub fn without_preload(page: &[u8], script: &str) -> Result<Vec<u8>, String> {
    let page = std::str::from_utf8(page).map_err(|_| String::from("the page is not UTF-8"))?;
    let start = format!("<link rel=\"modulepreload\" href=\"/{script}\"");
    let found: Vec<usize> = page.match_indices(&start).map(|(at, _)| at).collect();
    let [at] = found.as_slice() else {
        return Err(format!(
            "the page must hold one modulepreload link for /{script}; it holds {}",
            found.len()
        ));
    };
    let rest = page.get(*at..).unwrap_or_default();
    let end = rest
        .find(">\n")
        .ok_or("the modulepreload link does not end its line")?
        .saturating_add(2);
    let mut changed = page.get(..*at).unwrap_or_default().to_owned();
    changed.push_str(rest.get(end..).unwrap_or_default());
    Ok(changed.into_bytes())
}

/// The headers of an answer to a request for `path` of the build: those the header `rules` give
/// the path, then `fixed`, which every answer carries; then `Cache-Control: no-store` and the
/// route's content type, unless the rules gave either. The rules' headers are sent as they are.
pub fn response_headers(
    rules: &[Rule],
    fixed: &[(String, String)],
    path: &str,
    content_type: Option<&str>,
) -> Vec<(String, String)> {
    let mut headers = hosting::headers_for(rules, path);
    headers.extend(fixed.iter().cloned());
    let has = |headers: &[(String, String)], name: &str| {
        headers
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case(name))
    };
    if !has(&headers, "Cache-Control") {
        headers.push((String::from("Cache-Control"), String::from("no-store")));
    }
    if let Some(content_type) = content_type
        && !has(&headers, "Content-Type")
    {
        headers.push((String::from("Content-Type"), content_type.to_owned()));
    }
    headers
}

/// A browser feature a smoke test relies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    /// Trusted Types (KC-232).
    TrustedTypes,
    /// The `integrity` key of an import map (KC-231).
    ImportMapIntegrity,
}

/// The browser's major version, from its user agent: the number after `Edg/` for Edge,
/// `Chrome/` for Chrome, `Firefox/` for Firefox, and `Version/` for Safari (whose `Safari/` is
/// the WebKit build, not its version, and which every Chromium user agent carries as well).
pub fn major_version(kind: Kind, user_agent: &str) -> Option<u32> {
    let marker = match kind {
        Kind::Chrome => "Chrome/",
        Kind::Edge => "Edg/",
        Kind::Firefox => "Firefox/",
        Kind::Safari => "Version/",
    };
    let (_, after) = user_agent.split_once(marker)?;
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Why `feature` cannot be shown in a browser of `kind` at `user_agent`, if it cannot: the
/// browser is older than the first version that has it. Chrome and Edge have both features from
/// Chromium 127 (Trusted Types from 83), Firefox has import map integrity from 138 and Trusted
/// Types from 148 (KC-231, KC-232), Safari has Trusted Types from 26 (KC-232) and import map
/// integrity from 18 (by the compatibility data; no release note read confirms it, so the Safari
/// run is what shows it); no browser kind these tests drive lacks either altogether.
pub fn lacks(kind: Kind, feature: Feature, user_agent: &str) -> Option<String> {
    let first = match (kind, feature) {
        (Kind::Chrome | Kind::Edge, Feature::TrustedTypes) => 83,
        (Kind::Chrome | Kind::Edge, Feature::ImportMapIntegrity) => 127,
        (Kind::Firefox, Feature::TrustedTypes) => 148,
        (Kind::Firefox, Feature::ImportMapIntegrity) => 138,
        (Kind::Safari, Feature::TrustedTypes) => 26,
        (Kind::Safari, Feature::ImportMapIntegrity) => 18,
    };
    match major_version(kind, user_agent) {
        Some(version) if version >= first => None,
        Some(version) => Some(format!(
            "{kind:?} {version} predates {feature:?}, which {kind:?} has from version {first}"
        )),
        None => Some(format!(
            "the version of {kind:?} cannot be read from its user agent {user_agent:?}"
        )),
    }
}

/// Whether a request that the server answered with `status` is one a browser of `kind` makes by
/// itself, guessing that a site has an icon there, and that the server answered as missing, so
/// that a test does not hold it against the page: `/favicon.ico` in every browser, and in Safari
/// the two touch icons that Apple's guide to web content says Safari looks for at the root of a
/// site whose page links none (the page links a tab icon, not a touch icon). Only 404 is that
/// answer: any other status, a server error included, is a fault like any other.
pub fn guessed_by_the_browser(kind: Kind, path: &str, status: u16) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    status == 404
        && (path == "/favicon.ico"
            || (kind == Kind::Safari
                && ["/apple-touch-icon.png", "/apple-touch-icon-precomposed.png"].contains(&path)))
}

/// What a test may ask of a browser beyond showing the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// That it offer neither WebGL nor WebGPU ([`Graphics::Withheld`]).
    WithheldGraphics,
    /// That it answer a request for persistent storage by itself, without asking the user.
    UnpromptedPersistence,
}

/// Why a browser of `kind` cannot give what `need` asks, if it cannot: then a test that needs it
/// is not applicable in that browser, and must refuse to pass rather than prove nothing.
pub fn cannot(kind: Kind, need: Need) -> Option<String> {
    match (kind, need) {
        (Kind::Safari, Need::WithheldGraphics) => Some(String::from(
            "Safari takes no browser arguments or preferences through WebDriver, so WebGL and \
             WebGPU cannot be withheld from it",
        )),
        (Kind::Chrome | Kind::Edge | Kind::Firefox, Need::WithheldGraphics) => None,
        (Kind::Firefox, Need::UnpromptedPersistence) => Some(String::from(
            "Firefox answers a request for persistent storage with a prompt, which a WebDriver \
             session cannot answer (KC-339)",
        )),
        (Kind::Chrome | Kind::Edge | Kind::Safari, Need::UnpromptedPersistence) => None,
    }
}

/// What a violation report says: the form it was sent in, the URL that was blocked and the
/// directive that blocked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// `csp-report` for the form a `report-uri` receives in Chromium and Firefox (an object with
    /// a `csp-report` member, fields in kebab case), or `reporting-api` for the form of the
    /// Reporting API (a list of objects of `type` `csp-violation`, fields in camel case).
    pub form: &'static str,
    pub blocked: String,
    pub directive: String,
}

/// The violations a report's body holds, or why it is in neither form [`Violation`] names. Which
/// form Safari sends to a `report-uri` is to be seen in its first run: an error here quotes the
/// body, so that the failure shows the form it does send.
pub fn violation(body: &str) -> Result<Vec<Violation>, String> {
    let quoted = || body.chars().take(500).collect::<String>();
    let parsed: Value = serde_json::from_str(body)
        .map_err(|error| format!("the report is not JSON ({error}): {}", quoted()))?;
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    if let Some(report) = parsed.get("csp-report") {
        let blocked = text(report, "blocked-uri")
            .ok_or_else(|| format!("the csp-report has no `blocked-uri`: {}", quoted()))?;
        let directive = text(report, "effective-directive")
            .or_else(|| text(report, "violated-directive"))
            .ok_or_else(|| {
                format!(
                    "the csp-report has neither `effective-directive` nor `violated-directive`: {}",
                    quoted()
                )
            })?;
        return Ok(vec![Violation {
            form: "csp-report",
            blocked,
            directive,
        }]);
    }
    let entries = match &parsed {
        Value::Array(entries) => entries.clone(),
        Value::Object(_) if parsed.get("type").is_some() => vec![parsed.clone()],
        _ => {
            return Err(format!(
                "the report is in neither the csp-report form nor the Reporting API's: {}",
                quoted()
            ));
        }
    };
    entries
        .iter()
        .map(|entry| {
            let kind = text(entry, "type").unwrap_or_default();
            let body = entry
                .get("body")
                .filter(|_| kind == "csp-violation")
                .ok_or_else(|| {
                    format!(
                        "a Reporting API entry is not a csp-violation with a body: {}",
                        quoted()
                    )
                })?;
            Ok(Violation {
                form: "reporting-api",
                blocked: text(body, "blockedURL")
                    .ok_or_else(|| format!("a csp-violation has no `blockedURL`: {}", quoted()))?,
                directive: text(body, "effectiveDirective").ok_or_else(|| {
                    format!("a csp-violation has no `effectiveDirective`: {}", quoted())
                })?,
            })
        })
        .collect()
}

impl Server {
    /// Serves the build directory `dist`, whose page declares `policy`.
    pub fn build(dist: &Path, policy: &str, setup: &Setup) -> Result<Self, String> {
        let mut files = BTreeMap::new();
        let entries = std::fs::read_dir(dist)
            .map_err(|error| format!("cannot read {}: {error}", dist.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("cannot read the build: {error}"))?;
            let bytes = std::fs::read(entry.path())
                .map_err(|error| format!("cannot read {}: {error}", entry.path().display()))?;
            files.insert(entry.file_name().to_string_lossy().into_owned(), bytes);
        }
        if !files.contains_key("index.html") {
            return Err(format!("{} has no index.html", dist.display()));
        }
        if setup.tampered_module {
            let module = files
                .iter_mut()
                .find(|(name, _)| name.ends_with("_bg.wasm"))
                .ok_or("the build has no module")?
                .1;
            *module = tampered(module);
        }
        let script = only_file(&files, ".js")?;
        let module = only_file(&files, "_bg.wasm")?;
        let icon = only_file(&files, ".png")?;
        if setup.tampered_script
            && let Some(bytes) = files.get_mut(&script)
        {
            *bytes = tampered_script(bytes);
        }
        if setup.without_preload
            && let Some(page) = files.get_mut(hosting::PAGE)
        {
            *page = without_preload(page, &script)?;
        }
        files.extend(setup.extra.iter().cloned());
        let report_only = format!("{policy}; report-uri {REPORT_PATH}");
        let (strict, hosted) = (setup.strict_header, setup.hosted);
        let policy = policy.to_owned();
        Self::start(move |address| {
            let mut headers = vec![(
                String::from("Content-Security-Policy-Report-Only"),
                report_only,
            )];
            let origin = Origin::parse(&format!("http://{address}"))?;
            let names = hosting::Files {
                script: &script,
                module: &module,
                icon: &icon,
            };
            let header_policy = hosting::header_policy(&policy, &origin, &script, &icon)?;
            if strict {
                headers.push((
                    String::from("Content-Security-Policy"),
                    format!("{header_policy}; report-uri {REPORT_PATH}"),
                ));
            }
            let rules = if hosted {
                // The samples' policy is enforced as written; this copy only reports.
                headers.push((
                    String::from("Content-Security-Policy-Report-Only"),
                    format!("{header_policy}; report-uri {REPORT_PATH}"),
                ));
                hosting::rules(&policy, &origin, &names)?
            } else {
                Vec::new()
            };
            Ok(Content::Build {
                files: Arc::new(files),
                headers,
                rules,
            })
        })
    }

    /// Serves one page that frames `url`.
    pub fn framer(url: &str) -> Result<Self, String> {
        let url = url.to_owned();
        Self::start(move |_| Ok(Content::Framer { url }))
    }

    fn start(content: impl FnOnce(SocketAddr) -> Result<Content, String>) -> Result<Self, String> {
        let listener = crate::loopback_listener()
            .map_err(|error| format!("cannot listen on loopback: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("cannot read the server's address: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("cannot configure the server: {error}"))?;
        let content = Arc::new(content(address)?);
        let log = Arc::new(Mutex::new(Log::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let thread = {
            let (log, stop) = (Arc::clone(&log), Arc::clone(&stop));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if active.load(Ordering::Acquire) >= MAX_CONNECTIONS {
                                answer(stream, &content, &log);
                                continue;
                            }
                            active.fetch_add(1, Ordering::AcqRel);
                            let (log, content, active) =
                                (Arc::clone(&log), Arc::clone(&content), Arc::clone(&active));
                            std::thread::spawn(move || {
                                answer(stream, &content, &log);
                                active.fetch_sub(1, Ordering::AcqRel);
                            });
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

    /// The requests answered, other than violation reports.
    pub fn served(&self) -> Vec<Served> {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .served
            .clone()
    }

    /// The violation reports received, as their bodies.
    pub fn reports(&self) -> Vec<String> {
        self.received()
            .into_iter()
            .map(|report| report.body)
            .collect()
    }

    /// The violation reports received, with their content types.
    pub fn received(&self) -> Vec<Report> {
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

/// A request: its method, its path as sent, its content type (empty when it has none), and its
/// body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// Reads the head of a request or an answer: its first line and its header fields, up to the
/// empty line. At most [`MAX_HEAD`] bytes are read.
fn read_head(reader: &mut impl BufRead) -> Result<(String, Vec<(String, String)>), String> {
    let mut limited = Read::by_ref(reader).take(u64::try_from(MAX_HEAD).unwrap_or(u64::MAX));
    let mut first = None;
    let mut fields = Vec::new();
    loop {
        let mut line = Vec::new();
        limited
            .read_until(b'\n', &mut line)
            .map_err(|error| format!("cannot read the head: {error}"))?;
        if !line.ends_with(b"\n") {
            return Err(if line.is_empty() && first.is_none() {
                String::from("the connection closed before a head was sent")
            } else {
                format!("the head is not complete within {MAX_HEAD} bytes")
            });
        }
        let line = String::from_utf8_lossy(&line)
            .trim_end_matches(['\r', '\n'])
            .to_owned();
        if first.is_none() {
            first = Some(line);
        } else if line.is_empty() {
            break;
        } else {
            let (name, value) = line
                .split_once(':')
                .ok_or_else(|| format!("the header line {line:?} has no `:`"))?;
            fields.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    Ok((first.unwrap_or_default(), fields))
}

fn field<'a>(fields: &'a [(String, String)], name: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Reads a body by its `Content-Length` or its chunks, at most `max` bytes. Without either, a
/// request has no body, and an answer runs to the end of the connection.
fn read_body(
    reader: &mut impl BufRead,
    fields: &[(String, String)],
    max: usize,
    to_end: bool,
) -> Result<Vec<u8>, String> {
    let too_long = || format!("the body is longer than {max} bytes");
    let chunked = field(fields, "transfer-encoding")
        .is_some_and(|value| value.to_ascii_lowercase().contains("chunked"));
    if chunked {
        let mut body = Vec::new();
        loop {
            let mut line = Vec::new();
            Read::by_ref(reader)
                .take(1024)
                .read_until(b'\n', &mut line)
                .map_err(|error| format!("cannot read a chunk size: {error}"))?;
            let line = String::from_utf8_lossy(&line);
            let size = line
                .trim()
                .split(';')
                .next()
                .and_then(|size| usize::from_str_radix(size.trim(), 16).ok())
                .ok_or_else(|| format!("the chunk size {line:?} is not a number"))?;
            if size == 0 {
                // The trailer, if any, up to the empty line.
                loop {
                    let mut trailer = Vec::new();
                    Read::by_ref(reader)
                        .take(1024)
                        .read_until(b'\n', &mut trailer)
                        .map_err(|error| format!("cannot read the trailer: {error}"))?;
                    if trailer.is_empty() || trailer == b"\r\n" || trailer == b"\n" {
                        return Ok(body);
                    }
                }
            }
            if body.len().saturating_add(size) > max {
                return Err(too_long());
            }
            let start = body.len();
            body.resize(start.saturating_add(size), 0);
            reader
                .read_exact(body.get_mut(start..).unwrap_or_default())
                .map_err(|error| format!("a chunk ends early: {error}"))?;
            let mut end = [0_u8; 2];
            reader
                .read_exact(&mut end)
                .map_err(|error| format!("a chunk has no line end: {error}"))?;
        }
    }
    match field(fields, "content-length") {
        Some(length) => {
            let length: usize = length
                .parse()
                .map_err(|_| format!("the Content-Length {length:?} is not a number"))?;
            if length > max {
                return Err(too_long());
            }
            let mut body = vec![0; length];
            reader
                .read_exact(&mut body)
                .map_err(|error| format!("the body ends before its {length} bytes: {error}"))?;
            Ok(body)
        }
        None if to_end => {
            let mut body = Vec::new();
            Read::by_ref(reader)
                .take(u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1))
                .read_to_end(&mut body)
                .map_err(|error| format!("cannot read the body: {error}"))?;
            if body.len() > max {
                return Err(too_long());
            }
            Ok(body)
        }
        None => Ok(Vec::new()),
    }
}

/// Reads one HTTP request, at most [`MAX_REQUEST`] bytes of body.
pub fn read_request(reader: &mut impl BufRead) -> Result<Request, String> {
    let (line, fields) = read_head(reader)?;
    let mut parts = line.split(' ');
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
        return Err(format!(
            "the request line {line:?} is not `METHOD PATH VERSION`"
        ));
    };
    let body = read_body(reader, &fields, MAX_REQUEST, false)?;
    Ok(Request {
        method: method.to_owned(),
        path: path.to_owned(),
        content_type: field(&fields, "content-type")
            .unwrap_or_default()
            .to_owned(),
        body,
    })
}

/// Reads one HTTP answer: its status and its body, at most [`MAX_ANSWER`] bytes.
pub fn read_answer(reader: &mut impl BufRead) -> Result<(u16, Vec<u8>), String> {
    let (line, fields) = read_head(reader)?;
    let status = line
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .ok_or_else(|| format!("the status line {line:?} has no status"))?;
    Ok((status, read_body(reader, &fields, MAX_ANSWER, true)?))
}

/// What the server answers a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// A file, with its content type.
    File {
        name: String,
        content_type: &'static str,
    },
    /// A violation report.
    Report,
    /// The framing page.
    Framer,
    NotFound,
    MethodNotAllowed,
}

/// Where a request for `path` goes: `/` is the page, any other path is the name of a file of
/// `files` (query and fragment left out, no decoding, so that nothing outside them is reached).
pub fn route(method: &str, path: &str, files: Option<&BTreeMap<String, Vec<u8>>>) -> Route {
    let path = path.split(['?', '#']).next().unwrap_or("/");
    let Some(files) = files else {
        return match method {
            "GET" if path == "/" => Route::Framer,
            "GET" => Route::NotFound,
            _ => Route::MethodNotAllowed,
        };
    };
    match method {
        "POST" if path == REPORT_PATH => Route::Report,
        "GET" => {
            let name = match path.strip_prefix('/') {
                Some("") => "index.html",
                Some(name) => name,
                None => return Route::NotFound,
            };
            if !files.contains_key(name) {
                return Route::NotFound;
            }
            let content_type = match name.rsplit_once('.').map(|(_, extension)| extension) {
                Some("html") => "text/html; charset=utf-8",
                Some("js") => "text/javascript",
                Some("wasm") => "application/wasm",
                Some("png") => "image/png",
                _ => "application/octet-stream",
            };
            Route::File {
                name: name.to_owned(),
                content_type,
            }
        }
        _ => Route::MethodNotAllowed,
    }
}

fn answer(stream: TcpStream, content: &Content, log: &Mutex<Log>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let Ok(request) = read_request(&mut reader) else {
        return;
    };
    let (files, fixed, rules) = match content {
        Content::Build {
            files,
            headers,
            rules,
        } => (Some(files.as_ref()), headers.as_slice(), rules.as_slice()),
        Content::Framer { .. } => (None, [].as_slice(), [].as_slice()),
    };
    let mut content_type = None;
    let (status, body) = match route(&request.method, &request.path, files) {
        Route::Report => {
            let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
            if log.reports.len() < MAX_RECORDED {
                log.reports.push(Report {
                    content_type: request.content_type.clone(),
                    body: String::from_utf8_lossy(&request.body).into_owned(),
                });
            }
            (204, Vec::new())
        }
        Route::File {
            name,
            content_type: file_type,
        } => {
            content_type = Some(file_type);
            let bytes = files
                .and_then(|files| files.get(&name))
                .cloned()
                .unwrap_or_default();
            (200, bytes)
        }
        Route::Framer => {
            content_type = Some("text/html; charset=utf-8");
            let url = match content {
                Content::Framer { url } => url.as_str(),
                Content::Build { .. } => "",
            };
            let page = format!(
                "<!DOCTYPE html><html><head><title>frame</title></head><body>\
                 <iframe src=\"{url}\" width=\"800\" height=\"600\"></iframe></body></html>"
            );
            (200, page.into_bytes())
        }
        Route::NotFound => (404, Vec::new()),
        Route::MethodNotAllowed => (405, Vec::new()),
    };
    let headers = response_headers(rules, fixed, &request.path, content_type);
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        match status {
            200 => "OK",
            204 => "No Content",
            404 => "Not Found",
            _ => "Method Not Allowed",
        },
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = writer.write_all(head.as_bytes());
    let _ = writer.write_all(&body);
    if status != 204 {
        let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
        if log.served.len() < MAX_RECORDED {
            log.served.push(Served {
                method: request.method,
                path: request.path,
                status,
                body,
            });
        }
    }
}

/// SHA-256 in hexadecimal, as the file names carry its first 16 digits.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `sha384-<base64>`, as an integrity value holds it.
pub fn integrity(bytes: &[u8]) -> String {
    format!("sha384-{}", BASE64.encode(Sha384::digest(bytes)))
}

/// The browser a driver drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Chrome,
    Edge,
    Firefox,
    Safari,
}

/// Chromium's arguments for `session` (see [`Kind::capabilities`], which says why each is
/// needed), on macOS when `macos`. A function of its two inputs, so that the arguments of every
/// system are tested on any.
fn chromium_arguments(session: Session, macos: bool) -> Vec<&'static str> {
    let mut arguments = vec!["--enable-unsafe-swiftshader", "--window-size=1024,768"];
    if !session.headed {
        arguments.insert(0, "--headless=new");
    }
    if macos {
        arguments.push("--use-angle=swiftshader");
    }
    if session.graphics == Graphics::Withheld {
        arguments.extend([
            "--disable-3d-apis",
            "--disable-gpu",
            "--disable-blink-features=WebGPU",
        ]);
    }
    arguments
}

impl Kind {
    /// From the name `cargo xtask wasm smoke --browser` takes.
    pub fn named(name: &str) -> Result<Self, String> {
        match name {
            "chrome" => Ok(Self::Chrome),
            "edge" => Ok(Self::Edge),
            "firefox" => Ok(Self::Firefox),
            "safari" => Ok(Self::Safari),
            _ => Err(format!(
                "unknown browser {name:?}: chrome, edge, firefox or safari"
            )),
        }
    }

    /// From the driver's program name, when no browser is named.
    pub fn of(driver: &Path) -> Self {
        let name = driver
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if name.starts_with("geckodriver") {
            Self::Firefox
        } else if name.starts_with("msedgedriver") {
            Self::Edge
        } else if name.starts_with("safaridriver") {
            Self::Safari
        } else {
            Self::Chrome
        }
    }

    /// Whether the browser admits only one WebDriver session at a time, so that its tests must
    /// run one after another. Safari is reported to refuse a second session while one is open;
    /// the first run in continuous integration is to confirm it.
    pub const fn one_session_at_a_time(self) -> bool {
        matches!(self, Self::Safari)
    }

    /// The driver's arguments: its port on loopback. A Chromium driver also passes the
    /// browser's own log to its output (`--enable-chrome-logs`), so that a browser that does not
    /// start says why in the failure message. `safaridriver` is given only `--port` (its help gives
    /// `-p, --port`), and is reached on 127.0.0.1 like the others: should it listen elsewhere,
    /// the failure says that the connection to 127.0.0.1 was refused.
    pub fn driver_arguments(self, port: u16) -> Vec<String> {
        match self {
            Self::Firefox => vec![
                String::from("--host"),
                String::from("127.0.0.1"),
                String::from("--port"),
                port.to_string(),
            ],
            Self::Chrome | Self::Edge => vec![
                format!("--port={port}"),
                String::from("--enable-chrome-logs"),
            ],
            Self::Safari => vec![String::from("--port"), port.to_string()],
        }
    }

    /// How long ending a session may take before the driver is stopped anyway.
    const fn delete_timeout(self) -> Duration {
        match self {
            Self::Safari => SAFARI_DELETE_TIMEOUT,
            Self::Chrome | Self::Edge | Self::Firefox => DELETE_TIMEOUT,
        }
    }

    /// The capabilities of a session, for a runner with no GPU and, unless [`Session::headed`],
    /// no display.
    ///
    /// Chromium's arguments, each needed:
    /// - `--headless=new`, unless headed: there is no display.
    /// - `--enable-unsafe-swiftshader`: without a GPU, WebGL runs only on the SwiftShader software
    ///   renderer, which Chromium no longer falls back to unless allowed. The app needs WebGL 2
    ///   when WebGPU has no adapter, as on a runner.
    /// - `--window-size=1024,768`: a window of known size, so that the canvas has one.
    /// - `--use-angle=swiftshader`, on macOS only ([`chromium_arguments`]): a macOS runner has a
    ///   virtual GPU, which Chromium uses, and a run there lost its graphics context, after which
    ///   Chromium blocked WebGL for the page (the test ledger's entry of 2026-12-21). Drawing
    ///   WebGL in software, as the runners without a GPU already do, takes the runner's graphics
    ///   driver out of the test.
    ///
    /// Not passed: `--no-sandbox`, which Chromium needs when it runs as root or where its sandbox
    /// cannot start (Ubuntu's AppArmor restriction on user namespaces, without the setuid helper
    /// that Google Chrome's package installs); the runner's user is not root. Should a session fail
    /// for that reason, Chromium's own log, which the driver passes on, says "No usable sandbox".
    /// Nor `--disable-dev-shm-usage`, which matters only where `/dev/shm` is small, as in a
    /// container; the runner is a virtual machine.
    ///
    /// Firefox: `-headless` unless headed, and the preference `webgl.force-enabled`, which lets
    /// WebGL past the checks that block it where Firefox's graphics probe failed or found no
    /// hardware (it is read by `WebGLContext::CreateAndInitGL`); Firefox then draws with Mesa's
    /// software renderer through EGL.
    ///
    /// With [`Graphics::Withheld`], the browser offers neither WebGL nor WebGPU: Chromium with
    /// `--disable-3d-apis`, `--disable-gpu` and the Blink feature `WebGPU` turned off, Firefox with
    /// `webgl.disabled` and `dom.webgpu.enabled` off.
    ///
    /// Safari: only `browserName`. It has no headless mode, so its window is shown whatever
    /// [`Session::headed`] says (the runner has a display), and it takes no browser arguments or
    /// preferences, so [`Graphics::Withheld`] cannot be given to it; [`Browser::start_with`]
    /// refuses that rather than start a session that would offer graphics after all.
    ///
    /// Every browser gets page-load and script timeouts shorter than the client's own wait, so
    /// that the driver reports a slow page itself.
    pub fn capabilities(self, session: Session) -> Value {
        let chromium = json!({
            "args": chromium_arguments(session, cfg!(target_os = "macos")),
        });
        let firefox_arguments: Vec<&str> = if session.headed {
            Vec::new()
        } else {
            vec!["-headless"]
        };
        let firefox_preferences = match session.graphics {
            Graphics::Available => json!({ "webgl.force-enabled": true }),
            Graphics::Withheld => json!({ "webgl.disabled": true, "dom.webgpu.enabled": false }),
        };
        let mut capabilities = match self {
            Self::Chrome => json!({
                "browserName": "chrome",
                "goog:chromeOptions": chromium,
                "goog:loggingPrefs": { "browser": "ALL" },
            }),
            Self::Edge => json!({
                "browserName": "MicrosoftEdge",
                "ms:edgeOptions": chromium,
                "ms:loggingPrefs": { "browser": "ALL" },
            }),
            Self::Firefox => json!({
                "browserName": "firefox",
                "moz:firefoxOptions": {
                    "args": firefox_arguments,
                    "prefs": firefox_preferences,
                },
            }),
            Self::Safari => json!({ "browserName": "safari" }),
        };
        if let Some(map) = capabilities.as_object_mut() {
            map.insert(String::from("pageLoadStrategy"), json!("normal"));
            map.insert(
                String::from("timeouts"),
                json!({ "pageLoad": PAGE_LOAD_MS, "script": SCRIPT_MS, "implicit": 0 }),
            );
        }
        capabilities
    }
}

/// Whether the browser offers the app a graphics interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Graphics {
    /// As it can: WebGPU, or WebGL 2 in software.
    #[default]
    Available,
    /// Neither WebGPU nor WebGL, so that the app cannot start.
    Withheld,
}

/// How a session is started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Session {
    /// With a window, on the display the tests run on ([`HEADED_VARIABLE`]).
    pub headed: bool,
    pub graphics: Graphics,
}

/// The last [`OUTPUT_TAIL`] bytes a driver wrote, to standard output or error.
#[derive(Default)]
struct Tail(Vec<u8>);

impl Tail {
    fn push(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
        let excess = self.0.len().saturating_sub(OUTPUT_TAIL);
        if excess > 0 {
            self.0.drain(..excess);
        }
    }
}

/// The last `count` lines of `text`, indented.
pub fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let skip = lines.len().saturating_sub(count);
    lines
        .iter()
        .skip(skip)
        .map(|line| format!("    {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Copies `source` into `tail` until it ends, on a thread of its own. The thread is not joined:
/// a browser the driver started may hold the pipe open after the driver is gone.
fn keep(source: Option<impl Read + Send + 'static>, tail: &Arc<Mutex<Tail>>) {
    let Some(mut source) = source else {
        return;
    };
    let tail = Arc::clone(tail);
    std::thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        while let Ok(read) = source.read(&mut buffer) {
            if read == 0 {
                break;
            }
            tail.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(buffer.get(..read).unwrap_or_default());
        }
    });
}

/// A WebDriver process started by the test, and one browser session in it. Dropping it ends the
/// session (waiting at most [`DELETE_TIMEOUT`]) and stops the driver, by its process handle.
pub struct Browser {
    driver: Child,
    program: PathBuf,
    /// The driver's arguments, as it was started with them.
    arguments: Vec<String>,
    kind: Kind,
    port: u16,
    session: String,
    /// The capabilities the driver answered the new session with: the browser's name, its
    /// version and its platform among them.
    capabilities: Value,
    output: Arc<Mutex<Tail>>,
    deadline: Instant,
    /// How many times the driver was started.
    attempts: usize,
}

impl Browser {
    /// Starts the driver and a session in its browser, headless unless the environment says it
    /// has a display.
    pub fn start(environment: &Environment) -> Result<Self, String> {
        Self::start_with(environment, Graphics::Available)
    }

    /// [`Browser::start`], with the browser's graphics as `graphics` says.
    pub fn start_with(environment: &Environment, graphics: Graphics) -> Result<Self, String> {
        if graphics == Graphics::Withheld
            && let Some(reason) = cannot(environment.kind, Need::WithheldGraphics)
        {
            return Err(format!(
                "step `start a session`: not applicable, so not passed: the test needs graphics \
                 withheld, and {reason}; `cargo xtask wasm smoke` leaves the test out of this \
                 browser's run"
            ));
        }
        let options = Session {
            headed: environment.headed,
            graphics,
        };
        let deadline = Instant::now()
            .checked_add(TEST_BUDGET)
            .ok_or("the clock cannot count the test's time budget")?;
        let mut attempt = 0_usize;
        let mut browser = loop {
            attempt = attempt.saturating_add(1);
            let mut browser = Self::spawn(environment, deadline, attempt)?;
            match browser.wait_until_ready() {
                Ok(()) => break browser,
                Err(problem) => {
                    let exited = browser.driver.try_wait().ok().flatten().is_some();
                    if exited && attempt < DRIVER_ATTEMPTS {
                        // The port may have been taken between choosing it and the start.
                        continue;
                    }
                    return Err(browser.failure("start the WebDriver", &problem));
                }
            }
        };
        let created = browser.call(
            "POST",
            "/session",
            Some(json!({
                "capabilities": {
                    "alwaysMatch": environment.kind.capabilities(options)
                }
            })),
            SESSION_TIMEOUT,
        );
        let session = created.and_then(|created| {
            let session = created
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("the driver returned no session: {created}"))?;
            let capabilities = created.get("capabilities").cloned().unwrap_or(Value::Null);
            Ok((session, capabilities))
        });
        match session {
            Ok((session, capabilities)) => {
                browser.session = session;
                browser.capabilities = capabilities;
                Ok(browser)
            }
            Err(problem) => {
                let step = session_step(browser.kind, options.headed);
                let problem = if browser.kind.one_session_at_a_time() {
                    format!(
                        "{problem} (Safari admits one WebDriver session at a time: if it refused \
                         this one as already in use, a session of an earlier test is still open, \
                         such as one whose test was ended by its time limit)"
                    )
                } else {
                    problem
                };
                Err(browser.failure(&step, &problem))
            }
        }
    }

    fn spawn(
        environment: &Environment,
        deadline: Instant,
        attempts: usize,
    ) -> Result<Self, String> {
        let port = crate::loopback_listener()
            .and_then(|listener| listener.local_addr())
            .map(|address| address.port())
            .map_err(|error| format!("cannot find a free port: {error}"))?;
        let arguments = environment.kind.driver_arguments(port);
        let mut driver = Command::new(&environment.driver)
            .args(&arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                format!(
                    "step `start the WebDriver`: cannot start {}: {error}",
                    environment.driver.display()
                )
            })?;
        let output = Arc::new(Mutex::new(Tail::default()));
        keep(driver.stdout.take(), &output);
        keep(driver.stderr.take(), &output);
        Ok(Self {
            driver,
            program: environment.driver.clone(),
            arguments,
            kind: environment.kind,
            port,
            session: String::new(),
            capabilities: Value::Null,
            output,
            deadline,
            attempts,
        })
    }

    /// Waits until the driver answers that it is ready, and fails at once if it exits. Each
    /// `GET /status` may take [`STATUS_TIMEOUT`]; the error names the last problem and how many
    /// requests were tried.
    fn wait_until_ready(&mut self) -> Result<(), String> {
        let started = Instant::now();
        let mut tries = 0_usize;
        loop {
            if let Ok(Some(status)) = self.driver.try_wait() {
                return Err(format!(
                    "the driver exited ({status}) before it was ready, after {tries} requests \
                     for its status"
                ));
            }
            tries = tries.saturating_add(1);
            let problem = match self.call("GET", "/status", None, STATUS_TIMEOUT) {
                Ok(status) if status.get("ready").and_then(Value::as_bool) != Some(false) => {
                    return Ok(());
                }
                Ok(status) => format!("it answered that it is not ready: {status}"),
                Err(problem) => problem,
            };
            if started.elapsed() >= DRIVER_READY {
                return Err(format!(
                    "the driver was not ready within {} s ({tries} requests for its status); \
                     the last: {problem}",
                    DRIVER_READY.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// A failure of `step`, with the driver's state and last output.
    fn failure(&mut self, step: &str, problem: &str) -> String {
        let state = match self.driver.try_wait() {
            Ok(Some(status)) => format!("exited ({status})"),
            Ok(None) => String::from("still running"),
            Err(error) => format!("unknown ({error})"),
        };
        let output =
            String::from_utf8_lossy(&self.output.lock().unwrap_or_else(PoisonError::into_inner).0)
                .into_owned();
        failure_message(
            step,
            problem,
            &format!(
                "{} {} on port {}, {state}, started {} times",
                self.program.display(),
                self.arguments.join(" "),
                self.port,
                self.attempts
            ),
            &output,
        )
    }

    /// The driver's state and last output, for a test's failure message.
    pub fn driver_report(&mut self) -> String {
        self.failure("(report)", "none")
    }

    /// What the session shows of the browser, in one line, for the run's public record: its
    /// name, version and platform from the session's capabilities, whether a WebGL 2 context was
    /// made, and what [`GRAPHICS_PROBE`] found, the user agent last.
    pub fn observed(&self) -> String {
        let probe = self.execute(GRAPHICS_PROBE);
        let webgl2 = match &probe {
            Ok(found)
                if found
                    .get("webgl2")
                    .and_then(|webgl2| webgl2.get("context"))
                    .and_then(Value::as_bool)
                    == Some(true) =>
            {
                "made"
            }
            Ok(_) => "not made",
            Err(_) => "unknown",
        };
        let graphics = probe.map_or_else(
            |problem| format!("graphics not probed: {problem}"),
            |found| graphics_line(&found),
        );
        format!(
            "{}; WebGL 2 context {webgl2}; {graphics}",
            capabilities_line(&self.capabilities)
        )
    }

    /// Opens `url` in the session.
    pub fn goto(&mut self, url: &str) -> Result<(), String> {
        let answer = self.command("POST", "url", Some(json!({ "url": url })));
        answer
            .map(|_| ())
            .map_err(|problem| self.failure(&format!("open {url}"), &problem))
    }

    /// Goes back one step in the session's history, as the browser's back button does (W3C
    /// WebDriver, Back): the browser may show the page again out of its back/forward cache.
    pub fn back(&mut self) -> Result<(), String> {
        let answer = self.command("POST", "back", Some(json!({})));
        answer
            .map(|_| ())
            .map_err(|problem| self.failure("go back", &problem))
    }

    /// Runs `script` (a function body) in the current frame and returns its result.
    pub fn execute(&self, script: &str) -> Result<Value, String> {
        self.command(
            "POST",
            "execute/sync",
            Some(json!({ "script": script, "args": [] })),
        )
    }

    /// Runs `script` (a function body) in the current frame; it ends by calling its last
    /// argument with the result.
    pub fn execute_async(&self, script: &str) -> Result<Value, String> {
        self.command(
            "POST",
            "execute/async",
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
    /// returns its marks; at most `timeout`, and never past the test's budget.
    pub fn wait_for_outcome(&mut self, timeout: Duration) -> Result<Vec<String>, String> {
        let started = Instant::now();
        loop {
            let marks = match self.marks() {
                Ok(marks) => marks,
                Err(problem) => return Err(self.failure("read the page's marks", &problem)),
            };
            let decided = marks
                .iter()
                .any(|mark| mark == STARTED || NOT_STARTED.contains(&mark.as_str()));
            if decided || started.elapsed() >= timeout || self.remaining().is_zero() {
                return Ok(marks);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// What the page and the browser say, for a failure message: first what the browser offers
    /// for drawing (see [`GRAPHICS_PROBE`]), then the marks, the page's messages and why the
    /// loader failed, the console (Chromium only) and the driver's output. The first lines matter
    /// most: continuous integration shows only the first few of a failure.
    pub fn diagnosis(&mut self) -> String {
        let graphics = self.execute(GRAPHICS_PROBE).map_or_else(
            |problem| format!("(not available: {problem})"),
            |value| graphics_line(&value),
        );
        let page = self
            .execute(&format!(
                "const text = id => {{ const e = document.getElementById(id); \
                 return e ? [e.hidden, e.className, e.textContent] : null; }};\
                 return {{ marks: document.documentElement.getAttributeNames(), \
                 loadError: document.documentElement.getAttribute('{LOAD_ERROR}'), \
                 readyState: document.readyState, url: location.href, \
                 status: text('{STATUS_ID}'), unavailable: text('{UNAVAILABLE_ID}') }};"
            ))
            .unwrap_or_else(Value::String);
        let console = match self.kind {
            Kind::Chrome | Kind::Edge => self
                .command("POST", "se/log", Some(json!({ "type": "browser" })))
                .map(|entries| {
                    entries
                        .as_array()
                        .map(|entries| {
                            entries
                                .iter()
                                .map(|entry| {
                                    format!(
                                        "{} {}",
                                        entry.get("level").and_then(Value::as_str).unwrap_or(""),
                                        entry.get("message").and_then(Value::as_str).unwrap_or("")
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default()
                })
                .unwrap_or_else(|problem| format!("(not available: {problem})")),
            Kind::Firefox => String::from("(not available in Firefox)"),
            Kind::Safari => String::from("(not available in Safari)"),
        };
        format!(
            "graphics: {graphics}\n  the page: {page}\n  its console:\n{}\n  {}",
            last_lines(&console, OUTPUT_LINES),
            self.driver_report()
        )
    }

    /// What is left of the test's time budget.
    fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    fn command(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        self.call(
            method,
            &format!("/session/{}/{path}", self.session),
            body,
            COMMAND_TIMEOUT,
        )
    }

    /// One WebDriver request, waiting at most `limit` and never past the test's budget; the
    /// `value` of the answer, or the driver's error.
    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        limit: Duration,
    ) -> Result<Value, String> {
        let wait = limit.min(self.remaining());
        if wait.is_zero() {
            return Err(format!(
                "the test's time budget of {} s ran out before WebDriver {method} {path}",
                TEST_BUDGET.as_secs()
            ));
        }
        request(self.port, method, path, body.as_ref(), wait)
    }
}

/// What a page can learn of the browser's graphics: for WebGL 2 and WebGL each, whether a
/// context is created, and if not the `statusMessage` of the `webglcontextcreationerror` event
/// (Firefox names its blocking reason there, such as `FEATURE_FAILURE_…`), and if so its version
/// and renderer (the unmasked one through `WEBGL_debug_renderer_info` where offered); whether
/// `navigator.gpu` exists; and the browser's user agent.
pub const GRAPHICS_PROBE: &str = "const probe = kind => {\
     const canvas = document.createElement('canvas'); let message = null;\
     canvas.addEventListener('webglcontextcreationerror', e => { message = e.statusMessage; });\
     let gl = null; try { gl = canvas.getContext(kind); } catch (e) { return { error: String(e) }; }\
     if (!gl) return { context: false, statusMessage: message };\
     const info = gl.getExtension('WEBGL_debug_renderer_info');\
     return { context: true, version: gl.getParameter(gl.VERSION), \
       renderer: info ? gl.getParameter(info.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER) };\
   };\
   return { webgl2: probe('webgl2'), webgl: probe('webgl'), webgpu: 'gpu' in navigator, \
     userAgent: navigator.userAgent };";

/// One line of what [`GRAPHICS_PROBE`] found.
pub fn graphics_line(found: &Value) -> String {
    let context = |kind: &str| {
        let probe = &found[kind];
        if let Some(error) = probe.get("error").and_then(Value::as_str) {
            format!("{kind} threw {error}")
        } else if probe["context"] == true {
            format!(
                "{kind} {} on {}",
                probe["version"].as_str().unwrap_or("?"),
                probe["renderer"].as_str().unwrap_or("?")
            )
        } else {
            format!(
                "{kind} none ({})",
                probe["statusMessage"]
                    .as_str()
                    .filter(|message| !message.is_empty())
                    .unwrap_or("no reason given")
            )
        }
    };
    format!(
        "{}; {}; WebGPU {}; {}",
        context("webgl2"),
        context("webgl"),
        if found["webgpu"] == true {
            "offered"
        } else {
            "not offered"
        },
        found["userAgent"].as_str().unwrap_or("unknown browser")
    )
}

/// The name of the step that starts a session of `kind`. Safari has no headless mode: its window
/// is shown whatever the environment says.
pub fn session_step(kind: Kind, headed: bool) -> String {
    match kind {
        Kind::Safari => String::from("start a Safari session (always with a window)"),
        Kind::Chrome | Kind::Edge | Kind::Firefox => format!(
            "start a {} {kind:?} session",
            if headed { "headed" } else { "headless" }
        ),
    }
}

/// The browser a session runs, from the capabilities the driver answered it with: its name,
/// version and platform, each as given or `?`.
pub fn capabilities_line(capabilities: &Value) -> String {
    let named = |key: &str| {
        capabilities
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_owned()
    };
    format!(
        "{} {} on {}",
        named("browserName"),
        named("browserVersion"),
        named("platformName")
    )
}

/// The message of a failed step: the step and the problem first, then the driver, then the last
/// [`OUTPUT_LINES`] lines of its output, so that the first lines of a test's failure say what
/// failed.
pub fn failure_message(step: &str, problem: &str, driver: &str, output: &str) -> String {
    let output = if output.trim().is_empty() {
        String::from("    (none)")
    } else {
        last_lines(output, OUTPUT_LINES)
    };
    format!("step `{step}` failed: {problem}\n  driver: {driver}\n  its last output:\n{output}")
}

/// A reader that gives up when `deadline` passes, however the bytes trickle in: each read may
/// wait only for what is left.
struct Bounded {
    stream: TcpStream,
    deadline: Instant,
}

impl Read for Bounded {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out",
            ));
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buffer)
    }
}

/// One WebDriver request to the driver on `port`, which must be answered completely within
/// `wait`: the answer is read by its framing, never to the end of the connection. The `value` of
/// the answer, or what went wrong: the connection refused, the time out, or the answer.
pub fn request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
    wait: Duration,
) -> Result<Value, String> {
    let deadline = Instant::now()
        .checked_add(wait)
        .ok_or("the clock cannot count the wait")?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    #[expect(
        clippy::disallowed_methods,
        reason = "the WebDriver this test started listens on loopback; this is test tooling, not \
                  an egress path of the app"
    )]
    let stream = TcpStream::connect(address).map_err(|error| {
        format!("WebDriver {method} {path}: cannot connect to 127.0.0.1:{port}: {error}")
    })?;
    let _ = stream.set_write_timeout(Some(wait));
    let body = body.map(Value::to_string).unwrap_or_default();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json; \
         charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut writer = stream.try_clone().map_err(|error| {
        format!("WebDriver {method} {path}: cannot use the connection: {error}")
    })?;
    writer
        .write_all(head.as_bytes())
        .map_err(|error| format!("WebDriver {method} {path}: cannot send the request: {error}"))?;
    let mut reader = BufReader::new(Bounded { stream, deadline });
    let (status, payload) = read_answer(&mut reader).map_err(|problem| {
        format!(
            "WebDriver {method} {path}: no complete answer within {} ms: {problem}",
            wait.as_millis()
        )
    })?;
    value_of(method, path, status, &payload)
}

/// The `value` of a WebDriver answer, or its error with the driver's message.
pub fn value_of(method: &str, path: &str, status: u16, payload: &[u8]) -> Result<Value, String> {
    let answer: Value = serde_json::from_slice(payload).map_err(|error| {
        format!(
            "WebDriver {method} {path}: the answer ({status}) is not JSON: {error}: {}",
            String::from_utf8_lossy(payload.get(..payload.len().min(500)).unwrap_or_default())
        )
    })?;
    let value = answer.get("value").cloned().unwrap_or(Value::Null);
    match value.get("error").and_then(Value::as_str) {
        Some(error) => Err(format!(
            "WebDriver {method} {path} ({status}): {error}: {}",
            value.get("message").and_then(Value::as_str).unwrap_or("")
        )),
        None if status >= 400 => Err(format!("WebDriver {method} {path}: {status}: {answer}")),
        None => Ok(value),
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        if !self.session.is_empty() {
            let path = format!("/session/{}", self.session);
            // Past the budget, ending the session still gets its few seconds. For a browser that
            // admits one session at a time this must finish before the next test starts one, and
            // it does: run one at a time, nextest starts the next test only when this test's
            // process has ended.
            let timeout = self.kind.delete_timeout();
            let deadline = self.deadline;
            if let Some(extended) = Instant::now().checked_add(timeout) {
                self.deadline = deadline.max(extended);
            }
            let _ = self.call("DELETE", &path, None, timeout);
        }
        let _ = self.driver.kill();
        let _ = self.driver.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Feature, Graphics, Kind, MAX_ANSWER, MAX_REQUEST, Need, OUTPUT_TAIL, Route, Session, Tail,
        Violation, cannot, capabilities_line, chromium_arguments, failure_message, graphics_line,
        guessed_by_the_browser, lacks, last_lines, major_version, read_answer, read_request,
        request, response_headers, route, session_step, tampered, tampered_script, value_of,
        violation, without_preload,
    };
    use crate::covers;
    use crate::hosting::{Files, Origin, rules};
    use std::collections::BTreeMap;
    use std::io::{BufReader, Cursor, Read};
    use std::path::Path;

    /// A reader that hands out its bytes, then blocks the test (fails) if read again: as a
    /// driver that keeps the connection open would.
    struct OpenConnection(Cursor<Vec<u8>>);

    impl Read for OpenConnection {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let read = self.0.read(buffer)?;
            if read == 0 && !buffer.is_empty() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "read past the answer",
                ));
            }
            Ok(read)
        }
    }

    fn open(bytes: &[u8]) -> BufReader<OpenConnection> {
        BufReader::new(OpenConnection(Cursor::new(bytes.to_vec())))
    }

    #[test]
    fn reads_an_answer_by_its_length_without_waiting_for_the_connection_to_close() {
        covers!("QA-053");
        let answer = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 13\r\n\r\n{\"value\":42}\n";
        let (status, body) = read_answer(&mut open(answer)).unwrap();
        assert_eq!(status, 200);
        assert_eq!(body, b"{\"value\":42}\n");
        assert_eq!(value_of("GET", "/x", status, &body).unwrap(), 42);
    }

    #[test]
    fn reads_a_chunked_answer_and_one_that_ends_with_the_connection() {
        covers!("QA-053");
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"va\r\n9;x=y\r\nlue\":\"a\"}\r\n0\r\n\r\n";
        let (_, body) = read_answer(&mut open(chunked)).unwrap();
        assert_eq!(body, b"{\"value\":\"a\"}");
        let closing = b"HTTP/1.0 200 OK\r\n\r\n{\"value\":null}";
        let (_, body) = read_answer(&mut BufReader::new(Cursor::new(closing.to_vec()))).unwrap();
        assert_eq!(body, b"{\"value\":null}");
    }

    #[test]
    fn refuses_an_answer_that_is_cut_short_too_long_or_not_http() {
        covers!("QA-053");
        let short = b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc";
        assert!(read_answer(&mut BufReader::new(Cursor::new(short.to_vec()))).is_err());
        let long = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            MAX_ANSWER + 1
        );
        assert!(read_answer(&mut open(long.as_bytes())).is_err());
        let endless = vec![b'a'; 100 * 1024];
        assert!(read_answer(&mut BufReader::new(Cursor::new(endless))).is_err());
        assert!(read_answer(&mut BufReader::new(Cursor::new(Vec::new()))).is_err());
        let bad_chunk = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n";
        assert!(read_answer(&mut open(bad_chunk)).is_err());
    }

    #[test]
    fn reports_the_drivers_error_with_its_message() {
        covers!("QA-053");
        let body = br#"{"value":{"error":"session not created","message":"Chrome failed to start: exited normally.","stacktrace":""}}"#;
        let problem = value_of("POST", "/session", 500, body).unwrap_err();
        assert!(problem.contains("session not created"), "{problem}");
        assert!(problem.contains("Chrome failed to start"), "{problem}");
        let problem = value_of("POST", "/session", 500, b"<html>").unwrap_err();
        assert!(
            problem.contains("not JSON") && problem.contains("<html>"),
            "{problem}"
        );
    }

    #[test]
    fn reads_a_request_with_its_body_and_bounds_it() {
        covers!("QA-053");
        let request = b"POST /csp-report HTTP/1.1\r\nHost: x\r\ncontent-length: 5\r\n\r\nhello";
        let read = read_request(&mut open(request)).unwrap();
        assert_eq!(
            (read.method.as_str(), read.path.as_str()),
            ("POST", "/csp-report")
        );
        assert_eq!(read.body, b"hello");
        let get = b"GET /a.js?x=1 HTTP/1.1\r\nHost: x\r\n\r\n";
        let read = read_request(&mut open(get)).unwrap();
        assert_eq!(read.path, "/a.js?x=1");
        assert!(read.body.is_empty());
        let mut huge = format!(
            "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_REQUEST + 1
        )
        .into_bytes();
        huge.extend(std::iter::repeat_n(b'x', MAX_REQUEST.saturating_add(1)));
        assert!(read_request(&mut open(&huge)).is_err());
        let endless_head = vec![b'a'; 200 * 1024];
        assert!(read_request(&mut BufReader::new(Cursor::new(endless_head))).is_err());
    }

    #[test]
    fn serves_only_the_files_of_the_build() {
        covers!("QA-053");
        let files = BTreeMap::from([
            (String::from("index.html"), Vec::new()),
            (String::from("app-1.js"), Vec::new()),
            (String::from("app-1_bg.wasm"), Vec::new()),
            (String::from("icon-1.png"), Vec::new()),
            (String::from("__/other.js"), Vec::new()),
        ]);
        let get = |path| route("GET", path, Some(&files));
        assert_eq!(
            get("/"),
            Route::File {
                name: String::from("index.html"),
                content_type: "text/html; charset=utf-8"
            }
        );
        assert_eq!(
            get("/app-1_bg.wasm?v=1#x"),
            Route::File {
                name: String::from("app-1_bg.wasm"),
                content_type: "application/wasm"
            }
        );
        assert_eq!(
            get("/app-1.js"),
            Route::File {
                name: String::from("app-1.js"),
                content_type: "text/javascript"
            }
        );
        assert_eq!(
            get("/icon-1.png"),
            Route::File {
                name: String::from("icon-1.png"),
                content_type: "image/png"
            }
        );
        assert!(matches!(get("/__/other.js"), Route::File { .. }));
        for missing in [
            "/../Cargo.toml",
            "/%2e%2e/x",
            "app-1.js",
            "/dist/app-1.js",
            "/favicon.ico",
            "//index.html",
        ] {
            assert_eq!(get(missing), Route::NotFound, "{missing}");
        }
        assert_eq!(route("POST", "/csp-report", Some(&files)), Route::Report);
        assert_eq!(route("POST", "/", Some(&files)), Route::MethodNotAllowed);
        assert_eq!(route("GET", "/", None), Route::Framer);
        assert_eq!(route("GET", "/x", None), Route::NotFound);
    }

    #[test]
    fn writes_headless_capabilities_for_each_browser() {
        covers!("QA-053");
        let chrome = Kind::Chrome.capabilities(Session::default());
        assert_eq!(chrome["browserName"], "chrome");
        assert_eq!(
            chrome["goog:chromeOptions"]["args"],
            serde_json::json!(chromium_arguments(
                Session::default(),
                cfg!(target_os = "macos")
            ))
        );
        assert_eq!(
            chromium_arguments(Session::default(), false),
            [
                "--headless=new",
                "--enable-unsafe-swiftshader",
                "--window-size=1024,768"
            ]
        );
        // On macOS alone WebGL is drawn in software, whatever the runner's GPU does.
        assert_eq!(
            chromium_arguments(Session::default(), true),
            [
                "--headless=new",
                "--enable-unsafe-swiftshader",
                "--window-size=1024,768",
                "--use-angle=swiftshader"
            ]
        );
        assert_eq!(chrome["timeouts"]["pageLoad"], 30_000);
        let edge = Kind::Edge.capabilities(Session::default());
        assert_eq!(edge["browserName"], "MicrosoftEdge");
        assert_eq!(
            edge["ms:edgeOptions"]["args"],
            chrome["goog:chromeOptions"]["args"]
        );
        let firefox = Kind::Firefox.capabilities(Session::default());
        assert_eq!(firefox["browserName"], "firefox");
        assert_eq!(firefox["moz:firefoxOptions"]["args"][0], "-headless");
        assert_eq!(
            firefox["moz:firefoxOptions"]["prefs"]["webgl.force-enabled"],
            true
        );
        assert_eq!(firefox["timeouts"]["script"], 20_000);
        assert_eq!(
            Kind::Firefox.driver_arguments(4444),
            ["--host", "127.0.0.1", "--port", "4444"]
        );
        assert_eq!(Kind::Chrome.driver_arguments(9515)[0], "--port=9515");
        assert_eq!(Kind::named("edge").unwrap(), Kind::Edge);
        assert_eq!(Kind::named("safari").unwrap(), Kind::Safari);
        assert!(Kind::named("opera").is_err());
        assert_eq!(Kind::of(Path::new("/usr/bin/geckodriver")), Kind::Firefox);
        assert_eq!(Kind::of(Path::new("C:/x/msedgedriver.exe")), Kind::Edge);
        assert_eq!(Kind::of(Path::new("chromedriver")), Kind::Chrome);
    }

    #[test]
    fn drives_safari_through_safaridriver_with_its_port_and_nothing_it_cannot_take() {
        covers!("QA-053");
        assert_eq!(Kind::Safari.driver_arguments(4445), ["--port", "4445"]);
        assert_eq!(Kind::of(Path::new("/usr/bin/safaridriver")), Kind::Safari);
        // Safari takes no arguments or preferences: the same capabilities whatever the session
        // asks, the timeouts aside.
        for session in [
            Session::default(),
            Session {
                headed: true,
                graphics: Graphics::Available,
            },
            Session {
                headed: false,
                graphics: Graphics::Withheld,
            },
        ] {
            assert_eq!(
                Kind::Safari.capabilities(session),
                serde_json::json!({
                    "browserName": "safari",
                    "pageLoadStrategy": "normal",
                    "timeouts": { "pageLoad": 30_000, "script": 20_000, "implicit": 0 },
                })
            );
        }
        assert_eq!(
            session_step(Kind::Safari, false),
            "start a Safari session (always with a window)"
        );
        assert_eq!(
            session_step(Kind::Firefox, true),
            "start a headed Firefox session"
        );
    }

    #[test]
    fn only_safari_runs_one_session_at_a_time_and_cannot_withhold_graphics() {
        covers!("QA-053");
        for kind in [Kind::Chrome, Kind::Edge, Kind::Firefox] {
            assert!(!kind.one_session_at_a_time(), "{kind:?}");
            assert_eq!(cannot(kind, Need::WithheldGraphics), None, "{kind:?}");
        }
        assert!(Kind::Safari.one_session_at_a_time());
        let reason = cannot(Kind::Safari, Need::WithheldGraphics).unwrap();
        assert!(reason.contains("no browser arguments"), "{reason}");
        // A longer wait to end a Safari session, so that the next test's is not refused.
        assert!(Kind::Safari.delete_timeout() > Kind::Chrome.delete_timeout());
    }

    #[test]
    fn names_the_browser_of_a_session_from_its_capabilities() {
        covers!("QA-053");
        let capabilities = serde_json::json!({
            "browserName": "Safari",
            "browserVersion": "27.2",
            "platformName": "mac",
            "acceptInsecureCerts": false,
        });
        assert_eq!(capabilities_line(&capabilities), "Safari 27.2 on mac");
        assert_eq!(capabilities_line(&serde_json::Value::Null), "? ? on ?");
    }

    #[test]
    fn reads_the_content_type_of_a_report() {
        covers!("QA-053");
        let request = b"POST /csp-report HTTP/1.1\r\nContent-Type: application/csp-report\r\nContent-Length: 2\r\n\r\n{}";
        let read = read_request(&mut open(request)).unwrap();
        assert_eq!(read.content_type, "application/csp-report");
        let bare = b"GET / HTTP/1.1\r\n\r\n";
        assert_eq!(read_request(&mut open(bare)).unwrap().content_type, "");
    }

    #[test]
    fn reads_a_violation_report_in_either_form_and_names_the_form() {
        covers!("SEC-070", "QA-053");
        // The csp-report form as Chromium and Firefox send it to a `report-uri`.
        let chromium = r#"{"csp-report":{"document-uri":"http://127.0.0.1:5/","referrer":"","violated-directive":"script-src-elem","effective-directive":"script-src-elem","original-policy":"default-src 'none'; report-uri /csp-report","disposition":"enforce","blocked-uri":"http://127.0.0.1:5/__/other.js","status-code":200,"script-sample":""}}"#;
        assert_eq!(
            violation(chromium).unwrap(),
            [Violation {
                form: "csp-report",
                blocked: String::from("http://127.0.0.1:5/__/other.js"),
                directive: String::from("script-src-elem"),
            }]
        );
        // The same form with only the directive as the policy wrote it, as a browser that sends
        // no `effective-directive` would: the directive's name still leads.
        let older = r#"{"csp-report":{"document-uri":"http://127.0.0.1:5/","violated-directive":"script-src http://127.0.0.1:5/app-1.js 'sha256-L'","original-policy":"x","blocked-uri":"http://127.0.0.1:5/__/other.js","status-code":0}}"#;
        let found = violation(older).unwrap();
        assert_eq!(found[0].form, "csp-report");
        assert!(found[0].directive.starts_with("script-src"));
        // The Reporting API's form: a list of entries, fields in camel case.
        let reporting = r#"[{"age":0,"type":"csp-violation","url":"http://127.0.0.1:5/","user_agent":"Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.2 Safari/605.1.15","body":{"documentURL":"http://127.0.0.1:5/","blockedURL":"http://127.0.0.1:5/__/other.js","effectiveDirective":"script-src-elem","originalPolicy":"x","disposition":"enforce","statusCode":200}}]"#;
        assert_eq!(
            violation(reporting).unwrap(),
            [Violation {
                form: "reporting-api",
                blocked: String::from("http://127.0.0.1:5/__/other.js"),
                directive: String::from("script-src-elem"),
            }]
        );
        // Anything else is named as such, with the body quoted.
        for (body, said) in [
            ("not json", "is not JSON"),
            (r#"{"other":1}"#, "neither the csp-report form"),
            (
                r#"{"csp-report":{"violated-directive":"x"}}"#,
                "no `blocked-uri`",
            ),
            (
                r#"[{"type":"deprecation","body":{}}]"#,
                "not a csp-violation",
            ),
            (
                r#"[{"type":"csp-violation","body":{"blockedURL":"x"}}]"#,
                "no `effectiveDirective`",
            ),
        ] {
            let problem = violation(body).unwrap_err();
            assert!(problem.contains(said), "{problem}");
            assert!(problem.contains(body), "{problem}");
        }
    }

    #[test]
    fn starts_on_a_display_when_told_and_can_withhold_graphics() {
        // Headless Firefox on a Linux runner offers no WebGL; on a display it can.
        covers!("QA-053");
        let headed = Session {
            headed: true,
            graphics: Graphics::Available,
        };
        let firefox = Kind::Firefox.capabilities(headed);
        assert_eq!(firefox["moz:firefoxOptions"]["args"], serde_json::json!([]));
        assert_eq!(
            firefox["moz:firefoxOptions"]["prefs"]["webgl.force-enabled"],
            true
        );
        let chrome = Kind::Chrome.capabilities(headed);
        assert_eq!(
            chrome["goog:chromeOptions"]["args"],
            serde_json::json!(chromium_arguments(headed, cfg!(target_os = "macos")))
        );
        assert_eq!(
            chromium_arguments(headed, false),
            ["--enable-unsafe-swiftshader", "--window-size=1024,768"]
        );
        let withheld = Session {
            headed: false,
            graphics: Graphics::Withheld,
        };
        let firefox = Kind::Firefox.capabilities(withheld);
        assert_eq!(
            firefox["moz:firefoxOptions"]["prefs"],
            serde_json::json!({ "webgl.disabled": true, "dom.webgpu.enabled": false })
        );
        let edge = Kind::Edge.capabilities(withheld);
        let arguments = edge["ms:edgeOptions"]["args"].as_array().unwrap();
        for argument in [
            "--headless=new",
            "--disable-3d-apis",
            "--disable-blink-features=WebGPU",
        ] {
            assert!(arguments.iter().any(|a| a == argument), "{argument}");
        }
    }

    #[test]
    fn says_in_one_line_what_the_browser_offers_for_drawing() {
        covers!("QA-053");
        let found = serde_json::json!({
            "webgl2": { "context": false, "statusMessage": "FEATURE_FAILURE_GLXTEST_FAILED" },
            "webgl": { "context": true, "version": "WebGL 1.0", "renderer": "llvmpipe" },
            "webgpu": false,
            "userAgent": "Mozilla/5.0 Firefox/161.0",
        });
        assert_eq!(
            graphics_line(&found),
            "webgl2 none (FEATURE_FAILURE_GLXTEST_FAILED); webgl WebGL 1.0 on llvmpipe; WebGPU \
             not offered; Mozilla/5.0 Firefox/161.0"
        );
        let silent = serde_json::json!({
            "webgl2": { "context": false, "statusMessage": null },
            "webgl": { "error": "SecurityError" },
        });
        assert_eq!(
            graphics_line(&silent),
            "webgl2 none (no reason given); webgl threw SecurityError; WebGPU not offered; \
             unknown browser"
        );
    }

    #[test]
    fn a_tampered_script_keeps_its_bytes_and_gains_a_comment() {
        covers!("SEC-072");
        let changed = tampered_script(b"export default 1;");
        assert!(changed.starts_with(b"export default 1;"));
        assert!(changed.ends_with(b"\n// changed\n"));
    }

    const PAGE_POLICY: &str = "default-src 'none'; script-src 'self' 'sha256-L' \
                               'wasm-unsafe-eval'; style-src 'sha256-S'; img-src 'self'; \
                               connect-src 'self' http://localhost:*; \
                               require-trusted-types-for 'script'; trusted-types 'none'";

    #[test]
    fn sends_each_path_the_headers_of_the_archives_samples_as_they_are() {
        covers!("REL-032", "SEC-070");
        let origin = Origin::parse("http://127.0.0.1:5").unwrap();
        let files = Files {
            script: "app-1.js",
            module: "app-1_bg.wasm",
            icon: "icon-1.png",
        };
        let rules = rules(PAGE_POLICY, &origin, &files).unwrap();
        let fixed = vec![(
            String::from("Content-Security-Policy-Report-Only"),
            String::from("x; report-uri /csp-report"),
        )];
        let value = |headers: &[(String, String)], name: &str| -> Vec<String> {
            headers
                .iter()
                .filter(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
                .collect()
        };
        let page = response_headers(&rules, &fixed, "/", Some("text/html; charset=utf-8"));
        let policy = value(&page, "Content-Security-Policy");
        assert_eq!(
            policy,
            [
                "default-src 'none'; script-src http://127.0.0.1:5/app-1.js 'sha256-L' \
                 'wasm-unsafe-eval'; style-src 'sha256-S'; img-src http://127.0.0.1:5/icon-1.png; \
                 connect-src 'self' http://localhost:*; require-trusted-types-for 'script'; \
                 trusted-types 'none'; frame-ancestors 'none'"
            ]
        );
        assert_eq!(value(&page, "X-Frame-Options"), ["DENY"]);
        assert_eq!(value(&page, "Cross-Origin-Opener-Policy"), ["same-origin"]);
        assert_eq!(value(&page, "X-Content-Type-Options"), ["nosniff"]);
        assert_eq!(value(&page, "Referrer-Policy"), ["no-referrer"]);
        assert_eq!(value(&page, "Cache-Control"), ["no-cache"]);
        assert_eq!(value(&page, "Content-Type"), ["text/html; charset=utf-8"]);
        assert_eq!(value(&page, "Content-Security-Policy-Report-Only").len(), 1);
        let module = response_headers(&rules, &fixed, "/app-1_bg.wasm", Some("x/y"));
        assert_eq!(value(&module, "Content-Type"), ["application/wasm"]);
        assert_eq!(
            value(&module, "Cache-Control"),
            ["public, max-age=31536000, immutable"]
        );
        // Without the rules: no caching, and the route's type.
        let plain = response_headers(&[], &fixed, "/app-1.js", Some("text/javascript"));
        assert_eq!(value(&plain, "Cache-Control"), ["no-store"]);
        assert_eq!(value(&plain, "Content-Type"), ["text/javascript"]);
        assert!(value(&plain, "Content-Security-Policy").is_empty());
    }

    #[test]
    fn takes_out_the_preload_link_and_nothing_else() {
        covers!("SEC-072");
        let page = "<head>\n<script type=\"importmap\">{}</script>\n\
                    <link rel=\"modulepreload\" href=\"/app-1.js\" crossorigin=\"anonymous\" \
                    integrity=\"sha384-x\">\n<script type=\"module\">import('/app-1.js');</script>\n";
        let changed =
            String::from_utf8(without_preload(page.as_bytes(), "app-1.js").unwrap()).unwrap();
        assert_eq!(
            changed,
            "<head>\n<script type=\"importmap\">{}</script>\n\
             <script type=\"module\">import('/app-1.js');</script>\n"
        );
        assert!(without_preload(changed.as_bytes(), "app-1.js").is_err());
        let twice = format!("{page}{page}");
        assert!(without_preload(twice.as_bytes(), "app-1.js").is_err());
    }

    #[test]
    fn knows_which_browsers_have_trusted_types_and_import_map_integrity() {
        covers!("SEC-070", "SEC-072");
        let chrome = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
                      Chrome/150.0.0.0 Safari/537.36";
        let edge = format!("{chrome} Edg/149.0.1.2");
        let firefox = "Mozilla/5.0 (X11; Linux x86_64; rv:150.0) Gecko/20100101 Firefox/150.0";
        assert_eq!(major_version(Kind::Chrome, chrome), Some(150));
        assert_eq!(major_version(Kind::Edge, &edge), Some(149));
        assert_eq!(major_version(Kind::Firefox, firefox), Some(150));
        for (kind, agent) in [
            (Kind::Chrome, chrome),
            (Kind::Edge, edge.as_str()),
            (Kind::Firefox, firefox),
        ] {
            for feature in [Feature::TrustedTypes, Feature::ImportMapIntegrity] {
                assert_eq!(lacks(kind, feature, agent), None, "{kind:?} {feature:?}");
            }
        }
        let old_firefox = firefox.replace("Firefox/150.0", "Firefox/140.0");
        assert!(lacks(Kind::Firefox, Feature::TrustedTypes, &old_firefox).is_some());
        assert_eq!(
            lacks(Kind::Firefox, Feature::ImportMapIntegrity, &old_firefox),
            None
        );
        let old_chrome = chrome.replace("Chrome/150", "Chrome/120");
        assert!(lacks(Kind::Chrome, Feature::ImportMapIntegrity, &old_chrome).is_some());
        assert!(lacks(Kind::Edge, Feature::TrustedTypes, "no version").is_some());
        // Safari's version follows `Version/`; its `Safari/` is the WebKit build.
        let safari = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
                      (KHTML, like Gecko) Version/27.2 Safari/605.1.15";
        assert_eq!(major_version(Kind::Safari, safari), Some(27));
        assert_eq!(major_version(Kind::Safari, chrome), None);
        for feature in [Feature::TrustedTypes, Feature::ImportMapIntegrity] {
            assert_eq!(lacks(Kind::Safari, feature, safari), None, "{feature:?}");
        }
        // Safari 18, a supported previous version, has the import map's check but not Trusted
        // Types (KC-232); 17 has neither.
        let safari_18 = safari.replace("Version/27.2", "Version/18.6");
        assert!(lacks(Kind::Safari, Feature::TrustedTypes, &safari_18).is_some());
        assert_eq!(
            lacks(Kind::Safari, Feature::ImportMapIntegrity, &safari_18),
            None
        );
        let safari_17 = safari.replace("Version/27.2", "Version/17.6");
        assert!(lacks(Kind::Safari, Feature::ImportMapIntegrity, &safari_17).is_some());
        // A user agent without `Version/` says so, rather than passing for a version.
        let unread = lacks(
            Kind::Safari,
            Feature::TrustedTypes,
            "Mozilla/5.0 AppleWebKit/605.1.15",
        )
        .unwrap();
        assert!(unread.contains("cannot be read"), "{unread}");
    }

    #[test]
    fn keeps_the_last_output_of_the_driver() {
        covers!("QA-053");
        let mut tail = Tail::default();
        tail.push(&[b'a'; OUTPUT_TAIL]);
        tail.push(b"\nlast line\n");
        assert_eq!(tail.0.len(), OUTPUT_TAIL);
        assert!(tail.0.ends_with(b"last line\n"));
        assert_eq!(last_lines("one\n\ntwo\nthree\n", 2), "    two\n    three");
    }

    #[test]
    fn a_tampered_module_keeps_its_bytes_and_gains_a_custom_section() {
        covers!("SEC-072");
        let module = b"\0asm\x01\0\0\0";
        let changed = tampered(module);
        assert!(changed.starts_with(module));
        // Section id 0, its size, then the name's length and the name.
        let section = &changed[module.len()..];
        assert_eq!(section[0], 0);
        assert_eq!(usize::from(section[1]), section[2..].len());
        assert_eq!(usize::from(section[2]), section[3..].len());
    }

    /// A stand-in driver on loopback: answers one request with `answer`, then keeps the
    /// connection open for `hold`, as a driver that ignores `Connection: close` would.
    fn stand_in(answer: &'static [u8], hold: std::time::Duration) -> u16 {
        use std::io::{BufRead, Write};
        let listener = crate::loopback_listener().unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            stream.write_all(answer).unwrap();
            stream.flush().unwrap();
            std::thread::sleep(hold);
        });
        port
    }

    #[test]
    fn a_driver_that_keeps_the_connection_open_is_answered_promptly() {
        covers!("QA-053");
        let hold = std::time::Duration::from_secs(20);
        let wait = std::time::Duration::from_secs(10);
        for answer in [
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: 30\r\n\r\n{\"value\":{\"ready\":true,\"x\":1}}".as_slice(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\n{\"value\":{\"ready\r\ne\r\n\":true,\"x\":1}}\r\n0\r\n\r\n".as_slice(),
        ] {
            let port = stand_in(answer, hold);
            let started = std::time::Instant::now();
            let value = request(port, "GET", "/status", None, wait).unwrap();
            assert_eq!(value["ready"], true);
            assert!(
                started.elapsed() < std::time::Duration::from_secs(3),
                "the answer took {:?}",
                started.elapsed()
            );
        }
    }

    #[test]
    fn a_driver_that_does_not_answer_or_does_not_listen_is_named_as_such() {
        covers!("QA-053");
        let port = stand_in(b"", std::time::Duration::from_secs(5));
        let started = std::time::Instant::now();
        let problem = request(
            port,
            "GET",
            "/status",
            None,
            std::time::Duration::from_millis(500),
        )
        .unwrap_err();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "{problem}"
        );
        assert!(
            problem.contains("no complete answer within 500 ms"),
            "{problem}"
        );
        let closed = {
            let listener = crate::loopback_listener().unwrap();
            listener.local_addr().unwrap().port()
        };
        let problem = request(
            closed,
            "GET",
            "/status",
            None,
            std::time::Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(
            problem.contains("cannot connect to 127.0.0.1:"),
            "{problem}"
        );
        let port = stand_in(
            b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nnot json!",
            std::time::Duration::from_secs(1),
        );
        let problem = request(
            port,
            "GET",
            "/status",
            None,
            std::time::Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(
            problem.contains("not JSON") && problem.contains("not json!"),
            "{problem}"
        );
    }

    #[test]
    fn a_failure_says_the_step_and_the_problem_first_and_the_drivers_last_lines() {
        covers!("QA-053");
        let output: String = (1..=50).map(|n| format!("line {n}\n")).collect();
        let message = failure_message(
            "start the WebDriver",
            "the driver was not ready within 20 s (100 requests for its status); the last: \
             cannot connect: refused",
            "/usr/bin/chromedriver on port 9515, exited (exit status: 1), started 3 times",
            &output,
        );
        let lines: Vec<&str> = message.lines().collect();
        assert!(
            lines[0].starts_with("step `start the WebDriver` failed: the driver was not ready")
        );
        assert!(lines[0].contains("refused"));
        assert!(lines[1].contains("exited (exit status: 1)"));
        assert_eq!(lines.len(), 3 + 20, "{message}");
        assert_eq!(lines[3], "    line 31");
        assert_eq!(lines[22], "    line 50");
        assert!(failure_message("s", "p", "d", "").ends_with("(none)"));
    }

    #[test]
    fn an_answer_that_trickles_in_is_given_up_at_the_calls_deadline() {
        covers!("QA-053");
        use std::io::{BufRead, Write};
        let listener = crate::loopback_listener().unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n");
            for _ in 0..100 {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if stream.write_all(b" ").is_err() {
                    break;
                }
            }
        });
        let started = std::time::Instant::now();
        let problem = request(
            port,
            "GET",
            "/status",
            None,
            std::time::Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(
            started.elapsed() < std::time::Duration::from_millis(2500),
            "took {:?}: {problem}",
            started.elapsed()
        );
    }

    #[test]
    fn only_a_missing_icon_that_the_browser_guessed_is_passed_over() {
        covers!("QA-053");
        for kind in [Kind::Chrome, Kind::Edge, Kind::Firefox, Kind::Safari] {
            assert!(
                guessed_by_the_browser(kind, "/favicon.ico", 404),
                "{kind:?}"
            );
            assert!(
                guessed_by_the_browser(kind, "/favicon.ico?v=1", 404),
                "{kind:?}"
            );
            // Any other answer for it is a fault of the server, not a guess of the browser.
            for status in [200, 304, 403, 500, 503] {
                assert!(
                    !guessed_by_the_browser(kind, "/favicon.ico", status),
                    "{kind:?} {status}"
                );
            }
            // A file the page itself asks for is never passed over.
            assert!(
                !guessed_by_the_browser(kind, "/index.html", 404),
                "{kind:?}"
            );
        }
        for path in ["/apple-touch-icon.png", "/apple-touch-icon-precomposed.png"] {
            assert!(guessed_by_the_browser(Kind::Safari, path, 404));
            assert!(!guessed_by_the_browser(Kind::Safari, path, 500));
            assert!(!guessed_by_the_browser(Kind::Chrome, path, 404));
        }
    }
}
