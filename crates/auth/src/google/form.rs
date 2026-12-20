//! Percent-encoding for the query of Google's page and the form bodies of the token and
//! revocation endpoints, and percent-decoding for the query of the redirect.
//!
//! Every byte but the unreserved characters of RFC 3986 (`A-Z a-z 0-9 - . _ ~`) is encoded, so
//! that a value comes back unchanged however the receiver splits and decodes (SEC-011, CON-129).
//! A form body is written into one buffer that erases itself, allocated at its final size, so
//! that no copy of the code, the verifier, the secret or a refresh token is left in a buffer that
//! grew (SEC-005).

use firecraft_model::{Category, Error, SecretBytes, error_code};

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// Whether `byte` is written as it is.
const fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

/// The length of the encoding of `value`.
pub(super) fn encoded_len(value: &[u8]) -> usize {
    value.iter().fold(0_usize, |total, byte| {
        total.saturating_add(if is_unreserved(*byte) { 1 } else { 3 })
    })
}

/// Appends the encoding of `value` to `out`.
pub(super) fn push_encoded(out: &mut Vec<u8>, value: &[u8]) {
    for byte in value {
        if is_unreserved(*byte) {
            out.push(*byte);
        } else {
            out.push(b'%');
            out.push(HEX.get(usize::from(byte >> 4)).copied().unwrap_or(b'0'));
            out.push(HEX.get(usize::from(byte & 0x0f)).copied().unwrap_or(b'0'));
        }
    }
}

/// The encoding of `value` as text.
pub(super) fn encoded(value: &[u8]) -> String {
    let mut out = Vec::with_capacity(encoded_len(value));
    push_encoded(&mut out, value);
    String::from_utf8(out).unwrap_or_default()
}

/// A form body (`application/x-www-form-urlencoded`) of `fields`, in a buffer that erases itself
/// and is allocated once at its final size.
///
/// # Errors
///
/// `Internal` should the computed size be wrong, which would mean the buffer had to grow.
pub(super) fn form_body(fields: &[(&str, &[u8])]) -> Result<SecretBytes, Error> {
    let length = fields.iter().fold(0_usize, |total, (name, value)| {
        total
            .saturating_add(name.len())
            .saturating_add(1)
            .saturating_add(encoded_len(value))
            .saturating_add(1)
    });
    let mut body = SecretBytes::with_capacity(length.saturating_sub(1));
    let mut scratch: Vec<u8> = Vec::new();
    for (index, (name, value)) in fields.iter().enumerate() {
        let mut fits = true;
        if index > 0 {
            fits &= body.extend_within_capacity(b"&");
        }
        fits &= body.extend_within_capacity(name.as_bytes());
        fits &= body.extend_within_capacity(b"=");
        // Encoded a few bytes at a time, so that no buffer outside `body` ever holds more than
        // three encoded bytes of the value.
        for byte in value.iter() {
            scratch.clear();
            push_encoded(&mut scratch, std::slice::from_ref(byte));
            fits &= body.extend_within_capacity(&scratch);
        }
        if !fits {
            firecraft_model::secret::erase(&mut scratch);
            return Err(Error::new(
                Category::Internal,
                error_code!("auth.google.form_size"),
            ));
        }
    }
    firecraft_model::secret::erase(&mut scratch);
    Ok(body)
}

/// The value of one hexadecimal digit.
const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte.wrapping_sub(b'0')),
        b'a'..=b'f' => Some(byte.wrapping_sub(b'a').wrapping_add(10)),
        b'A'..=b'F' => Some(byte.wrapping_sub(b'A').wrapping_add(10)),
        _ => None,
    }
}

/// Decodes one name or value of a query as a browser writes it (`application/x-www-form-
/// urlencoded`): `%XX` is the byte it names and `+` a space. A `%` not followed by two
/// hexadecimal digits is kept as it is, as the URL standard does.
pub(super) fn decode_component(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0_usize;
    while let Some(byte) = text.get(at) {
        let escaped = text
            .get(at.saturating_add(1))
            .copied()
            .and_then(hex_value)
            .zip(text.get(at.saturating_add(2)).copied().and_then(hex_value));
        match (byte, escaped) {
            (b'%', Some((high, low))) => {
                out.push(high.wrapping_shl(4) | low);
                at = at.saturating_add(3);
            }
            (b'+', _) => {
                out.push(b' ');
                at = at.saturating_add(1);
            }
            _ => {
                out.push(*byte);
                at = at.saturating_add(1);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{decode_component, encoded, form_body};
    use firecraft_testkit::covers;

    #[test]
    fn everything_but_the_unreserved_characters_is_encoded_and_comes_back() {
        covers!("SEC-011", "CON-129");
        assert_eq!(encoded(b"aZ09-._~"), "aZ09-._~");
        assert_eq!(
            encoded(b" /+&=%?#\x00\xff"),
            "%20%2F%2B%26%3D%25%3F%23%00%FF"
        );
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(decode_component(encoded(&all).as_bytes()), all);
    }

    #[test]
    fn a_form_body_fills_its_buffer_exactly() {
        covers!("SEC-005", "CON-131");
        let body =
            form_body(&[("code", b"4/a b&c"), ("grant_type", b"authorization_code")]).unwrap();
        assert_eq!(
            body.expose(),
            b"code=4%2Fa%20b%26c&grant_type=authorization_code"
        );
        assert_eq!(body.len(), body.capacity());
        assert!(form_body(&[]).unwrap().is_empty());
    }
}
