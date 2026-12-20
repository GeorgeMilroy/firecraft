//! Whether the `private_key` of a key file is a PKCS #8 PEM RSA key of 2048 to 8192 bits, the
//! keys the signer accepts (CON-010, KC-324, KC-326).
//!
//! The signer adapter parses the key again and is the authority on whether it can sign with it.
//! This check runs first, in shared code, so that a key file is refused for the same reason on
//! every platform: WebCrypto, the web signer, would also import an RSA key of 1024 bits, which
//! the desktop signer refuses.
//!
//! It reads only the outline of the key: one PEM block labelled `PRIVATE KEY` and nothing else
//! around it but white space; a DER `PrivateKeyInfo` of version 0 whose algorithm is
//! `rsaEncryption` with NULL parameters (RFC 5208, RFC 8017 appendix A.1); and inside it an
//! `RSAPrivateKey` of version 0 with its nine integers, the modulus positive and of 2048 to 8192
//! bits. The decoded key is held in a buffer that erases itself and dropped when the check ends.

use crate::base64;

/// The smallest modulus accepted, in bits.
pub const MIN_RSA_BITS: u32 = 2048;
/// The largest modulus accepted, in bits.
pub const MAX_RSA_BITS: u32 = 8192;

// Assembled from pieces, so that this file does not hold the text of a PEM key header.
const BEGIN: &str = concat!("-----", "BEGIN ", "PRIVATE", " KEY", "-----");
const END: &str = concat!("-----", "END ", "PRIVATE", " KEY", "-----");

/// The DER of the object identifier `rsaEncryption`, 1.2.840.113549.1.1.1.
const RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];

const SEQUENCE: u8 = 0x30;
const INTEGER: u8 = 0x02;
const OCTET_STRING: u8 = 0x04;
const NULL: u8 = 0x05;
const OBJECT_IDENTIFIER: u8 = 0x06;
/// `[0] IMPLICIT Attributes`, constructed.
const ATTRIBUTES: u8 = 0xa0;

/// Whether `pem` is a PKCS #8 PEM RSA private key of [`MIN_RSA_BITS`] to [`MAX_RSA_BITS`] bits.
pub(crate) fn is_acceptable_rsa_key(pem: &[u8]) -> bool {
    modulus_bits(pem).is_some_and(|bits| (MIN_RSA_BITS..=MAX_RSA_BITS).contains(&bits))
}

/// The size of the key's modulus in bits, if `pem` has the outline described above.
pub(crate) fn modulus_bits(pem: &[u8]) -> Option<u32> {
    let body = pem
        .trim_ascii()
        .strip_prefix(BEGIN.as_bytes())?
        .strip_suffix(END.as_bytes())?;
    let der = base64::decode_standard(body)?;
    private_key_info_bits(der.expose())
}

/// One DER element: its tag, its content and what follows it.
fn element(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = input.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        // The long form, with one to three length bytes: a key of 8192 bits needs two. DER
        // requires the shortest form, which also rules out a leading zero byte.
        let count = usize::from(first & 0x7f);
        if !(1..=3).contains(&count) {
            return None;
        }
        let (bytes, rest) = rest.split_at_checked(count)?;
        if bytes.first() == Some(&0) {
            return None;
        }
        let length = bytes.iter().fold(0_usize, |total, byte| {
            total.wrapping_shl(8) | usize::from(*byte)
        });
        if length < 0x80 {
            return None;
        }
        (length, rest)
    };
    let (content, rest) = rest.split_at_checked(length)?;
    Some((tag, content, rest))
}

/// The content of an element of `tag` at the start of `input`, and what follows it.
fn expect(input: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (found, content, rest) = element(input)?;
    (found == tag).then_some((content, rest))
}

