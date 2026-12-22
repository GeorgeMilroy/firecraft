//! The stored form of the web vault: the `passphrase` record and each of its refusals, the
//! order of the cost bounds, the passphrase's own rule, the names and the framing of a wrapped
//! key's additional data.

#![allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code: small fixed inputs"
)]

use firecraft_model::ErrorCode;
use firecraft_testkit::covers;

use super::{
    COST_TOO_HIGH, COST_TOO_LOW, Cost, PassphraseRecord, RECORD_UNREADABLE, SALT_LEN, TOO_SHORT,
    WRAP_LABEL, base64url, check_passphrase, from_base64url, join_wrapped, signer_credential,
    signer_key_name, split_wrapped, wrapped_key_associated_data,
};

const SALT: [u8; SALT_LEN] = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
];

/// The salt above as base64url without padding.
const SALT_TEXT: &str = "ABEiM0RVZneImaq7zN3u_w";

/// A record of the form, with each member given as its JSON text; `None` leaves it out.
fn record(members: &[(&str, Option<&str>)]) -> Vec<u8> {
    let body: Vec<String> = members
        .iter()
        .filter_map(|(name, value)| value.map(|value| format!("\"{name}\": {value}")))
        .collect();
    format!("{{{}}}", body.join(", ")).into_bytes()
}

/// The members of the build's record, as JSON texts.
fn members() -> Vec<(&'static str, Option<String>)> {
    vec![
        ("formatVersion", Some("1".to_owned())),
        ("kdf", Some("\"argon2id\"".to_owned())),
        ("version", Some("19".to_owned())),
        ("memoryKiB", Some("65536".to_owned())),
        ("passes", Some("3".to_owned())),
        ("lanes", Some("1".to_owned())),
        ("salt", Some(format!("\"{SALT_TEXT}\""))),
    ]
}

/// The build's record with the member `name` given `value` (`None` removes it).
fn with(name: &str, value: Option<&str>) -> Vec<u8> {
    let members: Vec<(&str, Option<String>)> = members()
        .into_iter()
        .map(|(member, text)| {
            if member == name {
                (member, value.map(str::to_owned))
            } else {
                (member, text)
            }
        })
        .collect();
    let borrowed: Vec<(&str, Option<&str>)> = members
        .iter()
        .map(|(name, value)| (*name, value.as_deref()))
        .collect();
    record(&borrowed)
}

fn code_of(bytes: &[u8]) -> Option<ErrorCode> {
    PassphraseRecord::read(bytes)
        .err()
        .map(|error| error.code())
}

#[test]
fn the_record_is_written_exactly_as_its_row_writes_it_and_reads_back() {
    covers!("SEC-078", "LOC-067");
    let record = PassphraseRecord::new(SALT);
    assert_eq!(
        record.text(),
        format!(
            "{{\"formatVersion\": 1, \"kdf\": \"argon2id\", \"version\": 19, \"memoryKiB\": \
             65536, \"passes\": 3, \"lanes\": 1, \"salt\": \"{SALT_TEXT}\"}}"
        )
    );
    assert_eq!(PassphraseRecord::read(record.text().as_bytes()), Ok(record));
    assert_eq!(record.cost, Cost::BUILD);
    // White space and the order of members carry no meaning.
    let reordered = format!(
        "{{\"salt\":\"{SALT_TEXT}\",\"lanes\":1,\"passes\":3,\"memoryKiB\":65536,\
         \"version\":19,\"kdf\":\"argon2id\",\"formatVersion\":1}}"
    );
    assert_eq!(PassphraseRecord::read(reordered.as_bytes()), Ok(record));
}

