//! The derivation (RFC 9106, the prototype's value) and the vault's test vector of ADR-0018
//! decision 6, made by this code and reproduced by a second implementation written here from the
//! decision's text.

#![allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::string_slice,
    reason = "test code: fixed inputs and slices of hexadecimal ASCII"
)]

use firecraft_model::json::{self, Limits, Value};
use firecraft_ports::vault::{
    COST_TOO_HIGH, COST_TOO_LOW, Cost, DERIVATION_FAILED, PassphraseRecord, SALT_LEN, TOO_SHORT,
    WRAPPED_KEY_LEN, join_wrapped, wrapped_key_associated_data,
};
use firecraft_testkit::covers;

use super::{Inputs, argon2id, checked, derive, from_utf16, needs_normalizing};

/// The vault's vector, beside the store's of LOC-065.
const VECTOR: &str = include_str!("../../../store/tests/vectors/vault-v1.json");

fn vector() -> Value {
    json::read(
        VECTOR.as_bytes(),
        Limits {
            max_bytes: 1 << 16,
            max_depth: 8,
        },
    )
    .unwrap()
}

fn member<'a>(value: &'a Value, path: &[&str]) -> &'a str {
    path.iter()
        .try_fold(value, |at, name| at.get(name))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{path:?} is text in the vector"))
}

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "{text}");
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The vector's inputs.
struct VectorInputs {
    passphrase: String,
    salt: [u8; SALT_LEN],
    // Read by the second implementation of the wrapping alone, which has no wasm build.
    #[cfg_attr(target_arch = "wasm32", expect(dead_code))]
    key: Vec<u8>,
    name: String,
    iv: [u8; 12],
}

fn inputs(vector: &Value) -> VectorInputs {
    let at = |name: &str| member(vector, &["inputs", name]);
    VectorInputs {
        passphrase: at("passphrase").to_owned(),
        salt: hex(at("salt")).try_into().unwrap(),
        key: hex(at("family_key")),
        name: at("family_key_name").to_owned(),
        iv: hex(at("iv")).try_into().unwrap(),
    }
}

#[test]
fn the_derivation_gives_the_argon2id_vector_of_rfc_9106() {
    // RFC 9106 section 5.3: Argon2id, version 0x13, 32 KiB, 3 passes, 4 lanes, a password of 32
    // bytes 01, a salt of 16 bytes 02, a secret of 8 bytes 03, associated data of 12 bytes 04.
    covers!("SEC-078", "LOC-018");
    let mut tag = [0_u8; 32];
    argon2id(
        &[1; 32],
        &[2; 16],
        &Inputs {
            secret: &[3; 8],
            data: &[4; 12],
        },
        Cost {
            memory_kib: 32,
            passes: 3,
            lanes: 4,
        },
        &mut tag,
    )
    .unwrap();
    assert_eq!(
        to_hex(&tag),
        "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659"
    );
}

#[test]
fn the_derivation_gives_the_value_the_browsers_of_the_prototype_were_held_to() {
    // The prototype of LOC-059 derived this value in each browser at the build's cost (KC-410);
    // the vault's derivation gives the same bytes.
    covers!("SEC-078");
    use firecraft_testkit::passphrase::{EXPECTED, PASSPHRASE, SALT};
    let derived = derive(PASSPHRASE, &PassphraseRecord::new(SALT)).unwrap();
    assert_eq!(derived.expose(), EXPECTED);
    // Nothing of the key in its `Debug` form.
    let shown = format!("{derived:?}");
    assert!(!shown.contains(&to_hex(&EXPECTED[..4])), "{shown}");
    assert!(!shown.contains(&format!("{}", EXPECTED[0])), "{shown}");
}

#[test]
fn a_cost_outside_the_bounds_is_never_derived() {
    covers!("SEC-078", "SEC-129");
    for (memory_kib, passes, code) in [
        (32_768, 3, COST_TOO_LOW),
        (65_536, 2, COST_TOO_LOW),
        (524_288, 3, COST_TOO_HIGH),
        (65_536, 13, COST_TOO_HIGH),
    ] {
        let record = PassphraseRecord {
            cost: Cost {
                memory_kib,
                passes,
                lanes: 1,
            },
            salt: [0; SALT_LEN],
        };
        // Refused at once: a derivation at 512 MiB would not end within a test's time.
        assert_eq!(
            derive(b"a passphrase of some length", &record)
                .err()
                .map(|error| error.code()),
            Some(code)
        );
    }
}

