//! Google sign-in end to end, through the CLI built with the test kit (CON-080, CON-105,
//! CON-129 to CON-132, CON-135, SEC-001, UX-360, UX-361, UX-363) and scenarios 9 to 11 of
//! spec 005 section 11.
//!
//! The CLI's test build signs in with the test kit's stand-in browser in place of the system's
//! (`firecraft_platform_native::test_browser`): it shows the address the sign-in opened to the
//! stand-in of Google's page, on the token endpoint's host of the test routing, and brings the
//! page's answer to the CLI's loopback listener, as the test's script says. Nothing is opened and
//! every request goes to a stand-in on loopback.
//!
//! The decision a sign-in leaves lives in the memory of the run that signed in (CON-132,
//! CON-135). The CLI answers it in that run with `--answer`, which the tests at the end of this
//! file use; the others take that step through an app session on the same store and stand-ins
//! ([`session::AppSession`]), as the desktop app would, and every step before and after it goes
//! through the CLI.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;
#[path = "end_to_end/session.rs"]
mod session;

use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use end_to_end::{Google, Machine, assert_nowhere, fact, failed, ok, outcomes, routed_machine};
use firecraft_platform_native::test_browser::SIGN_IN_VARIABLE;
use firecraft_platform_native::test_clock::WAIT_LIMIT_VARIABLE;
use firecraft_testkit::covers;
use firecraft_testkit::standins::apis::{Probe, ProbeAnswer};
use firecraft_testkit::standins::signin::{
    Authorization, CLIENT_ID, CLIENT_SECRET, CodeAnswer, EMAIL, RefreshAnswer, SUBJECT,
};
use serde_json::{Value, json};
use session::AppSession;

/// The scope of the project listing, always asked for (CON-105).
const PROJECTS: &str = "https://www.googleapis.com/auth/firebase.readonly";
/// The scope of Firestore (CON-105).
const DATASTORE: &str = "https://www.googleapis.com/auth/datastore";
/// Another account, for the tests that sign in a second one.
const OTHER_SUBJECT: &str = "100000000000000000002";
const OTHER_EMAIL: &str = "other@example.com";

/// A client file as Google's console gives it for an `installed` client, with URLs that point
/// elsewhere, which FireCraft ignores (CON-129).
fn client_file(client_id: &str, secret: &str) -> String {
    json!({
        "installed": {
            "client_id": client_id,
            "project_id": "demo-project",
            "auth_uri": "https://attacker.invalid/auth",
            "token_uri": "https://attacker.invalid/token",
            "auth_provider_x509_cert_url": "https://attacker.invalid/certs",
            "client_secret": secret,
            "redirect_uris": ["http://attacker.invalid"],
        }
    })
    .to_string()
}

/// A machine routed to `google`, with the stand-in's client saved from its file.
fn machine_with_client(name: &str, google: &Google) -> Machine {
    let machine = routed_machine(name, google);
    let saved = machine.ok(
        "connections.google_client.set",
        &json!({ "name": "Demo client", "file": client_file(CLIENT_ID, CLIENT_SECRET) }),
    );
    assert_eq!(saved["client"]["client_id"], CLIENT_ID, "{saved}");
    machine
}

/// Keeps an account in an app session on `machine`'s store (see the module documentation) and
/// returns its ID.
fn keep_account(machine: &Machine, google: &Google, services: &[&str]) -> String {
    let session = AppSession::start(machine, google);
    let kept = session.keep_account(services);
    kept["id"].as_str().unwrap().to_owned()
}

/// What Google's page read from each address the CLI's browser showed it.
fn pages(google: &Google) -> Vec<Authorization> {
    google
        .oauth
        .sign_in()
        .pages()
        .into_iter()
        .map(|page| page.unwrap_or_else(|refusal| panic!("the page refused: {refusal:?}")))
        .collect()
}

/// How many code exchanges and renewals reached the token endpoint.
fn token_posts(google: &Google) -> usize {
    google.token_requests()
}

/// The signed-in accounts, as Home lists them after the connections.
fn accounts(machine: &Machine) -> Vec<Value> {
    machine.ok("connections.google_account.list", &json!({}))["accounts"]
        .as_array()
        .unwrap()
        .clone()
}

/// Whether nothing accepts a connection on loopback at `port` any more.
#[expect(
    clippy::disallowed_methods,
    reason = "the test looks whether the CLI's loopback listener is still open, as a browser would"
)]
fn closed(port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_secs(2),
    )
    .is_err()
}

fn port_of(page: &Authorization) -> u16 {
    page.redirect_uri
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .parse()
        .unwrap()
}

/// The error a CLI run of a sign-in ended with, whatever its exit status: a refusal on Google's
/// page ends with the status of Ctrl+C (see `a_refusal_is_not_reported_as_an_interruption`).
fn sign_in_error(output: &std::process::Output) -> Value {
    assert_ne!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    serde_json::from_slice::<Value>(&output.stderr).unwrap()["error"].clone()
}

/// Adds the account's project `project_id` with `environment`; returns the connection.
fn add_project(machine: &Machine, account: &str, project_id: &str, environment: &str) -> Value {
    let added = machine.ok(
        "connections.add_project",
        &json!({ "account": account, "project_id": project_id, "environment": environment }),
    );
    added["connection"].clone()
}

