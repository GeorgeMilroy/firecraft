//! Base64 of RFC 4648: the standard alphabet with padding (section 4), which Typed JSON, its
//! canonical form and plain JSON write, and a reader that also takes the URL-safe alphabet
//! (section 5), which Firestore accepts on input (KC-483).

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` in standard base64 with padding.
#[must_use]
pub fn encode(bytes: &[u8]) -> String {
    let symbol = |index: u32| {
        STANDARD
            .get(usize::try_from(index & 0x3f).unwrap_or(0))
            .map_or('A', |byte| char::from(*byte))
    };
    let mut out = String::with_capacity(bytes.len().div_ceil(3).saturating_mul(4));
    for chunk in bytes.chunks(3) {
        let [first, second, third] = match chunk {
            [a] => [*a, 0, 0],
            [a, b] => [*a, *b, 0],
            [a, b, c, ..] => [*a, *b, *c],
            [] => continue,
        };
        let group = u32::from(first) << 16 | u32::from(second) << 8 | u32::from(third);
        out.push(symbol(group >> 18));
        out.push(symbol(group >> 12));
        out.push(if chunk.len() > 1 {
            symbol(group >> 6)
        } else {
            '='
        });
        out.push(if chunk.len() > 2 { symbol(group) } else { '=' });
    }
    out
}

fn value_of(byte: u8, url_safe: bool) -> Option<u32> {
    let value = match byte {
        b'A'..=b'Z' => byte.wrapping_sub(b'A'),
        b'a'..=b'z' => byte.wrapping_sub(b'a').wrapping_add(26),
        b'0'..=b'9' => byte.wrapping_sub(b'0').wrapping_add(52),
        b'+' if !url_safe => 62,
        b'/' if !url_safe => 63,
        b'-' if url_safe => 62,
        b'_' if url_safe => 63,
        _ => return None,
    };
    Some(u32::from(value))
}

fn decode_with(text: &str, url_safe: bool) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity((bytes.len() / 4).saturating_mul(3));
    let groups = bytes.chunks(4).count();
    for (index, group) in bytes.chunks(4).enumerate() {
        let last = index.saturating_add(1) == groups;
        let [a, b, c, d] = group else {
            return None;
        };
        let padding = match (*c, *d) {
            (b'=', b'=') => 2,
            (_, b'=') => 1,
            _ => 0,
        };
        if padding > 0 && !last {
            return None;
        }
        let a = value_of(*a, url_safe)?;
        let b = value_of(*b, url_safe)?;
        let c = if padding == 2 {
            0
        } else {
            value_of(*c, url_safe)?
        };
        let d = if padding >= 1 {
            0
        } else {
            value_of(*d, url_safe)?
        };
        let group = a << 18 | b << 12 | c << 6 | d;
        let [_, first, second, third] = group.to_be_bytes();
        out.push(first);
        match padding {
            2 => {
                // The bits after the last byte must be zero, so that one text names the bytes.
                if group & 0xffff != 0 {
                    return None;
                }
            }
            1 => {
                if group & 0xff != 0 {
                    return None;
                }
                out.push(second);
            }
            _ => {
                out.push(second);
                out.push(third);
            }
        }
    }
    Some(out)
}

/// Reads standard base64 with padding, exactly as [`encode`] writes it: a length that is a
/// multiple of four, padding only at the end, and the unused bits of the last symbol zero.
/// `None` for any other text.
#[must_use]
pub fn decode(text: &str) -> Option<Vec<u8>> {
    decode_with(text, false)
}

/// Reads base64 as Firestore accepts it on input (KC-483): the standard alphabet, or the
/// URL-safe one (`-` and `_`), always with padding.
#[must_use]
pub fn decode_standard_or_url_safe(text: &str) -> Option<Vec<u8>> {
    decode_with(text, false).or_else(|| decode_with(text, true))
}
