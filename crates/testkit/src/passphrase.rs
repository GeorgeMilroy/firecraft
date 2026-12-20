//! The passphrase half of the browser key prototype of LOC-059: what the browser probe
//! (`apps/firecraft-web/examples/browser_probe.rs`) and the desktop share, so that everything
//! that can be shown without a browser is shown here, by unit tests, and only the WebCrypto calls
//! themselves are first run in a browser.
//!
//! - [`derive`]: the wrapping key of ADR-0005 (decision 4) from a passphrase and a salt, with
//!   Argon2id (RFC 9106) at the least that SEC-078 allows, 64 MiB and 3 passes, one lane and 32
//!   bytes of output. No browser offers Argon2id in WebCrypto (KC-091), so the app will carry
//!   its own, compiled to WebAssembly; this is the same crate the probe runs.
//! - [`EXPECTED`]: what [`derive`] gives for [`PASSPHRASE`] and [`SALT`], computed on the
//!   desktop by the test below, which the probe compares with its own result in each browser.
//! - [`known_answer`]: the Argon2id test vector of RFC 9106 (section 5.3), at small parameters,
//!   to show that the code is Argon2id at all.
//! - [`seal_record`] and [`open_record`]: how a wrapped key is kept in IndexedDB (KC-091). A
//!   service account key is kept as the PKCS #8 bytes of its key file, as they are, encrypted
//!   with AES-256-GCM under the wrapping key with a random 96-bit IV and a 128-bit tag, which
//!   `unwrapKey('pkcs8', …)` with the same parameters restores as a key for signing only; a
//!   family or index key is kept as the output of `wrapKey('raw', …)` with the same parameters.
//! - [`kdf_record`] and [`read_kdf_record`]: the salt and the cost, kept beside the wrapped keys
//!   so that the key can be derived again after a reload.
//! - [`signing_input`] and [`jwt`]: the RS256 JWT the restored service account key signs, which
//!   the test then verifies outside the browser.
//!
//! Test code only: no product code uses a passphrase in this stage (SEC-078 is M2, SEC-004
//! M13). The passphrases and salts are fixed, synthetic and public; so is every key derived from
//! them.

use argon2::{Algorithm, Argon2, AssociatedData, ParamsBuilder, Version};

/// The cost of one derivation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cost {
    /// Memory, in KiB.
    pub memory_kib: u32,
    /// Passes over the memory.
    pub passes: u32,
    /// Lanes.
    pub lanes: u32,
}

impl Cost {
    /// The least SEC-078 allows: 64 MiB and 3 passes. One lane: a page has one thread (the
    /// probe, like the app, runs no worker), so more lanes would be computed one after another
    /// and cost the page the same time, while each lane would fill a smaller part of the memory
    /// on its own: a guesser with several cores would compute the lanes of one guess side by
    /// side and finish it sooner. With one lane every block depends on the one before, so one
    /// guess cannot be spread over cores at all.
    pub const SEC_078: Self = Self {
        memory_kib: 65_536,
        passes: 3,
        lanes: 1,
    };
}

/// The length of the wrapping key: AES-256.
pub const KEY_BYTES: usize = 32;
/// The passphrase of the prototype: synthetic, fixed and public.
pub const PASSPHRASE: &[u8] = b"firecraft prototype passphrase";
/// Another passphrase, which must not unwrap what [`PASSPHRASE`] wrapped.
pub const WRONG_PASSPHRASE: &[u8] = b"firecraft prototype passphrasf";
/// The salt of the derivation the probe compares with [`EXPECTED`]: 16 bytes, the length RFC
/// 9106 recommends. The cycles of the prototype use a random salt of the same length.
pub const SALT: [u8; 16] = *b"firecraft salt 1";

/// What [`derive`] gives for [`PASSPHRASE`] and [`SALT`] at [`Cost::SEC_078`], computed on the
/// desktop (see the test `the_derivation_on_the_desktop_gives_the_value_the_browsers_are_held_to`).
/// It is a key only of this public passphrase; a browser's own result is compared with it there
/// and never printed.
pub const EXPECTED: [u8; KEY_BYTES] = [
    0x6f, 0x27, 0x61, 0x21, 0x78, 0xee, 0x56, 0xc2, 0x7a, 0x20, 0x5b, 0x0b, 0xe9, 0x3d, 0x5a, 0xaf,
    0x84, 0x36, 0x36, 0x50, 0xa9, 0x26, 0xcc, 0x95, 0x09, 0x2e, 0x4f, 0xb3, 0xce, 0xf3, 0x2f, 0x6b,
];

