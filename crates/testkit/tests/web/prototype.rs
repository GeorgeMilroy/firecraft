//! The prototype of LOC-059: the web key design of ADR-0005 tried against WebCrypto and IndexedDB
//! in the browser, one test per claim, each recording one line per browser for the run's public
//! notice, its verdict first. Test code only: none of it is the app's, and the app calls none of
//! it. The script runs in the app's page through WebDriver, at the app's origin; the databases it
//! makes are named `fc-prototype-*` and deleted again.
//!
//! The mode with a passphrase, with Argon2id compiled to WebAssembly and the wrapped keys kept in
//! IndexedDB across a reload, is in `passphrase.rs`, through the browser probe. Here, in the KC-091
//! test, a random 32-byte value still stands for the derived key, and the test records whether
//! the browser offers an `Argon2id` algorithm of its own (no engine does).
//!
//! What it leaves unproven, by design:
//!
//! - That a key survives a reload in a private window, and a crash of the tab's process, is not
//!   tried: WebDriver offers neither.

use firecraft_testkit::covers;
use firecraft_testkit::web::{Kind, NOT_STARTED, START_TIMEOUT, STARTED, observe};
use serde_json::Value;

use super::{Session, open};

/// Records `line` for the notice, its verdict first, and fails with it when there are
/// `problems`, after recording, so that a failing run leaves its line too.
pub(super) fn verdict(
    kind: Kind,
    claim: &str,
    answer: &Value,
    problems: &[String],
) -> Result<(), String> {
    let verdict = if problems.is_empty() { "pass" } else { "fail" };
    let mut line = format!("{verdict} {kind:?} LOC-059 {claim}: {answer}");
    if !problems.is_empty() {
        line.push_str(&format!(" | {}", problems.join("; ")));
    }
    observe(&line).map_err(|problem| format!("the line was not recorded: {problem}"))?;
    if problems.is_empty() {
        Ok(())
    } else {
        Err(line)
    }
}

/// Adds a problem unless `answer[field]` is `wanted`.
pub(super) fn want(problems: &mut Vec<String>, answer: &Value, field: &str, wanted: &Value) {
    let found = answer.get(field).unwrap_or(&Value::Null);
    if found != wanted {
        problems.push(format!("{field} is {found}, not {wanted}"));
    }
}

/// Runs `body`, an async function body that returns an object, in the page, and returns the
/// object or `{ error }` with the name of what it threw.
fn run(session: &Session, body: &str) -> Result<Value, String> {
    let script = format!(
        "const done = arguments[arguments.length - 1];\
         setTimeout(() => done({{ error: 'no answer within 18 s' }}), 18000);\
         {HELPERS}\
         (async () => {{ {body} }})().then(done, error => \
           done({{ error: String(error && error.name) + ' ' + String(error && error.message) }}));"
    );
    session.browser.execute_async(&script)
}

/// Small helpers every script shares: promises for a request, a transaction and opening or
/// deleting a database.
const HELPERS: &str = "\
const request = r => new Promise((ok, no) => { r.onsuccess = () => ok(r.result); \
  r.onerror = () => no(r.error); });\
const ended = t => new Promise(ok => { t.oncomplete = () => ok('committed'); \
  t.onabort = () => ok('aborted ' + (t.error ? t.error.name : 'without error')); });\
const remove = name => request(indexedDB.deleteDatabase(name));\
const open = (name, store) => { const r = indexedDB.open(name, 1); \
  r.onupgradeneeded = () => r.result.createObjectStore(store); return request(r); };\
const refusal = promise => promise.then(() => 'accepted', error => error.name);\
const text = new TextEncoder().encode('firecraft prototype');";

