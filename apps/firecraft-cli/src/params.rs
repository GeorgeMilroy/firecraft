//! Reading a command's JSON parameters from the command line, a file or standard input.
//!
//! A file or standard input is read up to [`LIMIT`] bytes, so that a huge file or an endless
//! stream (`/dev/zero`) cannot exhaust memory (SEC-061). A UTF-8 byte-order mark, which some
//! editors and PowerShell write, is skipped. Text that is not UTF-8 (such as the UTF-16 that
//! Windows PowerShell 5.1 writes by default) has its own error code, so that the user learns
//! what to change.
//!
//! The parameters can hold a secret: the text of a service account key file, or a token (CON-012,
//! SEC-005). What this module reads is kept in buffers that erase themselves: the bytes are read
//! straight into one [`SecretBytes`], sized from the file's length when there is one, and grown,
//! for standard input, only by [`SecretBytes::grow_to`], which erases the allocation it leaves;
//! the text is decoded in place, without a copy; and once the command has taken its parameters,
//! [`erase_strings`] overwrites every string of the parsed value. The parser's own working
//! copies, inside `serde_json`, are freed without being erased: spec 003 names them among the
//! risks that remain.

use std::io::Read;

use firecraft_engine::{CommandSpec, params};
use firecraft_model::secret::erase;
use firecraft_model::{Category, Error, ErrorCode, SecretBytes, error_code};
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
/// `--params` holds a parameter marked as secret (ARC-095): a private key, a token, a secret or
/// a passphrase on the command line, where other programs of the same user can read it. Give it
/// in a file or on standard input with `--params-file` instead.
pub const SECRET_ON_COMMAND_LINE: ErrorCode = error_code!("cli.params.secret_on_command_line");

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
            // Room for the whole file and one byte more, so that reading it never grows the
            // buffer, and the end is seen without a second allocation.
            let room = file
                .metadata()
                .ok()
                .and_then(|metadata| usize::try_from(metadata.len()).ok())
                .map_or(FIRST_ROOM, |len| len.saturating_add(1));
            let bytes = read_limited_into(file, room)?;
            params::parse_json(decode(bytes.expose())?)
        }
        ParamsSource::Stdin => {
            let bytes = read_limited(std::io::stdin().lock())?;
            params::parse_json(decode(bytes.expose())?)
        }
    }
}

