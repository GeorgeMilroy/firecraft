//! Browser tests (W) of a page left with a write in flight (LOC-069): the adapters' `pagehide`
//! listener ends what the page has open in the browser's database, so that a page the browser
//! keeps in its back/forward cache cannot make the next page's transactions wait, and the app
//! shown again out of that cache loads again and holds the store again.
//!
//! The pairs run in two documents of the probe's page (`mod leaving` of
//! `apps/firecraft-web/examples/browser_probe.rs`): the first keeps a strict write on `records`
//! in flight and answers once it has loaded and painted, so that the browser may cache it (KC-439,
//! KC-440); the test then leaves it for the second, which writes to the same database.
//!
//! - Through the adapters, the second document's write must finish in every browser.
//! - With a write made with IndexedDB directly, which no listener ends, what the second
//!   document's write did is recorded, not judged: these lines settle what Safari does with a
//!   cached page's transaction (KC-448), whether an upgrade frees it (KC-451), and, with the
//!   first page left by `location.replace`, which WebKit never caches, whether a destroyed page
//!   strands its transaction (KC-447). After a navigation the test goes back and reads what the
//!   first page's `pagehide` saw, if the page is still there: then it came out of the cache.
//!
//! Each test has a session, a server and so an origin of its own, so a page one of them leaves
//! behind holds no database another test uses. Every line is recorded for the run's notice,
//! `<verdict> <Browser> <what>: <line>`; the browser's name and version are in the notice's line
//! of `the_app_starts_in_the_browser`.

use std::time::{Duration, Instant};

use firecraft_testkit::covers;
use firecraft_testkit::web::{NOT_STARTED, STARTED, Setup, observe};
use serde_json::Value;

use super::adapters::{PROBE_TIMEOUT, wait_for_line};
use super::vault::{line_of, record, session_with};
use super::{Session, open_with};

/// The name of the store's Web Lock (`firecraft_platform_web::indexeddb::LOCK_NAME`).
const LOCK_NAME: &str = "firecraft-store";
/// The mark set on the app's page before it is left, which a new document does not have.
const MARK: &str = "fcLeavingMark";
/// How long the app shown again may take to hold the store's lock again.
const HELD_AGAIN: Duration = Duration::from_secs(30);
/// Another page of the origin, with content, to leave the app for.
const ELSEWHERE: &str = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<title>Another page</title>\n</head>\n<body>\n<p>Another page of the same origin, which the \
browser tests open to leave the app and then go back to it.</p>\n</body>\n</html>\n";

/// The address of the probe's page running `function` with `prefix`; with `keep`, the page does
/// not load again when it is shown again out of the back/forward cache, so that the test finds
/// it as it was left.
fn probe_url(session: &Session, function: &str, prefix: &str, keep: bool) -> String {
    let shown_again = if keep { "&shown_again=keep" } else { "" };
    format!(
        "{}probe/index.html?run={function}&prefix={prefix}{shown_again}",
        session.server.url()
    )
}

