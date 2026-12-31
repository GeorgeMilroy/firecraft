//! The fuzz harnesses of SEC-061 and QA-045, run with the ordinary tests: each over its seed
//! corpus (`fuzz/corpus/<target>/`), over inputs made here at and above its limits (too large to
//! keep in the corpus), and over a bounded number of generated inputs, seeds changed at random
//! and bytes at random. This is what proves, on the stable toolchain and before every push, that each
//! harness compiles and that its rules hold; a fuzzer, run by hand, only adds time and coverage.
//!
//! The key-file harness is given the desktop adapter's signer, as its fuzz target gives it, so
//! that what the key file's reader accepts is carried through the signer's own key parser.
//!
//! A further test holds the `fuzz/` crate to the list of targets: one target per harness, each
//! calling the harness of its name, and a corpus folder for each.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use firecraft_platform_native::DesktopSigner;
use firecraft_testkit::covers;
use firecraft_testkit::fuzzing::{self, Outcome, TARGETS};
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;
use rcgen::{KeyPair, PKCS_RSA_SHA256};

/// The `fuzz/` crate at the root of the repository.
fn fuzz_crate() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz")
}

/// The seeds of `target`, in the order of their names.
fn seeds(target: &str) -> Vec<Vec<u8>> {
    let folder = fuzz_crate().join("corpus").join(target);
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap_or_else(|error| panic!("the corpus of {target} cannot be read: {error}"))
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|path| std::fs::read(path).unwrap())
        .collect()
}

/// The key-file harness with the desktop signer, as the fuzz target calls it.
fn key_file(data: &[u8]) -> Outcome {
    fuzzing::key_file(data, &DesktopSigner::new())
}

/// `json` followed by spaces, which JSON allows, up to `total` bytes.
fn padded(json: &str, total: usize) -> Vec<u8> {
    let mut bytes = json.as_bytes().to_vec();
    assert!(bytes.len() <= total);
    bytes.resize(total, b' ');
    bytes
}

/// `prefix` followed by `json` padded to `total` bytes in all.
fn framed(prefix: &[u8], json: &str, total: usize) -> Vec<u8> {
    let mut bytes = prefix.to_vec();
    bytes.extend(padded(json, total));
    bytes
}