/// The wrapping key from `passphrase` and `salt` at `cost`: Argon2id, version 0x13, no secret
/// and no associated data, 32 bytes.
///
/// # Errors
///
/// The name of what Argon2 refused: a cost or salt out of its bounds, or memory that could not
/// be allocated (`out of memory`), which the allocation reports rather than aborting.
pub fn derive(passphrase: &[u8], salt: &[u8], cost: Cost) -> Result<[u8; KEY_BYTES], String> {
    let params = ParamsBuilder::new()
        .m_cost(cost.memory_kib)
        .t_cost(cost.passes)
        .p_cost(cost.lanes)
        .output_len(KEY_BYTES)
        .build()
        .map_err(|error| error.to_string())?;
    let mut key = [0_u8; KEY_BYTES];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase, salt, &mut key)
        .map_err(|error| error.to_string())?;
    Ok(key)
}

/// The tag of the Argon2id test vector of RFC 9106, section 5.3.
pub const RFC_9106_TAG: [u8; 32] = [
    0x0d, 0x64, 0x0d, 0xf5, 0x8d, 0x78, 0x76, 0x6c, 0x08, 0xc0, 0x37, 0xa3, 0x4a, 0x8b, 0x53, 0xc9,
    0xd0, 0x1e, 0xf0, 0x45, 0x2d, 0x75, 0xb6, 0x5e, 0xb5, 0x25, 0x20, 0xe9, 0x6b, 0x01, 0xe6, 0x59,
];

/// Argon2id on the inputs of RFC 9106, section 5.3: 32 KiB, 3 passes, 4 lanes, a 32-byte
/// password of `01`, a 16-byte salt of `02`, an 8-byte secret of `03` and 12 bytes of associated
/// data of `04`. The result must be [`RFC_9106_TAG`].
///
/// # Errors
///
/// The name of what Argon2 refused.
pub fn known_answer() -> Result<[u8; 32], String> {
    let data = AssociatedData::new(&[0x04; 12]).map_err(|error| error.to_string())?;
    let params = ParamsBuilder::new()
        .m_cost(32)
        .t_cost(3)
        .p_cost(4)
        .data(data)
        .output_len(32)
        .build()
        .map_err(|error| error.to_string())?;
    let secret = [0x03_u8; 8];
    let mut tag = [0_u8; 32];
    Argon2::new_with_secret(&secret, Algorithm::Argon2id, Version::V0x13, params)
        .map_err(|error| error.to_string())?
        .hash_password_into(&[0x01; 32], &[0x02; 16], &mut tag)
        .map_err(|error| error.to_string())?;
    Ok(tag)
}

/// The IV of AES-GCM, in bytes: 96 bits, random for each wrap.
pub const IV_BYTES: usize = 12;
/// The tag of AES-GCM, in bits.
pub const TAG_BITS: u32 = 128;
/// The tag of AES-GCM, in bytes: what a wrap adds to the bytes it encrypts.
pub const TAG_BYTES: usize = 16;
/// The first byte of a kept record: the version of this layout.
pub const RECORD_VERSION: u8 = 1;

/// How long the output of a wrap of `plain` bytes is: the bytes, encrypted, then the tag.
#[must_use]
pub const fn sealed_len(plain: usize) -> Option<usize> {
    plain.checked_add(TAG_BYTES)
}

/// The record kept in IndexedDB for one wrapped key: [`RECORD_VERSION`], the IV, then the output
/// of the wrap (the encrypted bytes and the tag).
///
/// # Errors
///
/// Why the parts cannot be a record: an IV that is not [`IV_BYTES`] long, or an output shorter
/// than a tag and one byte.
pub fn seal_record(iv: &[u8], sealed: &[u8]) -> Result<Vec<u8>, &'static str> {
    if iv.len() != IV_BYTES {
        return Err("the IV is not 12 bytes");
    }
    if sealed.len() <= TAG_BYTES {
        return Err("the wrapped bytes are no longer than a tag");
    }
    let mut record = Vec::with_capacity(
        1_usize
            .saturating_add(IV_BYTES)
            .saturating_add(sealed.len()),
    );
    record.push(RECORD_VERSION);
    record.extend_from_slice(iv);
    record.extend_from_slice(sealed);
    Ok(record)
}

/// The IV and the wrapped bytes of a record made by [`seal_record`].
///
/// # Errors
///
/// Why `record` is not one: another version, or too short to hold an IV, a tag and one byte.
pub fn open_record(record: &[u8]) -> Result<(&[u8], &[u8]), &'static str> {
    let Some((version, rest)) = record.split_first() else {
        return Err("the record is empty");
    };
    if *version != RECORD_VERSION {
        return Err("the record is of another version");
    }
    let Some((iv, sealed)) = rest.split_at_checked(IV_BYTES) else {
        return Err("the record is shorter than an IV");
    };
    if sealed.len() <= TAG_BYTES {
        return Err("the wrapped bytes are no longer than a tag");
    }
    Ok((iv, sealed))
}

