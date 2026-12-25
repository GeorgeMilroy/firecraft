//! Browser tests of the store's adapters on IndexedDB and Web Locks (W).
//!
//! `cargo xtask wasm smoke` builds the probe (`apps/firecraft-web/examples/browser_probe.rs`),
//! binds it, and names its directory in [`PROBE_VARIABLE`]. Each test serves it beside the app's
//! build, under `/probe/`, with a page of its own whose module script imports it, runs the one
//! function the address names with a database prefix of the test's own, and writes the line the
//! function answers into the root element ([`LINE_MARK`]); the test waits for that mark. The page
//! is served by the same server, at the same origin as the app, so it reaches the same IndexedDB,
//! Web Locks and WebCrypto. It is not the app's page, so the app's content security policy is
//! neither used nor changed: IndexedDB, WebCrypto and Web Locks are not governed by any directive
//! of a policy, so the app needs none to reach them.
//!
//! Every line is recorded for the run's public notice, whether it passed or not, so that the
//! first run in each browser can be read from the notice alone.

use std::time::{Duration, Instant};

use firecraft_testkit::covers;
use firecraft_testkit::web::{Browser, Setup, observe};

use super::{Session, open_with};

/// The directory of the bound probe, which `cargo xtask wasm smoke` sets.
const PROBE_VARIABLE: &str = "FIRECRAFT_WEB_PROBE";
/// The mark of the root element that holds the probe's answer.
const LINE_MARK: &str = "data-fc-probe-line";
/// How long one function of the probe may take: the conformance suite opens a database for each
/// of its checks and writes 8 MiB in one batch.
pub(super) const PROBE_TIMEOUT: Duration = Duration::from_secs(150);

/// The probe's page: it imports the probe, runs the function named by `run` in the address with
/// the prefix `prefix`, and writes its line (or why it could not) into the root element.
///
/// It keeps what its `pagehide` saw in `window.fcPageHide` (`persisted` and the document's
/// `readyState`), which a test reads after going back to learn whether the browser showed the
/// page again out of its back/forward cache. Like the app's page, it loads again when it is
/// shown again out of that cache (LOC-069), unless its address has `shown_again=keep`, for the
/// test that must find the page as it was left.
const PAGE: &str = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<title>FireCraft browser probe</title>\n</head>\n<body>\n<script type=\"module\">\n\
const root = document.documentElement;\n\
const answer = line => root.setAttribute('data-fc-probe-line', line);\n\
window.addEventListener('pagehide', event => {\n\
  window.fcPageHide = { persisted: event.persisted, readyState: document.readyState };\n\
});\n\
try {\n\
  const query = new URLSearchParams(location.search);\n\
  const probe = await import('/probe/browser_probe.js');\n\
  await probe.default();\n\
  if (query.get('shown_again') !== 'keep') { probe.reload_when_shown_again(); }\n\
  const run = probe[query.get('run')];\n\
  if (typeof run !== 'function') { answer('fail: the probe has no function ' + query.get('run')); }\n\
  else { answer(String(await run(query.get('prefix')))); }\n\
} catch (error) {\n\
  answer('fail: the probe threw ' + String(error && error.name) + ' ' + String(error && error.message));\n\
}\n\
</script>\n</body>\n</html>\n";

/// The probe's files and page, as extra files of the server.
pub(super) fn probe_files() -> Result<Vec<(String, Vec<u8>)>, String> {
    let dir = std::env::var_os(PROBE_VARIABLE).ok_or_else(|| {
        format!("{PROBE_VARIABLE} is not set: run the browser tests with `cargo xtask wasm smoke`")
    })?;
    let dir = std::path::PathBuf::from(dir);
    let mut files = vec![(String::from("probe/index.html"), PAGE.as_bytes().to_vec())];
    for name in ["browser_probe.js", "browser_probe_bg.wasm"] {
        let bytes = std::fs::read(dir.join(name))
            .map_err(|problem| format!("the probe's {name} cannot be read: {problem}"))?;
        files.push((format!("probe/{name}"), bytes));
    }
    Ok(files)
}

/// The app's build served with the probe beside it, and a browser on the app's page.
fn session() -> Result<Session, String> {
    let setup = Setup {
        extra: probe_files()?,
        ..Setup::default()
    };
    let mut session = open_with(&setup)?;
    session.check_started()?;
    Ok(session)
}