/// Standard base64 with padding.
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in data.chunks(3) {
        let mut group = [0_u8; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let bits = u32::from(group[0]) << 16 | u32::from(group[1]) << 8 | u32::from(group[2]);
        for index in 0..4 {
            if index <= chunk.len() {
                text.push(char::from(
                    ALPHABET[((bits >> (18 - 6 * index)) & 63) as usize],
                ));
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// A key file of an RSA key made for this test when it runs, so that the signer's accepting path
/// is reached; no key is kept in the repository.
fn real_key_file() -> Vec<u8> {
    let key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    let body = base64(&key.serialize_der());
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    // The armour is put together here so that this file holds no key-shaped line.
    let dashes = "-".repeat(5);
    let label = "PRIVATE KEY";
    let pem = format!(
        "{dashes}BEGIN {label}{dashes}\n{}\n{dashes}END {label}{dashes}\n",
        lines.join("\n")
    );
    let mut file = serde_json::json!({
        "project_id": "demo-project",
        "private_key": pem,
        "client_email": "fc-test@demo-project.iam.gserviceaccount.com",
    });
    // Set apart from the literal so that this file holds no key-file-shaped line.
    file["type"] = serde_json::Value::from("service_account");
    serde_json::to_vec(&file).unwrap()
}

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

/// A JSON value nested `depth` arrays deep.
fn nested(depth: usize) -> String {
    format!("{}1{}", "[".repeat(depth), "]".repeat(depth))
}

/// The redirect request that carries a code for the harness's sign-in, with headers padded so
/// that the whole head is `total` bytes.
fn redirect_head(total: usize) -> Vec<u8> {
    let state = format!("{}Wlo", "Wlpa".repeat(10));
    let start = format!("GET /?state={state}&code=c HTTP/1.1\r\nHost: 127.0.0.1:53682\r\n");
    let end = "\r\n\r\n";
    let filler = total - start.len() - "X-Padding: ".len() - end.len();
    format!("{start}X-Padding: {}{end}", "p".repeat(filler)).into_bytes()
}

/// The inputs made when the test runs, with the outcome each must have: those at and above the
/// limits of SEC-061 that are too large to keep in the corpus, and a key file of a real key.
fn made(target: &str) -> Vec<(Vec<u8>, Outcome)> {
    let token = r#"{"access_token":"fake-token","expires_in":60,"token_type":"Bearer"}"#;
    let hub = r#"{"hub":{"name":"hub","host":"127.0.0.1","port":4400}}"#;
    let error = r#"{"error":{"code":403,"status":"PERMISSION_DENIED","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"SERVICE_DISABLED","domain":"googleapis.com","metadata":{"service":"firestore.googleapis.com"}}]}}"#;
    let refused = Outcome::Refused;
    let accepted = Outcome::Accepted;
    match target {
        "key_file" => vec![
            (real_key_file(), accepted),
            (padded(r#"{"type":"x"}"#, 64 * KIB + 1), refused),
            (nested(17).into_bytes(), refused),
        ],
        "token_answer" => vec![
            (framed(&[0, b'\n'], token, 64 * KIB), accepted),
            (framed(&[0, b'\n'], token, 64 * KIB + 1), refused),
        ],
        "token_info" => vec![
            (framed(&[0], r#"{"expires_in":"60"}"#, 64 * KIB), accepted),
            (
                framed(&[0], r#"{"expires_in":"60"}"#, 64 * KIB + 1),
                refused,
            ),
        ],
        "oauth_client_file" => {
            let client =
                r#"{"installed":{"client_id":"example-client","client_secret":"example-secret"}}"#;
            vec![
                (padded(client, 64 * KIB), accepted),
                (padded(client, 64 * KIB + 1), refused),
            ]
        }
        "exchange_answer" | "renewal_answer" => vec![(framed(&[0], token, 64 * KIB + 1), refused)],
        "redirect_request" => vec![
            (redirect_head(8 * KIB), accepted),
            (redirect_head(8 * KIB + 1), refused),
        ],
        "gcloud_output" => {
            let version = r#"{"Google Cloud SDK":"500.0.0"}"#;
            let run = |stdout: &[u8], stderr: &[u8]| {
                let mut input = vec![0];
                input.extend_from_slice(&u32::try_from(stdout.len()).unwrap().to_le_bytes()[..3]);
                input.extend_from_slice(stdout);
                input.extend_from_slice(stderr);
                input
            };
            vec![
                (run(&padded(version, 64 * KIB), b""), accepted),
                (run(&padded(version, 64 * KIB + 1), b""), refused),
                (run(b"fake-token\n", &vec![b'e'; 64 * KIB + 1]), refused),
            ]
        }
        "pasted_token" => vec![(vec![b'a'; 8 * KIB + 1], refused)],
        "clients_json" => vec![
            (padded("{}", MIB), accepted),
            (padded("{}", MIB + 1), refused),
        ],
        "api_refusal" => vec![(framed(&[2, 5], error, MIB + 1), refused)],
        "project_listing" => vec![
            (framed(&[0, 255], r#"{"results":[]}"#, MIB), accepted),
            (framed(&[0, 255], r#"{"results":[]}"#, MIB + 1), refused),
        ],
        "emulator_answers" => vec![
            (framed(&[0, 0], hub, MIB), accepted),
            (framed(&[0, 0], hub, MIB + 1), refused),
            (framed(&[2, 0], hub, MIB + 1), refused),
        ],
        "locator_file" => {
            let locator = r#"{"origins":["http://127.0.0.1:4400"],"pid":1}"#;
            vec![
                (
                    framed(b"hub-demo-project.json\n", locator, 16 * KIB),
                    accepted,
                ),
                (
                    framed(b"hub-demo-project.json\n", locator, 16 * KIB + 1),
                    refused,
                ),
            ]
        }
        "settings_file" => {
            // Version 1 and version 2 alike (LOC-071).
            let first = r#"{"firecraft":"settings","formatVersion":1,"settings":{}}"#;
            let second = r#"{"firecraft":"settings","formatVersion":2,"settings":{}}"#;
            vec![
                (padded(first, 16 * MIB), accepted),
                (padded(first, 16 * MIB + 1), refused),
                (padded(second, 16 * MIB), accepted),
                (padded(second, 16 * MIB + 1), refused),
            ]
        }
        "egress_url" => {
            let url = |total: usize| {
                let start = "https://firestore.googleapis.com/v1/";
                let mut input = vec![0];
                input.extend_from_slice(start.as_bytes());
                input.resize(total + 1, b'a');
                input
            };
            vec![(url(16 * KIB), accepted), (url(16 * KIB + 1), refused)]
        }
        "http_body" => {
            let body = |announced: &str, length: usize| {
                let mut input = vec![0, 255];
                input.extend_from_slice(announced.as_bytes());
                input.push(b'\n');
                input.resize(input.len() + length, b'b');
                input
            };
            vec![
                (body("65536", 64 * KIB), accepted),
                (body("", 64 * KIB + 1), refused),
                (body("65537", 1), refused),
            ]
        }
        "google_error_answer" => vec![(framed(&[5], error, MIB + 1), refused)],
        "typed_json_value" => vec![
            (padded("{}", 16 * MIB), accepted),
            (padded("{}", 16 * MIB + 1), refused),
        ],
        "typed_json_file" => {
            let file =
                r#"{"firecraft":"export","formatVersion":1,"service":"firestore","documents":[]}"#;
            let mark = b"\xef\xbb\xbf";
            vec![
                (padded(file, 16 * MIB), accepted),
                (padded(file, 16 * MIB + 1), refused),
                // The byte-order mark counts toward the size.
                (framed(mark, file, 16 * MIB - 3), accepted),
                (framed(mark, file, 16 * MIB - 2), refused),
            ]
        }
        "firestore_query_json" => {
            let query = r#"{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{"from":[{"collectionId":"c"}]}}"#;
            vec![
                (padded(query, MIB), accepted),
                (padded(query, MIB + 1), refused),
            ]
        }
        "firestore_pasted_query" => {
            let query = r#"{"from":[{"collectionId":"c"}]}"#;
            // Both are read, and pass the limits once written as query JSON: groups at the last
            // level a paste may have, and orders whose missing directions are written.
            let groups = 20;
            let deep = format!(
                r#"{{"from":[{{"collectionId":"c"}}],"where":{}{}{}}}"#,
                r#"{"compositeFilter":{"op":"AND","filters":["#.repeat(groups),
                r#"{"unaryFilter":{"op":"IS_NULL","field":{"fieldPath":"a"}}}"#,
                "]}}".repeat(groups)
            );
            let orders = vec![r#"{"field":{"fieldPath":"a"}}"#; 36_000].join(",");
            let long = format!(r#"{{"from":[{{"collectionId":"c"}}],"orderBy":[{orders}]}}"#);
            vec![
                (padded(query, MIB), accepted),
                (padded(query, MIB + 1), refused),
                (deep.into_bytes(), accepted),
                (long.into_bytes(), accepted),
            ]
        }
        _ => Vec::new(),
    }
}

/// Runs `harness` over the seeds of `target` and the inputs made for it, and checks that the
/// corpus reaches both outcomes, so that the fuzzer starts from both sides of the parser.
fn holds_over_seeds(target: &str, harness: impl Fn(&[u8]) -> Outcome) {
    let seeds = seeds(target);
    assert!(seeds.len() >= 3, "{target} has fewer than three seeds");
    let mut reached = BTreeSet::new();
    for seed in &seeds {
        reached.insert(format!("{:?}", harness(seed)));
    }
    for (input, expected) in made(target) {
        assert_eq!(
            harness(&input),
            expected,
            "{target}: an input of {} bytes made at a limit",
            input.len()
        );
        reached.insert(format!("{expected:?}"));
    }
    assert_eq!(
        reached.len(),
        2,
        "{target}: its seeds do not reach both outcomes: {reached:?}"
    );
}

/// Input for `target`: a seed changed in a few places, or bytes at random.
fn input(target: &'static str) -> impl Strategy<Value = Vec<u8>> {
    let seeds = seeds(target);
    let edits = prop::collection::vec((any::<u8>(), any::<usize>(), any::<u8>()), 0..8);
    let changed = (prop::sample::select(seeds), edits).prop_map(|(mut seed, edits)| {
        for (kind, at, byte) in edits {
            let at = if seed.is_empty() { 0 } else { at % seed.len() };
            match kind % 5 {
                0 if !seed.is_empty() => seed[at] = byte,
                1 => seed.insert(at, byte),
                2 if !seed.is_empty() => {
                    seed.remove(at);
                }
                3 => seed.truncate(at),
                _ => {
                    let copy: Vec<u8> = seed[at..].iter().take(16).copied().collect();
                    seed.splice(at..at, copy);
                }
            }
        }
        seed
    });
    prop_oneof![
        3 => changed,
        1 => prop::collection::vec(any::<u8>(), 0..512),
    ]
}

/// The cases each generated property runs: the harnesses are pure functions, so a few hundred
/// each keeps the whole set within seconds.
const CASES: u32 = 256;

#[test]
fn the_key_file_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("key_file", key_file);
}

#[test]
fn the_token_answer_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("token_answer", fuzzing::token_answer);
}

#[test]
fn the_token_info_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("token_info", fuzzing::token_info);
}

#[test]
fn the_oauth_client_file_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("oauth_client_file", fuzzing::oauth_client_file);
}

#[test]
fn the_exchange_answer_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("exchange_answer", fuzzing::exchange_answer);
}

#[test]
fn the_renewal_answer_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("renewal_answer", fuzzing::renewal_answer);
}

#[test]
fn the_redirect_request_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("redirect_request", fuzzing::redirect_request);
}

#[test]
fn the_gcloud_output_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("gcloud_output", fuzzing::gcloud_output);
}

#[test]
fn the_gcloud_search_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("gcloud_search", fuzzing::gcloud_search);
}

#[test]
fn the_pasted_token_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("pasted_token", fuzzing::pasted_token);
}

#[test]
fn the_clients_json_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("clients_json", fuzzing::clients_json);
}

#[test]
fn the_api_refusal_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("api_refusal", fuzzing::api_refusal);
}

#[test]
fn the_project_listing_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("project_listing", fuzzing::project_listing);
}

#[test]
fn the_emulator_answers_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("emulator_answers", fuzzing::emulator_answers);
}

#[test]
fn the_locator_file_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("locator_file", fuzzing::locator_file);
}