/// The line of the document of the probe's page that runs `function`, once that document is
/// the current one and has written it. A page that navigates by itself leaves the old document
/// current for a moment, with its own line; that line is not taken.
fn line_at(session: &Session, function: &str) -> String {
    let started = Instant::now();
    let wanted = format!("run={function}&");
    loop {
        let found = session.browser.execute(
            "return [location.search, \
             document.documentElement.getAttribute('data-fc-probe-line')];",
        );
        if let Ok(found) = &found
            && found[0]
                .as_str()
                .is_some_and(|search| search.contains(&wanted))
            && let Some(line) = found[1].as_str()
        {
            return line.to_owned();
        }
        if started.elapsed() >= PROBE_TIMEOUT {
            return format!(
                "fail: no document running {function} wrote a line within {} s (last read: {})",
                PROBE_TIMEOUT.as_secs(),
                found.map_or_else(|problem| problem, |found| found.to_string())
            );
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Records `line` of `what` for the notice, its verdict first, without judging it.
fn note(session: &Session, what: &str, line: &str) -> Result<(), String> {
    let (verdict, rest) = line.split_once(": ").unwrap_or(("fail", line));
    observe(&format!("{verdict} {:?} {what}: {rest}", session.kind))
        .map_err(|problem| format!("the line of {what} was not recorded: {problem}"))
}

/// The first document of the pair that the page's record does not know, recorded; the test
/// cannot observe anything when it did not start its write.
fn leave_unrecorded(session: &mut Session, prefix: &str, then: &str) -> Result<(), String> {
    let url = probe_url(session, "leave_in_flight_unrecorded", prefix, true);
    let first = match session.browser.goto(&url) {
        Ok(()) => wait_for_line(&session.browser, PROBE_TIMEOUT)
            .unwrap_or_else(|problem| format!("fail: {problem}")),
        Err(problem) => format!("fail: the probe's page did not open: {problem}"),
    };
    note(
        session,
        &format!("leave_in_flight_unrecorded (then {then})"),
        &first,
    )?;
    if first.starts_with("pass:") {
        Ok(())
    } else {
        Err(format!(
            "the first page did not keep a write in flight, so nothing could be observed: {first}"
        ))
    }
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_page_left_with_a_write_in_flight_through_the_adapters_holds_up_no_write_of_the_next_page() {
    // The first document keeps a strict write on `records` in flight through the adapters, and
    // has loaded and painted, so that the browser may keep it in its back/forward cache. Its
    // `pagehide` listener aborts that write, closes the connection and lets the page go; the next
    // document's strict write to the same database finishes within 10 s in every browser.
    covers!(W: "LOC-069");
    let mut session = session_with(Vec::new()).unwrap_or_else(|problem| panic!("{problem}"));
    let prefix = "fc-leaving-recorded";
    let first = line_of(&mut session, "leave_in_flight", prefix);
    let first = record(&session, "leave_in_flight", &first);
    let second = line_of(&mut session, "after_leave", prefix);
    let second = record(&session, "after_leave", &second);
    first
        .and(second)
        .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn what_the_browser_does_with_a_cacheable_pages_write_that_no_listener_ends() {
    // Recorded, not judged (KC-448, KC-451): the first document keeps a write made with
    // IndexedDB directly in flight, which no listener ends, and is left by a navigation, after
    // which the browser may cache it. The second document's write either finishes or not within
    // 10 s; when not, whether an upgrade to a higher version frees it. The test then goes back:
    // the first page's `pagehide` record still there, with `persisted` true, means it came out
    // of the back/forward cache; none means it was loaded anew. Fails only when the first page
    // could not keep its write in flight, or a line could not be recorded.
    covers!(W: "LOC-069");
    let mut session = session_with(Vec::new()).unwrap_or_else(|problem| panic!("{problem}"));
    let prefix = "fc-leaving-cacheable";
    leave_unrecorded(&mut session, prefix, "left by a navigation")
        .unwrap_or_else(|problem| panic!("{problem}"));
    let second = line_of(&mut session, "after_leave_unrecorded", prefix);
    note(
        &session,
        "after_leave_unrecorded (the first page left by a navigation)",
        &second,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
    let shown = session.browser.back().and_then(|()| {
        session.browser.execute(
            "const entry = performance.getEntriesByType('navigation')[0];\
             return { pageHide: window.fcPageHide === undefined ? null : window.fcPageHide, \
             navigation: entry ? entry.type : null, search: location.search, \
             line: document.documentElement.getAttribute('data-fc-probe-line') };",
        )
    });
    let line = match &shown {
        Ok(found) if found["pageHide"]["persisted"] == Value::Bool(true) => format!(
            "pass: what the browser did, not judged (KC-448): the first page came out of the \
             back/forward cache: {found}"
        ),
        Ok(found) if found["pageHide"].is_null() => format!(
            "pass: what the browser did, not judged (KC-448): the first page was loaded anew: \
             {found}"
        ),
        Ok(found) => format!(
            "pass: what the browser did, not judged (KC-448): the first page is there, but its \
             pagehide was not persisted: {found}"
        ),
        Err(problem) => format!("fail: going back was not observed: {problem}"),
    };
    note(&session, "leave_in_flight_unrecorded shown again", &line)
        .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn what_the_browser_does_with_a_destroyed_pages_write_that_no_listener_ends() {
    // Recorded, not judged (KC-447, KC-451): as the test before, but the first page leaves by
    // `location.replace`, called by the page itself once its line was read, which WebKit never
    // caches. A second document that waits here too shows that a destroyed page strands its
    // transaction in this browser.
    covers!(W: "LOC-069");
    let mut session = session_with(Vec::new()).unwrap_or_else(|problem| panic!("{problem}"));
    let prefix = "fc-leaving-replaced";
    leave_unrecorded(&mut session, prefix, "left by location.replace")
        .unwrap_or_else(|problem| panic!("{problem}"));
    let next = probe_url(&session, "after_leave_unrecorded", prefix, false);
    let address = Value::from(next.as_str()).to_string();
    let second = match session
        .browser
        .execute(&format!("location.replace({address}); return true;"))
    {
        Ok(_) => line_at(&session, "after_leave_unrecorded"),
        Err(problem) => format!("fail: location.replace was refused: {problem}"),
    };
    note(
        &session,
        "after_leave_unrecorded (the first page left by location.replace)",
        &second,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}

/// The app's page as the test reads it: the mark, the start mark, how the document was loaded
/// and the names of the Web Locks the page holds.
fn app_state(session: &Session) -> Result<Value, String> {
    session.browser.execute_async(&format!(
        "const done = arguments[arguments.length - 1];\
         const entry = performance.getEntriesByType('navigation')[0];\
         const state = {{ mark: typeof window.{MARK}, \
           started: document.documentElement.hasAttribute('{STARTED}'), \
           failed: {not_started}.filter(mark => document.documentElement.hasAttribute(mark)), \
           navigation: entry ? entry.type : null }};\
         setTimeout(() => done(Object.assign(state, {{ held: 'no answer' }})), 5000);\
         if (!navigator.locks) {{ done(Object.assign(state, {{ held: null }})); }}\
         else {{ navigator.locks.query().then(\
           found => done(Object.assign(state, {{ held: found.held.map(lock => lock.name) }})),\
           error => done(Object.assign(state, {{ held: String(error) }}))); }}",
        not_started = Value::from(NOT_STARTED.to_vec())
    ))
}

/// Whether the page's state shows the store's lock held.
fn holds_the_store(state: &Value) -> bool {
    state["held"]
        .as_array()
        .is_some_and(|names| names.iter().any(|name| name == LOCK_NAME))
}

/// Reads the app's state until `ready` says yes or `limit` has passed; the last state read (or
/// why none was), and how long it took.
fn wait_for_state(
    session: &Session,
    limit: Duration,
    ready: impl Fn(&Value) -> bool,
) -> (Result<Value, String>, Duration) {
    let started = Instant::now();
    loop {
        // A page that loads again while it is read answers with an error: it is read again.
        let state = app_state(session);
        if state.as_ref().is_ok_and(&ready) || started.elapsed() >= limit {
            return (state, started.elapsed());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_app_shown_again_after_it_was_left_is_a_new_page_that_holds_the_store_again() {
    // The app holds the store's lock; a mark is set on its page, which is left for another page
    // of the origin, and the test goes back. Whether the browser loads the page anew or shows
    // it out of its back/forward cache, where the app loads itself again (`pageshow` with
    // `persisted`), the page is a new document: the mark is gone, the app has started, and it
    // holds the store's lock again within 30 s. A page left without letting its lock go, or kept
    // as it was, fails here. How the new document was loaded (`back_forward`, or `reload` when
    // the app loaded itself again out of the cache) is recorded, not judged.
    covers!(W: "LOC-069");
    let setup = Setup {
        extra: vec![(
            String::from("elsewhere.html"),
            ELSEWHERE.as_bytes().to_vec(),
        )],
        ..Setup::default()
    };
    let mut session = open_with(&setup).unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let (before, _) = wait_for_state(&session, HELD_AGAIN, holds_the_store);
    let before = before.unwrap_or_else(|problem| panic!("the app's page was not read: {problem}"));
    assert!(
        holds_the_store(&before),
        "the app did not hold the store's lock before it was left: {before}"
    );
    session
        .browser
        .execute(&format!(
            "window.{MARK} = 'set before leaving'; return true;"
        ))
        .unwrap_or_else(|problem| panic!("the mark was not set: {problem}"));
    let elsewhere = format!("{}elsewhere.html", session.server.url());
    session
        .browser
        .goto(&elsewhere)
        .and_then(|()| session.browser.back())
        .unwrap_or_else(|problem| panic!("{problem}"));
    let (after, took) = wait_for_state(&session, HELD_AGAIN, |state| {
        state["mark"] == "undefined" && state["started"] == true && holds_the_store(state)
    });
    let mut problems = Vec::new();
    let line = match &after {
        Ok(state) => {
            if state["mark"] != "undefined" {
                problems.push("the mark is still there: the page was shown as it was left");
            }
            if state["started"] != true {
                problems.push("the app has not started again");
            }
            if !holds_the_store(state) {
                problems.push("the page does not hold the store's lock again");
            }
            format!(
                "navigation {} (recorded, not judged), after {} ms: {state}",
                state["navigation"],
                took.as_millis()
            )
        }
        Err(problem) => {
            problems.push("the page was not read");
            format!("after {} ms: {problem}", took.as_millis())
        }
    };
    let verdict = if problems.is_empty() { "pass" } else { "fail" };
    let line = if problems.is_empty() {
        format!("{verdict}: {line}")
    } else {
        format!(
            "{verdict}: {} within {} s | {line}",
            problems.join("; "),
            HELD_AGAIN.as_secs()
        )
    };
    record(&session, "app shown again", &line).unwrap_or_else(|problem| panic!("{problem}"));
}
