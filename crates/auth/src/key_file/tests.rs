#![allow(
    clippy::arithmetic_side_effects,
    clippy::string_slice,
    reason = "test code: the times, sizes and offsets here are small and fixed by the test, and the text sliced is ASCII"
)]

use std::sync::LazyLock;

use firecraft_model::{Category, Error, FactValue, error_code};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, json_value};
use firecraft_testkit::signer::{RecordingSigner, SEALED_KEY_PREFIX};

use firecraft_model::UtcTime;
use firecraft_ports::fakes::FakeClock;

use super::{
    KeyField, KeyFileProblem, KeyFileRefusal, MAX_KEY_FILE_BYTES, import_key_file, read_key_file,
};
use crate::assertion::sign_assertion;
use crate::json::Location;
use crate::scopes::{Access, ScopeNeed, scopes_for};
use crate::test_support::{
    CLIENT_EMAIL, J, PROJECT_ID, key_file, key_file_json, key_file_members, pem_body, run, secret,
    shows_part_of, synthetic_pem,
};

fn refusal(file: &str) -> KeyFileRefusal {
    read_key_file(&secret(file)).unwrap_err()
}

/// The well-formed members with `name` replaced by `value`, or removed when `value` is `None`.
fn with_member(pem: &str, name: &str, value: Option<J<'_>>) -> String {
    let mut members = key_file_members(pem);
    let at = members.iter().position(|(n, _)| *n == name).unwrap();
    match value {
        Some(value) => members[at].1 = value,
        None => {
            members.remove(at);
        }
    }
    key_file_json(&members)
}

fn at(line: u64, column: u64) -> Option<Location> {
    Some(Location { line, column })
}

#[test]
fn reads_what_a_connection_keeps_and_hands_the_key_to_the_signer() {
    covers!("CON-010", "CON-012");
    let (file, pem) = key_file(2048);
    let contents = read_key_file(&secret(&file)).unwrap();
    assert_eq!(contents.client_email, CLIENT_EMAIL);
    assert_eq!(contents.project_id, PROJECT_ID);
    assert_eq!(contents.key_id.as_deref(), Some("0123456789abcdef"));
    assert_eq!(contents.private_key_pem.expose(), pem.as_bytes());

    let signer = RecordingSigner::new();
    let key = run(import_key_file(secret(&file), &signer)).unwrap();
    assert_eq!(key.client_email(), CLIENT_EMAIL);
    assert_eq!(key.project_id(), PROJECT_ID);
    assert_eq!(key.key_id(), Some("0123456789abcdef"));
    assert!(key.sealed().as_bytes().starts_with(SEALED_KEY_PREFIX));
    // The signer received the PEM text, exactly, once.
    assert_eq!(signer.imported_lengths(), [pem.len()]);

    // Without `private_key_id`, or with an empty one, the key has no id.
    for value in [None, Some(J::S(""))] {
        let file = with_member(&pem, "private_key_id", value);
        assert_eq!(read_key_file(&secret(&file)).unwrap().key_id, None);
    }
}

#[test]
fn ignores_token_uri_and_every_other_url_in_the_file() {
    covers!("CON-011");
    let pem = synthetic_pem(2048, 5);
    let mut members = key_file_members(&pem);
    for (name, value) in &mut members {
        if name.ends_with("_uri") || *name == "universe_domain" {
            *value = J::S("https://tokens.attacker.invalid/token");
        }
    }
    let file = key_file_json(&members);
    let key = run(import_key_file(secret(&file), &RecordingSigner::new())).unwrap();
    // Nothing the connection keeps can hold the other host: it has no place for a URL.
    assert!(!format!("{key:?}").contains("attacker"));
    assert_eq!(crate::TOKEN_ENDPOINT, "https://oauth2.googleapis.com/token");
}