#[test]
fn the_emulator_address_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("emulator_address", fuzzing::emulator_address);
}

#[test]
fn the_store_layout_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("store_layout", fuzzing::store_layout);
}

#[test]
fn the_passphrase_record_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("passphrase_record", fuzzing::passphrase_record);
}

#[test]
fn the_store_records_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("store_records", fuzzing::store_records);
}

/// A defect the settings file's harness found, kept here as the input that showed it (QA-043):
/// a file cut off just after a line break was refused as not JSON at column 0, which is no
/// column, because the error's place was taken from `serde_json` as it is
/// (`params::parse_json` in `firecraft-engine`). The engine now counts columns from 1.
#[test]
fn a_settings_file_cut_after_a_line_break_is_refused_at_a_column_from_1() {
    covers!("SEC-061");
    fuzzing::settings_file(b"{\n  \"firecraft\": \"settings\",\n");
}

#[test]
fn the_settings_file_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("settings_file", fuzzing::settings_file);
}

#[test]
fn the_egress_url_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("egress_url", fuzzing::egress_url);
}

#[test]
fn the_http_body_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("http_body", fuzzing::http_body);
}

#[test]
fn the_google_error_answer_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("google_error_answer", fuzzing::google_error_answer);
}

#[test]
fn the_typed_json_value_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("typed_json_value", fuzzing::typed_json_value);
}