/// The length of a salt: 16 bytes, as RFC 9106 recommends.
pub const SALT_BYTES: usize = 16;

/// The record kept beside the wrapped keys: the salt, then the memory, the passes and the lanes,
/// each a 32-bit unsigned big-endian integer. Nothing in it is secret.
#[must_use]
pub fn kdf_record(salt: &[u8; SALT_BYTES], cost: Cost) -> Vec<u8> {
    let mut record = Vec::with_capacity(SALT_BYTES.saturating_add(12));
    record.extend_from_slice(salt);
    for value in [cost.memory_kib, cost.passes, cost.lanes] {
        record.extend_from_slice(&value.to_be_bytes());
    }
    record
}

/// The salt and the cost of a record made by [`kdf_record`].
///
/// # Errors
///
/// Why `record` is not one: it is not 28 bytes long.
pub fn read_kdf_record(record: &[u8]) -> Result<([u8; SALT_BYTES], Cost), &'static str> {
    let Some((salt, rest)) = record.split_first_chunk::<SALT_BYTES>() else {
        return Err("the record is shorter than a salt");
    };
    let (numbers, []) = rest.as_chunks::<4>() else {
        return Err("the record is not a salt and three numbers");
    };
    let [memory_kib, passes, lanes] = numbers else {
        return Err("the record is not a salt and three numbers");
    };
    Ok((
        *salt,
        Cost {
            memory_kib: u32::from_be_bytes(*memory_kib),
            passes: u32::from_be_bytes(*passes),
            lanes: u32::from_be_bytes(*lanes),
        },
    ))
}

/// Where the browser tests serve the service account key's PKCS #8 bytes, made outside the
/// browser, for the probe to fetch as the app would read a key file the user chose: a path on
/// the test server, without the leading `/`.
pub const ACCOUNT_KEY_FILE: &str = "probe/service-account.p8";

/// The issuer of the prototype's JWT: synthetic.
pub const ISSUER: &str = "signer@example.com";
/// The audience of the prototype's JWT: the token URL, as a service account's assertion names it.
pub const AUDIENCE: &str = "https://oauth2.googleapis.com/token";

/// The part of the prototype's RS256 JWT that is signed: its header and claims, each encoded as
/// base64url without padding, joined by a dot.
#[must_use]
pub fn signing_input() -> String {
    use base64::Engine as _;
    let encode = |text: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text);
    let header = encode(r#"{"alg":"RS256","typ":"JWT"}"#);
    let claims = encode(&format!(
        r#"{{"iss":"{ISSUER}","aud":"{AUDIENCE}","scope":"https://www.googleapis.com/auth/cloud-platform","iat":1,"exp":3601}}"#
    ));
    format!("{header}.{claims}")
}

/// The JWT of `input` and its `signature`, the signature encoded as base64url without padding.
#[must_use]
pub fn jwt(input: &str, signature: &[u8]) -> String {
    use base64::Engine as _;
    let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(signature);
    format!("{input}.{signature}")
}

