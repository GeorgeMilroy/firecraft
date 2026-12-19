//! The web smoke tests (QA-053): the finished web build in a real browser, served from loopback.
//!
//! Each test is marked ignored, so that an ordinary test run reports it as skipped: it needs the
//! finished build and a WebDriver that is already installed. `cargo xtask wasm smoke` checks for
//! both, reports that the tests did not run when there is no driver, and otherwise runs them with
//! the `web` nextest profile. See `src/web.rs`.
//!
//! A test that cannot open the app fails with the step that failed (read the environment, serve
//! the build, start the WebDriver, start a session, open the page, wait for the app), the
//! driver's state and last output, and what the page and the browser said.

use firecraft_testkit::covers;
use firecraft_testkit::web::{
    Browser, FAILED, NOT_STARTED, REFUSED, SETTLE, START_TIMEOUT, STARTED, Server, Setup,
    UNAVAILABLE_ID, environment, integrity, sha256_hex, texts,
};
use serde_json::Value;

/// The build served, a browser on its page, and the marks the page ended with.
struct Session {
    server: Server,
    browser: Browser,
    marks: Vec<String>,
}

impl Session {
    fn started(&self) -> bool {
        self.marks.iter().any(|mark| mark == STARTED)
    }

    /// Everything that says why the app did not start, if it did not.
    fn check_started(&mut self) -> Result<(), String> {
        if self.started() {
            return Ok(());
        }
        let diagnosis = self.browser.diagnosis();
        Err(format!(
            "the app did not start within {} s; the root element has {:?}\n  {diagnosis}",
            START_TIMEOUT.as_secs(),
            self.marks
        ))
    }
}

fn open_with(setup: &Setup) -> Result<Session, String> {
    let environment = environment().map_err(|e| format!("step `read the environment`: {e}"))?;
    let server = Server::build(&environment.dist, &environment.policy, setup)
        .map_err(|e| format!("step `serve the build`: {e}"))?;
    let mut browser = Browser::start(&environment)?;
    browser.goto(&server.url())?;
    let marks = browser.wait_for_outcome(START_TIMEOUT)?;
    // Late requests and violation reports arrive after the start.
    std::thread::sleep(SETTLE);
    Ok(Session {
        server,
        browser,
        marks,
    })
}

fn open() -> Result<Session, String> {
    open_with(&Setup::default())
}