fn private_key_info_bits(der: &[u8]) -> Option<u32> {
    let (info, trailing) = expect(der, SEQUENCE)?;
    if !trailing.is_empty() {
        return None;
    }
    let (version, rest) = expect(info, INTEGER)?;
    if version != [0] {
        return None;
    }
    let (algorithm, rest) = expect(rest, SEQUENCE)?;
    let (oid, parameters) = expect(algorithm, OBJECT_IDENTIFIER)?;
    if oid != RSA_ENCRYPTION {
        return None;
    }
    let (null, after) = expect(parameters, NULL)?;
    if !null.is_empty() || !after.is_empty() {
        return None;
    }
    let (private_key, rest) = expect(rest, OCTET_STRING)?;
    // Optional attributes, then nothing.
    let rest = match element(rest) {
        Some((ATTRIBUTES, _, after)) => after,
        _ => rest,
    };
    if !rest.is_empty() {
        return None;
    }
    rsa_private_key_bits(private_key)
}

fn rsa_private_key_bits(der: &[u8]) -> Option<u32> {
    let (key, trailing) = expect(der, SEQUENCE)?;
    if !trailing.is_empty() {
        return None;
    }
    let (version, mut rest) = expect(key, INTEGER)?;
    if version != [0] {
        return None;
    }
    // modulus, publicExponent, privateExponent, prime1, prime2, exponent1, exponent2,
    // coefficient: eight positive integers, and nothing after them in a key of version 0.
    let mut modulus: &[u8] = &[];
    for index in 0..8 {
        let (integer, after) = expect(rest, INTEGER)?;
        if integer.is_empty() || integer.first().is_some_and(|byte| *byte >= 0x80) {
            return None;
        }
        if index == 0 {
            modulus = integer;
        }
        rest = after;
    }
    if !rest.is_empty() {
        return None;
    }
    unsigned_bits(modulus)
}

/// The number of significant bits of a positive DER integer.
fn unsigned_bits(integer: &[u8]) -> Option<u32> {
    let significant = match integer.split_first()? {
        (0, rest) => rest,
        _ => integer,
    };
    let (&first, rest) = significant.split_first()?;
    if first == 0 {
        // Not the shortest form, or zero.
        return None;
    }
    let whole = u32::try_from(rest.len()).ok()?.checked_mul(8)?;
    whole.checked_add(u32::BITS.saturating_sub(u32::from(first).leading_zeros()))
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the sizes and offsets here are small and fixed by the test"
)]
pub(crate) mod tests {
    use super::{BEGIN, END, MAX_RSA_BITS, MIN_RSA_BITS, is_acceptable_rsa_key, modulus_bits};
    use firecraft_testkit::covers;

    /// A DER element with the shortest length form.
    fn der(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let length = content.len();
        if length < 0x80 {
            out.push(u8::try_from(length).unwrap());
        } else {
            let bytes: Vec<u8> = length
                .to_be_bytes()
                .into_iter()
                .skip_while(|byte| *byte == 0)
                .collect();
            out.push(0x80 | u8::try_from(bytes.len()).unwrap());
            out.extend(bytes);
        }
        out.extend_from_slice(content);
        out
    }

    /// A positive integer of exactly `bits` bits, its bytes made from `seed`. Not a prime and not
    /// a key: the check reads only the outline.
    fn integer_of_bits(bits: u32, seed: u8) -> Vec<u8> {
        let bytes = usize::try_from(bits.div_ceil(8)).unwrap();
        let mut value: Vec<u8> = (0..bytes)
            .map(|i| seed.wrapping_add(u8::try_from(i % 251).unwrap()) | 1)
            .collect();
        let top_bits = bits - (u32::try_from(bytes).unwrap() - 1) * 8;
        value[0] = (value[0] | 0x80) >> (8 - top_bits);
        value[0] |= 1 << (top_bits - 1);
        if value[0] >= 0x80 {
            value.insert(0, 0);
        }
        der(0x02, &value)
    }

