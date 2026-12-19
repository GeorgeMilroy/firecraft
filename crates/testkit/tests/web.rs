//! The web smoke tests (QA-053): the finished web build in a real browser, served from loopback.
//!
//! Each test is marked ignored, so that an ordinary test run reports it as skipped: it needs the
//! finished build and a WebDriver that is already installed. `cargo xtask wasm smoke` checks for
//! both, reports that the tests did not run when there is no driver, and otherwise runs them with
//! the `web` nextest profile. See `src/web.rs`.

use firecraft_testkit::covers;
use firecraft_testkit::web::{
    Browser, NOT_STARTED, REFUSED, SETTLE, START_TIMEOUT, STARTED, Server, environment, integrity,
    sha256_hex, texts,
};
use serde_json::Value;

/// The build served, a browser on its page, and the marks the page ended with.
struct Session {
    server: Server,
    browser: Browser,
    marks: Vec<String>,
}

fn open() -> Result<Session, String> {
    let (dist, driver) = environment()?;
    let server = Server::build(&dist)?;
    let browser = Browser::start(&driver)?;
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
    let session = open().unwrap();
    assert!(
        session.marks.iter().any(|mark| mark == STARTED),
        "the app did not start; the root element has {:?}",
        session.marks
    );
    for mark in NOT_STARTED {
        assert!(!session.marks.iter().any(|found| found == mark), "{mark}");
    }
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_page_runs_with_no_policy_violation() {
    covers!(W: "SEC-070");
    let session = open().unwrap();
    assert!(session.marks.iter().any(|mark| mark == STARTED));
    assert_eq!(
        session.server.reports(),
        Vec::<String>::new(),
        "the browser reported policy violations"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn every_request_goes_to_the_pages_own_origin() {
    covers!(W: "SEC-071");
    let session = open().unwrap();
    assert!(session.marks.iter().any(|mark| mark == STARTED));
    let origin = session.server.origin();
    let loaded = resources(&session.browser).unwrap();
    assert!(loaded.len() >= 3, "{loaded:?}");
    for url in &loaded {
        assert!(
            url.starts_with(&format!("{origin}/")),
            "{url} is not on {origin}"
        );
    }
    // Nothing reached this origin that the page did not need, and nothing was refused.
    for served in session.server.served() {
        assert!(
            served.status == 200 || served.path == "/favicon.ico",
            "{} {} answered {}",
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
    let session = open().unwrap();
    assert!(session.marks.iter().any(|mark| mark == STARTED));
    let links = session
        .browser
        .execute(
            "return Array.from(document.querySelectorAll('link[integrity]'))\
             .map(link => [new URL(link.href).pathname, link.integrity]);",
        )
        .unwrap();
    let links: Vec<(String, String)> = links
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| {
            let pair = pair.as_array().unwrap();
            (
                pair[0].as_str().unwrap().to_owned(),
                pair[1].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let served = session.server.served();
    let mut checked = Vec::new();
    for served in served.iter().filter(|served| {
        served.status == 200 && (served.path.ends_with(".js") || served.path.ends_with("_bg.wasm"))
    }) {
        // The name carries the first 16 hexadecimal digits of the SHA-256 of the bytes served.
        let hash = sha256_hex(&served.body);
        assert!(
            served
                .path
                .contains(&format!("-{}", hash.get(..16).unwrap())),
            "{} does not carry the hash of its bytes ({hash})",
            served.path
        );
        let (_, value) = links
            .iter()
            .find(|(path, _)| *path == served.path)
            .unwrap_or_else(|| panic!("no integrity value for {}", served.path));
        assert_eq!(*value, integrity(&served.body), "{}", served.path);
        checked.push(served.path.clone());
    }
    assert_eq!(
        checked.len(),
        2,
        "expected the script and the module: {served:?}"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_page_of_another_origin_cannot_frame_the_app() {
    covers!(W: "SEC-075");
    let (dist, driver) = environment().unwrap();
    let app = Server::build(&dist).unwrap();
    // Another port on loopback is another origin.
    let framer = Server::framer(&app.url()).unwrap();
    let browser = Browser::start(&driver).unwrap();
    browser.goto(&framer.url()).unwrap();
    std::thread::sleep(SETTLE);
    browser.frame(Some(0)).unwrap();
    let marks = browser.wait_for_outcome(START_TIMEOUT).unwrap();
    assert!(marks.iter().any(|mark| mark == REFUSED), "{marks:?}");
    // Give a start that was not stopped time to happen, then look again.
    std::thread::sleep(SETTLE);
    let marks = browser.marks().unwrap();
    assert!(!marks.iter().any(|mark| mark == STARTED), "{marks:?}");
    let shown = browser.execute("return document.body.innerText;").unwrap();
    assert!(
        shown.as_str().unwrap().contains(&texts::framed_refusal()),
        "{shown}"
    );
    let canvases = browser
        .execute("return document.querySelectorAll('canvas').length;")
        .unwrap();
    assert_eq!(canvases, Value::from(0));
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_page_says_that_assistive_technology_cannot_read_the_app() {
    covers!(W: "UX-132");
    let session = open().unwrap();
    assert!(session.marks.iter().any(|mark| mark == STARTED));
    let status = session
        .browser
        .execute(
            "const status = document.querySelector('[role=status]');\
             return status ? status.textContent : null;",
        )
        .unwrap();
    assert_eq!(
        status.as_str(),
        Some(texts::accessibility_notice().as_str())
    );
}
