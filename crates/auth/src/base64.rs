//! Base64 in the two forms sign-in needs (RFC 4648): the URL-safe form without padding that a
//! JWT is made of (section 5), and the standard form inside a PEM block (section 4).
//!
//! Both write into a buffer allocated once at its final size, so that a key or a signature never
//! leaves a copy behind in a buffer that grew.
//!
//! The URL-safe form is also how the store writes a byte string in a record's JSON (LOC-068), so
//! its encoder and its decoder are public: the store's record families use them rather than a
//! second implementation.

use firecraft_model::SecretBytes;

const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// The length of the URL-safe, unpadded encoding of `len` bytes.
const fn url_safe_len(len: usize) -> usize {
    let whole = len.saturating_div(3).saturating_mul(4);
    match len.rem_euclid(3) {
        0 => whole,
        1 => whole.saturating_add(2),
        _ => whole.saturating_add(3),
    }
}

fn symbol(index: u32) -> u8 {
    URL_SAFE
        .get(usize::try_from(index & 0x3f).unwrap_or_default())
        .copied()
        .unwrap_or(b'A')
}

/// Appends the URL-safe, unpadded encoding of `input` to `out`, reserving its room first.
pub fn encode_url_safe(input: &[u8], out: &mut Vec<u8>) {
    out.reserve_exact(url_safe_len(input.len()));
    for chunk in input.chunks(3) {
        let mut group = [0_u8; 3];
        for (slot, byte) in group.iter_mut().zip(chunk) {
            *slot = *byte;
        }
        let [a, b, c] = group;
        let bits = u32::from(a).wrapping_shl(16) | u32::from(b).wrapping_shl(8) | u32::from(c);
        let count = chunk.len().saturating_add(1);
        for (position, shift) in [18_u32, 12, 6, 0].into_iter().enumerate() {
            if position < count {
                out.push(symbol(bits.wrapping_shr(shift)));
            }
        }
    }
}

/// The value of one symbol of the URL-safe alphabet.
const fn url_safe_value(byte: u8) -> Option<u32> {
    let value = match byte {
        b'A'..=b'Z' => byte.wrapping_sub(b'A'),
        b'a'..=b'z' => byte.wrapping_sub(b'a').wrapping_add(26),
        b'0'..=b'9' => byte.wrapping_sub(b'0').wrapping_add(52),
        b'-' => 62,
        b'_' => 63,
        _ => return None,
    };
    Some(value as u32)
}

/// Decodes the URL-safe form without padding (RFC 4648 section 5) straight into a buffer of its
/// exact size that erases itself. `None` for any character outside the alphabet (padding, white
/// space and the standard alphabet's `+` and `/` included), for a length no encoding has, and
/// for a last symbol whose unused bits are not zero, so that every byte string has one encoding
/// only.
#[must_use]
pub fn decode_url_safe(input: &[u8]) -> Option<SecretBytes> {
    let tail = input.len().rem_euclid(4);
    if tail == 1 {
        return None;
    }
    let size = input
        .len()
        .saturating_div(4)
        .saturating_mul(3)
        .saturating_add(tail.saturating_sub(1));
    let mut out = SecretBytes::with_capacity(size);
    for chunk in input.chunks(4) {
        let mut group: u32 = 0;
        for byte in chunk {
            group = group.wrapping_shl(6) | url_safe_value(*byte)?;
        }
        let (bits, keep, unused) = match chunk.len() {
            4 => (group, 3_usize, 0),
            3 => (group.wrapping_shl(6), 2, 0xff),
            _ => (group.wrapping_shl(12), 1, 0xffff),
        };
        if bits & unused != 0 {
            return None;
        }
        let bytes = bits.to_be_bytes();
        let part = bytes.get(1..keep.saturating_add(1)).unwrap_or_default();
        if !out.extend_within_capacity(part) {
            return None;
        }
    }
    Some(out)
}