/// The refresh tokens the stand-in issued, the client secret and every access token, in the forms
/// in which none may be found under the store directory (SEC-001, CON-135).
fn sign_in_secrets(google: &Google) -> Vec<(String, Vec<u8>)> {
    let mut secrets = vec![
        (
            String::from("client secret"),
            CLIENT_SECRET.as_bytes().to_vec(),
        ),
        (String::from("an access token"), b"standin-access-".to_vec()),
        (
            String::from("a refresh token"),
            b"standin-refresh-".to_vec(),
        ),
    ];
    for token in google.oauth.sign_in().live_refresh_tokens() {
        secrets.push((format!("refresh token {token}"), token.into_bytes()));
    }
    secrets
}

// ----- the acceptance scenarios of spec 005 ------------------------------------------------

/// Scenario 9: the client from its file, the services chosen, a sign-in whose account is kept,
/// two of its projects added with a tag each, every secret encrypted, requests only to Google's
/// token endpoint, the project listing and the hosts of the test; then signing out revokes once
/// and removes the account and both connections.
#[test]
fn google_sign_in_end_to_end() {
    covers!(E: "CON-080", "CON-129", "CON-131", "CON-132", "CON-135", "SEC-001", "UX-363", "SEC-012", "CON-024", "CON-106");
    let google = Google::start();
    google.apis.answer(Probe::ProjectList, ProbeAnswer::Paged);
    let machine = routed_machine("google-end-to-end", &google);
    let file = client_file(CLIENT_ID, CLIENT_SECRET);
    // Before it is saved the client is shown by its ID in full, and never by its secret.
    let checked = machine.ok("connections.google_client.check", &json!({ "file": file }));
    assert_eq!(checked["client_id"], CLIENT_ID, "{checked}");
    assert!(!checked.to_string().contains(CLIENT_SECRET), "{checked}");
    machine.ok(
        "connections.google_client.set",
        &json!({ "name": "Demo client", "file": file }),
    );

    // The sign-in through the CLI ends with the decision to keep the account, and nothing is
    // saved until it is answered.
    let signed = machine.ok(
        "connections.add_google",
        &json!({ "services": ["firestore"] }),
    );
    assert_eq!(signed["outcome"], "decision_needed", "{signed}");
    let decision = &signed["decision"];
    assert_eq!(decision["asks"], "keep_new_account");
    assert_eq!(decision["address"]["shown"], EMAIL);
    assert_eq!(decision["client_name"], "Demo client");
    assert_eq!(decision["expires_in_minutes"], 10);
    assert_eq!(signed["unexpected_requests"], 0);
    let page = &pages(&google)[0];
    assert_eq!(
        page.names,
        [
            "client_id",
            "redirect_uri",
            "response_type",
            "scope",
            "code_challenge",
            "code_challenge_method",
            "state"
        ]
    );
    assert_eq!(page.scopes, ["openid", "email", PROJECTS, DATASTORE]);
    assert!(closed(port_of(page)), "the listener is closed");
    assert_eq!(token_posts(&google), 1, "one exchange");
    assert_eq!(accounts(&machine), Vec::<Value>::new());
    assert_eq!(
        machine.records("credentials"),
        1,
        "only the client is saved"
    );

    let account = keep_account(&machine, &google, &["firestore"]);
    let listed = accounts(&machine);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["id"], account.as_str());
    assert_eq!(listed[0]["address"]["shown"], EMAIL);
    assert_eq!(listed[0]["client"]["name"], "Demo client");
    assert_eq!(listed[0]["state"]["state"], "ready", "{listed:?}");

    // Two of its projects, each with its own tag, as connections whose principal is the
    // account's address.
    let projects = machine.ok("projects.list", &json!({ "account": account }));
    let ids: Vec<&str> = projects["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|project| project["project_id"]["shown"].as_str().unwrap())
        .collect();
    assert!(
        ids.contains(&"demo-project") && ids.contains(&"demo-second"),
        "{projects}"
    );
    let first = add_project(&machine, &account, "demo-project", "development");
    let second = add_project(&machine, &account, "demo-second", "staging");
    let connections = machine.connections();
    assert_eq!(connections.len(), 2);
    for (connection, environment) in [(&first, "development"), (&second, "staging")] {
        let saved = connections
            .iter()
            .find(|view| view["id"] == connection["id"])
            .unwrap();
        assert_eq!(saved["environment"], environment);
        assert_eq!(saved["principal"]["shown"], EMAIL, "{saved}");
        assert_eq!(saved["credential"], account.as_str());
    }
    assert_eq!(
        accounts(&machine)[0]["connections"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    assert_nowhere(&machine.data(), &sign_in_secrets(&google));
    let hosts: Vec<String> = machine
        .egress()
        .iter()
        .map(|entry| entry.host.clone())
        .collect();
    for host in &hosts {
        assert!(
            [
                "oauth2.googleapis.com",
                "firebase.googleapis.com",
                "firestore.googleapis.com",
                "identitytoolkit.googleapis.com",
                "firebasestorage.googleapis.com",
                "firebasedatabase.googleapis.com",
            ]
            .contains(&host.as_str()),
            "{hosts:?}"
        );
    }

    // Signing out revokes once and takes the account and both connections with it.
    let out = machine.confirmed(
        "connections.remove_credential",
        &json!({ "account": account }),
        EMAIL,
    );
    assert_eq!(out["revocation"], "confirmed", "{out}");
    assert_eq!(google.oauth.sign_in().revocations(), 1);
    assert_eq!(accounts(&machine), Vec::<Value>::new());
    assert_eq!(machine.connections(), Vec::<Value>::new());
    assert_eq!(machine.records("credentials"), 1, "the client stays");
}

/// Scenario 10: a refusal, a page that never answers (five minutes on the hurried clock), an
/// exchange without a refresh token and a declined account each save nothing, close the
/// listener and say which happened; in the first two no code is exchanged. A request with
/// another `state` first gets the failure page and is counted, and the sign-in goes on.
#[test]
fn google_sign_in_that_is_refused_or_interrupted() {
    covers!(E: "CON-080", "CON-131", "CON-132", "SEC-127");
    let cases: [(&str, &str, Option<CodeAnswer>, &str, usize); 3] = [
        ("decline", "", None, "auth.google.sign_in.refused", 0),
        ("nothing", "200", None, "auth.google.sign_in.timed_out", 0),
        (
            "consent",
            "",
            Some(CodeAnswer::NoRefreshToken),
            "auth.google.exchange.no_refresh_token",
            1,
        ),
    ];
    for (script, wait, code_answer, code, exchanges) in cases {
        let google = Google::start();
        if let Some(answer) = code_answer {
            google.oauth.sign_in().answer_codes_with(answer);
        }
        let mut machine = machine_with_client(&format!("google-interrupted-{script}"), &google);
        machine.set(SIGN_IN_VARIABLE, script);
        if !wait.is_empty() {
            machine.set(WAIT_LIMIT_VARIABLE, wait);
        }
        let started = Instant::now();
        let error = sign_in_error(&machine.run("connections.add_google", &json!({}), None));
        assert_eq!(error["code"], code, "{script}: {error}");
        assert!(started.elapsed() < Duration::from_secs(120), "{script}");
        assert_eq!(token_posts(&google), exchanges, "{script}");
        let page = &pages(&google)[0];
        assert!(closed(port_of(page)), "{script}: the listener is closed");
        assert_eq!(accounts(&machine), Vec::<Value>::new(), "{script}");
        assert_eq!(machine.records("credentials"), 1, "{script}");
        assert_nowhere(&machine.data(), &sign_in_secrets(&google));
    }

    // The account is declined when the app asks: nothing kept, nothing revoked, and the page
    // where the access can be removed is named (CON-132, KC-387, KC-388).
    let google = Google::start();
    let machine = machine_with_client("google-declined", &google);
    {
        let session = AppSession::start(&machine, &google);
        let signed = session.run("connections.add_google", &json!({})).unwrap();
        let declined = session
            .run(
                "connections.answer_sign_in",
                &json!({ "decision": signed["decision"]["id"], "answer": "decline" }),
            )
            .unwrap();
        assert_eq!(declined["outcome"], "declined", "{declined}");
        assert!(declined["manual_page"].is_string(), "{declined}");
    }
    assert_eq!(google.oauth.sign_in().revocations(), 0);
    assert_eq!(accounts(&machine), Vec::<Value>::new());
    assert_eq!(machine.records("credentials"), 1);

    // Another `state` first: counted, and the sign-in goes on to the account's decision.
    let google = Google::start();
    let mut machine = machine_with_client("google-other-state", &google);
    machine.set(SIGN_IN_VARIABLE, "other-state,consent");
    let signed = machine.ok("connections.add_google", &json!({}));
    assert_eq!(signed["outcome"], "decision_needed", "{signed}");
    assert_eq!(signed["unexpected_requests"], 1, "{signed}");
}

/// Scenario 11: a signed-in account with two connections whose grant Google ended: both need
/// attention with **Sign in again** and keep their settings; after signing in again as the same
/// account both work; signing in as another account is refused and names both addresses.
#[test]
fn a_grant_that_google_ended() {
    covers!(E: "CON-130", "CON-053", "CON-101");
    let google = Google::start();
    google.apis.answer(Probe::ProjectList, ProbeAnswer::Paged);
    let machine = machine_with_client("google-grant-ended", &google);
    let account = keep_account(&machine, &google, &[]);
    let first = add_project(&machine, &account, "demo-project", "development");
    let second = add_project(&machine, &account, "demo-second", "production");
    machine.ok(
        "connections.update",
        &json!({ "connection": first["id"], "notes": "kept across the new sign-in" }),
    );
    // What the user set; when each was last used moves on with every test (SEC-009).
    let settings = |machine: &Machine| {
        let mut connections = machine.connections();
        for connection in &mut connections {
            connection.as_object_mut().unwrap().remove("last_used");
        }
        connections
    };
    let before = settings(&machine);

    google.oauth.sign_in().end_grants();
    for connection in [&first, &second] {
        let tested = machine.ok(
            "connections.test",
            &json!({ "connection": connection["id"] }),
        );
        let state = &tested["connection"]["state"];
        assert_eq!(state["state"], "needs_attention", "{tested}");
        assert_eq!(state["code"], "auth.google.renewal.grant_ended", "{tested}");
        assert_eq!(state["next"], "sign_in_again", "{tested}");
        for outcome in outcomes(&tested["test"]).values() {
            assert_ne!(outcome, "reachable", "{tested}");
        }
    }
    assert_eq!(settings(&machine), before, "settings kept");

    let again = machine.ok("connections.add_google", &json!({ "account": account }));
    assert_eq!(again["outcome"], "replaced", "{again}");
    assert_eq!(again["account"]["id"], account.as_str());
    let page = pages(&google).pop().unwrap();
    assert_eq!(page.login_hint.as_deref(), Some(SUBJECT));
    for connection in [&first, &second] {
        let tested = machine.ok(
            "connections.test",
            &json!({ "connection": connection["id"] }),
        );
        assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
        assert!(
            outcomes(&tested["test"])
                .values()
                .any(|outcome| outcome == "reachable"),
            "{tested}"
        );
    }
    assert_eq!(settings(&machine), before, "settings and order kept");

    google
        .oauth
        .sign_in()
        .sign_in_as(OTHER_SUBJECT, OTHER_EMAIL);
    let other = machine.ok("connections.add_google", &json!({ "account": account }));
    assert_eq!(other["outcome"], "different_account", "{other}");
    assert_eq!(other["held"]["shown"], EMAIL);
    assert_eq!(other["signed_in"]["shown"], OTHER_EMAIL);
    assert_eq!(machine.records("credentials"), 2, "nothing was added");
    assert_eq!(accounts(&machine).len(), 1);
}

// ----- the rows -----------------------------------------------------------------------------

/// CON-080: an error Google sends back is named, cleaned, and nothing is saved; a browser that
/// cannot be opened is said, with no address shown and nothing waiting.
#[test]
fn an_error_from_google_or_a_browser_that_cannot_open() {
    covers!(E: "CON-080");
    let google = Google::start();
    let mut machine = machine_with_client("google-error", &google);
    machine.set(SIGN_IN_VARIABLE, "error=temporarily_unavailable");
    let answered = machine.ok("connections.add_google", &json!({}));
    assert_eq!(answered["outcome"], "google_error", "{answered}");
    assert_eq!(answered["code"]["shown"], "temporarily_unavailable");
    assert_eq!(token_posts(&google), 0);
    assert_eq!(accounts(&machine), Vec::<Value>::new());

    machine.set(SIGN_IN_VARIABLE, "unopenable");
    let output = machine.run("connections.add_google", &json!({}), None);
    let error = failed(&output);
    assert_eq!(
        error["code"], "auth.google.sign_in.browser_not_opened",
        "{error}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("accounts.google.com"), "{stderr}");
    assert_eq!(
        pages(&google).len(),
        1,
        "only the first sign-in reached the page"
    );
    assert_eq!(machine.records("credentials"), 1);
}

/// CON-080: one sign-in waits at a time. While a CLI run waits for Google's answer, another run
/// cannot start a second one; ending the run that waits closes its listener.
#[test]
fn one_sign_in_waits_at_a_time() {
    covers!(E: "CON-080");
    let google = Google::start();
    let mut machine = machine_with_client("google-one-at-a-time", &google);
    machine.set(SIGN_IN_VARIABLE, "nothing");
    let args = ["run", "connections.add_google", "--params", "{}"];
    let mut waiting = machine.command_to_kill(&args);
    let started = Instant::now();
    while google.oauth.sign_in().pages().is_empty() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "no page was shown"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let port = port_of(&pages(&google)[0]);
    assert!(!closed(port), "the first sign-in waits");

    let second = machine.run("connections.add_google", &json!({}), None);
    let refused = failed(&second);
    assert_eq!(refused["code"], "store.unavailable", "{refused}");
    assert_eq!(
        fact(&refused, "state").and_then(Value::as_str),
        Some("held_elsewhere"),
        "{refused}"
    );
    assert_eq!(pages(&google).len(), 1, "no second sign-in started");

    waiting.kill().unwrap();
    waiting.wait().unwrap();
    assert!(closed(port), "the listener closed with the run");
    assert_eq!(token_posts(&google), 0);
}

/// CON-129: the client as its file and typed by hand; every other shape refused with its reason,
/// never quoting the file or the secret; the URLs of the file ignored.
#[test]
fn a_client_from_its_file_or_typed_and_every_other_shape_refused() {
    covers!(E: "CON-129");
    let google = Google::start();
    let machine = routed_machine("google-client-shapes", &google);
    let typed = machine.ok(
        "connections.google_client.set",
        &json!({ "name": "Typed", "client_id": CLIENT_ID, "secret": CLIENT_SECRET }),
    );
    assert_eq!(typed["client"]["client_id"], CLIENT_ID);
    assert_eq!(typed["client"]["chooser_label"], "123-standin");
    let from_file = machine.ok(
        "connections.google_client.set",
        &json!({ "name": "From file", "file": client_file(CLIENT_ID, CLIENT_SECRET) }),
    );
    assert_eq!(from_file["client"]["client_id"], CLIENT_ID);

    let mut web = serde_json::from_str::<Value>(&client_file(CLIENT_ID, "web-secret")).unwrap();
    web["web"] = web["installed"].take();
    web.as_object_mut().unwrap().remove("installed");
    let mut key = json!({ "client_id": "100000000000000000001", "project_id": "demo-project" });
    // Set apart so that the source holds no key-file-shaped line.
    key["type"] = Value::from("service_account");
    let no_secret = json!({ "installed": { "client_id": CLIENT_ID } }).to_string();
    let refusals = [
        (
            json!({ "file": web.to_string() }),
            "auth.google.client.web_client",
        ),
        (
            json!({ "file": key.to_string() }),
            "auth.google.client.service_account",
        ),
        (json!({ "file": no_secret }), "auth.google.client.no_secret"),
        (
            json!({ "file": client_file("not a client id", "s3cret-value") }),
            "auth.google.client.invalid_id",
        ),
        (
            json!({ "file": client_file(CLIENT_ID, "a secret with spaces") }),
            "auth.google.client.invalid_secret",
        ),
        (
            json!({ "client_id": CLIENT_ID, "secret": "a secret with spaces" }),
            "auth.google.client.invalid_secret",
        ),
        (
            json!({ "file": "{\"installed\": [1, 2" }),
            "auth.google.client.not_json",
        ),
        (
            json!({ "file": "x".repeat(70_000) }),
            "auth.google.client.too_large",
        ),
    ];
    for (params, code) in refusals {
        for id in [
            "connections.google_client.check",
            "connections.google_client.set",
        ] {
            let mut params = params.clone();
            if id.ends_with(".set") {
                params["name"] = Value::from("Refused");
            }
            let output = machine.run(id, &params, None);
            let error = failed(&output);
            assert_eq!(error["code"], code, "{id} {params}: {error}");
            let shown = String::from_utf8_lossy(&output.stderr);
            for quoted in [
                "web-secret",
                "s3cret-value",
                "secret with spaces",
                "installed",
            ] {
                assert!(!shown.contains(quoted), "{quoted} in {shown}");
            }
        }
    }
    let clients = machine.ok("connections.google_client.list", &json!({}));
    assert_eq!(clients["clients"].as_array().unwrap().len(), 2, "{clients}");
    assert_nowhere(&machine.data(), &sign_in_secrets(&google));

    // The client from the file signs in with Google's own endpoints, never the file's.
    let signed = machine.ok(
        "connections.add_google",
        &json!({ "client": from_file["client"]["id"] }),
    );
    assert_eq!(signed["outcome"], "decision_needed", "{signed}");
    assert!(
        machine
            .egress()
            .iter()
            .all(|entry| entry.host == "oauth2.googleapis.com")
    );
}

/// CON-105, CON-135: only the scopes of the services chosen are asked for, the projects' always;
/// one more is granted later by asking for every scope held and the new one, with the account's
/// `sub` as `login_hint`, which replaces the stored refresh token and keeps the account; an answer
/// without a new refresh token keeps the stored one and reports the service as not granted.
#[test]
fn only_the_chosen_scopes_and_one_more_later() {
    covers!(E: "CON-105", "CON-135", "SEC-001");
    let google = Google::start();
    let machine = machine_with_client("google-scopes", &google);
    let signed = machine.ok("connections.add_google", &json!({}));
    assert_eq!(signed["outcome"], "decision_needed", "{signed}");
    let services = signed["decision"]["services"].as_array().unwrap();
    assert!(
        services
            .iter()
            .any(|service| service["service"] == "firestore" && service["granted"] == false),
        "{signed}"
    );
    machine.ok(
        "connections.add_google",
        &json!({ "services": ["firestore", "authentication"] }),
    );
    let asked = pages(&google);
    assert_eq!(asked[0].scopes, ["openid", "email", PROJECTS]);
    assert!(asked[0].login_hint.is_none());
    assert!(
        asked[1].scopes.contains(&String::from(DATASTORE)),
        "{:?}",
        asked[1]
    );
    assert!(asked[1].scopes.len() > 4, "{:?}", asked[1]);

    // The account holds the listing of projects and Authentication; Firestore comes later.
    let account = keep_account(&machine, &google, &["authentication"]);
    let held = google.oauth.sign_in().live_refresh_tokens();
    let granted = machine.ok(
        "connections.grant_scopes",
        &json!({ "account": account, "service": "firestore" }),
    );
    assert_eq!(granted["outcome"], "replaced", "{granted}");
    assert_eq!(granted["account"]["id"], account.as_str());
    assert!(
        granted["account"]["services"]
            .as_array()
            .unwrap()
            .iter()
            .any(|service| service["service"] == "firestore" && service["granted"] == true),
        "{granted}"
    );
    // Every scope held is asked for again with the new one: what a first sign-in with both
    // services asks for.
    let page = pages(&google).pop().unwrap();
    let mut again = page.scopes.clone();
    let mut both = asked[1].scopes.clone();
    again.sort();
    both.sort();
    assert_eq!(again, both);
    assert_eq!(page.login_hint.as_deref(), Some(SUBJECT));
    assert_eq!(
        google.oauth.sign_in().revocations(),
        0,
        "the earlier token is not revoked"
    );
    assert_eq!(machine.records("credentials"), 2, "still one account");

    // The stored refresh token is the new one: once the earlier ones end, the account still
    // lists its projects.
    let newest = google
        .oauth
        .sign_in()
        .live_refresh_tokens()
        .into_iter()
        .filter(|token| !held.contains(token))
        .collect::<Vec<_>>();
    assert_eq!(newest.len(), 1);
    machine.ok("projects.list", &json!({ "account": account }));

    // One more scope whose answer carries no refresh token: the stored one is kept.
    google
        .oauth
        .sign_in()
        .answer_codes_with(CodeAnswer::NoRefreshToken);
    let not_granted = machine.ok(
        "connections.grant_scopes",
        &json!({ "account": account, "service": "storage_buckets" }),
    );
    assert_eq!(not_granted["outcome"], "not_granted", "{not_granted}");
    assert_eq!(not_granted["service"], "storage_buckets");
    machine.ok("projects.list", &json!({ "account": account }));
    assert_nowhere(&machine.data(), &sign_in_secrets(&google));
}

/// CON-131: the exchange and each renewal are `POST`s to the token endpoint with the form in the
/// body: no query, no header but the form's content type. The stand-in accepts an exchange only
/// with the code, the verifier, the redirect address and the client's ID and secret in the form,
/// and a renewal only with a live refresh token and the client's: that each succeeded shows that
/// each carried them there.
#[test]
fn the_exchange_and_each_renewal_post_a_form() {
    covers!(E: "CON-131", "CON-135");
    let google = Google::start();
    let machine = machine_with_client("google-posts", &google);
    let signed = machine.ok("connections.add_google", &json!({}));
    assert_eq!(signed["outcome"], "decision_needed", "{signed}");
    let account = keep_account(&machine, &google, &[]);
    google
        .oauth
        .sign_in()
        .answer_refreshes_with(RefreshAnswer::TokenAndRefreshToken);
    machine.ok("projects.list", &json!({ "account": account }));
    google
        .oauth
        .sign_in()
        .answer_refreshes_with(RefreshAnswer::Token);
    // A new run renews with the refresh token the last renewal gave, which the store now holds.
    let live = google.oauth.sign_in().live_refresh_tokens();
    machine.ok("projects.list", &json!({ "account": account }));
    assert_eq!(google.oauth.sign_in().live_refresh_tokens(), live);

    let token_calls: Vec<_> = machine
        .egress()
        .into_iter()
        .filter(|entry| entry.host == "oauth2.googleapis.com")
        .collect();
    assert_eq!(
        token_calls.len(),
        3,
        "one exchange and two renewals: {token_calls:?}"
    );
    for entry in &token_calls {
        assert_eq!(entry.method.as_str(), "POST", "{entry:?}");
        assert_eq!(entry.headers, ["content-type"], "{entry:?}");
        assert!(entry.query.is_empty(), "{entry:?}");
    }
    for request in google
        .oauth
        .received()
        .iter()
        .filter(|request| request.path() == "/token")
    {
        assert_eq!(request.target, "/token");
        assert_eq!(
            request.header("content-type"),
            Some("application/x-www-form-urlencoded")
        );
        assert!(request.header("authorization").is_none(), "{request:?}");
    }
}

/// CON-132, UX-363: an account is listed from the moment it is kept until it is signed out,
/// with or without a project; several at once; removing its last connection does not sign it
/// out.
#[test]
fn an_account_is_listed_until_it_is_signed_out() {
    covers!(E: "CON-132", "UX-363", "SEC-007", "CON-109");
    let google = Google::start();
    let machine = machine_with_client("google-accounts", &google);
    let first = keep_account(&machine, &google, &[]);
    google
        .oauth
        .sign_in()
        .sign_in_as(OTHER_SUBJECT, OTHER_EMAIL);
    let second = keep_account(&machine, &google, &[]);
    let listed = accounts(&machine);
    let addresses: Vec<&str> = listed
        .iter()
        .map(|account| account["address"]["shown"].as_str().unwrap())
        .collect();
    assert_eq!(addresses, [OTHER_EMAIL, EMAIL], "by address");
    for account in &listed {
        assert_eq!(account["client"]["name"], "Demo client");
        assert_eq!(account["connections"], json!([]));
    }

    let connection = add_project(&machine, &first, "demo-project", "development");
    let name = connection["name"].as_str().unwrap().to_owned();
    let removed = machine.confirmed(
        "connections.remove",
        &json!({ "connection": connection["id"] }),
        &name,
    );
    assert!(!removed.to_string().contains("revoc"), "{removed}");
    assert_eq!(
        accounts(&machine).len(),
        2,
        "the last connection's removal signs nothing out"
    );
    assert_eq!(google.oauth.sign_in().revocations(), 0);
    assert_eq!(
        machine.records("credentials"),
        3,
        "the client and two accounts"
    );

    machine.confirmed(
        "connections.remove_credential",
        &json!({ "account": second }),
        OTHER_EMAIL,
    );
    let left = accounts(&machine);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["id"], first.as_str());
    assert_eq!(machine.records("credentials"), 2);
}

/// CON-130: a renewal Google refuses names the cause the answer documents and the step to take:
/// signing in again for an ended grant or `invalid_rapt`, supplying the client again for a client
/// Google refused; a failure that is not a refusal can be tried again.
#[test]
fn a_refused_renewal_names_its_cause_and_the_next_step() {
    covers!(E: "CON-130");
    for (answer, next) in [
        (RefreshAnswer::InvalidGrant, Some("sign_in_again")),
        (RefreshAnswer::InvalidRapt, Some("sign_in_again")),
        (RefreshAnswer::InvalidClient, Some("supply_client")),
        (RefreshAnswer::UnauthorizedClient, Some("supply_client")),
        (RefreshAnswer::ServerError, None),
    ] {
        let google = Google::start();
        let machine = machine_with_client(&format!("google-refused-{answer:?}"), &google);
        let account = keep_account(&machine, &google, &[]);
        let connection = add_project(&machine, &account, "demo-project", "development");
        google.oauth.sign_in().answer_refreshes_with(answer);
        let tested = machine.ok(
            "connections.test",
            &json!({ "connection": connection["id"] }),
        );
        let state = &tested["connection"]["state"];
        match next {
            Some(next) => {
                assert_eq!(state["state"], "needs_attention", "{answer:?}: {tested}");
                assert_eq!(state["next"], next, "{answer:?}: {tested}");
            }
            None => assert_ne!(state["state"], "needs_attention", "{answer:?}: {tested}"),
        }
        let error = machine.fails("projects.list", &json!({ "account": account }));
        // A refusal is an authentication error; a 503 is an ordinary one that may be tried
        // again (CON-051).
        let category = if next.is_some() { "auth" } else { "network" };
        assert_eq!(error["category"], category, "{answer:?}: {error}");
        assert_eq!(
            machine.connections().len(),
            1,
            "{answer:?}: the connection stays"
        );
    }
}

/// UX-360, UX-361: what Home lists comes from the store without a request: every connection in
/// the user's groups and order, then the accounts. Opening a connection is reading that list;
/// the overview's results come from the connection test, which sends requests only when run.
#[test]
fn home_lists_without_a_request_and_the_test_runs_on_request() {
    covers!(E: "UX-360", "UX-361");
    let google = Google::start();
    let machine = machine_with_client("google-home", &google);
    google.apis.answer(Probe::ProjectList, ProbeAnswer::Paged);
    let account = keep_account(&machine, &google, &[]);
    let first = add_project(&machine, &account, "demo-project", "development");
    let second = add_project(&machine, &account, "demo-second", "production");
    machine.ok(
        "connections.arrange",
        &json!({ "order": [
            { "connection": second["id"], "group": "Live" },
            { "connection": first["id"] },
        ] }),
    );
    let sent = machine.egress().len();
    let received = google.requests();

    let connections = machine.connections();
    let order: Vec<&Value> = connections.iter().map(|view| &view["id"]).collect();
    assert_eq!(order, [&second["id"], &first["id"]]);
    assert_eq!(connections[0]["group"], "Live");
    for view in &connections {
        assert_eq!(view["principal"]["shown"], EMAIL);
        assert!(view["environment"].is_string());
        assert!(view["read_only"].is_boolean());
        assert!(view["project_id"].is_string());
    }
    let listed = accounts(&machine);
    assert_eq!(listed.len(), 1);
    assert_eq!(machine.egress().len(), sent, "listing sent nothing");
    assert_eq!(google.requests(), received, "listing reached nothing");

    let tested = machine.ok("connections.test", &json!({ "connection": first["id"] }));
    assert!(
        tested["test"]["services"].as_array().unwrap().len() >= 4,
        "{tested}"
    );
    assert!(machine.egress().len() > sent, "the test sends its probes");
}

/// CON-080, ARC-050: a user who refuses on Google's page stopped the sign-in. The refusal has
/// the category `cancelled`, as every command the user stopped, and the CLI ends with the exit
/// status of that category, 130, as it does after Ctrl+C; the code says which of the two it was.
#[test]
fn a_refusal_ends_as_a_command_the_user_stopped() {
    covers!(E: "CON-080");
    let google = Google::start();
    let mut machine = machine_with_client("google-refusal-status", &google);
    machine.set(SIGN_IN_VARIABLE, "decline");
    let output = machine.run("connections.add_google", &json!({}), None);
    assert_eq!(output.status.code(), Some(130), "{output:?}");
    let error = sign_in_error(&output);
    assert_eq!(error["code"], "auth.google.sign_in.refused", "{error}");
    assert_eq!(error["category"], "cancelled", "{error}");
}

/// Runs `id` with `params` from a file and `--answer answer`.
fn run_answering(
    machine: &Machine,
    id: &str,
    params: &Value,
    answer: &str,
) -> std::process::Output {
    let file = machine
        .root()
        .join("params")
        .join(format!("{id}-answer.json"));
    std::fs::write(&file, params.to_string()).unwrap();
    let path = file.to_string_lossy().into_owned();
    let output = machine.cli(&["run", id, "--params-file", &path, "--answer", answer]);
    std::fs::remove_file(&file).unwrap();
    output
}

/// CON-132: the CLI alone keeps an account. `--answer keep` answers the decision the sign-in
/// leaves in the same run, and prints both results in one document; the account is then listed
/// by the next run.
#[test]
fn an_account_is_kept_through_the_cli_alone() {
    covers!(E: "CON-132");
    let google = Google::start();
    let machine = machine_with_client("google-cli-alone", &google);
    let both = ok(&run_answering(
        &machine,
        "connections.add_google",
        &json!({}),
        "keep",
    ));
    assert_eq!(both["result"]["outcome"], "decision_needed", "{both}");
    assert_eq!(
        both["result"]["decision"]["asks"], "keep_new_account",
        "{both}"
    );
    assert_eq!(both["answer"]["outcome"], "kept", "{both}");
    assert_eq!(
        both["answer"]["account"]["address"]["shown"], EMAIL,
        "{both}"
    );
    let listed = accounts(&machine);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], both["answer"]["account"]["id"]);
    // Kept, the account's projects are listed by the next run.
    google.apis.answer(Probe::ProjectList, ProbeAnswer::Paged);
    let projects = machine.ok(
        "projects.list",
        &json!({ "account": both["answer"]["account"]["id"] }),
    );
    assert!(
        !projects["projects"].as_array().unwrap().is_empty(),
        "{projects}"
    );
}