#[test]
fn the_typed_json_file_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("typed_json_file", fuzzing::typed_json_file);
}

#[test]
fn the_firestore_paths_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("firestore_paths", fuzzing::firestore_paths);
}

#[test]
fn the_firestore_value_text_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("firestore_value_text", fuzzing::firestore_value_text);
}

#[test]
fn the_firestore_query_json_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("firestore_query_json", fuzzing::firestore_query_json);
}

#[test]
fn the_firestore_pasted_query_harness_holds_over_its_seeds() {
    covers!(P: "SEC-061", "QA-045");
    holds_over_seeds("firestore_pasted_query", fuzzing::firestore_pasted_query);
}

proptest! {
    #![proptest_config(config(CASES))]

    #[test]
    fn the_key_file_harness_holds_for_generated_input(data in input("key_file")) {
        covers!(P: "SEC-061", "QA-045");
        key_file(&data);
    }

    #[test]
    fn the_token_answer_harness_holds_for_generated_input(data in input("token_answer")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::token_answer(&data);
    }

    #[test]
    fn the_token_info_harness_holds_for_generated_input(data in input("token_info")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::token_info(&data);
    }

    #[test]
    fn the_oauth_client_file_harness_holds_for_generated_input(
        data in input("oauth_client_file"),
    ) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::oauth_client_file(&data);
    }

    #[test]
    fn the_exchange_answer_harness_holds_for_generated_input(data in input("exchange_answer")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::exchange_answer(&data);
    }

    #[test]
    fn the_renewal_answer_harness_holds_for_generated_input(data in input("renewal_answer")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::renewal_answer(&data);
    }

    #[test]
    fn the_redirect_request_harness_holds_for_generated_input(
        data in input("redirect_request"),
    ) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::redirect_request(&data);
    }

    #[test]
    fn the_gcloud_output_harness_holds_for_generated_input(data in input("gcloud_output")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::gcloud_output(&data);
    }

    #[test]
    fn the_gcloud_search_harness_holds_for_generated_input(data in input("gcloud_search")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::gcloud_search(&data);
    }

    #[test]
    fn the_pasted_token_harness_holds_for_generated_input(data in input("pasted_token")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::pasted_token(&data);
    }

    #[test]
    fn the_clients_json_harness_holds_for_generated_input(data in input("clients_json")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::clients_json(&data);
    }

    #[test]
    fn the_api_refusal_harness_holds_for_generated_input(data in input("api_refusal")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::api_refusal(&data);
    }

    #[test]
    fn the_project_listing_harness_holds_for_generated_input(data in input("project_listing")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::project_listing(&data);
    }

    #[test]
    fn the_emulator_answers_harness_holds_for_generated_input(
        data in input("emulator_answers"),
    ) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::emulator_answers(&data);
    }

    #[test]
    fn the_locator_file_harness_holds_for_generated_input(data in input("locator_file")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::locator_file(&data);
    }

    #[test]
    fn the_emulator_address_harness_holds_for_generated_input(
        data in input("emulator_address"),
    ) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::emulator_address(&data);
    }

    #[test]
    fn the_store_layout_harness_holds_for_generated_input(data in input("store_layout")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::store_layout(&data);
    }

    #[test]
    fn the_passphrase_record_harness_holds_for_generated_input(
        data in input("passphrase_record"),
    ) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::passphrase_record(&data);
    }

    #[test]
    fn the_store_records_harness_holds_for_generated_input(data in input("store_records")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::store_records(&data);
    }

    #[test]
    fn the_settings_file_harness_holds_for_generated_input(data in input("settings_file")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::settings_file(&data);
    }

    #[test]
    fn the_egress_url_harness_holds_for_generated_input(data in input("egress_url")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::egress_url(&data);
    }

    #[test]
    fn the_http_body_harness_holds_for_generated_input(data in input("http_body")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::http_body(&data);
    }

    #[test]
    fn the_google_error_answer_harness_holds_for_generated_input(
        data in input("google_error_answer"),
    ) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::google_error_answer(&data);
    }

    #[test]
    fn the_typed_json_value_harness_holds_for_generated_input(data in input("typed_json_value")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::typed_json_value(&data);
    }

    #[test]
    fn the_typed_json_file_harness_holds_for_generated_input(data in input("typed_json_file")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::typed_json_file(&data);
    }

    #[test]
    fn the_firestore_paths_harness_holds_for_generated_input(data in input("firestore_paths")) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::firestore_paths(&data);
    }

    #[test]
    fn the_firestore_value_text_harness_holds_for_generated_input(
        data in input("firestore_value_text"),
    ) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::firestore_value_text(&data);
    }

    #[test]
    fn the_firestore_query_json_harness_holds_for_generated_input(
        data in input("firestore_query_json"),
    ) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::firestore_query_json(&data);
    }

    #[test]
    fn the_firestore_pasted_query_harness_holds_for_generated_input(
        data in input("firestore_pasted_query"),
    ) {
        covers!(P: "SEC-061", "QA-045");
        fuzzing::firestore_pasted_query(&data);
    }
}