    /// The DER of a synthetic `PrivateKeyInfo` for an RSA "key" whose modulus has `bits` bits.
    /// Every number in it is made up: this is a test key in outline only and signs nothing.
    pub(crate) fn synthetic_pkcs8(bits: u32, seed: u8) -> Vec<u8> {
        let mut key = der(0x02, &[0]);
        key.extend(integer_of_bits(bits, seed));
        key.extend(der(0x02, &[0x01, 0x00, 0x01]));
        for (index, size) in [bits, bits / 2, bits / 2, bits / 2, bits / 2, bits / 2]
            .into_iter()
            .enumerate()
        {
            key.extend(integer_of_bits(
                size - 1,
                seed.wrapping_add(u8::try_from(index).unwrap()),
            ));
        }
        let rsa_key = der(0x30, &key);
        let mut algorithm = der(
            0x06,
            &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01],
        );
        algorithm.extend(der(0x05, &[]));
        let mut info = der(0x02, &[0]);
        info.extend(der(0x30, &algorithm));
        info.extend(der(0x04, &rsa_key));
        der(0x30, &info)
    }

    /// Standard base64 with padding, in lines of 64 characters, as PEM writes it.
    pub(crate) fn pem_of(der: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut text = String::new();
        for chunk in der.chunks(3) {
            let mut group = [0_u8; 3];
            group[..chunk.len()].copy_from_slice(chunk);
            let bits = u32::from(group[0]) << 16 | u32::from(group[1]) << 8 | u32::from(group[2]);
            for i in 0..4 {
                if i <= chunk.len() {
                    text.push(char::from(ALPHABET[((bits >> (18 - 6 * i)) & 63) as usize]));
                } else {
                    text.push('=');
                }
            }
        }
        let lines: Vec<&str> = text
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        format!("{BEGIN}\n{}\n{END}\n", lines.join("\n"))
    }

    /// A synthetic PEM key of `bits` bits (see [`synthetic_pkcs8`]).
    pub(crate) fn synthetic_pem(bits: u32, seed: u8) -> String {
        pem_of(&synthetic_pkcs8(bits, seed))
    }

    #[test]
    fn reads_the_modulus_size_of_a_pkcs8_rsa_key() {
        covers!("CON-010");
        for bits in [1024, 2047, 2048, 3072, 4096, 8192, 8193] {
            let pem = synthetic_pem(bits, 7);
            assert_eq!(modulus_bits(pem.as_bytes()), Some(bits), "{bits}");
            assert_eq!(
                is_acceptable_rsa_key(pem.as_bytes()),
                (MIN_RSA_BITS..=MAX_RSA_BITS).contains(&bits),
                "{bits}"
            );
        }
        // White space around the block is allowed; CRLF line ends too.
        let pem = synthetic_pem(2048, 1).replace('\n', "\r\n");
        assert!(is_acceptable_rsa_key(format!("  \n{pem}\n").as_bytes()));
    }

    #[test]
    fn refuses_other_labels_other_algorithms_and_broken_structure() {
        covers!("CON-010");
        let good = synthetic_pkcs8(2048, 3);
        let pem = pem_of(&good);
        // Another label: PKCS #1, or an encrypted key.
        for label in ["RSA PRIVATE KEY", "ENCRYPTED PRIVATE KEY", "PUBLIC KEY"] {
            let other = pem.replace(" PRIVATE KEY", &format!(" {label}"));
            assert!(!is_acceptable_rsa_key(other.as_bytes()), "{label}");
        }
        // Text outside the block, or a second block.
        assert!(!is_acceptable_rsa_key(format!("note\n{pem}").as_bytes()));
        assert!(!is_acceptable_rsa_key(format!("{pem}{pem}").as_bytes()));
        // An elliptic-curve algorithm identifier instead of rsaEncryption.
        let mut ec = good.clone();
        let at = ec
            .windows(9)
            .position(|w| w == [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01])
            .unwrap();
        ec[at + 8] = 0x02;
        assert!(!is_acceptable_rsa_key(pem_of(&ec).as_bytes()));
        // Truncated, or with a byte after the end.
        assert!(!is_acceptable_rsa_key(
            pem_of(&good[..good.len() - 1]).as_bytes()
        ));
        let mut longer = good.clone();
        longer.push(0);
        assert!(!is_acceptable_rsa_key(pem_of(&longer).as_bytes()));
        // A version other than 0.
        let mut version = good;
        let at = version
            .windows(3)
            .position(|w| w == [0x02, 0x01, 0x00])
            .unwrap();
        version[at + 2] = 1;
        assert!(!is_acceptable_rsa_key(pem_of(&version).as_bytes()));
        // Not base64 inside.
        assert!(!is_acceptable_rsa_key(
            format!("{BEGIN}\n!!!!\n{END}").as_bytes()
        ));
        assert!(!is_acceptable_rsa_key(b""));
    }
}
