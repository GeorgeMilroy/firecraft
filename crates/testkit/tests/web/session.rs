//! Browser tests (W) of what the web app does with credentials, emulators and a lost network,
//! through the probe's `session`, `vault` and `app` functions
//! (`apps/firecraft-web/examples/browser_probe.rs`), each driving the engine as the app makes it.
//!
//! The probe replaces `window.fetch` in its own document: for Google it answers as Google
//! would, without a request leaving the page, and it records every request it was asked for. A
//! connection can then be added and tested in continuous integration without a real account or
//! the network, which `oauth2.googleapis.com` would need. What that leaves unproven is said in
//! each test.
//!
//! Each probe function answers one line, recorded as `<verdict> <Browser> <function>: <rest>`.

use std::hash::{BuildHasher, Hasher};

use firecraft_testkit::covers;
use firecraft_testkit::leaks;
use firecraft_testkit::web::{Need, cannot};
use serde_json::{Value, json};

use super::adapters::passes;
use super::prototype::{reload, reload_problems};
use super::vault::{line_of, record, session_with};

/// Where the probe reads the secrets of the session tests (`mod session`, `SECRETS`).
const SECRETS_FILE: &str = "probe/session-secrets.json";

/// A token made for this run: the stand-in of the token endpoint hands it out for a key, or the
/// test pastes it.
fn token() -> String {
    let part = |seed: u64| {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(seed);
        hasher.finish()
    };
    format!("ya29.probe-{:016x}{:016x}", part(1), part(2))
}

/// The PKCS #8 PEM form of `der`, the armour put together so that no key-shaped line is written.
fn pem(der: &[u8]) -> String {
    let body = leaks::base64(der);
    // Base64 is ASCII, so each piece of 64 bytes is text.
    let lines: Vec<String> = body
        .as_bytes()
        .chunks(64)
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect();
    let dashes = "-".repeat(5);
    let label = "PRIVATE KEY";
    format!(
        "{dashes}BEGIN {label}{dashes}\n{}\n{dashes}END {label}{dashes}\n",
        lines.join("\n")
    )
}

/// The secrets file: a key file of a key generated here, the token, and the key's private bytes
/// in hexadecimal.
fn secrets() -> Result<Vec<u8>, String> {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256)
        .map_err(|problem| format!("the key was not generated: {problem}"))?;
    let der = key.serialize_der();
    let mut file = json!({
        "project_id": "demo-project",
        "private_key_id": "0123456789abcdef",
        "private_key": pem(&der),
        "client_email": "probe@demo-project.iam.gserviceaccount.com",
        "client_id": "100000000000000000001",
        "auth_uri": "https://accounts.google.com/o/oauth2/auth",
        "token_uri": "https://oauth2.googleapis.com/token",
        "universe_domain": "googleapis.com",
    });
    // Set apart from the literal so that the file holds no key-file-shaped line.
    if let Some(fields) = file.as_object_mut() {
        fields.insert(String::from("type"), Value::from("service_account"));
    }
    Ok(json!({
        "key_file": file.to_string(),
        "token": token(),
        "der_hex": leaks::hex(&der),
    })
    .to_string()
    .into_bytes())
}

/// The secrets file and where the probe reads it, for a session that serves it.
pub(super) fn secrets_file() -> Result<(String, Vec<u8>), String> {
    Ok((SECRETS_FILE.to_owned(), secrets()?))
}

/// `session_keep` with `kind`, a reload, then `session_reloaded`; both lines recorded.
fn kept_then_reloaded(kind: &str) -> Result<(), String> {
    let mut session = session_with(vec![secrets_file()?])?;
    let kept = line_of(&mut session, "session_keep", kind);
    let kept = record(&session, "session_keep", &kept);
    let reloaded = reload(&mut session);
    let problems = reload_problems(&reloaded);
    let after = line_of(&mut session, "session_reloaded", kind);
    let after = if problems.is_empty() {
        after
    } else {
        format!("fail: {} | {reloaded} | {after}", problems.join("; "))
    };
    let after = record(&session, "session_reloaded", &after);
    kept.and(after)
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_key_added_on_the_web_is_asked_for_again_after_a_reload_and_nothing_secret_is_kept() {
    // Scenario 7 of spec 005. A service account key generated here is added through the engine
    // with a tag; its connection test fetches a token from the stand-in of the token endpoint.
    // Every WebCrypto call of the app is recorded: each key is a key object script cannot read,
    // and the bytes handed to `importKey` are zero after the call (LOC-014); the module's memory
    // then holds no piece of the key's private bytes. After a reload the connection is listed as
    // needing its credential (the session ended), and no key or value of any object store holds
    // a piece of the key's private bytes, its PEM text, its Base64, the key file, the token or
    // the token in Base64. Not proven: that the real token endpoint accepts the browser's
    // assertion (the signer's own test verifies one), and anything about the JavaScript heap.
    covers!(W: "SEC-076", "LOC-014");
    kept_then_reloaded("key").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_pasted_token_on_the_web_is_listed_then_asked_for_again_after_a_reload_and_kept_nowhere() {
    // A pasted token connection is added and tested through the engine: every request to the
    // APIs carries the token as its bearer, and none goes to the token endpoint or to token
    // information (CON-028). After a reload it is listed asking for its token again, and the
    // token is in no key or value of any object store, in clear or in Base64.
    covers!(W: "CON-026", "CON-028", "SEC-076");
    kept_then_reloaded("token").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn emulator_discovery_asks_loopback_only_and_another_host_is_refused_before_fetch() {
    // Discovery from the page asks loopback addresses only; what the browser did with each
    // request is printed, not judged (KC-306): the page is served over HTTP from loopback, not
    // from the HTTPS-hosted build, so this is not yet the answer KC-306 asks. An emulator at a
    // name or an address that is not loopback is refused before `fetch` is called (CON-035).
    covers!(W: "CON-030", "CON-035");
    passes("app_emulators").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_vector_of_the_conformance_suite_gives_the_same_bytes_in_the_browser() {
    // LOC-065: the vector's derived keys imported as keys script cannot read, then the keyed
    // hash, the store key, the associated data and the record bytes of the record and of the
    // pointer, with the nonces drawn through the `Random` port, each byte for byte the vector's,
    // which the desktop adapter reproduces from the device-bound key.
    covers!(W: "LOC-065");
    passes("vault_vector").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn without_a_network_local_data_still_changes_and_a_remote_operation_names_the_cause() {
    // PRD-017, once loaded: every request is rejected as a browser rejects one that finds no
    // network; a setting is changed and read back, a connection is added, renamed and listed,
    // and the connection test reports each service failed with the network as its cause. Not
    // proven: what the interface shows (the offline banner), and a real loss of the network.
    covers!(W: "PRD-017");
    passes("app_offline").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_browser_answers_a_request_for_persistent_storage_without_a_prompt() {
    // `navigator.storage.persist()`, as the app asks it at the first save (SEC-077), called in
    // the browsers that decide by themselves (Chrome, Edge, Safari: KC-339) and recorded, not
    // judged. Firefox answers it with a prompt that a WebDriver session cannot answer (KC-339),
    // so the test is left out of Firefox's run as not applicable there.
    covers!(W: "SEC-077", "LOC-034");
    let kind = firecraft_testkit::web::environment()
        .unwrap_or_else(|problem| panic!("step `read the environment`: {problem}"))
        .kind;
    if let Some(reason) = cannot(kind, Need::UnpromptedPersistence) {
        panic!("not applicable, so not passed: {reason}");
    }
    passes("storage_request").unwrap_or_else(|problem| panic!("{problem}"));
}