/// What a key read back must do (KC-084): the same object type, not extractable, still usable,
/// and refused to `exportKey`.
const CHECK_KEYS: &str = "\
const check = async read => ({\
  is_crypto_key: read.aes instanceof CryptoKey && read.hmac instanceof CryptoKey,\
  extractable: [read.aes.extractable, read.hmac.extractable],\
  decrypts: new TextDecoder().decode(await crypto.subtle.decrypt(\
    { name: 'AES-GCM', iv: read.expected.iv }, read.aes, read.expected.sealed))\
    === 'firecraft prototype',\
  verifies: await crypto.subtle.verify('HMAC', read.hmac, read.expected.mac, text),\
  export: [await refusal(crypto.subtle.exportKey('raw', read.aes)),\
    await refusal(crypto.subtle.exportKey('jwk', read.hmac))],\
});\
const readKeys = async database => { const t = database.transaction('keys'); \
  const s = t.objectStore('keys'); const a = s.get('family/prototype/g1'); \
  const h = s.get('index'); const e = s.get('expected'); await ended(t); \
  return { aes: a.result, hmac: h.result, expected: e.result }; };";

/// The mark set on the page before a reload, which a new document does not have.
const MARK: &str = "fcPrototypeMark";

/// Loads the app's page again, as a reload does (finding 4 of LOC-059's record of 2026-12-20):
/// a mark is set on the page, the page is navigated to the app's address, and the test waits
/// for the app to have started before anything runs in the new document. The answer says
/// whether the mark was set, whether it is gone (the document was replaced, not kept), whether
/// the new document's time origin is later, and whether the app started.
pub(super) fn reload(session: &mut Session) -> Value {
    let before = session.browser.execute(&format!(
        "window.{MARK} = 'set before the reload'; return performance.timeOrigin;"
    ));
    let url = session.server.url();
    let marks = session
        .browser
        .goto(&url)
        .and_then(|()| session.browser.wait_for_outcome(START_TIMEOUT));
    let after = session.browser.execute(&format!(
        "return [typeof window.{MARK}, performance.timeOrigin];"
    ));
    let app_started = match &marks {
        Ok(marks) => Value::Bool(
            marks.iter().any(|mark| mark == STARTED)
                && !marks
                    .iter()
                    .any(|mark| NOT_STARTED.contains(&mark.as_str())),
        ),
        Err(problem) => Value::String(format!("not loaded: {problem}")),
    };
    let (mark_before, origin_before) = match &before {
        Ok(origin) => (Value::from("set"), origin.as_f64()),
        Err(problem) => (Value::String(format!("not set: {problem}")), None),
    };
    let (mark_after, time_origin) = match &after {
        Ok(found) => (
            Value::from(if found[0] == "undefined" {
                "absent"
            } else {
                "present"
            }),
            match (origin_before, found[1].as_f64()) {
                (Some(before), Some(after)) if after > before => Value::from("later"),
                (Some(_), Some(_)) => Value::from("not later"),
                _ => Value::from("not read"),
            },
        ),
        Err(problem) => (
            Value::String(format!("not read: {problem}")),
            Value::from("not read"),
        ),
    };
    serde_json::json!({
        "mark_before": mark_before,
        "mark_after": mark_after,
        "time_origin": time_origin,
        "app_started": app_started,
    })
}

/// What a reload must show: the mark set before and gone after, and the app started again. The
/// time origin is recorded only: a later one is what a new document has, but the specification
/// lets an engine coarsen the clock, so its answer is not what the claim rests on.
pub(super) fn reload_problems(reload: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    want(&mut problems, reload, "mark_before", &Value::from("set"));
    want(&mut problems, reload, "mark_after", &Value::from("absent"));
    want(&mut problems, reload, "app_started", &Value::Bool(true));
    problems
        .into_iter()
        .map(|problem| format!("the reload: {problem}"))
        .collect()
}

/// Checks outside the browser the RS256 JWT `token` that a browser signed, against
/// `public_key` (PKCS #1 DER) from the same outside source as the private key, with the token
/// endpoint stand-in's verifier (finding 6 of LOC-059's record of 2026-12-20). Answers
/// `{ signature_bytes, verifies }`, or why the token could not be read.
pub(super) fn verified_outside(token: Option<&Value>, public_key: &[u8]) -> Value {
    let Some(token) = token.and_then(Value::as_str) else {
        return Value::from("no JWT came out of the browser");
    };
    match firecraft_testkit::passphrase::split_jwt(token) {
        Ok((input, signature)) => serde_json::json!({
            "signature_bytes": signature.len(),
            "verifies": firecraft_testkit::rs256::verify(public_key, input.as_bytes(), &signature),
        }),
        Err(why) => Value::String(format!("{why}: {token}")),
    }
}