/// CON-132: `--answer decline` keeps nothing and revokes nothing (KC-388), and names the page
/// where the access can be removed (KC-387).
#[test]
fn an_account_is_declined_through_the_cli_alone() {
    covers!(E: "CON-132");
    let google = Google::start();
    let machine = machine_with_client("google-cli-decline", &google);
    let both = ok(&run_answering(
        &machine,
        "connections.add_google",
        &json!({}),
        "decline",
    ));
    assert_eq!(both["result"]["outcome"], "decision_needed", "{both}");
    assert_eq!(both["answer"]["outcome"], "declined", "{both}");
    assert!(both["answer"]["manual_page"].is_string(), "{both}");
    assert!(accounts(&machine).is_empty());
    assert_eq!(
        machine.records("credentials"),
        1,
        "the client alone is kept"
    );
    assert_eq!(
        google.oauth.sign_in().revocations(),
        0,
        "nothing was revoked"
    );
}

/// CON-132: an answer the decision does not offer is a usage error that names the answers it
/// offers; the command's own result is still printed, and nothing is kept. An answer given with a
/// command that leaves no decision is refused before anything runs.
#[test]
fn an_answer_the_decision_does_not_offer_is_refused_naming_those_it_offers() {
    covers!(E: "CON-132");
    let google = Google::start();
    let machine = machine_with_client("google-cli-not-offered", &google);
    let output = run_answering(&machine, "connections.add_google", &json!({}), "replace");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let printed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(printed["result"]["outcome"], "decision_needed", "{printed}");
    assert!(printed["answer"].is_null(), "{printed}");
    let error = serde_json::from_slice::<Value>(&output.stderr).unwrap()["error"].clone();
    assert_eq!(error["code"], "cli.answer.not_offered", "{error}");
    assert_eq!(error["category"], "invalid_input", "{error}");
    assert_eq!(fact(&error, "answer"), Some(&json!("replace")), "{error}");
    let offered: Vec<&Value> = error["facts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|fact| fact["name"] == "offered")
        .map(|fact| &fact["value"])
        .collect();
    assert_eq!(offered, [&json!("keep"), &json!("decline")], "{error}");
    assert!(accounts(&machine).is_empty());

    let opened = pages(&google).len();
    let output = run_answering(&machine, "connections.list", &json!({}), "keep");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let error = serde_json::from_slice::<Value>(&output.stderr).unwrap()["error"].clone();
    assert_eq!(error["code"], "cli.answer.no_decision_to_answer", "{error}");
    assert_eq!(pages(&google).len(), opened, "nothing ran");
}

/// A connection that came from a file has no account. The CLI gives it one that is signed in, by the
/// account's ID, once the user confirmed it with the connection's name: which account the file names
/// proves nothing, also when it is the same one (LOC-041, CON-101, CON-106).
#[test]
fn a_connection_without_an_account_is_given_one() {
    covers!(E: "CON-101", "CON-106", "CON-130");
    let google = Google::start();
    let machine = machine_with_client("google-give-account", &google);
    let account = keep_account(&machine, &google, &["firestore"]);
    let before = add_project(&machine, &account, "demo-project", "staging");
    let file = machine.ok("settings.export", &json!({ "sections": ["connections"] }));
    machine.confirmed(
        "connections.remove_credential",
        &json!({ "account": account }),
        EMAIL,
    );
    machine.ok(
        "settings.import",
        &json!({
            "contents": file["contents"], "sections": ["connections"], "apply": true,
            "connections": [{ "id": before["id"], "choice": "add" }],
        }),
    );
    let account = keep_account(&machine, &google, &["firestore"]);
    let waits = &machine.connections()[0];
    assert_eq!(waits["state"]["state"], "credential_needed", "{waits}");
    assert!(waits["credential"].is_null(), "{waits}");

    let params = json!({ "connection": before["id"], "account": account });
    let checked = machine.ok("connections.check_credential", &params);
    assert_eq!(checked["principals"], "old_unknown", "{checked}");
    assert_eq!(checked["claimed"]["shown"], EMAIL, "{checked}");
    let refused = machine.fails("connections.set_credential", &params);
    assert_eq!(
        refused["code"], "command.confirmation_required",
        "{refused}"
    );
    let name = before["name"].as_str().unwrap();
    // What each service needs is printed, and the run fails, since nothing was given (CON-103).
    let probes = [Probe::FirestoreDatabases, Probe::ProjectGet];
    for probe in probes {
        google.apis.answer(probe, ProbeAnswer::ServiceDisabled);
    }
    let run = machine.run("connections.set_credential", &params, Some(name));
    assert_eq!(run.status.code(), Some(1), "{run:?}");
    let refused = serde_json::from_slice::<Value>(&run.stderr).unwrap()["error"].clone();
    assert_eq!(
        refused["code"], "connections.project_not_reached",
        "{refused}"
    );
    assert_eq!(
        fact(&refused, "reason"),
        Some(&json!("refused")),
        "{refused}"
    );
    let told: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(told["not_given"], "refused", "{told}");
    let command = &told["test"]["services"][0]["remedy"]["command"];
    let enable = "gcloud services enable firestore.googleapis.com --project=demo-project";
    assert_eq!(command, enable, "{told}");
    assert!(machine.connections()[0]["credential"].is_null());
    for probe in probes {
        google.apis.answer(probe, ProbeAnswer::Success);
    }
    // A sign-in that Google ended is told as one, and not as a project out of reach (CON-130).
    for (answer, reason) in [
        (RefreshAnswer::InvalidGrant, "sign_in_ended"),
        (RefreshAnswer::InvalidClient, "client_refused"),
    ] {
        google.oauth.sign_in().answer_refreshes_with(answer);
        let run = machine.run("connections.set_credential", &params, Some(name));
        assert_eq!(run.status.code(), Some(1), "{run:?}");
        let refused = serde_json::from_slice::<Value>(&run.stderr).unwrap()["error"].clone();
        let code = &refused["code"];
        assert_eq!(code, "connections.project_not_reached", "{refused}");
        assert_eq!(refused["category"], "auth", "{refused}");
        assert_eq!(fact(&refused, "reason"), Some(&json!(reason)), "{refused}");
        let told: Value = serde_json::from_slice(&run.stdout).unwrap();
        assert_eq!(told["not_given"], reason, "{told}");
        assert!(machine.connections()[0]["credential"].is_null());
    }
    google
        .oauth
        .sign_in()
        .answer_refreshes_with(RefreshAnswer::Token);
    let given = machine.confirmed("connections.set_credential", &params, name);
    assert_eq!(given["connection"]["credential"], json!(account), "{given}");
    assert_eq!(given["connection"]["environment"], "staging", "{given}");
    assert!(given["test"]["services"].is_array(), "{given}");
    let tested = machine.ok("connections.test", &json!({ "connection": before["id"] }));
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
    let again = machine.fails("connections.set_credential", &params);
    assert_eq!(again["code"], "connections.has_credential", "{again}");
}