/// The text of `path` under the fuzz crate.
fn fuzz_text(path: &str) -> String {
    std::fs::read_to_string(fuzz_crate().join(path))
        .unwrap_or_else(|error| panic!("fuzz/{path} cannot be read: {error}"))
}

#[test]
fn the_fuzz_crate_has_one_target_per_harness_each_calling_its_harness() {
    covers!("SEC-061");
    let listed: BTreeSet<&str> = TARGETS.iter().copied().collect();
    assert_eq!(listed.len(), TARGETS.len(), "a target is listed twice");

    // The manifest: one `[[bin]]` per target, named after it, at `fuzz_targets/<name>.rs`.
    let manifest = fuzz_text("Cargo.toml");
    let mut bins = BTreeSet::new();
    for block in manifest.split("[[bin]]").skip(1) {
        let value = |key: &str| {
            block
                .lines()
                .find_map(|line| line.trim().strip_prefix(key))
                .and_then(|rest| rest.trim().strip_prefix('='))
                .map(|rest| rest.trim().trim_matches('"').to_owned())
                .unwrap_or_else(|| panic!("a [[bin]] of fuzz/Cargo.toml has no {key}"))
        };
        let name = value("name");
        assert_eq!(value("path"), format!("fuzz_targets/{name}.rs"));
        assert!(bins.insert(name));
    }
    let bins: BTreeSet<&str> = bins.iter().map(String::as_str).collect();
    assert_eq!(
        bins, listed,
        "fuzz/Cargo.toml and the harnesses name other targets"
    );

    // Each target calls the harness of its name, and nothing else of the kit.
    for target in TARGETS {
        let text = fuzz_text(&format!("fuzz_targets/{target}.rs"));
        // The code alone, without the comments that name the harness for a reader.
        let source: String = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect();
        let call = format!("firecraft_testkit::fuzzing::{target}(");
        assert_eq!(
            source.matches("firecraft_testkit::").count(),
            1,
            "fuzz_targets/{target}.rs calls the kit more than once"
        );
        assert!(
            source.contains(&call),
            "fuzz_targets/{target}.rs does not call its harness"
        );
        assert!(
            source.contains("fuzz_target!"),
            "{target} is not a fuzz target"
        );
    }
    let mut files = BTreeSet::new();
    for entry in std::fs::read_dir(fuzz_crate().join("fuzz_targets")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        files.insert(name.strip_suffix(".rs").unwrap().to_owned());
    }
    let files: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    assert_eq!(
        files, listed,
        "fuzz_targets/ holds a file that is no target"
    );

    // A corpus folder for each target and none besides.
    let mut folders = BTreeSet::new();
    for entry in std::fs::read_dir(fuzz_crate().join("corpus")).unwrap() {
        folders.insert(entry.unwrap().file_name().into_string().unwrap());
    }
    let folders: BTreeSet<&str> = folders.iter().map(String::as_str).collect();
    assert_eq!(folders, listed, "fuzz/corpus/ and the targets differ");
}