/// The URLs of every resource the page loaded, from the page's own record of them, and the page.
fn resources(browser: &Browser) -> Result<Vec<String>, String> {
    let value = browser.execute(
        "return performance.getEntriesByType('resource').map(entry => entry.name)\
         .concat([location.href]);",
    )?;
    Ok(value
        .as_array()
        .ok_or("the page did not return a list")?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect())
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_app_starts_in_the_browser() {
    covers!(W: "PRD-002");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    for mark in NOT_STARTED {
        assert!(
            !session.marks.iter().any(|found| found == mark),
            "the root element has {mark} as well as the start mark: {:?}",
            session.marks
        );
    }
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_page_runs_with_no_policy_violation() {
    covers!(W: "SEC-070");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    assert_eq!(
        session.server.reports(),
        Vec::<String>::new(),
        "the browser reported policy violations"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_policy_in_the_page_is_enforced() {
    covers!(W: "SEC-070");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    // The server sends the policy only as report-only: an image (refused by `default-src 'none'`)
    // is blocked only if the page's own policy is in force.
    let seen = session
        .browser
        .execute_async(
            "const done = arguments[arguments.length - 1];\
             const seen = [];\
             document.addEventListener('securitypolicyviolation', \
               event => seen.push([event.disposition, event.effectiveDirective]));\
             const image = new Image();\
             const finish = () => setTimeout(() => done(seen), 500);\
             image.onload = finish; image.onerror = finish;\
             setTimeout(() => done(seen), 5000);\
             image.src = '/index.html?policy-probe';",
        )
        .unwrap_or_else(|problem| panic!("the probe did not run: {problem}"));
    let enforced = seen.as_array().is_some_and(|events| {
        events
            .iter()
            .any(|event| event[0] == "enforce" && event[1] == "img-src")
    });
    assert!(
        enforced,
        "no violation of the page's own policy was enforced for an image: {seen}"
    );
    assert!(
        !session
            .server
            .served()
            .iter()
            .any(|served| served.path.contains("policy-probe")),
        "the refused image was requested from the server"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_app_starts_under_a_policy_that_admits_its_script_by_exact_url() {
    // KC-107: the header a host sends can admit the script one by one, with no `'self'`; a
    // script the host serves on the same origin is then refused.
    covers!(W: "SEC-070");
    let setup = Setup {
        strict_header: true,
        extra: vec![(
            String::from("__/other.js"),
            b"document.documentElement.setAttribute('data-fc-other', '');".to_vec(),
        )],
        ..Setup::default()
    };
    let mut session = open_with(&setup).unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    assert_eq!(
        session.server.reports(),
        Vec::<String>::new(),
        "the browser reported violations of the policy that names the script by URL"
    );
    let outcome = session
        .browser
        .execute_async(
            "const done = arguments[arguments.length - 1];\
             const script = document.createElement('script');\
             script.onload = () => done('loaded'); script.onerror = () => done('refused');\
             setTimeout(() => done('no answer'), 5000);\
             script.src = '/__/other.js'; document.head.append(script);",
        )
        .unwrap_or_else(|problem| panic!("the probe did not run: {problem}"));
    assert_eq!(
        outcome, "refused",
        "another script on the app's origin was not refused"
    );
    let marks = session.browser.marks().unwrap_or_default();
    assert!(
        !marks.iter().any(|mark| mark == "data-fc-other"),
        "the other script ran: {marks:?}"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn every_request_goes_to_the_pages_own_origin() {
    covers!(W: "SEC-071");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let origin = session.server.origin();
    let loaded = resources(&session.browser)
        .unwrap_or_else(|problem| panic!("cannot list the resources: {problem}"));
    assert!(
        loaded.len() >= 3,
        "expected the page, the script and the module: {loaded:?}"
    );
    for url in &loaded {
        assert!(
            url.starts_with(&format!("{origin}/")),
            "{url} is not on {origin}"
        );
    }
    // Nothing reached this origin that the page did not need, and nothing was refused. Violation
    // reports are kept apart (see `the_page_runs_with_no_policy_violation`).
    for served in session.server.served() {
        assert!(
            served.status == 200 || served.path == "/favicon.ico",
            "the page asked for {} {}, which the server answered with {}",
            served.method,
            served.path,
            served.status
        );
    }
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_served_files_match_their_names_and_integrity_values() {
    covers!(W: "SEC-072");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let page = session
        .browser
        .execute(
            "return [Array.from(document.querySelectorAll('link[integrity]'))\
             .map(link => [new URL(link.href).pathname, link.integrity]), \
             document.querySelector('script[type=module]').textContent];",
        )
        .unwrap_or_else(|problem| panic!("cannot read the page: {problem}"));
    let links: Vec<(String, String)> = page[0]
        .as_array()
        .expect("a list of links")
        .iter()
        .map(|pair| {
            (
                pair[0].as_str().unwrap_or_default().to_owned(),
                pair[1].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    let loader = page[1].as_str().unwrap_or_default();
    let served = session.server.served();
    let files: Vec<_> = served
        .iter()
        .filter(|served| {
            served.status == 200
                && (served.path.ends_with(".js") || served.path.ends_with("_bg.wasm"))
        })
        .collect();
    // What is required: the script and the module, each downloaded once.
    let mut paths: Vec<&str> = files.iter().map(|served| served.path.as_str()).collect();
    paths.sort_unstable();
    let mut distinct = paths.clone();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        2,
        "expected the script and the module: {paths:?}"
    );
    assert_eq!(paths, distinct, "a file was downloaded more than once");
    for served in files {
        // The name carries the first 16 hexadecimal digits of the SHA-256 of the bytes served.
        let hash = sha256_hex(&served.body);
        assert!(
            served
                .path
                .contains(&format!("-{}", hash.get(..16).unwrap_or_default())),
            "{} does not carry the hash of its bytes ({hash})",
            served.path
        );
        let expected = integrity(&served.body);
        if served.path.ends_with(".js") {
            // The script's integrity value is on its preload link.
            let linked = links.iter().find(|(path, _)| *path == served.path);
            assert_eq!(
                linked.map(|(_, value)| value.as_str()),
                Some(expected.as_str()),
                "the preload link of {} has the wrong integrity value: {links:?}",
                served.path
            );
        } else {
            // The module's is in the loader, which fetches it.
            assert!(
                loader.contains(&format!(
                    "fetch('{}', {{ integrity: '{expected}' }})",
                    served.path
                )),
                "the loader does not fetch {} with {expected}: {loader}",
                served.path
            );
        }
    }
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_changed_module_is_refused_and_the_page_says_so() {
    // M2 of the security review: a module with a custom section appended is still valid, so
    // only its integrity value can stop it.
    covers!(W: "SEC-072");
    let setup = Setup {
        tampered_module: true,
        ..Setup::default()
    };
    let mut session = open_with(&setup).unwrap_or_else(|problem| panic!("{problem}"));
    if !session.marks.iter().any(|mark| mark == FAILED) || session.started() {
        let diagnosis = session.browser.diagnosis();
        panic!(
            "the changed module was not refused: the root element has {:?}\n  {diagnosis}",
            session.marks
        );
    }
    let message = session
        .browser
        .execute(&format!(
            "const message = document.getElementById('{UNAVAILABLE_ID}');\
             return [message.hidden, message.textContent, \
             document.querySelectorAll('canvas').length];"
        ))
        .unwrap_or_else(|problem| panic!("cannot read the page: {problem}"));
    assert_eq!(
        message[0], false,
        "the page's message stays hidden: {message}"
    );
    assert!(
        message[1]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty()),
        "the page's message is empty: {message}"
    );
    assert_eq!(message[2], 0, "the canvas is still on the page: {message}");
    let modules = session
        .server
        .served()
        .iter()
        .filter(|served| served.path.ends_with("_bg.wasm"))
        .count();
    assert_eq!(modules, 1, "the module was requested {modules} times");
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_page_of_another_origin_cannot_frame_the_app() {
    covers!(W: "SEC-075");
    let environment = environment().unwrap_or_else(|problem| panic!("{problem}"));
    let app = Server::build(&environment.dist, &environment.policy, &Setup::default())
        .unwrap_or_else(|problem| panic!("step `serve the build`: {problem}"));
    // Another port on loopback is another origin.
    let framer = Server::framer(&app.url())
        .unwrap_or_else(|problem| panic!("step `serve the framing page`: {problem}"));
    let mut browser = Browser::start(&environment).unwrap_or_else(|problem| panic!("{problem}"));
    browser
        .goto(&framer.url())
        .unwrap_or_else(|problem| panic!("{problem}"));
    std::thread::sleep(SETTLE);
    browser
        .frame(Some(0))
        .unwrap_or_else(|problem| panic!("cannot switch to the frame: {problem}"));
    let marks = browser
        .wait_for_outcome(START_TIMEOUT)
        .unwrap_or_else(|problem| panic!("{problem}"));
    if !marks.iter().any(|mark| mark == REFUSED) {
        let diagnosis = browser.diagnosis();
        panic!("the framed app did not refuse to run: {marks:?}\n  {diagnosis}");
    }
    // Give a start that was not stopped time to happen, then look again.
    std::thread::sleep(SETTLE);
    let marks = browser
        .marks()
        .unwrap_or_else(|problem| panic!("{problem}"));
    assert!(
        !marks.iter().any(|mark| mark == STARTED),
        "the framed app started anyway: {marks:?}"
    );
    let shown = browser
        .execute("return document.body.innerText;")
        .unwrap_or_else(|problem| panic!("{problem}"));
    assert!(
        shown
            .as_str()
            .is_some_and(|text| text.contains(&texts::framed_refusal())),
        "the frame does not show the refusal: {shown}"
    );
    let canvases = browser
        .execute("return document.querySelectorAll('canvas').length;")
        .unwrap_or_else(|problem| panic!("{problem}"));
    assert_eq!(
        canvases,
        Value::from(0),
        "the framed page still has a canvas"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_page_says_that_assistive_technology_cannot_read_the_app() {
    covers!(W: "UX-132");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let status = session
        .browser
        .execute(
            "const status = document.querySelector('[role=status]');\
             return status ? status.textContent : null;",
        )
        .unwrap_or_else(|problem| panic!("{problem}"));
    assert_eq!(
        status.as_str(),
        Some(texts::accessibility_notice().as_str()),
        "the status paragraph does not hold the notice"
    );
}
