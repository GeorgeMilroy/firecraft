//! Searching saved bytes and memory for a secret (SEC-076, LOC-014), as the browser tests of the
//! web app do: in every value and key of the page's database after a reload, and in the
//! WebAssembly module's memory after a key was imported.
//!
//! A secret is searched for in pieces of a fixed size ([`pieces`]), so that a copy of part of it,
//! or a copy cut into records, is still found: any run of at least `2 × size − 1` consecutive
//! bytes of the secret holds one piece whole. Its encodings are searched for as secrets of their
//! own ([`base64`], [`base64_url`]).
//!
//! Memory is searched with [`find_hex`], which reads the secret from its hexadecimal text one
//! byte at a time while it compares: a search that first decoded the secret into a buffer would
//! put the bytes it looks for into the memory it searches.
//!
//! No dependency: the probe of `firecraft-web` and the kit's own tests use it as it is.

/// Consecutive pieces of `secret`, each `size` bytes long, from its start; a shorter last piece
/// is left out. Empty when `size` is zero.
#[must_use]
pub fn pieces(secret: &[u8], size: usize) -> Vec<&[u8]> {
    if size == 0 {
        return Vec::new();
    }
    secret.chunks_exact(size).collect()
}

/// Where `needle` first occurs in `haystack`; `None` for an empty needle.
#[must_use]
pub fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The first piece of a secret of `secrets` (each a name and its bytes) found in `haystack`, as
/// the secret's name and the offset where it was found.
#[must_use]
pub fn first_piece(
    haystack: &[u8],
    secrets: &[(String, Vec<u8>)],
    size: usize,
) -> Option<(String, usize)> {
    secrets.iter().find_map(|(name, secret)| {
        pieces(secret, size)
            .into_iter()
            .find_map(|piece| find(haystack, piece))
            .map(|offset| (name.clone(), offset))
    })
}

/// The value of one hexadecimal digit, either case.
const fn nibble(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit.wrapping_sub(b'0')),
        b'a'..=b'f' => Some(digit.wrapping_sub(b'a').wrapping_add(10)),
        b'A'..=b'F' => Some(digit.wrapping_sub(b'A').wrapping_add(10)),
        _ => None,
    }
}

/// The byte at `index` of the bytes `hex` writes, decoded on its own.
fn byte_of(hex: &[u8], index: usize) -> Option<u8> {
    let at = index.checked_mul(2)?;
    let high = nibble(*hex.get(at)?)?;
    let low = nibble(*hex.get(at.checked_add(1)?)?)?;
    Some(high.wrapping_shl(4) | low)
}

/// Where the bytes that `hex` writes first occur in `haystack`, without decoding them into a
/// buffer: each byte is read from its two digits when it is compared. `None` when `hex` is empty,
/// of odd length, or not hexadecimal.
#[must_use]
pub fn find_hex(haystack: &[u8], hex: &str) -> Option<usize> {
    let digits = hex.as_bytes();
    if digits.is_empty() || !digits.len().is_multiple_of(2) || nibble_free(digits) {
        return None;
    }
    let length = digits.len().checked_div(2)?;
    let last = haystack.len().checked_sub(length)?;
    (0..=last).find(|start| {
        (0..length).all(|index| {
            let found = start.checked_add(index).and_then(|at| haystack.get(at));
            found.is_some() && found.copied() == byte_of(digits, index)
        })
    })
}

/// Whether some character of `digits` is not a hexadecimal digit.
fn nibble_free(digits: &[u8]) -> bool {
    digits.iter().any(|digit| nibble(*digit).is_none())
}

/// Consecutive pieces of the hexadecimal text `hex`, each writing `size` bytes, from its start;
/// a shorter last piece is left out.
#[must_use]
pub fn hex_pieces(hex: &str, size: usize) -> Vec<&str> {
    let Some(width) = size.checked_mul(2).filter(|width| *width > 0) else {
        return Vec::new();
    };
    hex.as_bytes()
        .chunks_exact(width)
        .filter_map(|piece| std::str::from_utf8(piece).ok())
        .collect()
}

