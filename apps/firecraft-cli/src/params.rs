//! Reading a command's JSON parameters from the command line, a file or standard input.
//!
//! A file or standard input is read up to [`LIMIT`] bytes, so that a huge file or an endless
//! stream (`/dev/zero`) cannot exhaust memory (SEC-061). A UTF-8 byte-order mark, which some
//! editors and PowerShell write, is skipped. Text that is not UTF-8 (such as the UTF-16 that
//! Windows PowerShell 5.1 writes by default) has its own error code, so that the user learns
//! what to change.

use std::io::Read;

use firecraft_engine::params;
use firecraft_model::{Category, Error, ErrorCode, error_code};
use serde_json::Value;

use crate::args::ParamsSource;

/// The most bytes of parameters read from a file or standard input: 16 MiB, far beyond any
/// parameters a command takes (a document is at most 1 MiB in Firestore) and small enough to
/// hold in memory.
pub const LIMIT: u64 = 16 * 1024 * 1024;

/// The parameters file or standard input cannot be read.
pub const UNREADABLE: ErrorCode = error_code!("cli.params_file.unreadable");
/// The parameters are longer than [`LIMIT`].
pub const TOO_LARGE: ErrorCode = error_code!("cli.params.too_large");
/// The parameters are not UTF-8.
pub const NOT_UTF8: ErrorCode = error_code!("cli.params.not_utf8");

const BYTE_ORDER_MARK: &[u8] = &[0xEF, 0xBB, 0xBF];

/// The parameters `source` gives, parsed.
///
/// # Errors
///
/// `InvalidInput` with one of the codes of this module, or the parse errors of
/// [`params::parse_json`].
pub fn read(source: &ParamsSource) -> Result<Value, Error> {
    match source {
        ParamsSource::Empty => Ok(Value::Object(serde_json::Map::new())),
        ParamsSource::Text(text) => params::parse_json(text),
        ParamsSource::File(path) => {
            let file = std::fs::File::open(path).map_err(|_| refusal(UNREADABLE))?;
            // A regular file that is too long is refused before anything is read.
            if file
                .metadata()
                .is_ok_and(|metadata| metadata.is_file() && metadata.len() > LIMIT)
            {
                return Err(refusal(TOO_LARGE));
            }
            params::parse_json(&decode(&read_limited(file)?)?)
        }
        ParamsSource::Stdin => {
            params::parse_json(&decode(&read_limited(std::io::stdin().lock())?)?)
        }
    }
}

/// Up to [`LIMIT`] bytes of `reader`.
///
/// # Errors
///
/// [`TOO_LARGE`] when there is more, [`UNREADABLE`] when reading fails.
pub fn read_limited(reader: impl Read) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    reader
        .take(LIMIT.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| refusal(UNREADABLE))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > LIMIT {
        return Err(refusal(TOO_LARGE));
    }
    Ok(bytes)
}

/// `bytes` as text, without a leading byte-order mark.
///
/// # Errors
///
/// [`NOT_UTF8`] when they are not UTF-8.
pub fn decode(bytes: &[u8]) -> Result<String, Error> {
    let bytes = bytes.strip_prefix(BYTE_ORDER_MARK).unwrap_or(bytes);
    String::from_utf8(bytes.to_vec()).map_err(|_| refusal(NOT_UTF8))
}

const fn refusal(code: ErrorCode) -> Error {
    Error::new(Category::InvalidInput, code)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use firecraft_testkit::covers;

    use super::{LIMIT, NOT_UTF8, TOO_LARGE, decode, read_limited};

    /// An endless stream of spaces, like `/dev/zero` but valid JSON whitespace.
    struct Endless;

    impl Read for Endless {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            buffer.fill(b' ');
            Ok(buffer.len())
        }
    }

    #[test]
    fn an_endless_input_is_refused_at_the_limit() {
        covers!("SEC-061", "ARC-035");
        assert_eq!(read_limited(Endless).unwrap_err().code(), TOO_LARGE);
        let exact = usize::try_from(LIMIT).unwrap();
        assert_eq!(read_limited(Endless.take(LIMIT)).unwrap().len(), exact);
    }

    #[test]
    fn a_byte_order_mark_is_skipped_and_other_encodings_are_named() {
        covers!("ARC-035");
        assert_eq!(decode(b"\xEF\xBB\xBF{}").unwrap(), "{}");
        assert_eq!(decode(b"{}").unwrap(), "{}");
        // `{}` in UTF-16 LE with its byte-order mark, as Windows PowerShell 5.1 writes it.
        let utf16 = decode(b"\xFF\xFE{\x00}\x00").unwrap_err();
        assert_eq!(utf16.code(), NOT_UTF8);
    }
}