/// The value of one symbol of the standard alphabet.
const fn standard_value(byte: u8) -> Option<u32> {
    let value = match byte {
        b'A'..=b'Z' => byte.wrapping_sub(b'A'),
        b'a'..=b'z' => byte.wrapping_sub(b'a').wrapping_add(26),
        b'0'..=b'9' => byte.wrapping_sub(b'0').wrapping_add(52),
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    };
    Some(value as u32)
}

/// Decodes standard base64 with padding, ignoring line breaks, spaces and tabs between symbols,
/// as a PEM body is written. `None` for any other character, padding anywhere but at the end, a
/// length that is not a whole number of groups, or a group whose padding hides bits that are not
/// zero (RFC 4648 section 3.5): `QR==` is not another spelling of `QQ==`, so every key has one
/// encoding only. [`decode_url_safe`] is the crate's other decoder, for a byte string in a
/// record (LOC-068) and for the payload of a Google sign-in's ID token (CON-131).
pub(crate) fn decode_standard(input: &[u8]) -> Option<SecretBytes> {
    let mut out = SecretBytes::with_capacity(0);
    decode_standard_into(input, &mut out)?;
    Some(out)
}

/// Decodes as [`decode_standard`] does, into `out`, which it first gives room for the whole
/// result. Every decoded byte goes straight into that buffer, which erases itself: when the
/// input turns out not to be base64 part-way, the part of the key decoded so far is there and
/// nowhere else, and is erased with the buffer (CON-012).
fn decode_standard_into(input: &[u8], out: &mut SecretBytes) -> Option<()> {
    let is_space = |byte: &u8| matches!(byte, b'\n' | b'\r' | b' ' | b'\t');
    let symbols = input.iter().filter(|byte| !is_space(byte)).count();
    if symbols.rem_euclid(4) != 0 {
        return None;
    }
    out.grow_to(symbols.saturating_div(4).saturating_mul(3));
    let mut group: u32 = 0;
    let mut in_group: u32 = 0;
    let mut padding: u32 = 0;
    for byte in input.iter().filter(|byte| !is_space(byte)) {
        if *byte == b'=' {
            padding = padding.saturating_add(1);
            group = group.wrapping_shl(6);
        } else {
            // A symbol after padding is not base64.
            if padding > 0 {
                return None;
            }
            group = group.wrapping_shl(6) | standard_value(*byte)?;
        }
        in_group = in_group.saturating_add(1);
        if in_group == 4 {
            let bytes = group.to_be_bytes();
            // The bits under the padding, which no output byte carries, must be zero.
            let (keep, unused) = match padding {
                0 => (3, 0),
                1 => (2, 0xff),
                2 => (1, 0xffff),
                _ => return None,
            };
            if group & unused != 0 {
                return None;
            }
            if !out.extend_within_capacity(bytes.get(1..=keep).unwrap_or_default()) {
                return None;
            }
            group = 0;
            in_group = 0;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::{decode_standard, decode_standard_into, decode_url_safe, encode_url_safe};
    use firecraft_model::SecretBytes;
    use firecraft_testkit::covers;

    /// A PEM body that stops being base64 part-way leaves the part of the key decoded so far in
    /// the buffer that erases itself, and in no other (CON-012).
    #[test]
    fn a_body_refused_part_way_leaves_its_decoded_part_only_in_the_erasing_buffer() {
        covers!("CON-012", "SEC-005");
        for input in ["Zm9v\nYmFy\nQQ==Zg==", "Zm9vYmFy!!!!", "Zm9vYmFyQR=="] {
            let mut out = SecretBytes::with_capacity(16);
            let capacity = out.capacity();
            assert!(
                decode_standard_into(input.as_bytes(), &mut out).is_none(),
                "{input:?}"
            );
            assert!(out.expose().starts_with(b"foobar"), "{input:?}");
            assert_eq!(out.capacity(), capacity, "never moved");
        }
    }

    fn url(input: &[u8]) -> String {
        let mut out = Vec::new();
        encode_url_safe(input, &mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn encodes_the_vectors_of_rfc_4648_without_padding() {
        covers!("CON-011");
        let cases: &[(&[u8], &str)] = &[
            (b"", ""),
            (b"f", "Zg"),
            (b"fo", "Zm8"),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg"),
            (b"fooba", "Zm9vYmE"),
            (b"foobar", "Zm9vYmFy"),
            (&[0xfb, 0xff, 0xfe], "-__-"),
        ];
        for (input, expected) in cases {
            assert_eq!(url(input), *expected);
        }
    }

    #[test]
    fn decodes_padded_base64_across_line_breaks_and_refuses_anything_else() {
        covers!("CON-010");
        let cases: &[(&str, &[u8])] = &[
            ("", b""),
            ("Zg==", b"f"),
            ("Zm8=", b"fo"),
            ("Zm9v", b"foo"),
            ("Zm9v\r\nYmFy\n", b"foobar"),
            ("+/+/", &[0xfb, 0xff, 0xbf]),
        ];
        for (input, expected) in cases {
            assert_eq!(
                decode_standard(input.as_bytes()).unwrap().expose(),
                *expected,
                "{input:?}"
            );
        }
        for input in ["Zg=", "Z===", "Zg==Zg==", "Zm9v-_", "Zm9!", "Zm=v"] {
            assert!(decode_standard(input.as_bytes()).is_none(), "{input:?}");
        }
    }

    /// RFC 4648 section 3.5: bits under the padding must be zero, so that every byte string has
    /// one encoding only. `QR==` is not another spelling of `QQ==`.
    #[test]
    fn padding_that_hides_bits_that_are_not_zero_is_refused() {
        covers!("CON-010");
        assert_eq!(decode_standard(b"QQ==").unwrap().expose(), b"A");
        assert_eq!(decode_standard(b"QUE=").unwrap().expose(), b"AA");
        for input in [
            "QR==", "QT==", "Q/==", "QUF=", "QUH=", "QU/=", "Zm9vYh==", "Zm9vYmF=",
        ] {
            assert!(decode_standard(input.as_bytes()).is_none(), "{input:?}");
        }
    }

    #[test]
    fn the_url_safe_form_decodes_back_and_has_one_spelling_only() {
        covers!("LOC-068");
        for input in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            &[0xfb, 0xff, 0xbf, 0x00, 0x3e][..],
        ] {
            let encoded = url(input);
            let decoded = decode_url_safe(encoded.as_bytes()).unwrap();
            assert_eq!(decoded.expose(), input, "{encoded}");
            assert_eq!(decoded.capacity(), input.len(), "{encoded}");
        }
        // Padding, white space, the standard alphabet, a length no encoding has, and unused bits
        // that are not zero are all refused.
        for bad in ["Zg==", "Zm 9v", "+/8", "Z", "Zm9vY", "Zh", "Zm8="] {
            assert!(decode_url_safe(bad.as_bytes()).is_none(), "{bad:?}");
        }
        assert!(decode_url_safe(b"Zm8").is_some());
        assert!(
            decode_url_safe(b"Zm9").is_none(),
            "the last symbol hides a bit that is set"
        );
    }

    #[test]
    fn decodes_url_safe_base64_without_padding_and_only_its_one_spelling() {
        covers!("CON-131", "SEC-061");
        for input in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foobar",
            &[0xfb, 0xff, 0xfe],
            &[0, 1, 2, 3, 4, 255],
        ] {
            assert_eq!(
                decode_url_safe(url(input).as_bytes()).unwrap().expose(),
                input
            );
        }
        for input in [
            "Z", "Zg==", "Zm8=", "Zm9v Yg", "Zm9v\nYg", "+/+/", "Zh", "Zm9", "Zm!v",
        ] {
            assert!(decode_url_safe(input.as_bytes()).is_none(), "{input:?}");
        }
    }
}