/// The lower-case hexadecimal text of `bytes`.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn encode(bytes: &[u8], alphabet: &[u8; 64], pad: bool) -> String {
    let mut text = String::new();
    for group in bytes.chunks(3) {
        let first = group.first().copied().unwrap_or(0);
        let second = group.get(1).copied().unwrap_or(0);
        let third = group.get(2).copied().unwrap_or(0);
        let joined = u32::from(first).wrapping_shl(16)
            | u32::from(second).wrapping_shl(8)
            | u32::from(third);
        let written = group.len().saturating_add(1);
        for (place, shift) in [18_u32, 12, 6, 0].into_iter().enumerate() {
            if place < written {
                let index = usize::try_from(joined.wrapping_shr(shift) & 0x3f).unwrap_or(0);
                text.push(char::from(alphabet.get(index).copied().unwrap_or(b'A')));
            } else if pad {
                text.push('=');
            }
        }
    }
    text
}

/// The standard Base64 text of `bytes`, padded (RFC 4648 section 4), as a PEM block holds a key.
#[must_use]
pub fn base64(bytes: &[u8]) -> String {
    encode(bytes, STANDARD, true)
}

/// The URL-safe Base64 text of `bytes`, unpadded (RFC 4648 section 5), as a JWT holds its parts.
#[must_use]
pub fn base64_url(bytes: &[u8]) -> String {
    encode(bytes, URL_SAFE, false)
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: offsets into short arrays made here"
)]
mod tests {
    use super::{base64, base64_url, find, find_hex, first_piece, hex, hex_pieces, pieces};
    use crate::covers;

    #[test]
    fn a_secret_is_found_by_any_piece_of_it_however_it_is_cut() {
        // A copy of part of the secret, at any offset, is found as long as it is long enough to
        // hold one piece whole; bytes of other secrets are not.
        covers!("SEC-076");
        let secret: Vec<u8> = (0_u8..=99).collect();
        assert_eq!(pieces(&secret, 16).len(), 6);
        assert!(pieces(&secret, 0).is_empty());
        let secrets = vec![(String::from("key"), secret.clone())];
        for start in 0..(100 - 31) {
            let mut saved = b"record:".to_vec();
            saved.extend_from_slice(&secret[start..start + 31]);
            saved.extend_from_slice(b":end");
            let found = first_piece(&saved, &secrets, 16);
            assert_eq!(
                found.map(|(name, _)| name),
                Some(String::from("key")),
                "{start}"
            );
        }
        // Fifteen bytes hold no piece of sixteen.
        assert_eq!(first_piece(&secret[3..18], &secrets, 16), None);
        assert_eq!(first_piece(b"nothing of it", &secrets, 16), None);
        assert_eq!(find(b"abc", b""), None);
        assert_eq!(find(b"xxabcxx", b"abc"), Some(2));
    }

    #[test]
    fn memory_is_searched_from_hexadecimal_text_without_decoding_it() {
        // `find_hex` agrees with a search for the decoded bytes, and the hexadecimal pieces are
        // the byte pieces, written as text.
        covers!("SEC-076");
        let secret: Vec<u8> = (0_u8..64)
            .map(|n| n.wrapping_mul(37).wrapping_add(11))
            .collect();
        let text = hex(&secret);
        let mut memory = vec![0_u8; 300];
        memory[200..240].copy_from_slice(&secret[10..50]);
        for (piece, bytes) in hex_pieces(&text, 8).iter().zip(pieces(&secret, 8)) {
            assert_eq!(*piece, hex(bytes));
            assert_eq!(find_hex(&memory, piece), find(&memory, bytes), "{piece}");
        }
        assert_eq!(find_hex(&memory, &hex(&secret[16..24])), Some(206));
        assert_eq!(
            find_hex(&memory, &hex(&secret[16..24]).to_uppercase()),
            Some(206)
        );
        assert_eq!(find_hex(&memory, "abc"), None, "odd length");
        assert_eq!(find_hex(&memory, "zz"), None, "not hexadecimal");
        assert_eq!(find_hex(&memory, ""), None);
        assert_eq!(find_hex(b"\x01", "0102"), None, "longer than the memory");
        assert!(hex_pieces(&text, 0).is_empty());
    }

    #[test]
    fn base64_is_written_as_a_pem_block_and_a_jwt_write_it() {
        // The vectors of RFC 4648 section 10, and the URL-safe alphabet without padding.
        covers!("SEC-076");
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded, "{plain}");
            assert_eq!(base64_url(plain.as_bytes()), coded.trim_end_matches('='));
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
        assert_eq!(base64_url(&[0xfb, 0xff, 0xbf]), "-_-_");
    }
}