#[test]
fn a_record_not_exactly_of_its_form_is_refused_as_unreadable() {
    covers!("SEC-078", "SEC-129", "SEC-061");
    let unreadable = Some(RECORD_UNREADABLE);
    let mut cases: Vec<(&str, Vec<u8>)> = Vec::new();
    for (name, _) in members() {
        cases.push(("a member missing", with(name, None)));
    }
    let full = String::from_utf8(with("lanes", Some("1"))).unwrap();
    let unknown = full.replacen('}', ", \"extra\": 1}", 1).into_bytes();
    cases.push(("an unknown member", unknown));
    cases.push((
        "a member named twice",
        full.replacen('}', ", \"passes\": 3}", 1).into_bytes(),
    ));
    cases.push(("formatVersion 2", with("formatVersion", Some("2"))));
    cases.push((
        "formatVersion as text",
        with("formatVersion", Some("\"1\"")),
    ));
    cases.push(("kdf argon2i", with("kdf", Some("\"argon2i\""))));
    cases.push(("kdf in capitals", with("kdf", Some("\"Argon2id\""))));
    cases.push(("version 16", with("version", Some("16"))));
    cases.push(("lanes 2", with("lanes", Some("2"))));
    cases.push(("lanes 4", with("lanes", Some("4"))));
    cases.push(("lanes 0", with("lanes", Some("0"))));
    cases.push(("memory 0", with("memoryKiB", Some("0"))));
    cases.push(("passes 0", with("passes", Some("0"))));
    cases.push((
        "memory above 32 bits",
        with("memoryKiB", Some("4294967296")),
    ));
    cases.push(("a fraction", with("memoryKiB", Some("65536.0"))));
    cases.push(("an exponent", with("passes", Some("3e0"))));
    cases.push(("a sign", with("passes", Some("-3"))));
    cases.push(("a number as text", with("memoryKiB", Some("\"65536\""))));
    cases.push((
        "a salt of 15 bytes",
        with("salt", Some("\"ABEiM0RVZneImaq7zN3u\"")),
    ));
    cases.push((
        "a salt of 17 bytes",
        with("salt", Some("\"ABEiM0RVZneImaq7zN3u_wA\"")),
    ));
    cases.push((
        "a padded salt",
        with("salt", Some("\"ABEiM0RVZneImaq7zN3u_w==\"")),
    ));
    cases.push((
        "a salt in the other alphabet",
        with("salt", Some("\"ABEiM0RVZneImaq7zN3u/w\"")),
    ));
    cases.push((
        "a salt with bits beyond its last byte",
        with("salt", Some("\"ABEiM0RVZneImaq7zN3u_x\"")),
    ));
    cases.push(("a salt as bytes", with("salt", Some("[0, 17]"))));
    cases.push(("not JSON", b"formatVersion=1".to_vec()));
    cases.push(("an array", b"[1]".to_vec()));
    cases.push(("an empty object", b"{}".to_vec()));
    cases.push((
        "an object nested",
        format!("{{\"a\": {}}}", full).into_bytes(),
    ));
    cases.push(("not UTF-8", vec![0xff, 0xfe]));
    cases.push(("nothing", Vec::new()));
    cases.push(("far too large", vec![b' '; 4096]));
    for (case, bytes) in cases {
        assert_eq!(code_of(&bytes), unreadable, "{case}");
    }
}

#[test]
fn a_stored_cost_outside_the_bounds_is_refused_by_the_first_bound_it_breaks() {
    covers!("SEC-078", "SEC-129");
    let at = |memory: &str, passes: &str| {
        let mut members = members();
        for (name, value) in &mut members {
            if *name == "memoryKiB" {
                *value = Some(memory.to_owned());
            }
            if *name == "passes" {
                *value = Some(passes.to_owned());
            }
        }
        let borrowed: Vec<(&str, Option<&str>)> = members
            .iter()
            .map(|(name, value)| (*name, value.as_deref()))
            .collect();
        code_of(&record(&borrowed))
    };
    // The cases the row names: 32 MiB, 2 passes, 524,288 KiB, 13 passes.
    assert_eq!(at("32768", "3"), Some(COST_TOO_LOW));
    assert_eq!(at("65536", "2"), Some(COST_TOO_LOW));
    assert_eq!(at("524288", "3"), Some(COST_TOO_HIGH));
    assert_eq!(at("65536", "13"), Some(COST_TOO_HIGH));
    // The bounds themselves are inside.
    assert_eq!(at("65536", "3"), None);
    assert_eq!(at("262144", "12"), None);
    assert_eq!(at("65535", "3"), Some(COST_TOO_LOW));
    assert_eq!(at("262145", "3"), Some(COST_TOO_HIGH));
    // Memory before passes, and the low bound before the high.
    assert_eq!(at("32768", "13"), Some(COST_TOO_LOW));
    assert_eq!(at("524288", "2"), Some(COST_TOO_HIGH));
    assert_eq!(at("32768", "2"), Some(COST_TOO_LOW));
    assert_eq!(at("524288", "13"), Some(COST_TOO_HIGH));
    // A form error is told before any bound.
    let mut members = members();
    members[0].1 = Some("2".to_owned());
    members[3].1 = Some("32768".to_owned());
    let borrowed: Vec<(&str, Option<&str>)> = members
        .iter()
        .map(|(name, value)| (*name, value.as_deref()))
        .collect();
    assert_eq!(code_of(&record(&borrowed)), Some(RECORD_UNREADABLE));
}

