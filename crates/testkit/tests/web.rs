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
//!
//! A test that a browser cannot carry out (see `cannot` in `src/web.rs`) refuses to pass there;
//! `cargo xtask wasm smoke` leaves it out of that browser's run by name and says so in a notice.

// The store's adapters in the browser, through the probe (`web/adapters.rs`), and the prototype
// of LOC-059 (`web/prototype.rs`).
#[path = "web/adapters.rs"]
mod adapters;
#[path = "web/prototype.rs"]
mod prototype;
// The passphrase half of the prototype of LOC-059, through the probe (`web/passphrase.rs`).
#[path = "web/passphrase.rs"]
mod passphrase;

// The copy before a migration in the store's own database, the bounded takeover and the lost lock
// (`web/copy.rs`), through the probe as `web/adapters.rs` runs it.
#[path = "web/copy.rs"]
mod copy;

// The vault's adapters (key protector, signer, opener) and persistent storage, through the probe
// (`web/vault.rs`).
#[path = "web/vault.rs"]
mod vault;

// The app's store as the app opens it, through the engine (`web/app_store.rs`).
#[path = "web/app_store.rs"]
mod app_store;

// Connections added on the web, the emulators, the store's layout vector, the network gone, and
// persistent storage, through the probe (`web/session.rs`).
#[path = "web/session.rs"]
mod session;

// The passphrase of the web vault, through the probe (`web/web_vault.rs`).
#[path = "web/web_vault.rs"]
mod web_vault;

// A page left with a write in flight, and the app shown again after it was left
// (`web/leaving.rs`), through the probe (LOC-069).
#[path = "web/leaving.rs"]
mod leaving;

// What a host needs of the page beside its canvas: the request before leaving, dropped files,
// online and offline, the clipboard, the preferences and the takeover (`web/host.rs`), through the
// probe.
#[path = "web/host.rs"]
mod host;

// The release's version, its canonical origin and what its files carry (`web/release.rs`).
#[path = "web/release.rs"]
mod release;

use firecraft_testkit::covers;
use firecraft_testkit::web::{
    Browser, FAILED, Feature, Graphics, Kind, NOT_STARTED, Need, REFUSED, SETTLE, START_TIMEOUT,
    STARTED, STATUS_ID, Server, Setup, UNAVAILABLE_ID, cannot, environment, guessed_by_the_browser,
    integrity, lacks, observe, only_file, sha256_hex, texts, violation,
};
use serde_json::Value;

/// The file of a deployment that names its canonical origin (REL-034), which the app asks its
/// own origin for at start (`firecraft_platform_web::canonical::FILE`).
const CANONICAL_ORIGIN_FILE: &str = "/canonical-origin.txt";

/// Records `line` for the run's public notice, as `test: line`. A test fails when its record
/// cannot be written: the record is what a passing run leaves for others to read.
fn record(test: &str, line: &str) -> Result<(), String> {
    observe(&format!("{test}: {line}"))
        .map_err(|problem| format!("the observation of {test} was not recorded: {problem}"))
}

/// The build served, a browser on its page, and the marks the page ended with.
struct Session {
    server: Server,
    browser: Browser,
    marks: Vec<String>,
    /// The browser the driver drives.
    kind: Kind,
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
    open_in(setup, Graphics::Available)
}

fn open_in(setup: &Setup, graphics: Graphics) -> Result<Session, String> {
    let environment = environment().map_err(|e| format!("step `read the environment`: {e}"))?;
    let server = Server::build(&environment.dist, &environment.policy, setup)
        .map_err(|e| format!("step `serve the build`: {e}"))?;
    let mut browser = Browser::start_with(&environment, graphics)?;
    browser.goto(&server.url())?;
    let marks = browser.wait_for_outcome(START_TIMEOUT)?;
    // Late requests and violation reports arrive after the start.
    std::thread::sleep(SETTLE);
    Ok(Session {
        server,
        browser,
        marks,
        kind: environment.kind,
    })
}

fn open() -> Result<Session, String> {
    open_with(&Setup::default())
}