#[test]
fn a_parameter_argon2_refuses_is_a_failed_derivation() {
    covers!("SEC-129");
    let mut out = [0_u8; 32];
    // A salt shorter than Argon2's least is refused by Argon2 itself.
    let refused = argon2id(
        b"password",
        b"salt",
        &Inputs::default(),
        Cost::BUILD,
        &mut out,
    );
    assert_eq!(
        refused.err().map(|error| error.code()),
        Some(DERIVATION_FAILED)
    );
}

#[test]
fn only_text_beyond_ascii_is_normalized_and_a_short_passphrase_is_refused() {
    covers!("SEC-078", "SEC-129");
    assert!(!needs_normalizing("correct horse battery staple"));
    assert!(needs_normalizing("cafe\u{301} au lait, please"));
    assert!(needs_normalizing("caf\u{e9} au lait, please"));
    assert_eq!(
        checked(b"short phrase").map(<[u8]>::len),
        Ok("short phrase".len())
    );
    assert_eq!(
        checked(b"too short").err().map(|error| error.code()),
        Some(TOO_SHORT)
    );
    assert_eq!(
        checked(&[0xff; 20]).err().map(|error| error.code()),
        Some(DERIVATION_FAILED)
    );
}

#[test]
fn a_text_of_the_page_is_read_as_the_same_characters() {
    // One to four bytes of UTF-8 a character, alone and mixed; half of a surrogate pair is refused.
    covers!("SEC-078");
    for text in [
        "",
        "plain",
        "caf\u{e9} au lait",
        "\u{ffff}\u{ffff}",
        "a\u{1f525}\u{65e5}",
    ] {
        let units: Vec<u16> = text.encode_utf16().collect();
        let read = from_utf16(units.into_iter()).unwrap();
        assert_eq!(read.expose(), text.as_bytes());
    }
    assert_eq!(
        from_utf16([0x61, 0xd83d].into_iter())
            .err()
            .map(|error| error.code()),
        Some(DERIVATION_FAILED)
    );
}

#[test]
fn this_code_reproduces_the_vectors_record_derived_key_and_additional_data() {
    covers!("SEC-078", "LOC-065", "LOC-067");
    let vector = vector();
    let inputs = inputs(&vector);
    let record = PassphraseRecord::new(inputs.salt);
    assert_eq!(record.text(), member(&vector, &["outputs", "record"]));
    assert_eq!(
        PassphraseRecord::read(member(&vector, &["outputs", "record"]).as_bytes()),
        Ok(record)
    );
    let derived = derive(checked(inputs.passphrase.as_bytes()).unwrap(), &record).unwrap();
    assert_eq!(
        to_hex(derived.expose()),
        member(&vector, &["outputs", "derived_key"])
    );
    assert_eq!(
        to_hex(&wrapped_key_associated_data(&inputs.name)),
        member(&vector, &["outputs", "associated_data"])
    );
    let wrapped = hex(member(&vector, &["outputs", "wrapped"]));
    let kept = join_wrapped(&inputs.iv, &wrapped);
    assert_eq!(kept.len(), WRAPPED_KEY_LEN);
    assert_eq!(to_hex(&kept), member(&vector, &["outputs", "kept"]));
}