#[test]
fn a_passphrase_has_at_least_twelve_scalar_values() {
    covers!("SEC-078", "SEC-129");
    assert_eq!(
        check_passphrase("eleven char")
            .err()
            .map(|error| error.code()),
        Some(TOO_SHORT)
    );
    assert_eq!(check_passphrase("twelve chars"), Ok(()));
    // Counted in scalar values, not bytes: eleven of two bytes each is still eleven.
    assert_eq!(
        check_passphrase("ééééééééééé")
            .err()
            .map(|error| error.code()),
        Some(TOO_SHORT)
    );
    assert_eq!(check_passphrase("éééééééééééé"), Ok(()));
    // A character outside the basic plane is one scalar value, though two UTF-16 units.
    assert_eq!(
        check_passphrase("\u{1F511}\u{1F511}\u{1F511}\u{1F511}\u{1F511}\u{1F511}abcde")
            .err()
            .map(|error| error.code()),
        Some(TOO_SHORT)
    );
    assert_eq!(check_passphrase(""), Err(super::too_short()));
}

#[test]
fn a_wrapped_key_is_bound_to_its_name_by_a_framed_label() {
    covers!("SEC-078", "LOC-067", "LOC-011");
    let data = wrapped_key_associated_data("family/connections/g1");
    let mut expected = Vec::new();
    expected.extend_from_slice(&24_u32.to_be_bytes());
    expected.extend_from_slice(b"firecraft/v1/wrapped-key");
    expected.extend_from_slice(&21_u32.to_be_bytes());
    expected.extend_from_slice(b"family/connections/g1");
    assert_eq!(data, expected);
    assert_eq!(WRAP_LABEL.len(), 24);
    // Its first length is 24; a record's associated data always begins with the length 1.
    assert_eq!(data[..4], [0, 0, 0, 24]);
    // Another name gives other bytes, also when the two names join to the same text.
    assert_ne!(wrapped_key_associated_data("index"), data);
    assert_ne!(
        wrapped_key_associated_data("meta/g1"),
        wrapped_key_associated_data("meta/g11")
    );
}

#[test]
fn a_saved_service_account_key_is_named_by_its_credentials_id() {
    covers!("SEC-078", "LOC-067");
    let id = "4f2b6c1e-8a3d-4e5f-9b7a-1c2d3e4f5a6b";
    assert_eq!(
        signer_key_name(id).as_deref(),
        Some("signer/4f2b6c1e-8a3d-4e5f-9b7a-1c2d3e4f5a6b")
    );
    assert_eq!(signer_credential(&format!("signer/{id}")), Some(id));
    for refused in [
        "",
        "4f2b6c1e8a3d4e5f9b7a1c2d3e4f5a6b",
        "4F2B6C1E-8A3D-4E5F-9B7A-1C2D3E4F5A6B",
        "4f2b6c1e-8a3d-4e5f-9b7a-1c2d3e4f5a6",
        "4f2b6c1e-8a3d-4e5f-9b7a-1c2d3e4f5a6b0",
        "../../../index-8a3d-4e5f-9b7a-1c2d3e",
    ] {
        assert_eq!(signer_key_name(refused), None, "{refused}");
        assert_eq!(signer_credential(&format!("signer/{refused}")), None);
    }
    assert_eq!(signer_credential("index"), None);
    assert_eq!(signer_credential("passphrase"), None);
}

#[test]
fn a_kept_value_is_its_iv_then_what_webcrypto_returned() {
    covers!("SEC-078");
    let iv = [7_u8; 12];
    let kept = join_wrapped(&iv, &[1; 48]);
    assert_eq!(kept.len(), super::WRAPPED_KEY_LEN);
    let (read_iv, wrapped) = split_wrapped(&kept).unwrap();
    assert_eq!(read_iv, &iv);
    assert_eq!(wrapped, &[1; 48]);
    assert_eq!(split_wrapped(&[0; 27]), None);
}

#[test]
fn base64url_without_padding_reads_back_and_refuses_every_other_text() {
    covers!("SEC-078");
    assert_eq!(base64url(&SALT), SALT_TEXT);
    for length in 0..40_u8 {
        let bytes: Vec<u8> = (0..length).map(|byte| byte.wrapping_mul(37)).collect();
        let text = base64url(&bytes);
        assert!(!text.contains('='));
        assert_eq!(from_base64url(&text), Some(bytes), "{length}");
    }
    // RFC 4648 section 10, without padding.
    for (bytes, text) in [
        (&b""[..], ""),
        (b"f", "Zg"),
        (b"fo", "Zm8"),
        (b"foo", "Zm9v"),
        (b"foob", "Zm9vYg"),
        (b"fooba", "Zm9vYmE"),
        (b"foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64url(bytes), text);
    }
    for refused in ["Z", "Zh", "Zm9=", "Zm9v+", "Zm9v/", "Zm 9v"] {
        assert_eq!(from_base64url(refused), None, "{refused}");
    }
}