fn key_problems(answer: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    want(&mut problems, answer, "is_crypto_key", &Value::Bool(true));
    want(
        &mut problems,
        answer,
        "extractable",
        &serde_json::json!([false, false]),
    );
    want(&mut problems, answer, "decrypts", &Value::Bool(true));
    want(&mut problems, answer, "verifies", &Value::Bool(true));
    want(
        &mut problems,
        answer,
        "export",
        &serde_json::json!(["InvalidAccessError", "InvalidAccessError"]),
    );
    problems
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_key_kept_in_indexeddb_works_in_another_connection_and_after_a_reload_and_never_exports() {
    covers!(W: "LOC-059");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let kind = session.kind;
    let first = run(
        &session,
        &format!(
            "{CHECK_KEYS}\
             const name = 'fc-prototype-keys'; await remove(name);\
             const aes = await crypto.subtle.generateKey({{ name: 'AES-GCM', length: 256 }}, \
               false, ['encrypt', 'decrypt']);\
             const hmac = await crypto.subtle.generateKey({{ name: 'HMAC', hash: 'SHA-256' }}, \
               false, ['sign', 'verify']);\
             const iv = crypto.getRandomValues(new Uint8Array(12));\
             const sealed = new Uint8Array(await crypto.subtle.encrypt(\
               {{ name: 'AES-GCM', iv }}, aes, text));\
             const mac = new Uint8Array(await crypto.subtle.sign('HMAC', hmac, text));\
             const database = await open(name, 'keys');\
             const t = database.transaction('keys', 'readwrite'); const s = t.objectStore('keys');\
             s.put(aes, 'family/prototype/g1'); s.put(hmac, 'index'); \
             s.put({{ iv, sealed, mac }}, 'expected');\
             const stored = await ended(t); database.close();\
             const again = await open(name, 'keys');\
             const result = await check(await readKeys(again)); again.close();\
             result.stored = stored; return result;"
        ),
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
    let mut problems = key_problems(&first);
    want(
        &mut problems,
        &first,
        "stored",
        &Value::String(String::from("committed")),
    );
    // The page is loaded again: a new document, the same origin and profile, and the app started
    // in it before the keys are read.
    let reload = reload(&mut session);
    problems.extend(reload_problems(&reload));
    let reloaded = run(
        &session,
        &format!(
            "{CHECK_KEYS}\
             const name = 'fc-prototype-keys'; const database = await open(name, 'keys');\
             const result = await check(await readKeys(database)); database.close();\
             await remove(name); return result;"
        ),
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
    problems.extend(
        key_problems(&reloaded)
            .into_iter()
            .map(|problem| format!("after the reload, {problem}")),
    );
    verdict(
        kind,
        "KC-084 non-extractable AES-GCM and HMAC keys in IndexedDB",
        &serde_json::json!({
            "second connection": first,
            "reload": reload,
            "after reload": reloaded,
        }),
        &problems,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn requests_placed_from_callbacks_commit_and_one_placed_after_another_wait_is_never_half_done() {
    covers!(W: "LOC-059");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let answer = run(
        &session,
        "const name = 'fc-prototype-placement'; await remove(name);\
         const database = await open(name, 'records');\
         const write = () => { const t = database.transaction('records', 'readwrite'); \
           return [t, t.objectStore('records')]; };\
         const [t1, s1] = write(); const g1 = s1.get('k');\
         g1.onsuccess = () => { s1.put('v', 'from-callback'); };\
         const callback = await ended(t1);\
         const [t2, s2] = write(); const g2 = s2.get('k'); let fromMicrotask = 'not reached';\
         g2.onsuccess = () => { Promise.resolve().then(() => { try { \
           s2.put('v', 'from-microtask'); fromMicrotask = 'admitted'; } catch (error) { \
           fromMicrotask = 'refused ' + error.name; } }); };\
         const microtask = await ended(t2);\
         const [t3, s3] = write(); const end3 = ended(t3);\
         await crypto.subtle.digest('SHA-256', text); let afterCrypto;\
         try { s3.put('v', 'after-crypto'); afterCrypto = 'admitted'; } \
         catch (error) { afterCrypto = 'refused ' + error.name; }\
         const crypto3 = await end3;\
         const keys = await request(database.transaction('records').objectStore('records')\
           .getAllKeys());\
         database.close(); await remove(name);\
         return { callback, microtask: fromMicrotask + ', ' + microtask, \
           after_crypto: afterCrypto + ', ' + crypto3, keys };",
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
    let mut problems = Vec::new();
    want(
        &mut problems,
        &answer,
        "callback",
        &Value::String(String::from("committed")),
    );
    let keys = answer
        .get("keys")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let kept = |key: &str| keys.contains(&Value::String(key.to_owned()));
    if !kept("from-callback") {
        problems.push(String::from(
            "the put from the callback is not in the store",
        ));
    }
    // After a wait on WebCrypto an engine either refuses the put, as placed on a transaction
    // that is no longer active, or still admits it: engines differ (KC-089), and the design
    // relies on neither, since it places no request after a wait. Both answers are recorded.
    // What is judged is that nothing is half done: the transaction commits, and the store holds
    // the put exactly when the engine admitted it.
    match answer.get("after_crypto").and_then(Value::as_str) {
        Some("refused TransactionInactiveError, committed") => {
            if kept("after-crypto") {
                problems.push(String::from(
                    "the put refused after the WebCrypto wait is in the store",
                ));
            }
        }
        Some("admitted, committed") => {
            if !kept("after-crypto") {
                problems.push(String::from(
                    "the put admitted after the WebCrypto wait is not in the store",
                ));
            }
        }
        _ => problems.push(format!(
            "after_crypto is {}, neither a put refused with TransactionInactiveError nor an \
             admitted one, each with a committed transaction",
            answer.get("after_crypto").unwrap_or(&Value::Null)
        )),
    }
    verdict(session.kind, "KC-089 request placement", &answer, &problems)
        .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn keys_wrapped_under_a_passphrase_key_unwrap_as_non_extractable_keys() {
    covers!(W: "LOC-059");
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let answer = run(
        &session,
        "const raw = crypto.getRandomValues(new Uint8Array(32));\
         const wrapping = await crypto.subtle.importKey('raw', raw, { name: 'AES-GCM' }, false, \
           ['wrapKey', 'unwrapKey']);\
         const family = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, true, \
           ['encrypt', 'decrypt']);\
         const index = await crypto.subtle.generateKey({ name: 'HMAC', hash: 'SHA-256', \
           length: 256 }, true, ['sign', 'verify']);\
         const iv1 = crypto.getRandomValues(new Uint8Array(12));\
         const iv2 = crypto.getRandomValues(new Uint8Array(12));\
         const gcm = iv => ({ name: 'AES-GCM', iv, tagLength: 128 });\
         const wrappedFamily = await crypto.subtle.wrapKey('raw', family, wrapping, gcm(iv1));\
         const wrappedIndex = await crypto.subtle.wrapKey('raw', index, wrapping, gcm(iv2));\
         const dataIv = crypto.getRandomValues(new Uint8Array(12));\
         const sealed = await crypto.subtle.encrypt(gcm(dataIv), family, text);\
         const mac = await crypto.subtle.sign('HMAC', index, text);\
         const family2 = await crypto.subtle.unwrapKey('raw', wrappedFamily, wrapping, gcm(iv1), \
           { name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);\
         const index2 = await crypto.subtle.unwrapKey('raw', wrappedIndex, wrapping, gcm(iv2), \
           { name: 'HMAC', hash: 'SHA-256', length: 256 }, false, ['sign', 'verify']);\
         return {\
           wrapped_bytes: [wrappedFamily.byteLength, wrappedIndex.byteLength],\
           extractable: [family2.extractable, index2.extractable],\
           decrypts: new TextDecoder().decode(await crypto.subtle.decrypt(gcm(dataIv), family2, \
             sealed)) === 'firecraft prototype',\
           verifies: await crypto.subtle.verify('HMAC', index2, mac, text),\
           wrap_unextractable: await refusal(crypto.subtle.wrapKey('raw', family2, wrapping, \
             gcm(iv1))),\
           unwrap_wrong_iv: await refusal(crypto.subtle.unwrapKey('raw', wrappedFamily, wrapping, \
             gcm(iv2), { name: 'AES-GCM', length: 256 }, false, ['encrypt'])),\
           hkdf_extractable: await refusal(crypto.subtle.importKey('raw', raw, 'HKDF', true, \
             ['deriveKey'])),\
           derive_from_aes: await refusal(crypto.subtle.deriveKey({ name: 'HKDF', \
             hash: 'SHA-256', salt: new Uint8Array(32), info: text }, family2, \
             { name: 'AES-GCM', length: 256 }, false, ['encrypt'])),\
           argon2id: await refusal(crypto.subtle.importKey('raw', raw, 'Argon2id', false, \
             ['deriveBits'])),\
         };",
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
    let mut problems = Vec::new();
    want(
        &mut problems,
        &answer,
        "wrapped_bytes",
        &serde_json::json!([48, 48]),
    );
    want(
        &mut problems,
        &answer,
        "extractable",
        &serde_json::json!([false, false]),
    );
    want(&mut problems, &answer, "decrypts", &Value::Bool(true));
    want(&mut problems, &answer, "verifies", &Value::Bool(true));
    for (field, wanted) in [
        ("wrap_unextractable", "InvalidAccessError"),
        ("unwrap_wrong_iv", "OperationError"),
        ("derive_from_aes", "InvalidAccessError"),
    ] {
        want(
            &mut problems,
            &answer,
            field,
            &Value::String(wanted.to_owned()),
        );
    }
    // Whether the browser offers Argon2id is recorded, not judged: the design does not rely on
    // it (see the module's documentation). So is what it answers to an HKDF key imported as
    // extractable, which the specification refuses and one engine accepts (KC-091): the design
    // never asks for an extractable key.
    verdict(
        session.kind,
        "KC-091 wrap and unwrap under a passphrase key (AES-GCM, 96-bit IV, 128-bit tag)",
        &answer,
        &problems,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}

#[test]
#[ignore = "needs the finished web build and an installed WebDriver; run it with `cargo xtask wasm smoke`"]
fn a_service_account_key_imports_for_signing_only_and_signs_a_jwt_that_verifies() {
    covers!(W: "LOC-059");
    use base64::Engine as _;
    use rcgen::PublicKeyData as _;
    // The key file's key, made outside the browser, as a key file's key is: PKCS #8 from another
    // implementation, and the public half from the same, so that the browser verifies against a
    // key it did not make.
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256).unwrap();
    let pkcs8 = base64::engine::general_purpose::STANDARD.encode(key.serialize_der());
    let spki = base64::engine::general_purpose::STANDARD.encode(key.subject_public_key_info());
    // The public half in the form the verifier outside the browser takes (PKCS #1).
    let public_key = key.public_key_raw().to_vec();
    let mut session = open().unwrap_or_else(|problem| panic!("{problem}"));
    session
        .check_started()
        .unwrap_or_else(|problem| panic!("{problem}"));
    let answer = run(
        &session,
        &format!(
            "const bytes = b64 => Uint8Array.from(atob(b64), c => c.charCodeAt(0));\
             const url = data => btoa(String.fromCharCode(...new Uint8Array(data)))\
               .replace(/\\+/g, '-').replace(/\\//g, '_').replace(/=+$/, '');\
             const rsa = {{ name: 'RSASSA-PKCS1-v1_5', hash: 'SHA-256' }};\
             const jwt = async (signer, verifier) => {{\
               const header = url(new TextEncoder().encode(JSON.stringify(\
                 {{ alg: 'RS256', typ: 'JWT' }})));\
               const claims = url(new TextEncoder().encode(JSON.stringify({{ \
                 iss: 'signer@example.com', aud: 'https://oauth2.googleapis.com/token', \
                 iat: 1, exp: 3601 }})));\
               const input = new TextEncoder().encode(header + '.' + claims);\
               const signature = await crypto.subtle.sign('RSASSA-PKCS1-v1_5', signer, input);\
               return {{ bytes: signature.byteLength, verifies: await crypto.subtle.verify(\
                 'RSASSA-PKCS1-v1_5', verifier, signature, input), \
                 token: header + '.' + claims + '.' + url(signature) }}; }};\
             const outside = bytes('{pkcs8}');\
             const signer = await crypto.subtle.importKey('pkcs8', outside, rsa, false, ['sign']);\
             const verifier = await crypto.subtle.importKey('spki', bytes('{spki}'), rsa, true, \
               ['verify']);\
             const aes = await crypto.subtle.generateKey({{ name: 'AES-GCM', length: 256 }}, \
               false, ['wrapKey']);\
             const pair = await crypto.subtle.generateKey({{ ...rsa, modulusLength: 2048, \
               publicExponent: new Uint8Array([1, 0, 1]) }}, true, ['sign', 'verify']);\
             const file = await crypto.subtle.exportKey('pkcs8', pair.privateKey);\
             const own = await crypto.subtle.importKey('pkcs8', file, rsa, false, ['sign']);\
             return {{\
               extractable: signer.extractable, usages: signer.usages,\
               jwt_outside_key: await jwt(signer, verifier),\
               jwt_browser_key: await jwt(own, pair.publicKey),\
               export: [await refusal(crypto.subtle.exportKey('pkcs8', signer)),\
                 await refusal(crypto.subtle.exportKey('jwk', signer))],\
               wrap: await refusal(crypto.subtle.wrapKey('pkcs8', signer, aes, \
                 {{ name: 'AES-GCM', iv: new Uint8Array(12) }})),\
               sign_and_verify: await refusal(crypto.subtle.importKey('pkcs8', outside, rsa, \
                 false, ['sign', 'verify'])),\
             }};"
        ),
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
    // The token signed with the key from outside is verified here too, outside the browser; the
    // tokens themselves are not part of the line. The browser's own key is verified only by the
    // browser: its public half never leaves it in the form the verifier here reads.
    let mut answer = answer;
    let outside = verified_outside(answer["jwt_outside_key"].get("token"), &public_key);
    for signed in ["jwt_outside_key", "jwt_browser_key"] {
        if let Some(fields) = answer[signed].as_object_mut() {
            fields.remove("token");
        }
    }
    answer["jwt_verified_outside"] = outside;
    let mut problems = Vec::new();
    want(
        &mut problems,
        &answer,
        "jwt_verified_outside",
        &serde_json::json!({ "signature_bytes": 256, "verifies": true }),
    );
    want(&mut problems, &answer, "extractable", &Value::Bool(false));
    want(
        &mut problems,
        &answer,
        "usages",
        &serde_json::json!(["sign"]),
    );
    let signed = serde_json::json!({ "bytes": 256, "verifies": true });
    want(&mut problems, &answer, "jwt_outside_key", &signed);
    want(&mut problems, &answer, "jwt_browser_key", &signed);
    want(
        &mut problems,
        &answer,
        "export",
        &serde_json::json!(["InvalidAccessError", "InvalidAccessError"]),
    );
    want(
        &mut problems,
        &answer,
        "wrap",
        &Value::String(String::from("InvalidAccessError")),
    );
    want(
        &mut problems,
        &answer,
        "sign_and_verify",
        &Value::String(String::from("SyntaxError")),
    );
    verdict(
        session.kind,
        "KC-337 PKCS#8 RS256 key, sign only, JWT verifies",
        &answer,
        &problems,
    )
    .unwrap_or_else(|problem| panic!("{problem}"));
}
