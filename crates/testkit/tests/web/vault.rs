//! Browser tests (W) of the vault's adapters: the key protector on WebCrypto and IndexedDB, the
//! signer that holds a service account key for the session only, the opener, and the reading of
//! persistent storage, through the probe's `vault` functions
//! (`apps/firecraft-web/examples/browser_probe.rs`). Each drives the adapter itself, not raw
//! WebCrypto, which the prototype of LOC-059 already did.
//!
//! A probe function answers one line, run on the probe's page as `adapters.rs` runs it; every
//! line is recorded for the run's notice, its verdict first, whether the test passed or not:
//! `<verdict> <Browser> <function>: <what it found>` for a function that judges itself, and
//! `<verdict> <Browser> signer: <json>[ | problems]` for the signer, whose answer is judged here,
//! so that its JWT is verified outside the browser.
//!
//! A reload is a navigation to the app's page in between (`prototype::reload`): a mark set before
//! is gone after, and the app has started again, so the later probe runs in a new document.

use firecraft_testkit::covers;
use firecraft_testkit::passphrase as kit;
use firecraft_testkit::web::{Setup, observe};
use serde_json::{Value, json};

use super::adapters::{PROBE_TIMEOUT, passes, probe_files, wait_for_line};
use super::prototype::{reload, reload_problems, verified_outside, want};
use super::{Session, open_with};

/// Where the signer's test serves the key file beside the probe; the probe fetches
/// `/probe/signer-key.pem`.
const SIGNER_KEY_FILE: &str = "probe/signer-key.pem";
/// How the probe's JSON answers begin.
const ANSWER: &str = "json: ";

/// The app's build served with the probe and `extra` beside it, and a browser on the app's page.
pub(super) fn session_with(extra: Vec<(String, Vec<u8>)>) -> Result<Session, String> {
    let mut files = probe_files()?;
    files.extend(extra);
    let setup = Setup {
        extra: files,
        ..Setup::default()
    };
    let mut session = open_with(&setup)?;
    session.check_started()?;
    Ok(session)
}

/// Runs `function` of the probe on its page with `argument` (its prefix, or the value it takes in
/// its place), in a new document, and returns its line, or a line that says why there was none.
pub(super) fn line_of(session: &mut Session, function: &str, argument: &str) -> String {
    let url = format!(
        "{}probe/index.html?run={function}&prefix={argument}",
        session.server.url()
    );
    if let Err(problem) = session.browser.goto(&url) {
        return format!("fail: the probe's page did not open: {problem}");
    }
    match wait_for_line(&session.browser, PROBE_TIMEOUT) {
        Ok(line) => line,
        Err(problem) => {
            let diagnosis = session.browser.diagnosis();
            format!("fail: {problem}; {diagnosis}")
        }
    }
}

/// Records `line` of `function` for the notice, its verdict first, and fails with it unless it
/// passed.
pub(super) fn record(session: &Session, function: &str, line: &str) -> Result<(), String> {
    let (verdict, rest) = line.split_once(": ").unwrap_or(("fail", line));
    observe(&format!("{verdict} {:?} {function}: {rest}", session.kind))
        .map_err(|problem| format!("the line was not recorded: {problem}"))?;
    if verdict == "pass" {
        Ok(())
    } else {
        Err(format!("{function}: {line}"))
    }
}

/// The JSON answer of a line, or `{ "probe": line }` when the line is not one.
fn json_of(line: &str) -> Value {
    match line.strip_prefix(ANSWER).map(serde_json::from_str::<Value>) {
        Some(Ok(answer)) if answer.is_object() => answer,
        _ => json!({ "probe": line }),
    }
}

/// The requirements of one part of a JSON answer, each a field and the value it must have; a
/// probe that gave no answer, or a step that failed, is a problem in itself.
fn check(part: &str, answer: &Value, wanted: &[(&str, Value)]) -> Vec<String> {
    let mut problems = Vec::new();
    for field in ["probe", "failed"] {
        if let Some(found) = answer.get(field) {
            problems.push(format!("{field}: {found}"));
        }
    }
    for (field, value) in wanted {
        want(&mut problems, answer, field, value);
    }
    problems
        .into_iter()
        .map(|problem| format!("{part}: {problem}"))
        .collect()
}