/// Overwrites every string of `value`, at any depth, with zeros of the same length, in place:
/// the parameters can hold a key or a token, which must not outlive the command's start. Member
/// names are left as they are: they are a command's parameter names, never a secret.
pub fn erase_strings(value: &mut Value) {
    match value {
        Value::String(text) => {
            let mut bytes = std::mem::take(text).into_bytes();
            erase(&mut bytes);
            // Zeros are text: the erased string stays a string, of the length it had.
            *text = String::from_utf8(bytes).unwrap_or_default();
        }
        Value::Array(items) => items.iter_mut().for_each(erase_strings),
        Value::Object(members) => members.values_mut().for_each(erase_strings),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Refuses `params` given as `--params` text when they hold a parameter the command's schema
/// marks as secret (ARC-095); from a file or standard input they are taken. A marked parameter
/// given as `null` holds nothing and is let through. The error names no parameter and quotes
/// nothing.
///
/// # Errors
///
/// `InvalidInput` with code [`SECRET_ON_COMMAND_LINE`].
pub fn refuse_secrets_on_command_line(
    source: &ParamsSource,
    spec: Option<&CommandSpec>,
    params: &Value,
) -> Result<(), Error> {
    let (ParamsSource::Text(_), Some(spec), Some(given)) = (source, spec, params.as_object())
    else {
        return Ok(());
    };
    if spec
        .secret_params()
        .iter()
        .any(|name| given.get(*name).is_some_and(|value| !value.is_null()))
    {
        return Err(refusal(SECRET_ON_COMMAND_LINE));
    }
    Ok(())
}

/// The room a read starts with when the length is not known in advance: 8 KiB, more than a key
/// file needs.
const FIRST_ROOM: usize = 8 * 1024;

/// Up to [`LIMIT`] bytes of `reader`, in a buffer that erases itself.
///
/// # Errors
///
/// [`TOO_LARGE`] when there is more, [`UNREADABLE`] when reading fails.
pub fn read_limited(reader: impl Read) -> Result<SecretBytes, Error> {
    read_limited_into(reader, FIRST_ROOM)
}

/// Up to [`LIMIT`] bytes of `reader`, read straight into a buffer that erases itself and starts
/// with `room` bytes of room. When it is full and the reader has more, it grows by doubling, each
/// time through [`SecretBytes::grow_to`], which erases the allocation it leaves.
///
/// # Errors
///
/// As [`read_limited`].
pub fn read_limited_into(reader: impl Read, room: usize) -> Result<SecretBytes, Error> {
    // One byte past the limit, to tell a stream of exactly the limit from a longer one.
    let most = usize::try_from(LIMIT.saturating_add(1)).unwrap_or(usize::MAX);
    let mut reader = reader.take(LIMIT.saturating_add(1));
    let mut bytes = SecretBytes::with_capacity(room.clamp(1, most));
    loop {
        if bytes.len() == bytes.capacity() {
            if bytes.len() >= most {
                break;
            }
            bytes.grow_to(bytes.capacity().saturating_mul(2).min(most));
        }
        match bytes.fill_room(|room| reader.read(room)) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(refusal(UNREADABLE)),
        }
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > LIMIT {
        return Err(refusal(TOO_LARGE));
    }
    Ok(bytes)
}

/// `bytes` as text, without a leading byte-order mark; the text is `bytes` itself, not a copy.
///
/// # Errors
///
/// [`NOT_UTF8`] when they are not UTF-8.
pub fn decode(bytes: &[u8]) -> Result<&str, Error> {
    let bytes = bytes.strip_prefix(BYTE_ORDER_MARK).unwrap_or(bytes);
    std::str::from_utf8(bytes).map_err(|_| refusal(NOT_UTF8))
}

const fn refusal(code: ErrorCode) -> Error {
    Error::new(Category::InvalidInput, code)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use firecraft_engine::{About, BuildInfo, commands};
    use firecraft_ports::{CapabilityReport, PlatformKind};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::{
        LIMIT, NOT_UTF8, SECRET_ON_COMMAND_LINE, TOO_LARGE, decode, erase_strings, read,
        read_limited, read_limited_into, refuse_secrets_on_command_line,
    };
    use crate::args::ParamsSource;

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

    /// A key file given with `--params-file` is read into one buffer of its length and one byte
    /// more, which never grows; a stream of unknown length grows only through the step that
    /// erases what it leaves, and is read whole (CON-012).
    #[test]
    fn a_parameters_file_is_read_into_one_buffer_that_never_grows() {
        covers!("CON-012", "SEC-005");
        let text = br#"{"key": "synthetic-key-text\nline two\n"}"#;
        let whole = read_limited_into(&text[..], text.len().saturating_add(1)).unwrap();
        assert_eq!(whole.expose(), text);
        assert_eq!(
            whole.capacity(),
            text.len().saturating_add(1),
            "allocated once"
        );
        let streamed: Vec<u8> = b"abcdefghijklmnopqrstuvwxyz".repeat(800);
        let grown = read_limited_into(&streamed[..], 16).unwrap();
        assert_eq!(grown.expose(), streamed.as_slice());

        // Through the file: the same bytes, parsed.
        let folder = firecraft_testkit::TempDir::new("firecraft-cli-params").unwrap();
        let path = folder.path().join("params.json");
        std::fs::write(&path, text).unwrap();
        let value = read(&ParamsSource::File(path)).unwrap();
        assert_eq!(value["key"], "synthetic-key-text\nline two\n");
    }

    /// Once a command has started, every string of its parameters is overwritten in place, at
    /// any depth: a key or a token given on standard input does not stay in the CLI's memory
    /// while the command runs (CON-012, SEC-005).
    #[test]
    fn the_parameters_strings_are_overwritten_once_the_command_started() {
        covers!("CON-012", "SEC-005");
        let mut params = json!({
            "key": "synthetic-private-key",
            "nested": {"token": "synthetic-token", "list": ["one", 2, null, true]},
        });
        erase_strings(&mut params);
        let mut strings = Vec::new();
        collect(&params, &mut strings);
        assert_eq!(strings.len(), 3);
        for text in strings {
            assert!(
                !text.is_empty() && text.bytes().all(|byte| byte == 0),
                "{text:?}"
            );
        }
        assert_eq!(params["nested"]["list"][1], 2);
        assert!(!params.to_string().contains("synthetic"));
    }

    fn collect(value: &serde_json::Value, into: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) => into.push(text.clone()),
            serde_json::Value::Array(items) => items.iter().for_each(|item| collect(item, into)),
            serde_json::Value::Object(members) => {
                members.values().for_each(|item| collect(item, into));
            }
            _ => {}
        }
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

    /// A parameter marked as secret is refused on the command line, and taken from a file or
    /// standard input; the refusal quotes nothing of it (ARC-095, SEC-005).
    #[test]
    fn a_secret_parameter_is_refused_on_the_command_line() {
        covers!("ARC-095", "SEC-005", "PRD-020");
        let registry = commands::registry(About {
            build: BuildInfo::this_build(),
            platform: PlatformKind::Desktop,
            capabilities: CapabilityReport::new(),
        })
        .unwrap();
        let token = registry.spec("connections.add_access_token");
        let params = json!({"token": "synthetic-pasted-token", "project_id": "demo-project"});
        let text = ParamsSource::Text(params.to_string());
        let refused = refuse_secrets_on_command_line(&text, token, &params).unwrap_err();
        assert_eq!(refused.code(), SECRET_ON_COMMAND_LINE);
        assert!(!format!("{refused:?}").contains("synthetic"), "{refused:?}");
        for other in [
            ParamsSource::File(std::path::PathBuf::from("params.json")),
            ParamsSource::Stdin,
        ] {
            refuse_secrets_on_command_line(&other, token, &params).unwrap();
        }
        // Every command with a marked parameter refuses it, and none refuses what is unmarked.
        for spec in registry.specs() {
            for name in spec.secret_params() {
                let given = json!({ name: "synthetic-secret" });
                let text = ParamsSource::Text(given.to_string());
                assert!(
                    refuse_secrets_on_command_line(&text, Some(spec), &given).is_err(),
                    "{} {name}",
                    spec.id().as_str()
                );
            }
        }
        let set = registry.spec("settings.set");
        let setting = json!({"key": "appearance.theme", "value": "dark"});
        refuse_secrets_on_command_line(&ParamsSource::Text(setting.to_string()), set, &setting)
            .unwrap();
        let absent = json!({"token": null, "project_id": "demo-project"});
        refuse_secrets_on_command_line(&ParamsSource::Text(absent.to_string()), token, &absent)
            .unwrap();
    }
}