/// CON-011 end to end in the sign-in logic: a key file whose `token_uri` and other URLs name
/// another host is imported, an assertion is signed with the key it gave, and the assertion's
/// audience is the constant endpoint, as is the request it is sent with.
#[test]
fn an_assertion_from_a_key_file_naming_another_endpoint_goes_to_the_constant_one() {
    covers!("CON-011");
    let pem = synthetic_pem(2048, 5);
    let mut members = key_file_members(&pem);
    for (name, value) in &mut members {
        if name.ends_with("_uri") || name.ends_with("_url") || *name == "universe_domain" {
            *value = J::S("https://tokens.attacker.invalid/token");
        }
    }
    let file = key_file_json(&members);
    assert!(
        file.contains("token_uri"),
        "the file names a token endpoint"
    );
    let signer = RecordingSigner::new();
    let key = run(import_key_file(secret(&file), &signer)).unwrap();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_798_200_000_000));
    let scopes = scopes_for(ScopeNeed::Firestore, Access::ReadWrite);
    let assertion = run(sign_assertion(&signer, &clock, &key, scopes)).unwrap();
    let jwt = std::str::from_utf8(assertion.expose()).unwrap();
    let claims = jwt.split('.').nth(1).unwrap();
    let claims = String::from_utf8(decode_url_safe(claims)).unwrap();
    assert!(
        claims.contains(r#""aud":"https://oauth2.googleapis.com/token""#),
        "{claims}"
    );
    assert!(!claims.contains("attacker"), "{claims}");
    let request = assertion.token_request().unwrap();
    assert_eq!(request.url().as_str(), crate::TOKEN_ENDPOINT);
}

/// Decodes base64url without padding, as a verifier of the assertion would.
fn decode_url_safe(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bits = 0_u32;
    let mut count = 0;
    let mut out = Vec::new();
    for byte in text.bytes() {
        let value = ALPHABET.iter().position(|a| *a == byte).unwrap();
        bits = bits << 6 | u32::try_from(value).unwrap();
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push(u8::try_from((bits >> count) & 0xff).unwrap());
        }
    }
    out
}

/// SEC-041: no identifier of the key file shows in the `Debug` form of what is read from it or
/// of what a connection keeps: not the project, the account or the key's id.
#[test]
fn no_identifier_of_a_key_file_shows_in_debug() {
    covers!("SEC-041");
    let (file, _) = key_file(2048);
    let contents = read_key_file(&secret(&file)).unwrap();
    let key = run(import_key_file(secret(&file), &RecordingSigner::new())).unwrap();
    let shown = format!("{contents:?} {contents:#?} {key:?} {key:#?}");
    for identifier in [PROJECT_ID, CLIENT_EMAIL, "0123456789abcdef", "demo-project"] {
        assert!(!shown.contains(identifier), "{identifier} in {shown}");
    }
}