/// Every fuzz target has its two ordinary tests in this file: its harness over the saved inputs,
/// and over generated ones. So a target that is added without them, which only a fuzzer run by
/// hand would then try, fails here (QA-045). That the fuzzers run every night is not shown: nothing
/// runs them (ADR-0020).
#[test]
fn the_ordinary_tests_run_the_harness_of_every_fuzz_target() {
    covers!("QA-045");
    // Without the lines that are comments: a test that is commented out line by line runs nothing.
    // One inside a block comment would still be counted here.
    let source: String = include_str!("fuzzing.rs")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect();
    for target in TARGETS {
        // The key file's harness is given the desktop signer by the function of its name here.
        let harness = match *target {
            "key_file" => String::from("key_file"),
            target => format!("fuzzing::{target}"),
        };
        let over_seeds = format!("#[test]fnthe_{target}_harness_holds_over_its_seeds(){{");
        let over_generated = format!(
            "#[test]fnthe_{target}_harness_holds_for_generated_input(dataininput(\"{target}\")"
        );
        for (head, call) in [
            (
                over_seeds,
                format!(";holds_over_seeds(\"{target}\",{harness});}}"),
            ),
            (over_generated, format!(";{harness}(&data);}}")),
        ] {
            let test = source
                .split(&head)
                .nth(1)
                .and_then(|rest| rest.split("#[test]").next())
                .unwrap_or_else(|| panic!("no test of {target} begins with {head}"));
            assert!(
                test.contains(&call),
                "the test of {target} does not hold {call}: {test}"
            );
        }
    }
}