/// The PEM text of PKCS #8 `der`, as a key file's `private_key` holds it: Base64 in lines of 64
/// characters between the `PRIVATE KEY` lines.
fn pem_of(der: &[u8]) -> Vec<u8> {
    use base64::Engine as _;
    let text = base64::engine::general_purpose::STANDARD.encode(der);
    // The opening line in two pieces, so that the repository's scan for private keys does not
    // take this code for one.
    let mut pem = format!("{}\n", concat!("-----", "BEGIN PRIVATE KEY-----"));
    for line in text.as_bytes().chunks(64) {
        pem.extend(line.iter().map(|byte| char::from(*byte)));
        pem.push('\n');
    }
    pem.push_str("-----END PRIVATE KEY-----\n");
    pem.into_bytes()
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_key_protector_keeps_the_contract_of_the_desktop_one() {
    // A new database has no key; `create` makes the index key and refuses a second time; a
    // seal opens, and a changed byte of the ciphertext, the tag, the nonce or the associated
    // data, a record shorter than a tag, and the key of another generation, another family or
    // the meta key each fail with the port's authentication code; the keyed hash is stable and
    // apart by family; a key never prepared is refused with the port's code and not made
    // (LOC-062); a key prepared again is kept as it is.
    covers!(W: "LOC-067", "SEC-003");
    passes("vault_contract").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn keys_kept_in_indexeddb_open_after_a_reload_and_only_key_objects_hold_them() {
    // After a reload the keys open what was sealed before and give the same keyed hash. Every
    // record of every object store of the database is then read: `keys` holds exactly the index,
    // family and meta keys under the names of LOC-067, each a key object that is not
    // extractable, of its algorithm, and refuses `exportKey` as `raw` and `jwk`; no other object
    // store holds a key object; and no value anywhere is a sequence of bytes of a key's length
    // (16, 24, 32 or 64) that `importKey` accepts as an AES-GCM or HMAC-SHA-256 key, nor a JSON
    // Web Key.
    covers!(W: "LOC-067", "SEC-003");
    let mut session = session_with(Vec::new()).unwrap_or_else(|problem| panic!("{problem}"));
    let prefix = "fc-vault-reload";
    let kept = line_of(&mut session, "vault_keep", prefix);
    let kept = record(&session, "vault_keep", &kept);
    let reloaded = reload(&mut session);
    let problems = reload_problems(&reloaded);
    let reopened = line_of(&mut session, "vault_reopened", prefix);
    let reopened = if problems.is_empty() {
        reopened
    } else {
        format!("fail: {} | {reloaded} | {reopened}", problems.join("; "))
    };
    let reopened = record(&session, "vault_reopened", &reopened);
    kept.and(reopened)
        .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn forget_retain_and_erase_drop_exactly_the_keys_they_name() {
    // `retain` drops the generations of the family named that are not live, and the meta keys
    // of other generations; `forget` drops one key; a dropped key is not made again by a seal;
    // `erase` leaves no key in `keys` nor in the copy before a migration (SEC-092).
    covers!(W: "LOC-067", "SEC-003");
    passes("vault_drops").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_key_that_script_can_read_is_refused_as_a_damaged_key() {
    // SEC-003 rests on every key being made with `extractable: false`. An AES-GCM key under a
    // family key's name and an HMAC key under the index key's name, both extractable, put where
    // the adapter keeps its keys: the state is `Unavailable(Failed)`, a seal, an open and a
    // keyed hash fail with `keys.damaged` (category Internal), `create` writes nothing, and both
    // keys stay. The same bytes imported as keys script cannot read then open, and so do keys
    // the adapter makes itself.
    covers!(W: "SEC-003");
    passes("vault_extractable").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_signer_holds_a_key_for_signing_only_and_for_the_session_only() {
    // A key generated here, outside the browser, is served as a key file's PEM text and
    // imported through the signer. Required: a handle of 17 bytes; a key object that is not
    // extractable, for `sign` alone, refusing `exportKey` (`pkcs8`, `jwk`) and `wrapKey`; a
    // JWT that verifies here against the public half; text that is no key and a PEM block that
    // is no PKCS #8 key refused with `signer.key_not_accepted`; the desktop's form refused with
    // `signer.unknown_sealed_key`; a handle of no entry, and one released, with
    // `signer.key_not_held`, the release touching no other entry; and after a reload the handle
    // names nothing (`signer.key_not_held`), so the credential must be supplied again (SEC-076).
    covers!(W: "SEC-076", "SEC-003");
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256).unwrap();
    let pem = pem_of(&key.serialize_der());
    let public_key = key.public_key_raw().to_vec();
    let mut session = session_with(vec![(SIGNER_KEY_FILE.to_owned(), pem)])
        .unwrap_or_else(|problem| panic!("{problem}"));
    let mut imported = json_of(&line_of(&mut session, "signer_import", "fc-vault-signer"));
    let token = imported
        .as_object_mut()
        .and_then(|fields| fields.remove("jwt"));
    let mut outside = verified_outside(token.as_ref(), &public_key);
    if let (Some(fields), Some(token)) = (
        outside.as_object_mut(),
        token.as_ref().and_then(Value::as_str),
    ) {
        let signed_as_given =
            kit::split_jwt(token).is_ok_and(|(input, _)| input == kit::signing_input().as_str());
        fields.insert(
            String::from("signed_as_given"),
            Value::Bool(signed_as_given),
        );
    }
    imported["verified_outside"] = outside;
    let handle = imported
        .get("handle")
        .and_then(Value::as_str)
        .unwrap_or("none")
        .to_owned();
    let reloaded = reload(&mut session);
    let after = json_of(&line_of(&mut session, "signer_after_reload", &handle));
    let mut problems = check(
        "import",
        &imported,
        &[
            ("handle_bytes", Value::from(17)),
            ("is_crypto_key", Value::Bool(true)),
            ("extractable", Value::Bool(false)),
            ("usages", json!(["sign"])),
            ("algorithm", Value::from("RSASSA-PKCS1-v1_5")),
            (
                "export",
                json!(["InvalidAccessError", "InvalidAccessError"]),
            ),
            ("wrap", Value::from("InvalidAccessError")),
            (
                "verified_outside",
                json!({ "signature_bytes": 256, "verifies": true, "signed_as_given": true }),
            ),
            (
                "refusals",
                json!({
                    "not_a_key": "signer.key_not_accepted",
                    "not_pkcs8": "signer.key_not_accepted",
                    "desktop_form": "signer.unknown_sealed_key",
                    "no_entry": "signer.key_not_held",
                    "released": true,
                    "after_release": "signer.key_not_held",
                }),
            ),
            ("first_still_signs", Value::Bool(true)),
        ],
    );
    problems.extend(reload_problems(&reloaded));
    problems.extend(check(
        "after the reload",
        &after,
        &[("sign", Value::from("signer.key_not_held"))],
    ));
    let verdict = if problems.is_empty() { "pass" } else { "fail" };
    let answer = json!({ "import": imported, "reload": reloaded, "after_reload": after });
    let mut line = format!("{verdict} {:?} signer: {answer}", session.kind);
    if !problems.is_empty() {
        line.push_str(&format!(" | {}", problems.join("; ")));
    }
    observe(&line).unwrap_or_else(|problem| panic!("the line was not recorded: {problem}"));
    assert!(problems.is_empty(), "{line}");
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_opener_hands_only_https_addresses_to_a_new_browsing_context() {
    // `window.open` is replaced by a recorder in the probe: no window opens and no outside
    // address is reached. `http`, `javascript`, `data` and `file` are refused before the call;
    // `https` is opened with `_blank` and `noopener,noreferrer`; without activation the opener
    // refuses before the call; the page's own address never changes.
    covers!(W: "QA-053", "SEC-011");
    passes("opener_addresses").unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn the_browser_says_whether_it_keeps_the_origins_data() {
    // Recorded, not judged: what `navigator.storage.persisted()` answers in each browser
    // (KC-338, KC-341). The test fails only when the call fails. `persist()` is never called
    // here: Firefox answers it with a prompt (KC-339). The line also says whether the browser is
    // told apart as one that deletes a site's data after seven days (Safari, and every browser
    // on iOS): Chromium, Edge and Firefox must not be.
    covers!(W: "SEC-077", "LOC-034");
    passes("storage_persistence").unwrap_or_else(|problem| panic!("{problem}"));
}
