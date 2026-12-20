//! The passphrase half of the prototype of LOC-059 (ADR-0005, decision 4), which closes findings
//! 1 to 4 and 6 of its evidence record of 2026-12-20: Argon2id compiled to WebAssembly in each
//! engine; family and index keys wrapped under the key derived from a passphrase, kept in
//! IndexedDB and unwrapped after a reload; a service account key kept the same way and restored
//! for signing only, whose JWT is verified here, outside the browser. Test code only: no product
//! code uses a passphrase in this stage (SEC-078 is M2).
//!
//! The browser's half is in the probe (`apps/firecraft-web/examples/browser_probe.rs`, `mod
//! passphrase`), run on the probe's page as `adapters.rs` runs it. Each of its functions answers
//! JSON, one member per step, which the tests here judge: a member the design relies on is
//! required, any other is recorded, and every test leaves one line per browser for the run's
//! notice, `<verdict> <Browser> LOC-059 <entry> <claim>: <json>[ | problems]`, whether it passed
//! or not.
//!
//! A cycle runs in three documents: the probe's page keeps what it made; the app's page is
//! loaded again (`prototype::reload`: a mark set before is gone after, and the app has started);
//! the probe's page, loaded once more, restores and checks it.
//!
//! What stays unshown: a private window and a crash of the tab's process (WebDriver offers
//! neither), and the idle lock of SEC-004 and SEC-078, which locks after a time without use and
//! needs the web vault.

use firecraft_testkit::covers;
use firecraft_testkit::passphrase as kit;
use firecraft_testkit::web::Setup;
use serde_json::{Value, json};

use super::adapters::{PROBE_TIMEOUT, probe_files, wait_for_line};
use super::prototype::{reload, reload_problems, verdict, verified_outside, want};
use super::{Session, open_with};

/// How the probe's passphrase functions begin their line.
const ANSWER: &str = "json: ";