#[test]
fn refuses_each_problem_with_one_reason_its_field_and_its_place() {
    covers!("CON-010", "SEC-061");
    let pem = synthetic_pem(2048, 9);
    let well_formed = key_file_json(&key_file_members(&pem));
    let refused = |problem, field, location| KeyFileRefusal {
        problem,
        field,
        location,
    };

    // The size limit: exactly 64 KiB is read; one byte more is not.
    let padding = MAX_KEY_FILE_BYTES - well_formed.len();
    assert!(read_key_file(&secret(&format!("{well_formed}{}", " ".repeat(padding)))).is_ok());
    assert_eq!(
        refusal(&format!("{well_formed}{}", " ".repeat(padding + 1))),
        refused(KeyFileProblem::TooLarge, None, None)
    );

    // The depth limit: the object and 15 arrays inside it are 16 levels; one more is refused.
    let nested = |depth: usize| {
        let value = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        let mut members = key_file_members(&pem);
        members.push(("extra", J::Raw(&value)));
        key_file_json(&members)
    };
    assert!(read_key_file(&secret(&nested(15))).is_ok());
    let deep = refusal(&nested(16));
    assert_eq!(deep.problem, KeyFileProblem::TooDeeplyNested);
    assert_eq!(deep.field, None);
    assert_eq!(deep.location.map(|l| l.line), Some(11));

    // Not JSON, with its place.
    assert_eq!(
        refusal("{\n  \"type\" \"x\"\n}"),
        refused(KeyFileProblem::NotJson, None, at(2, 10))
    );
    assert_eq!(
        refusal(&well_formed[..well_formed.len() - 2]),
        refused(KeyFileProblem::NotJson, None, at(11, 1))
    );

    // `type`: missing, another value, not a string, or the document is not an object.
    assert_eq!(
        refusal(&with_member(&pem, "type", None)),
        refused(
            KeyFileProblem::NotServiceAccount,
            Some(KeyField::Type),
            None
        )
    );
    for value in [
        J::S("authorized_user"),
        J::Raw("5"),
        J::S("Service_Account"),
    ] {
        assert_eq!(
            refusal(&with_member(&pem, "type", Some(value))),
            refused(
                KeyFileProblem::NotServiceAccount,
                Some(KeyField::Type),
                at(2, 11)
            )
        );
    }
    assert_eq!(
        refusal("[]"),
        refused(
            KeyFileProblem::NotServiceAccount,
            Some(KeyField::Type),
            None
        )
    );

    // The three required fields: missing, empty or not a string.
    for (name, field, line) in [
        ("project_id", KeyField::ProjectId, 3),
        ("client_email", KeyField::ClientEmail, 6),
        ("private_key", KeyField::PrivateKey, 5),
    ] {
        assert_eq!(
            refusal(&with_member(&pem, name, None)),
            refused(KeyFileProblem::MissingField, Some(field), None),
            "{name}"
        );
        let column = u64::try_from(name.len()).unwrap() + 7;
        for value in [J::S(""), J::Raw("null"), J::Raw("[\"x\"]")] {
            assert_eq!(
                refusal(&with_member(&pem, name, Some(value))),
                refused(KeyFileProblem::MissingField, Some(field), at(line, column)),
                "{name}"
            );
        }
    }

    // The key: too small, too large, PKCS #1 instead of PKCS #8, or not a key at all.
    let pkcs1 = pem.replace(" PRIVATE KEY", " RSA PRIVATE KEY");
    let small = synthetic_pem(1024, 9);
    let large = synthetic_pem(8193, 9);
    for key in [small.as_str(), large.as_str(), pkcs1.as_str(), "not a key"] {
        assert_eq!(
            refusal(&with_member(&pem, "private_key", Some(J::S(key)))),
            refused(
                KeyFileProblem::NotAcceptableKey,
                Some(KeyField::PrivateKey),
                at(5, 18)
            )
        );
    }
    assert!(
        read_key_file(&secret(&with_member(
            &pem,
            "private_key",
            Some(J::S(&synthetic_pem(8192, 9)))
        )))
        .is_ok()
    );

    // With several problems, the first in the order of the list is the one reported.
    let mut members = key_file_members(&pem);
    members.retain(|(name, _)| *name != "private_key" && *name != "client_email");
    members[0].1 = J::S("other");
    assert_eq!(
        refusal(&key_file_json(&members)).problem,
        KeyFileProblem::NotServiceAccount
    );
}

#[test]
fn a_refusal_becomes_an_error_with_its_code_field_and_place() {
    covers!("CON-010", "SEC-040");
    let error = refused_error("{\n  \"type\" \"x\"\n}");
    assert_eq!(
        error.to_string(),
        "invalid_input: auth.key_file.not_json line=2 column=10"
    );
    let pem = synthetic_pem(2048, 2);
    let error = refused_error(&with_member(&pem, "client_email", Some(J::S(""))));
    assert_eq!(
        error.to_string(),
        "invalid_input: auth.key_file.field_missing field=client_email line=6 column=19"
    );
    let error = refused_error(&" ".repeat(MAX_KEY_FILE_BYTES + 1));
    assert_eq!(
        error.to_string(),
        "invalid_input: auth.key_file.too_large limit_bytes=65536"
    );
    let error = refused_error(&with_member(&pem, "private_key", Some(J::S("x"))));
    assert_eq!(error.code(), error_code!("auth.key_file.key_not_accepted"));
    assert_eq!(error.fact("min_bits"), Some(FactValue::Unsigned(2048)));
    assert_eq!(error.fact("max_bits"), Some(FactValue::Unsigned(8192)));
}

fn refused_error(file: &str) -> Error {
    run(import_key_file(secret(file), &RecordingSigner::new())).unwrap_err()
}

