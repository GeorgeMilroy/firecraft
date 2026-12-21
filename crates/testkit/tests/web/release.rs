//! Browser tests (W) of what the built release shows and carries, as far as the built files and
//! a page served from loopback can show without a deployment: its version (REL-031), the rule of
//! the canonical origin (REL-034) and the absence of code that is not part of the release
//! (REL-036).

use firecraft_testkit::covers;
use firecraft_testkit::web::{
    Browser, START_TIMEOUT, STARTED, Server, Setup, environment, observe,
};

use super::adapters::{PROBE_TIMEOUT, probe_files, wait_for_line};
use super::{Session, open, open_with};

/// The deployment's file that names its canonical origin (`firecraft_platform_web::canonical`).
const CANONICAL_FILE: &str = "canonical-origin.txt";
/// How long the store, opened on a task after the start, is given before it is looked for.
const STORE_SETTLE: std::time::Duration = std::time::Duration::from_secs(5);

/// Runs `function` of the probe at the origin of `url` (the probe's files served there) and
/// returns its line, or a line that says why there was none.
fn probe_at(browser: &mut Browser, url: &str, function: &str) -> String {
    let address = format!("{url}probe/index.html?run={function}&prefix=fc-release");
    if let Err(problem) = browser.goto(&address) {
        return format!("fail: the probe's page did not open: {problem}");
    }
    wait_for_line(browser, PROBE_TIMEOUT).unwrap_or_else(|problem| {
        let diagnosis = browser.diagnosis();
        format!("fail: {problem}; {diagnosis}")
    })
}

/// Records `line` as `<verdict> <Browser> <test>: <rest>`, and fails with it unless it passed.
fn judged(kind: firecraft_testkit::web::Kind, test: &str, line: &str) -> Result<(), String> {
    let (verdict, rest) = line.split_once(": ").unwrap_or(("fail", line));
    observe(&format!("{verdict} {kind:?} {test}: {rest}"))
        .map_err(|problem| format!("the line was not recorded: {problem}"))?;
    if verdict == "pass" {
        Ok(())
    } else {
        Err(format!("{test}: {line}"))
    }
}