/// The line the probe's page wrote, once it wrote one. One attempt to read it may fail, as it can
/// while the page loads itself again (`host_shown_again`); the second in a row is an error.
pub(super) fn wait_for_line(browser: &Browser, timeout: Duration) -> Result<String, String> {
    let started = Instant::now();
    let mut failed = false;
    loop {
        let read = browser.execute(&format!(
            "return document.documentElement.getAttribute('{LINE_MARK}');"
        ));
        match read {
            Ok(value) => {
                if let Some(line) = value.as_str() {
                    return Ok(line.to_owned());
                }
                failed = false;
            }
            Err(problem) if failed => return Err(problem),
            Err(_) => failed = true,
        }
        if started.elapsed() >= timeout {
            return Err(format!(
                "the probe wrote no line within {} s",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Runs `function` of the probe on its page and returns its line, recorded for the run's notice
/// whatever it says, its verdict first.
fn run(session: &mut Session, function: &str) -> Result<String, String> {
    let url = format!(
        "{}probe/index.html?run={function}&prefix=fc-probe-{function}",
        session.server.url()
    );
    session.browser.goto(&url)?;
    let line = match wait_for_line(&session.browser, PROBE_TIMEOUT) {
        Ok(line) => line,
        Err(problem) => {
            let diagnosis = session.browser.diagnosis();
            return Err(format!("{function}: {problem}\n  {diagnosis}"));
        }
    };
    let (verdict, rest) = line.split_once(": ").unwrap_or(("fail", line.as_str()));
    observe(&format!("{verdict} {:?} {function}: {rest}", session.kind))
        .map_err(|problem| format!("the line was not recorded: {problem}"))?;
    Ok(line)
}

/// Runs `function` in a session of its own, and fails with its line unless it passed.
pub(super) fn passes(function: &str) -> Result<(), String> {
    let mut session = session()?;
    let line = run(&mut session, function)?;
    if line.starts_with("pass:") {
        Ok(())
    } else {
        Err(line)
    }
}

/// What the origin holds outside IndexedDB, and the names of its IndexedDB databases, as
/// `{ cookies, local, session, local_keys, session_keys, caches, files, databases }`.
const OUTSIDE_INDEXEDDB: &str = "const done = arguments[arguments.length - 1];\
     setTimeout(() => done({ error: 'no answer' }), 15000);\
     const found = { cookies: document.cookie, local: localStorage.length, \
       session: sessionStorage.length, local_keys: Object.keys(localStorage), \
       session_keys: Object.keys(sessionStorage) };\
     const databases = typeof indexedDB.databases === 'function' \
       ? indexedDB.databases().then(list => list.map(database => database.name).sort()) \
       : Promise.resolve('none');\
     const caches_ = typeof caches === 'undefined' ? Promise.resolve('none') \
       : caches.keys().then(keys => keys.length);\
     const files = navigator.storage && navigator.storage.getDirectory \
       ? navigator.storage.getDirectory().then(async root => { let n = 0; \
           for await (const entry of root.keys()) { n += 1; } return n; }) \
           .catch(error => 'refused ' + error.name) \
       : Promise.resolve('none');\
     Promise.all([caches_, files, databases]).then(([c, f, d]) => { found.caches = c; \
       found.files = f; found.databases = d; done(found); }, \
       error => done({ error: String(error) }));";

/// The databases of the origin that are not the probe's own (named with its prefix,
/// `fc-probe-`): exactly the app's store, `firecraft`, which the app's page opened at start
/// (LOC-008). Its copy before a migration, `firecraft-premigration`, exists only while a
/// migration runs, and none runs here. `None` when the answer is not a list of names.
fn app_databases(databases: &serde_json::Value) -> Option<Vec<String>> {
    let names = databases.as_array()?;
    let mut found = Vec::new();
    for name in names {
        let name = name.as_str()?;
        if !name.starts_with("fc-probe-") {
            found.push(name.to_owned());
        }
    }
    Some(found)
}

/// Runs the store through the probe, then fails unless the origin holds nothing outside
/// IndexedDB; the line is recorded either way.
fn nothing_outside_indexeddb() -> Result<(), String> {
    let mut session = session()?;
    let line = run(&mut session, "store_on_indexeddb")?;
    if !line.starts_with("pass:") {
        return Err(line);
    }
    let found = session.browser.execute_async(OUTSIDE_INDEXEDDB)?;
    let at = |field: &str| found.get(field).cloned().unwrap_or_default();
    let no_keys = serde_json::Value::Array(Vec::new());
    let clean = at("cookies") == ""
        && at("local") == 0
        && at("session") == 0
        && at("local_keys") == no_keys
        && at("session_keys") == no_keys
        && app_databases(&at("databases")).is_some_and(|names| names == ["firecraft"])
        && (at("caches") == 0 || at("caches") == "none")
        && (at("files") == 0
            || at("files") == "none"
            || at("files")
                .as_str()
                .is_some_and(|text| text.starts_with("refused")));
    let verdict = if clean { "pass" } else { "fail" };
    let line = format!("{verdict} {:?} outside IndexedDB: {found}", session.kind);
    observe(&line).map_err(|problem| format!("the line was not recorded: {problem}"))?;
    if clean { Ok(()) } else { Err(line) }
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_store_on_indexeddb_passes_the_conformance_suite() {
    covers!(W: "ARC-024", "LOC-030");
    passes("conformance").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_store_crate_reads_its_records_back_from_indexeddb_after_reopening_and_a_rewrite() {
    covers!(W: "LOC-067", "ARC-024");
    passes("store_on_indexeddb").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_tab_that_lost_the_store_writes_nothing_after_the_takeover() {
    covers!(W: "ARC-045");
    passes("epoch_fence").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_web_lock_admits_one_holder_and_tells_the_one_it_was_taken_from() {
    covers!(W: "ARC-045", "LOC-031");
    passes("instance_lock").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_copy_before_a_migration_holds_every_record() {
    covers!(W: "LOC-022");
    passes("copy_before_migration").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn indexeddb_returns_the_store_keys_in_byte_order() {
    covers!(W: "LOC-063");
    passes("key_order").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_browser_clock_passes_the_conformance_checks_of_sleep() {
    // `setTimeout` in a visible tab: a sleep ends no earlier than asked by `performance.now()`,
    // a dropped one clears its timeout, and two end in deadline order.
    covers!(W: "ARC-037");
    passes("clock").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn requests_are_placed_where_the_browser_admits_them() {
    // Records whether a continuation of a Rust future may still place a request during a
    // success event, and whether a request placed after a wait on WebCrypto is refused or
    // admitted, which differs by engine (KC-089), and the durability write transactions report
    // (KC-335). The adapter relies on none of the three: it places its requests from request
    // callbacks, and the test fails only on an answer no engine may give.
    covers!(W: "ARC-024", "LOC-030");
    passes("placement").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_request_awaited_after_it_has_ended_still_gives_its_outcome() {
    // Two reads of one transaction, awaited through the adapter's wait only once both have
    // ended, as a scan awaits its second read after its first: each gives its outcome, where a
    // wait that set its handlers after the events had fired would never end.
    covers!(W: "ARC-024");
    passes("late_request").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_store_leaves_nothing_outside_indexeddb() {
    // After the store has been written and read through the probe, the origin holds no cookie,
    // no key in `localStorage` or `sessionStorage`, no Cache API entry and nothing in the
    // origin-private file system, and its IndexedDB databases are exactly the app's store and
    // the probe's own (LOC-008). Where an interface is missing, the browser cannot hold anything
    // in it, and the line says so; every engine FireCraft supports lists its databases.
    covers!(W: "LOC-008");
    nothing_outside_indexeddb().unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_file_the_page_holds_is_read_in_pieces_no_longer_than_asked() {
    // The source over a `File` (from a file input or a drop) and over pasted bytes reads with
    // `Blob.slice`, so a large file is never in memory whole.
    covers!(W: "ARC-066");
    passes("file_source").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_download_holds_every_part_written_under_a_safe_name() {
    // The link is read, not clicked: nothing reaches the machine's download folder.
    covers!(W: "ARC-066");
    passes("download_link").unwrap_or_else(|problem| panic!("{problem}"));
}