/// The app's build served with the probe and `extra` beside it, and a browser on the app's page.
fn session_with(extra: Vec<(String, Vec<u8>)>) -> Result<Session, String> {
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

/// Runs `function` of the probe on its page with `prefix`, in a new document, and returns its
/// answer, or `{ "probe": why }` when it gave none: the page did not open, the probe did not
/// load, or it wrote no line in time.
fn probe(session: &mut Session, function: &str, prefix: &str) -> Value {
    let url = format!(
        "{}probe/index.html?run={function}&prefix={prefix}",
        session.server.url()
    );
    if let Err(problem) = session.browser.goto(&url) {
        return json!({ "probe": format!("the page did not open: {problem}") });
    }
    match wait_for_line(&session.browser, PROBE_TIMEOUT) {
        Ok(line) => match line.strip_prefix(ANSWER).map(serde_json::from_str::<Value>) {
            Some(Ok(answer)) if answer.is_object() => answer,
            _ => json!({ "probe": line }),
        },
        Err(problem) => {
            let diagnosis = session.browser.diagnosis();
            json!({ "probe": format!("{problem}; {diagnosis}") })
        }
    }
}

/// The requirements of one part of an answer, each a field and the value it must have.
fn check(part: &str, answer: &Value, wanted: &[(&str, Value)]) -> Vec<String> {
    let mut problems = Vec::new();
    // A probe that gave no answer, or a step that failed, is a problem in itself, besides the
    // members it left out.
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

/// The cost of SEC-078, as the probe reports it.
fn cost() -> Value {
    let cost = kit::Cost::SEC_078;
    json!([cost.memory_kib, cost.passes, cost.lanes])
}

/// What a wrapping key must be: not extractable, for `usage` alone.
fn wrapping_key(usage: &str) -> Value {
    json!({ "extractable": false, "usages": [usage] })
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn argon2id_runs_in_the_browser_at_the_cost_of_sec_078_and_gives_the_desktops_bytes() {
    // Finding 1: no engine offers Argon2id in WebCrypto, so the app carries its own. Required:
    // the vector of RFC 9106, the desktop's bytes at 64 MiB, 3 passes and 1 lane, and the
    // memory allocated. Recorded: how long the derivation took and how large the module's
    // memory grew, which differ by machine and engine; SEC-078 sets no time.
    covers!(W: "LOC-059");
    let mut session = session_with(Vec::new()).unwrap_or_else(|problem| panic!("{problem}"));
    let answer = probe(
        &mut session,
        "argon2id_in_the_browser",
        "fc-prototype-argon2id",
    );
    let problems = check(
        "derivation",
        &answer,
        &[
            ("rfc_9106", Value::Bool(true)),
            ("cost", cost()),
            ("memory", Value::from("allocated")),
            ("equals_desktop", Value::Bool(true)),
        ],
    );
    verdict(
        session.kind,
        "KC-091 Argon2id in WebAssembly (64 MiB, 3 passes, 1 lane, 32 bytes)",
        &answer,
        &problems,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn keys_wrapped_under_a_passphrase_are_kept_in_indexeddb_and_unwrap_after_a_reload_only_with_it() {
    // Findings 2 and 4. Required: the wrapping key derived, imported for one usage and never
    // extractable, the bytes it came from overwritten; the two keys wrapped to 48 bytes each;
    // the write committed; after the reload, the database holding exactly the wrapped keys, the
    // salt and cost, and what was sealed and signed before, and nothing in the store of key
    // objects, so that no later script finds the wrapping key or anything that is it; a wrong
    // passphrase refused with `OperationError`; the keys unwrapped not extractable, opening and
    // verifying what was made before, and refusing export. Recorded: what the first half listed
    // after writing, the time origin across the reload, and whether the database was deleted.
    covers!(W: "LOC-059");
    let mut session = session_with(Vec::new()).unwrap_or_else(|problem| panic!("{problem}"));
    let prefix = "fc-prototype-passphrase";
    let seal = probe(&mut session, "passphrase_seal", prefix);
    let reload = reload(&mut session);
    let open = probe(&mut session, "passphrase_open", prefix);
    let mut problems = check(
        "seal",
        &seal,
        &[
            ("derived", Value::Bool(true)),
            ("raw_cleared", Value::Bool(true)),
            ("wrapping_key", wrapping_key("wrapKey")),
            ("wrapped_bytes", json!([48, 48])),
            ("stored", Value::from("committed")),
        ],
    );
    problems.extend(reload_problems(&reload));
    // The record of a wrapped key is a version byte, a 12-byte IV and the 48 wrapped bytes; the
    // salt and cost 28 bytes; the sealed check is the text and a 16-byte tag.
    let kept = json!({
        "records": {
            "kdf": 28,
            "family": 61,
            "index": 61,
            "check/iv": 12,
            "check/sealed": 35,
            "check/mac": 32,
        },
        "keys": {},
    });
    problems.extend(check(
        "open",
        &open,
        &[
            ("kept", kept),
            ("cost", cost()),
            ("wrong_passphrase", Value::from("OperationError")),
            ("derived", Value::Bool(true)),
            ("raw_cleared", Value::Bool(true)),
            ("wrapping_key", wrapping_key("unwrapKey")),
            ("extractable", json!([false, false])),
            ("decrypts", Value::Bool(true)),
            ("verifies", Value::Bool(true)),
            (
                "export",
                json!(["InvalidAccessError", "InvalidAccessError"]),
            ),
        ],
    ));
    verdict(
        session.kind,
        "KC-091 family and index keys wrapped under a passphrase key, kept in IndexedDB, \
         unwrapped after a reload",
        &json!({ "seal": seal, "reload": reload, "open": open }),
        &problems,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build, the probe and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_service_account_key_kept_under_a_passphrase_is_restored_after_a_reload_for_signing_only() {
    // Findings 3, 4 and 6. Required: the key file's bytes fetched whole, encrypted as they are
    // into the layout of `kit::seal_record` and then overwritten; the write committed; after
    // the reload, the database holding exactly the sealed key and the salt and cost; a wrong
    // passphrase refused with `OperationError`; the key restored not extractable, for `sign`
    // alone, refusing export and wrapping; and the JWT it signs verified here, outside the
    // browser, against the public half made outside it. Recorded: whether the database was
    // deleted, and the time origin across the reload.
    covers!(W: "LOC-059");
    // The key file's key, made outside the browser: PKCS #8 from another implementation, and its
    // public half in the form the verifier here takes.
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256).unwrap();
    let pkcs8 = key.serialize_der();
    let public_key = key.public_key_raw().to_vec();
    let mut session = session_with(vec![(kit::ACCOUNT_KEY_FILE.to_owned(), pkcs8.clone())])
        .unwrap_or_else(|problem| panic!("{problem}"));
    let prefix = "fc-prototype-account";
    let seal = probe(&mut session, "account_seal", prefix);
    let reload = reload(&mut session);
    let mut open = probe(&mut session, "account_open", prefix);
    let token = open.as_object_mut().and_then(|fields| fields.remove("jwt"));
    let mut outside = verified_outside(token.as_ref(), &public_key);
    if let (Some(fields), Some(token)) = (
        outside.as_object_mut(),
        token.as_ref().and_then(Value::as_str),
    ) {
        // The browser signed exactly the header and claims it was given.
        let signed_as_given =
            kit::split_jwt(token).is_ok_and(|(input, _)| input == kit::signing_input().as_str());
        fields.insert(
            String::from("signed_as_given"),
            Value::Bool(signed_as_given),
        );
    }
    open["verified_outside"] = outside;
    let mut problems = check(
        "seal",
        &seal,
        &[
            ("fetched_bytes", Value::from(pkcs8.len())),
            ("derived", Value::Bool(true)),
            ("raw_cleared", Value::Bool(true)),
            ("wrapping_key", wrapping_key("encrypt")),
            ("key_text_cleared", Value::Bool(true)),
            ("sealed_as_format", Value::Bool(true)),
            ("stored", Value::from("committed")),
        ],
    );
    problems.extend(reload_problems(&reload));
    let record = kit::sealed_len(pkcs8.len())
        .and_then(|sealed| sealed.checked_add(1 + kit::IV_BYTES))
        .unwrap_or_default();
    problems.extend(check(
        "open",
        &open,
        &[
            (
                "kept",
                json!({ "records": { "kdf": 28, "account": record }, "keys": {} }),
            ),
            ("cost", cost()),
            ("wrong_passphrase", Value::from("OperationError")),
            ("derived", Value::Bool(true)),
            ("raw_cleared", Value::Bool(true)),
            ("wrapping_key", wrapping_key("unwrapKey")),
            ("extractable", Value::Bool(false)),
            ("usages", json!(["sign"])),
            (
                "export",
                json!(["InvalidAccessError", "InvalidAccessError"]),
            ),
            ("wrap", Value::from("InvalidAccessError")),
            (
                "verified_outside",
                json!({ "signature_bytes": 256, "verifies": true, "signed_as_given": true }),
            ),
        ],
    ));
    verdict(
        session.kind,
        "KC-091 KC-337 service account key wrapped under a passphrase key, kept in IndexedDB, \
         restored after a reload for signing only, JWT verified outside the browser",
        &json!({ "seal": seal, "reload": reload, "open": open }),
        &problems,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}