/// How often the server answered `GET /<path>` with `status`.
fn answered(server: &Server, path: &str, status: u16) -> usize {
    server
        .served()
        .iter()
        .filter(|served| served.path == format!("/{path}") && served.status == status)
        .count()
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_page_shows_the_version_of_its_release() {
    // The root element carries the release's version (`data-fc-version`), set at start, so that
    // whoever reads the page sees which release the origin serves. Not proven: that the
    // interface's own About shows it (it is drawn in the canvas), nor that the deployment serves
    // only the newest release (REL-031's M part).
    covers!(W: "REL-031");
    let mut session: Session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let shown = session
        .browser
        .execute("return document.documentElement.getAttribute('data-fc-version');")
        .unwrap_or_else(|problem| panic!("cannot read the page: {problem}"));
    let wanted = env!("CARGO_PKG_VERSION");
    let line = if shown.as_str() == Some(wanted) {
        format!("pass: the page shows version {wanted}")
    } else {
        format!("fail: the page shows {shown}, not version {wanted}")
    };
    judged(
        session.kind,
        "the_page_shows_the_version_of_its_release",
        &line,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn without_a_canonical_origin_file_the_app_keeps_its_data_at_its_own_origin() {
    // The deployment names no canonical origin (the server answers 404 for the file): the page's
    // own origin is canonical, the app starts there and opens its store, and stays where it is.
    covers!(W: "REL-034");
    let setup = Setup {
        extra: probe_files().unwrap_or_else(|problem| panic!("{problem}")),
        ..Setup::default()
    };
    let mut session = open_with(&setup).unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    std::thread::sleep(STORE_SETTLE);
    let asked = answered(&session.server, CANONICAL_FILE, 404);
    let url = session.server.url();
    let line = probe_at(&mut session.browser, &url, "app_database_here");
    let line = match line.strip_prefix("pass: ") {
        Some(rest) if asked >= 1 && rest.ends_with(": true") => {
            format!("pass: the file was asked for and missing (404); {rest}")
        }
        Some(rest) => {
            format!("fail: the file was asked for {asked} times and answered 404; {rest}, not true")
        }
        None => line,
    };
    judged(
        session.kind,
        "without_a_canonical_origin_file_the_app_keeps_its_data_at_its_own_origin",
        &line,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn at_an_origin_that_is_not_canonical_the_app_keeps_nothing_and_goes_to_the_canonical_one() {
    // Two servers of the same build on loopback, two origins (two ports), as one site served at
    // two host names (KC-097). The first serves a file that names the second as canonical: the
    // app opened at the first goes to the second and starts there, and the first origin holds
    // no database of the app. The second has no such file, so it is canonical itself and opens
    // its store. Not proven: a real deployment's host names, and an `https` canonical origin.
    covers!(W: "REL-034");
    let environment = environment().unwrap_or_else(|problem| panic!("{problem}"));
    let files = probe_files().unwrap_or_else(|problem| panic!("{problem}"));
    let canonical = Server::build(
        &environment.dist,
        &environment.policy,
        &Setup {
            extra: files.clone(),
            ..Setup::default()
        },
    )
    .unwrap_or_else(|problem| panic!("step `serve the canonical origin`: {problem}"));
    let mut extra = files;
    extra.push((
        CANONICAL_FILE.to_owned(),
        format!("{}\n", canonical.origin()).into_bytes(),
    ));
    let other = Server::build(
        &environment.dist,
        &environment.policy,
        &Setup {
            extra,
            ..Setup::default()
        },
    )
    .unwrap_or_else(|problem| panic!("step `serve the other origin`: {problem}"));
    let mut browser = Browser::start(&environment).unwrap_or_else(|problem| panic!("{problem}"));
    browser
        .goto(&other.url())
        .unwrap_or_else(|problem| panic!("{problem}"));
    let marks = browser
        .wait_for_outcome(START_TIMEOUT)
        .unwrap_or_else(|problem| panic!("{problem}"));
    let at = browser
        .execute("return location.origin;")
        .ok()
        .and_then(|origin| origin.as_str().map(str::to_owned))
        .unwrap_or_default();
    std::thread::sleep(STORE_SETTLE);
    let mut problems = Vec::new();
    if at != canonical.origin() {
        problems.push(format!(
            "the browser is at {at}, not the canonical {}",
            canonical.origin()
        ));
    }
    if !marks.iter().any(|mark| mark == STARTED) {
        problems.push(format!("the app did not start there: {marks:?}"));
    }
    if answered(&other, CANONICAL_FILE, 200) == 0 {
        problems.push(String::from("the other origin's file was never asked for"));
    }
    let there = probe_at(&mut browser, &canonical.url(), "app_database_here");
    let here = probe_at(&mut browser, &other.url(), "app_database_here");
    if !(there.starts_with("pass: ") && there.ends_with(": true")) {
        problems.push(format!("at the canonical origin: {there}"));
    }
    if !(here.starts_with("pass: ") && here.ends_with(": false")) {
        problems.push(format!("at the other origin: {here}"));
    }
    let line = if problems.is_empty() {
        format!(
            "pass: opened at the other origin, the app went to {at} and started; {} ; {}",
            there.trim_start_matches("pass: "),
            here.trim_start_matches("pass: ")
        )
    } else {
        format!("fail: {}", problems.join("; "))
    };
    judged(
        environment.kind,
        "at_an_origin_that_is_not_canonical_the_app_keeps_nothing_and_goes_to_the_canonical_one",
        &line,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build; run it with `cargo xtask wasm smoke`"]
fn the_built_site_carries_no_code_or_address_outside_the_release() {
    // Every file of the build, text or WebAssembly, is read for addresses and for the names that
    // analytics and tracking code carries (`firecraft_testkit::site`): each address is loopback,
    // a host of the egress policy, a name reserved for examples, or one of the reviewed
    // addresses the build holds as text (licence notices, links the user opens, namespace
    // names). Not proven: what a host adds when it serves the files (its headers are tested by
    // REL-032), and code built from parts at run time, which the page's policy refuses anyway.
    covers!(W: "REL-036", "SEC-071");
    let environment = environment().unwrap_or_else(|problem| panic!("{problem}"));
    let mut found = Vec::new();
    let mut read = 0_usize;
    let mut folders = vec![environment.dist.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)
            .unwrap_or_else(|problem| panic!("cannot read {}: {problem}", folder.display()))
        {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            let name = path
                .strip_prefix(&environment.dist)
                .unwrap_or(&path)
                .display()
                .to_string();
            read = read.saturating_add(1);
            found.extend(firecraft_testkit::site::outside(
                &name,
                &bytes,
                &firecraft_ports::egress::is_allow_listed,
            ));
        }
    }
    let line = if found.is_empty() {
        format!("pass: {read} files read; no address outside the release and no tracking code")
    } else {
        format!("fail: {found:?}")
    };
    observe(&format!(
        "{} the_built_site_carries_no_code_or_address_outside_the_release: {}",
        if found.is_empty() { "pass" } else { "fail" },
        line.split_once(": ")
            .map_or(line.as_str(), |(_, rest)| rest)
    ))
    .unwrap_or_else(|problem| panic!("the line was not recorded: {problem}"));
    assert!(found.is_empty(), "{line}");
}