/// The second implementation, written from ADR-0018's text alone: the record's text as decision 2
/// spells it, Argon2id called directly with its own memory, the additional data framed by hand
/// as decision 3 says, and the wrapped bytes by plain AES-256-GCM, which is what WebCrypto's
/// `wrapKey` with the format `raw` computes over the key's 32 bytes.
#[cfg(not(target_arch = "wasm32"))]
mod second {
    use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};

    use super::{hex, inputs, member, to_hex, vector};
    use firecraft_testkit::covers;

    /// Base64url without padding, written out again here.
    fn base64url(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut bits = 0_u32;
        let mut held = 0_u32;
        let mut out = String::new();
        for byte in bytes {
            bits = (bits << 8) | u32::from(*byte);
            held += 8;
            while held >= 6 {
                held -= 6;
                out.push(char::from(ALPHABET[((bits >> held) & 0x3f) as usize]));
            }
        }
        if held > 0 {
            out.push(char::from(ALPHABET[((bits << (6 - held)) & 0x3f) as usize]));
        }
        out
    }

    pub(super) fn wrap(key: &[u8], derived: &[u8], iv: [u8; 12], name: &str) -> Vec<u8> {
        let label = b"firecraft/v1/wrapped-key";
        let mut aad = Vec::new();
        aad.extend_from_slice(&u32::try_from(label.len()).unwrap().to_be_bytes());
        aad.extend_from_slice(label);
        aad.extend_from_slice(&u32::try_from(name.len()).unwrap().to_be_bytes());
        aad.extend_from_slice(name.as_bytes());
        let sealing = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, derived).unwrap());
        let mut in_out = key.to_vec();
        sealing
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(iv),
                Aad::from(aad.as_slice()),
                &mut in_out,
            )
            .unwrap();
        in_out
    }

    #[test]
    fn a_second_implementation_reproduces_every_value_of_the_vector() {
        covers!("SEC-078", "LOC-065", "LOC-018");
        let vector = vector();
        let inputs = inputs(&vector);
        let record = format!(
            "{{\"formatVersion\": 1, \"kdf\": \"argon2id\", \"version\": 19, \"memoryKiB\": 65536, \
             \"passes\": 3, \"lanes\": 1, \"salt\": \"{}\"}}",
            base64url(&inputs.salt)
        );
        assert_eq!(record, member(&vector, &["outputs", "record"]));
        let params = argon2::Params::new(65_536, 3, 1, Some(32)).unwrap();
        let mut derived = [0_u8; 32];
        argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
            .hash_password_into(inputs.passphrase.as_bytes(), &inputs.salt, &mut derived)
            .unwrap();
        assert_eq!(
            to_hex(&derived),
            member(&vector, &["outputs", "derived_key"])
        );
        let wrapped = wrap(&inputs.key, &derived, inputs.iv, &inputs.name);
        assert_eq!(wrapped.len(), 48);
        assert_eq!(to_hex(&wrapped), member(&vector, &["outputs", "wrapped"]));
        let mut kept = inputs.iv.to_vec();
        kept.extend_from_slice(&wrapped);
        assert_eq!(to_hex(&kept), member(&vector, &["outputs", "kept"]));
        // A key moved to another name does not unwrap: its additional data differs.
        let elsewhere = wrap(&inputs.key, &derived, inputs.iv, "family/connections/g2");
        assert_ne!(elsewhere, wrapped);
        assert_eq!(hex(member(&vector, &["inputs", "iv"])), inputs.iv);
    }

    /// Prints the vector's outputs from its inputs, the way they were first written into
    /// `crates/store/tests/vectors/vault-v1.json`: run with `--ignored --nocapture` after
    /// changing an input.
    #[test]
    #[ignore = "writes the vector's outputs; run by hand after changing an input"]
    #[allow(clippy::print_stdout, reason = "the output is the point of this test")]
    fn print_the_vault_vector() {
        let vector = vector();
        let inputs = inputs(&vector);
        let record = firecraft_ports::vault::PassphraseRecord::new(inputs.salt);
        let derived = super::derive(inputs.passphrase.as_bytes(), &record).unwrap();
        let wrapped = wrap(&inputs.key, derived.expose(), inputs.iv, &inputs.name);
        println!("record: {}", record.text());
        println!("derived_key: {}", to_hex(derived.expose()));
        println!(
            "associated_data: {}",
            to_hex(&firecraft_ports::vault::wrapped_key_associated_data(
                &inputs.name
            ))
        );
        println!("wrapped: {}", to_hex(&wrapped));
        let mut kept = inputs.iv.to_vec();
        kept.extend_from_slice(&wrapped);
        println!("kept: {}", to_hex(&kept));
    }
}