#[test]
fn the_signer_refusing_the_key_is_a_key_refusal_and_other_failures_pass_through() {
    covers!("CON-010", "CON-012");
    let (file, _) = key_file(2048);
    let signer = RecordingSigner::new();
    signer.fail_next_import(Error::new(
        Category::InvalidInput,
        error_code!("test.not_a_key"),
    ));
    let error = run(import_key_file(secret(&file), &signer)).unwrap_err();
    assert_eq!(error.code(), error_code!("auth.key_file.key_not_accepted"));
    assert_eq!(
        error.fact("field").and_then(|value| value.as_text()),
        Some("private_key")
    );
    let unavailable = Error::new(Category::Internal, error_code!("test.keychain_locked"));
    signer.fail_next_import(unavailable.clone());
    assert_eq!(
        run(import_key_file(secret(&file), &signer)).unwrap_err(),
        unavailable
    );
}

#[test]
fn nothing_shown_of_a_key_file_holds_any_part_of_its_key() {
    covers!("CON-010", "CON-012", "SEC-005", "SEC-040");
    let pem = synthetic_pem(2048, 4);
    let body = pem_body(&pem);
    let shown = |text: String| assert!(!shows_part_of(&text, &body, 8), "{text}");

    let contents = read_key_file(&secret(&key_file_json(&key_file_members(&pem)))).unwrap();
    shown(format!("{contents:?} {contents:#?}"));
    assert!(!format!("{contents:?}").contains(CLIENT_EMAIL));
    let key = run(import_key_file(
        secret(&key_file_json(&key_file_members(&pem))),
        &RecordingSigner::new(),
    ))
    .unwrap();
    shown(format!("{key:?} {key:#?}"));
    assert!(!format!("{key:?}").contains(PROJECT_ID));

    // Every refusal of a file that holds the key, in every form it is shown.
    let broken_key = pem.replace("\n", "\n!");
    let files = [
        with_member(&pem, "type", Some(J::S(&pem))),
        with_member(&pem, "project_id", Some(J::Raw("{}"))),
        with_member(&pem, "private_key", Some(J::S(&broken_key))),
        with_member(&pem, "private_key", Some(J::Raw(&format!("[{:?}]", body)))),
        key_file_json(&key_file_members(&pem))[..400].to_owned(),
    ];
    for file in files {
        let refusal = refusal(&file);
        let error = refusal.to_error();
        shown(format!("{refusal:?} {error} {error:?}"));
    }
}

/// A well-formed key file, built once: the property tests mutate it.
static WELL_FORMED: LazyLock<(String, String)> = LazyLock::new(|| {
    let pem = synthetic_pem(2048, 21);
    (key_file_json(&key_file_members(&pem)), pem_body(&pem))
});

fn check_never_shown(bytes: &[u8]) -> Result<(), TestCaseError> {
    let body = &WELL_FORMED.1;
    match read_key_file(&firecraft_model::SecretBytes::new(bytes.to_vec())) {
        Ok(contents) => {
            let shown = format!("{contents:?}");
            prop_assert!(!shows_part_of(&shown, body, 8));
        }
        Err(refusal) => {
            let error = refusal.to_error();
            let text = format!("{refusal:?} {error} {error:?}");
            prop_assert!(!shows_part_of(&text, body, 8), "{}", text);
            // One reason: one code, and at most one field, line and column.
            for fact in ["field", "line", "column"] {
                prop_assert!(error.facts().iter().filter(|f| f.name == fact).count() <= 1);
            }
            prop_assert_eq!(error.category(), Category::InvalidInput);
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn arbitrary_bytes_are_read_or_refused_for_one_reason(
        bytes in prop::collection::vec(any::<u8>(), 0..600),
    ) {
        covers!(P: "SEC-061");
        check_never_shown(&bytes)?;
    }

    #[test]
    fn a_mutated_key_file_never_shows_its_key(
        cut in any::<prop::sample::Index>(),
        edits in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..6),
        truncate in any::<bool>(),
    ) {
        covers!(P: "SEC-061");
        let mut bytes = WELL_FORMED.0.as_bytes().to_vec();
        for (index, byte) in edits {
            let at = index.index(bytes.len());
            bytes[at] = byte;
        }
        if truncate {
            bytes.truncate(cut.index(bytes.len()));
        }
        check_never_shown(&bytes)?;
    }

    #[test]
    fn hostile_json_documents_are_read_or_refused(value in json_value(5)) {
        covers!(P: "SEC-061");
        check_never_shown(value.to_string().as_bytes())?;
    }
}