/// The signed part and the signature of `jwt`, as [`jwt`] made it.
///
/// # Errors
///
/// Why `jwt` is not three parts with a signature in base64url.
pub fn split_jwt(jwt: &str) -> Result<(&str, Vec<u8>), &'static str> {
    use base64::Engine as _;
    let Some((input, signature)) = jwt.rsplit_once('.') else {
        return Err("the JWT has no signature");
    };
    if input.split('.').count() != 2 {
        return Err("the JWT is not a header, claims and a signature");
    }
    let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(signature)
        .map_err(|_| "the signature is not base64url")?;
    Ok((input, signature))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::covers;

    #[test]
    fn the_derivation_on_the_desktop_gives_the_value_the_browsers_are_held_to() {
        // The browsers compare their own result with `EXPECTED`; this computes it with the same
        // crate at the same cost, so that a browser that agrees has run the same Argon2id.
        covers!("LOC-059");
        let key = derive(PASSPHRASE, &SALT, Cost::SEC_078).unwrap();
        assert!(key == EXPECTED, "the derivation does not give EXPECTED");
        // Each input counts: another passphrase or salt gives another key.
        let other = derive(WRONG_PASSPHRASE, &SALT, Cost::SEC_078).unwrap();
        assert!(other != key, "another passphrase gave the same key");
        let mut salt = SALT;
        salt[0] ^= 1;
        assert!(
            derive(PASSPHRASE, &salt, Cost::SEC_078).unwrap() != key,
            "another salt gave the same key"
        );
    }

    #[test]
    fn the_cost_is_the_least_sec_078_allows_with_one_lane() {
        covers!("LOC-059");
        assert_eq!(Cost::SEC_078.memory_kib, 64 * 1024);
        assert_eq!(Cost::SEC_078.passes, 3);
        assert_eq!(Cost::SEC_078.lanes, 1);
        assert_eq!(KEY_BYTES, 32);
        // A cost below Argon2's own bounds is refused by name, not computed.
        let refused = derive(
            PASSPHRASE,
            &SALT,
            Cost {
                memory_kib: 64,
                passes: 3,
                lanes: 0,
            },
        );
        assert!(refused.is_err(), "no lanes was accepted");
        assert!(
            derive(PASSPHRASE, b"short", Cost::SEC_078).is_err(),
            "a salt of five bytes was accepted"
        );
    }

    #[test]
    fn the_implementation_gives_the_argon2id_vector_of_rfc_9106() {
        covers!("LOC-059", "LOC-018");
        assert_eq!(known_answer().unwrap(), RFC_9106_TAG);
    }

    #[test]
    fn a_wrapped_key_is_kept_as_version_iv_and_the_wrap_output() {
        // The service account key is the PKCS #8 bytes of its key file, encrypted as they are:
        // the wrap's output is those bytes' length and a 128-bit tag, kept after a 96-bit IV.
        covers!("LOC-059");
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256).unwrap();
        let pkcs8 = key.serialize_der();
        let iv = [7_u8; IV_BYTES];
        let wrapped = vec![9_u8; sealed_len(pkcs8.len()).unwrap()];
        assert_eq!(wrapped.len(), pkcs8.len().checked_add(16).unwrap());
        assert_eq!(TAG_BITS as usize, TAG_BYTES * 8);
        let record = seal_record(&iv, &wrapped).unwrap();
        assert_eq!(record.len(), pkcs8.len().checked_add(1 + 12 + 16).unwrap());
        assert_eq!(record[0], RECORD_VERSION);
        let (read_iv, read_wrapped) = open_record(&record).unwrap();
        assert_eq!(read_iv, iv);
        assert_eq!(read_wrapped, wrapped.as_slice());
        // A raw 256-bit key wraps to 48 bytes, as every engine gave (KC-091).
        assert_eq!(sealed_len(32), Some(48));
    }

    #[test]
    fn the_salt_and_cost_are_kept_and_read_back() {
        // What the second half of the cycle derives with is what the first half kept.
        covers!("LOC-059");
        let salt = [5_u8; SALT_BYTES];
        let record = kdf_record(&salt, Cost::SEC_078);
        assert_eq!(record.len(), 28);
        assert_eq!(read_kdf_record(&record), Ok((salt, Cost::SEC_078)));
        assert!(read_kdf_record(&record[..27]).is_err());
        assert!(read_kdf_record(&[record.as_slice(), &[0]].concat()).is_err());
        assert!(read_kdf_record(&record[..15]).is_err());
    }

    #[test]
    fn the_jwt_is_its_signed_part_and_signature_and_reads_back() {
        covers!("LOC-059");
        let input = signing_input();
        let (header, claims) = input.split_once('.').unwrap();
        let decode = |part: &str| {
            use base64::Engine as _;
            let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(part)
                .unwrap();
            String::from_utf8(bytes).unwrap()
        };
        assert_eq!(decode(header), r#"{"alg":"RS256","typ":"JWT"}"#);
        assert!(decode(claims).contains(r#""aud":"https://oauth2.googleapis.com/token""#));
        let signature = [1_u8, 2, 254, 255];
        let token = jwt(&input, &signature);
        assert_eq!(split_jwt(&token), Ok((input.as_str(), signature.to_vec())));
        assert!(split_jwt("no-dots").is_err());
        assert!(split_jwt("a.b").is_err());
        assert!(split_jwt("a.b.c.d").is_err());
        assert!(split_jwt(&format!("{input}.***")).is_err());
    }

    #[test]
    fn a_record_of_another_layout_is_refused() {
        covers!("LOC-059");
        let iv = [7_u8; IV_BYTES];
        let wrapped = [9_u8; 48];
        assert!(seal_record(&iv[..11], &wrapped).is_err());
        assert!(seal_record(&iv, &wrapped[..16]).is_err());
        let mut record = seal_record(&iv, &wrapped).unwrap();
        assert!(open_record(&record[..1 + 12 + 16]).is_err());
        assert!(open_record(&record[..5]).is_err());
        assert!(open_record(&[]).is_err());
        record[0] = 2;
        assert!(open_record(&record).is_err());
    }
}