/// The browser's user agent, which says its version.
fn user_agent(browser: &Browser) -> String {
    browser
        .execute("return navigator.userAgent;")
        .ok()
        .and_then(|agent| agent.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The names of the build's script and module.
fn script_and_module() -> Result<(String, String), String> {
    let environment = environment()?;
    let names: std::collections::BTreeMap<String, Vec<u8>> = std::fs::read_dir(&environment.dist)
        .map_err(|problem| format!("cannot read the build: {problem}"))?
        .filter_map(Result::ok)
        .map(|entry| (entry.file_name().to_string_lossy().into_owned(), Vec::new()))
        .collect();
    Ok((only_file(&names, ".js")?, only_file(&names, "_bg.wasm")?))
}

/// How often the server answered a request for `path` (query and fragment left out) with 200.
fn served_ok(server: &Server, path: &str) -> usize {
    server
        .served()
        .iter()
        .filter(|served| served.status == 200 && served.path.split(['?', '#']).next() == Some(path))
        .count()
}

/// Waits up to `timeout` for a violation report that names `text`, and returns every report.
fn wait_for_report(server: &Server, text: &str, timeout: std::time::Duration) -> Vec<String> {
    let start = std::time::Instant::now();
    loop {
        let reports = server.reports();
        if reports.iter().any(|report| report.contains(text)) || start.elapsed() > timeout {
            return reports;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// The page's two messages, as `[hidden or not shown, text]` each: the app's own (the status
/// paragraph, shown when its class is `fc-message`) and the loader's (`fc-unavailable`), and how
/// many canvases the page still has.
fn messages(browser: &Browser) -> Result<Value, String> {
    browser.execute(&format!(
        "const status = document.getElementById('{STATUS_ID}');\
         const unavailable = document.getElementById('{UNAVAILABLE_ID}');\
         return {{ status: [status.className !== 'fc-message', status.textContent], \
         unavailable: [unavailable.hidden, unavailable.textContent], \
         canvases: document.querySelectorAll('canvas').length }};"
    ))
}

/// The page's icon links, as `[rel, type, href as written, href resolved]` each, and the
/// SHA-256 (hexadecimal) of the first one's bytes, fetched by the page from its own origin.
/// The fetch goes through `connect-src 'self'`; a browser that shows the icon has already
/// fetched it through `img-src`.
fn icon_from_page(browser: &Browser) -> Result<Value, String> {
    browser.execute_async(
        "const done = arguments[arguments.length - 1];\
         setTimeout(() => done('no answer'), 10000);\
         const links = Array.from(document.querySelectorAll('link'))\
           .filter(link => /icon/i.test(link.rel))\
           .map(link => [link.rel, link.type, link.getAttribute('href'), link.href]);\
         if (links.length === 0) { done({ links, hash: null }); }\
         else { fetch(links[0][3], { cache: 'no-store' })\
           .then(response => response.arrayBuffer())\
           .then(bytes => crypto.subtle.digest('SHA-256', bytes))\
           .then(digest => done({ links, hash: Array.from(new Uint8Array(digest))\
             .map(byte => byte.toString(16).padStart(2, '0')).join('') }),\
             error => done({ links, hash: String(error) })); }",
    )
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
    // What the browser is and what it offers for drawing, recorded before the verdict, so that
    // a run that fails here leaves the record too.
    record("the_app_starts_in_the_browser", &session.browser.observed())
        .unwrap_or_else(|problem| panic!("{problem}"));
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
    // The server sends the policy only as report-only, so something is blocked only if the
    // page's own policy is in force. The probe is an image from a `data:` URL: the policy admits
    // images from the page's own origin, for the tab icon, and from nowhere else.
    let answer = session
        .browser
        .execute_async(
            "const done = arguments[arguments.length - 1];\
             const seen = [];\
             document.addEventListener('securitypolicyviolation', \
               event => seen.push([event.disposition, event.effectiveDirective]));\
             const image = new Image();\
             const finish = outcome => setTimeout(() => done({seen, outcome}), 500);\
             image.onload = () => finish('loaded'); image.onerror = () => finish('refused');\
             setTimeout(() => done({seen, outcome: 'no answer'}), 5000);\
             image.src = 'data:image/gif;base64,\
             R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7';",
        )
        .unwrap_or_else(|problem| panic!("the probe did not run: {problem}"));
    let enforced = answer["seen"].as_array().is_some_and(|events| {
        events
            .iter()
            .any(|event| event[0] == "enforce" && event[1] == "img-src")
    });
    assert!(
        enforced,
        "no violation of the page's own policy was enforced for an image: {answer}"
    );
    // A browser may refuse the image with or without an error event on it: what must not
    // happen is that it loads.
    assert_ne!(
        answer["outcome"], "loaded",
        "the image from a data: URL was loaded: {answer}"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_page_refuses_a_string_at_an_injection_sink() {
    // KC-232: the page's own policy requires Trusted Types and allows no Trusted Types policy,
    // so a script cannot make markup from a string, nor create a policy that would call a string
    // trusted. The server sends the policy only as report-only, which refuses nothing: the
    // refusals below come from the policy in the page.
    covers!(W: "SEC-070");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    // Every browser these tests drive has Trusted Types at a supported version (KC-232): one
    // without them fails here rather than passing a test that proved nothing.
    let agent = user_agent(&session.browser);
    if let Some(reason) = lacks(session.kind, Feature::TrustedTypes, &agent) {
        panic!(
            "not applicable, so not passed: this browser cannot show the refusal ({reason}); \
             the smoke tests run supported browsers only"
        );
    }
    let outcome = session
        .browser
        .execute(
            "if (!('trustedTypes' in window)) return null;\
             const outcome = [];\
             try {\
               document.createElement('div').innerHTML = '<b>probe</b>';\
               outcome.push('markup accepted');\
             } catch (error) { outcome.push(error.name); }\
             try {\
               trustedTypes.createPolicy('probe', { createHTML: (text) => text });\
               outcome.push('policy created');\
             } catch (error) { outcome.push(error.name); }\
             return outcome;",
        )
        .unwrap_or_else(|problem| panic!("the probe did not run: {problem}"));
    assert!(
        !outcome.is_null(),
        "{:?} ({agent}) has no `trustedTypes`, though it has Trusted Types from the version \
         KC-232 names: the page's directives could not be shown to work",
        session.kind
    );
    assert_eq!(
        outcome,
        serde_json::json!(["TypeError", "TypeError"]),
        "the page accepted a string as markup, or let a Trusted Types policy be created"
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
    // Through `import()`, which `script-src` governs and Trusted Types do not: the page's policy
    // refuses a script element's `src` set from a string. First the control: the same kind of
    // import, from the same context, of the app's own script, which the policy admits by its
    // URL. Should `import()` not work from the driver's context at all, this fails, rather than
    // the refusal below passing for the wrong reason.
    let (script, _) = script_and_module().unwrap_or_else(|problem| panic!("{problem}"));
    let import = |path: &str| {
        session
            .browser
            .execute_async(&format!(
                "const done = arguments[arguments.length - 1];\
                 setTimeout(() => done('no answer'), 5000);\
                 import('{path}').then(() => done('loaded'), (error) => done('refused: ' + error));"
            ))
            .unwrap_or_else(|problem| panic!("the probe did not run: {problem}"))
    };
    let own = import(&format!("/{script}"));
    assert_eq!(
        own, "loaded",
        "the app's own script could not be imported from the probe's context, so a refusal of \
         another script would prove nothing"
    );
    let outcome = import("/__/other.js");
    assert!(
        outcome
            .as_str()
            .is_some_and(|text| text.starts_with("refused")),
        "another script on the app's origin was not refused: {outcome}"
    );
    // Refused for the right reason: the policy, which reported it under `script-src`, and not a
    // failed request.
    wait_for_report(&session.server, "/__/other.js", SETTLE.saturating_mul(5));
    let received = session.server.received();
    // Each report read in the form it came in; one that is in no known form is named with its
    // body, so that the failure shows the form the browser sends.
    let read: Vec<String> = received
        .iter()
        .map(|report| match violation(&report.body) {
            Ok(found) => format!("{} ({}): {found:?}", report.content_type, found.len()),
            Err(problem) => format!("{} (unread): {problem}", report.content_type),
        })
        .collect();
    let refused = received.iter().find_map(|report| {
        violation(&report.body).ok()?.into_iter().find_map(|found| {
            (found.blocked.ends_with("/__/other.js") && found.directive.starts_with("script-src"))
                .then(|| (report.content_type.clone(), found))
        })
    });
    let Some((content_type, found)) = refused else {
        panic!(
            "no violation report names the refused script under `script-src`; the reports, as \
             read: {read:#?}"
        );
    };
    record(
        "the_app_starts_under_a_policy_that_admits_its_script_by_exact_url",
        &format!(
            "{:?} refused another script on the app's origin and reported it to `report-uri` as \
             {content_type:?} in the {} form, directive {:?}",
            session.kind, found.form, found.directive
        ),
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
    assert_eq!(
        served_ok(&session.server, "/__/other.js"),
        0,
        "the other script was fetched from the server"
    );
    let marks = session.browser.marks().unwrap_or_default();
    assert!(
        !marks.iter().any(|mark| mark == "data-fc-other"),
        "the other script ran: {marks:?}"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_app_starts_with_every_header_the_archive_sends() {
    // The headers of the web archive's samples, made by the same code for the server's origin
    // and sent as written: the policy with `frame-ancestors 'none'`, `X-Frame-Options`,
    // `Cross-Origin-Opener-Policy`, `X-Content-Type-Options`, `Referrer-Policy`, the caching,
    // and the module's content type. A report-only copy of each policy reports any violation.
    covers!(W: "REL-032", "SEC-070");
    let setup = Setup {
        hosted: true,
        ..Setup::default()
    };
    let mut session = open_with(&setup).unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let (script, module) = script_and_module().unwrap_or_else(|problem| panic!("{problem}"));
    for path in ["/", &format!("/{script}"), &format!("/{module}")] {
        assert!(
            served_ok(&session.server, path) >= 1,
            "{path} was not served: {:?}",
            session
                .server
                .served()
                .iter()
                .map(|served| format!("{} {}", served.path, served.status))
                .collect::<Vec<_>>()
        );
    }
    assert_eq!(
        session.server.reports(),
        Vec::<String>::new(),
        "the browser reported violations under the headers the archive sends"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_headers_alone_keep_a_page_of_another_origin_from_framing_the_app() {
    // With the archive's headers (`frame-ancestors 'none'` and `X-Frame-Options: DENY`) the
    // browser refuses the framed page before it runs anything: the page is answered, but its
    // script and module are never asked for, so the app's own check (SEC-075), which needs them,
    // plays no part. `a_page_of_another_origin_cannot_frame_the_app` shows that without these
    // headers the framed page does load them.
    covers!(W: "REL-032", "SEC-075");
    let environment = environment().unwrap_or_else(|problem| panic!("{problem}"));
    let setup = Setup {
        hosted: true,
        ..Setup::default()
    };
    let app = Server::build(&environment.dist, &environment.policy, &setup)
        .unwrap_or_else(|problem| panic!("step `serve the build`: {problem}"));
    let framer = Server::framer(&app.url())
        .unwrap_or_else(|problem| panic!("step `serve the framing page`: {problem}"));
    let mut browser = Browser::start(&environment).unwrap_or_else(|problem| panic!("{problem}"));
    browser
        .goto(&framer.url())
        .unwrap_or_else(|problem| panic!("{problem}"));
    let start = std::time::Instant::now();
    while served_ok(&app, "/") == 0 && start.elapsed() < START_TIMEOUT {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(
        served_ok(&app, "/") >= 1,
        "the framing page never asked for the app's page"
    );
    // Time for a framed page that was not refused to ask for its files.
    std::thread::sleep(SETTLE.saturating_mul(3));
    let (script, module) = script_and_module().unwrap_or_else(|problem| panic!("{problem}"));
    let fetched: Vec<String> = app
        .served()
        .iter()
        .filter(|served| served.path != "/" && served.path != "/favicon.ico")
        .map(|served| format!("{} {}", served.path, served.status))
        .collect();
    assert_eq!(
        fetched,
        Vec::<String>::new(),
        "the framed page asked for more than itself (the script is /{script}, the module \
         /{module}): the browser let it run in the frame"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_tab_icon_is_a_file_of_the_build() {
    // The page links one icon, a PNG of the build named by the hash of its bytes; the host's
    // header form of the policy admits it by its exact URL, and no image is refused.
    covers!(W: "SEC-070", "SEC-071", "SEC-072");
    let setup = Setup {
        strict_header: true,
        ..Setup::default()
    };
    let mut session = open_with(&setup).unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let found = icon_from_page(&session.browser)
        .unwrap_or_else(|problem| panic!("the page did not fetch its icon: {problem}"));
    let links = found["links"].as_array().cloned().unwrap_or_default();
    let [link] = links.as_slice() else {
        panic!("the page must link one icon: {found}");
    };
    assert_eq!(link[0], "icon", "{found}");
    assert_eq!(link[1], "image/png", "{found}");
    let href = link[2].as_str().unwrap_or_default();
    let origin = session.server.origin();
    assert_eq!(
        link[3].as_str(),
        Some(format!("{origin}{href}").as_str()),
        "the icon is not on the page's origin: {found}"
    );
    let environment = environment().unwrap_or_else(|problem| panic!("{problem}"));
    let name = href.strip_prefix('/').unwrap_or_default();
    let bytes = std::fs::read(environment.dist.join(name))
        .unwrap_or_else(|problem| panic!("the icon {href} is not a file of the build: {problem}"));
    let hash = sha256_hex(&bytes);
    assert!(
        name.ends_with(&format!("-{}.png", hash.get(..16).unwrap_or_default())),
        "{name} does not carry the hash of its bytes ({hash})"
    );
    assert_eq!(
        found["hash"].as_str(),
        Some(hash.as_str()),
        "the page did not get the build's icon"
    );
    let served: Vec<_> = session
        .server
        .served()
        .into_iter()
        .filter(|served| served.path == href)
        .collect();
    assert!(
        !served.is_empty()
            && served
                .iter()
                .all(|served| served.status == 200 && served.body == bytes),
        "the server did not serve {href} with the build's bytes"
    );
    let image_reports: Vec<String> = session
        .server
        .reports()
        .into_iter()
        .filter(|report| report.contains("img-src") || report.contains("image"))
        .collect();
    assert_eq!(
        image_reports,
        Vec::<String>::new(),
        "the browser reported an image refused by the policy"
    );
    // Firefox guesses `/favicon.ico` only for a page that has linked no tab icon
    // (`LinkHandlerChild.sys.mjs`, `addRootIcon`); with the link it must not ask. Chromium was
    // not seen to ask headless, and its rule was not confirmed in its source, so it is not held
    // to this here.
    if session.kind == Kind::Firefox {
        let guessed: Vec<String> = session
            .server
            .served()
            .into_iter()
            .filter(|served| served.path.starts_with("/favicon.ico"))
            .map(|served| format!("{} {}", served.path, served.status))
            .collect();
        assert_eq!(
            guessed,
            Vec::<String>::new(),
            "Firefox asked for /favicon.ico although the page links its icon"
        );
    }
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn every_request_goes_to_the_pages_own_origin() {
    covers!(W: "SEC-071", "PRD-004");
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
    let mut guessed = Vec::new();
    let mut canonical_asked = 0_usize;
    for served in session.server.served() {
        // An icon the browser guessed at, answered 404, is passed over (see
        // `guessed_by_the_browser`); each one seen is recorded, so that what Safari asks for is
        // on the record rather than passed over in silence.
        if guessed_by_the_browser(session.kind, &served.path, served.status) {
            guessed.push(format!("{} {}", served.path, served.status));
            continue;
        }
        // The app asks its own origin for the file that names the canonical origin (REL-034);
        // this server has none, so it answers 404 and the page's origin is canonical.
        if served.method == "GET" && served.path == CANONICAL_ORIGIN_FILE && served.status == 404 {
            canonical_asked = canonical_asked.saturating_add(1);
            continue;
        }
        assert!(
            served.status == 200,
            "the page asked for {} {}, which the server answered with {}",
            served.method,
            served.path,
            served.status
        );
    }
    record(
        "every_request_goes_to_the_pages_own_origin",
        &format!(
            "{:?} loaded {} resources, all from the page's origin; it guessed {guessed:?} by itself; \
             the app asked for {CANONICAL_ORIGIN_FILE} {canonical_asked} times (404)",
            session.kind,
            loaded.len()
        ),
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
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
             document.querySelector('script[type=module]').textContent, \
             document.querySelector('script[type=importmap]').textContent];",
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
    let map: Value = serde_json::from_str(page[2].as_str().unwrap_or_default())
        .unwrap_or_else(|problem| panic!("the import map is not JSON: {problem}: {page}"));
    // A browser may not fetch the icon by itself (headless Chrome does not): the page fetches it,
    // so that the server has served it at least once.
    icon_from_page(&session.browser)
        .unwrap_or_else(|problem| panic!("the page did not fetch its icon: {problem}"));
    let served = session.server.served();
    // The icon: its name carries the first 16 hexadecimal digits of the SHA-256 of its bytes,
    // however often it was fetched.
    let icons: Vec<_> = served
        .iter()
        .filter(|served| served.status == 200 && served.path.ends_with(".png"))
        .collect();
    assert!(!icons.is_empty(), "the icon was not served");
    for served in icons {
        let hash = sha256_hex(&served.body);
        assert!(
            served
                .path
                .ends_with(&format!("-{}.png", hash.get(..16).unwrap_or_default())),
            "{} does not carry the hash of its bytes ({hash})",
            served.path
        );
    }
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
            // And so does the import map, for every other fetch of it.
            assert_eq!(
                map["integrity"][&served.path].as_str(),
                Some(expected.as_str()),
                "the import map does not give {} its integrity value: {map}",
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
    let shown = messages(&session.browser)
        .unwrap_or_else(|problem| panic!("cannot read the page: {problem}"));
    assert_eq!(
        shown["status"][0], true,
        "the app's own message is shown as well: {shown}"
    );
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
    // Without the host's headers the framed page loads its code: the refusal above is the app's.
    let (script, _) = script_and_module().unwrap_or_else(|problem| panic!("{problem}"));
    assert!(
        served_ok(&app, &format!("/{script}")) >= 1,
        "the framed page never asked for its script"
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

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_changed_script_is_refused_and_the_page_says_so() {
    // A script with a line appended is still valid JavaScript, so only its integrity value (on
    // the preload and in the import map) can stop it. Which of the two did is not told apart
    // here: `the_import_map_alone_refuses_a_changed_script` takes the preload away.
    covers!(W: "SEC-072");
    let setup = Setup {
        tampered_script: true,
        ..Setup::default()
    };
    let mut session = open_with(&setup).unwrap_or_else(|problem| panic!("{problem}"));
    if !session.marks.iter().any(|mark| mark == FAILED) || session.started() {
        let diagnosis = session.browser.diagnosis();
        panic!(
            "the changed script was not refused: the root element has {:?}\n  {diagnosis}",
            session.marks
        );
    }
    let shown = messages(&session.browser)
        .unwrap_or_else(|problem| panic!("cannot read the page: {problem}"));
    assert_eq!(
        shown["unavailable"][0], false,
        "the page's message stays hidden: {shown}"
    );
    assert!(
        shown["unavailable"][1]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty()),
        "the page's message is empty: {shown}"
    );
    assert_eq!(
        shown["status"][0], true,
        "the app's own message is shown as well: {shown}"
    );
    assert_eq!(
        shown["canvases"], 0,
        "the canvas is still on the page: {shown}"
    );
    // The script was served, so it was refused for its bytes, not for being missing.
    let (script, _) = script_and_module().unwrap_or_else(|problem| panic!("{problem}"));
    assert!(
        served_ok(&session.server, &format!("/{script}")) >= 1,
        "the changed script was never served"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_import_map_alone_refuses_a_changed_script() {
    // The page served without its modulepreload link, so that the import map's `integrity` is
    // the only integrity value of the script (KC-231). Nothing inline changes, so the policy's
    // hashes still match, which the empty list of violation reports shows.
    covers!(W: "SEC-072");
    let setup = Setup {
        tampered_script: true,
        without_preload: true,
        ..Setup::default()
    };
    let mut session = open_with(&setup).unwrap_or_else(|problem| panic!("{problem}"));
    let agent = user_agent(&session.browser);
    if let Some(reason) = lacks(session.kind, Feature::ImportMapIntegrity, &agent) {
        panic!(
            "not applicable, so not passed: this browser cannot show the import map's check \
             ({reason}); the smoke tests run supported browsers only"
        );
    }
    if !session.marks.iter().any(|mark| mark == FAILED) || session.started() {
        let diagnosis = session.browser.diagnosis();
        panic!(
            "the changed script was not refused by the import map alone: the root element has \
             {:?}\n  {diagnosis}",
            session.marks
        );
    }
    let preloads = session
        .browser
        .execute("return document.querySelectorAll('link[rel=modulepreload]').length;")
        .unwrap_or_else(|problem| panic!("cannot read the page: {problem}"));
    assert_eq!(preloads, 0, "the page still has its preload link");
    let shown = messages(&session.browser)
        .unwrap_or_else(|problem| panic!("cannot read the page: {problem}"));
    assert_eq!(
        shown["unavailable"][0], false,
        "the page's message stays hidden: {shown}"
    );
    let (script, _) = script_and_module().unwrap_or_else(|problem| panic!("{problem}"));
    assert_eq!(
        served_ok(&session.server, &format!("/{script}")),
        1,
        "the script was not fetched once, by the import alone"
    );
    assert_eq!(
        session.server.reports(),
        Vec::<String>::new(),
        "the page without its preload broke the policy"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_page_without_its_preload_starts_with_the_unchanged_script() {
    // The control of `the_import_map_alone_refuses_a_changed_script`: the same page, with the
    // script as built, starts, so that the refusal there is the changed bytes' doing.
    covers!(W: "SEC-072");
    let setup = Setup {
        without_preload: true,
        ..Setup::default()
    };
    let mut session = open_with(&setup).unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    assert_eq!(
        session.server.reports(),
        Vec::<String>::new(),
        "the page without its preload broke the policy"
    );
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn without_a_graphics_interface_the_page_says_why_once() {
    // With neither WebGL 2 nor WebGPU the app cannot start (section 7 of the product
    // specification names them as what a supported browser has). The page must say why, once,
    // and not that it could not load: headless Firefox once showed both messages together.
    covers!(W: "PRD-002");
    // A browser that cannot withhold graphics (Safari) would start the app and prove nothing:
    // the test refuses to pass there, and `cargo xtask wasm smoke` leaves it out of that
    // browser's run with a notice that names it.
    let kind = environment()
        .unwrap_or_else(|problem| panic!("step `read the environment`: {problem}"))
        .kind;
    if let Some(reason) = cannot(kind, Need::WithheldGraphics) {
        panic!("not applicable, so not passed: {reason}");
    }
    let mut session = open_in(&Setup::default(), Graphics::Withheld)
        .unwrap_or_else(|problem| panic!("{problem}"));
    if !session.marks.iter().any(|mark| mark == FAILED) || session.started() {
        let diagnosis = session.browser.diagnosis();
        panic!(
            "the app did not fail for lack of graphics: the root element has {:?}\n  {diagnosis}",
            session.marks
        );
    }
    let shown = messages(&session.browser)
        .unwrap_or_else(|problem| panic!("cannot read the page: {problem}"));
    if shown["status"][0] != false
        || shown["status"][1].as_str() != Some(texts::start_failed().as_str())
        || shown["unavailable"][0] != true
    {
        let diagnosis = session.browser.diagnosis();
        panic!("the page does not show exactly the app's own message: {shown}\n  {diagnosis}");
    }
    assert_eq!(
        shown["canvases"], 0,
        "the canvas is still on the page: {shown}"
    );
}
