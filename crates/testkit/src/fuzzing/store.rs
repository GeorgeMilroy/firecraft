//! The harnesses of what is read back from the local store (`firecraft-store`): the layout of
//! stored records and keys, and the plaintext of each record family; and of the settings file the
//! user imports (`firecraft-engine`).
//!
//! A record read back from disk is outside input (LOC-015, LOC-023): the file may be damaged or
//! written by another build. Its envelope and key are read before anything is authenticated; its
//! plaintext only after, but a family must still refuse what is not a record of its version.

use firecraft_engine::settings::{
    FILE_NOT_JSON, FILE_TOO_LARGE, MAX_FILE_BYTES, MAX_FILE_DEPTH, Settings, SettingsFamily,
    export, read_file,
};
use firecraft_store::layout::{
    ENVELOPE_VERSION, Envelope, META_KEY_PREFIX, Pointer, StoreKey, decode_u32, decode_u64,
    envelope, generation_prefix, meta_prefix, parse_envelope, parse_generation, parse_key,
    parse_sequence,
};
use firecraft_store::records::{Connections, Credentials};
use firecraft_store::{Family, FamilySpec};

use super::{
    Outcome, Parts, check_code, check_located, check_within, pick, unreachable_in_harness,
};

/// The layout of the store (ADR-0013, LOC-060, LOC-063, LOC-064): a record's envelope, a store
/// key, a generation pointer, a generation or sequence number, and the fixed-size counts. The
/// input is one byte for what is read, and the bytes.
///
/// Holds: what is read is exactly what the layout writes for it, so that writing it again gives
/// the same bytes; a record that is neither is never read as version 1.
pub fn store_layout(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let what = parts.byte();
    let bytes = parts.rest();
    let text = std::str::from_utf8(bytes).ok();
    let accepted = match what % 6 {
        0 => match parse_envelope(bytes) {
            Envelope::V1 { nonce, sealed } => {
                assert_eq!(bytes.first(), Some(&ENVELOPE_VERSION));
                assert_eq!(
                    envelope(&nonce, sealed),
                    bytes,
                    "an envelope does not write back the same"
                );
                true
            }
            Envelope::Unknown => {
                assert!(
                    bytes
                        .first()
                        .is_some_and(|first| *first != ENVELOPE_VERSION),
                    "a version 1 envelope was read as unknown"
                );
                false
            }
            Envelope::Truncated => false,
        },
        1 => match parse_key(bytes) {
            StoreKey::Own { meta, record } => {
                assert_eq!(
                    format!("{}{record}", meta_prefix(meta)).as_bytes(),
                    bytes,
                    "an own key does not write back the same"
                );
                true
            }
            StoreKey::Family {
                family,
                generation,
                suffix,
            } => {
                assert_eq!(
                    format!("{}{suffix}", generation_prefix(family, generation)).as_bytes(),
                    bytes,
                    "a family key does not write back the same"
                );
                true
            }
            StoreKey::MalformedOwn => {
                assert!(
                    bytes.starts_with(META_KEY_PREFIX.as_bytes()),
                    "a key outside the meta records was called a malformed one"
                );
                false
            }
            StoreKey::Other => false,
        },
        2 => match Pointer::decode(bytes) {
            Some(pointer) => {
                assert!(pointer.generation >= 1 && pointer.schema_version >= 1);
                assert_eq!(
                    pointer.encode(),
                    bytes,
                    "a pointer does not write back the same"
                );
                true
            }
            None => false,
        },
        3 => match text.and_then(parse_generation) {
            Some(generation) => {
                assert!(generation >= 1, "generation 0 was read");
                assert_eq!(Some(generation.to_string().as_str()), text);
                true
            }
            None => false,
        },
        4 => match text.and_then(parse_sequence) {
            Some(sequence) => {
                assert_eq!(Some(format!("{sequence:016x}").as_str()), text);
                true
            }
            None => false,
        },
        _ => {
            let small = decode_u32(bytes).map(|value| value.to_be_bytes().to_vec());
            let large = decode_u64(bytes).map(|value| value.to_be_bytes().to_vec());
            for written in [&small, &large].into_iter().flatten() {
                assert_eq!(written, bytes, "a count does not write back the same");
            }
            small.is_some() || large.is_some()
        }
    };
    Outcome::of(accepted)
}

/// Decodes `plaintext` as a record of family `F` written at `schema_version`, and checks that
/// what is accepted writes a plaintext that reads back to itself.
fn record_of<F: Family>(schema_version: u32, plaintext: &[u8]) -> bool {
    let Some(record) = F::decode(schema_version, plaintext) else {
        return false;
    };
    let spec: FamilySpec = F::SPEC;
    let Ok(written) = F::encode(&record) else {
        unreachable_in_harness("a record that was read cannot be written");
    };
    let Some(again) = F::decode(spec.schema_version(), &written) else {
        unreachable_in_harness("a record written by this build cannot be read back");
    };
    let Ok(rewritten) = F::encode(&again) else {
        unreachable_in_harness("a record read back cannot be written");
    };
    assert_eq!(written, rewritten, "a record does not write back the same");
    true
}

/// The schema versions a plaintext is given as written at, chosen by one byte: the current one
/// of M1's families, and versions that no family knows.
const SCHEMA_VERSIONS: [u32; 4] = [1, 1, 0, 2];

/// The plaintext of the records of M1's families (LOC-015, LOC-068): connections, credentials
/// and settings. The input is one byte for the family, one for the schema version, and the
/// plaintext.
///
/// Holds: a version no family knows is never read; what is read writes a plaintext that reads
/// back and writes again the same.
pub fn store_records(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let family = parts.byte();
    let version = SCHEMA_VERSIONS
        .get(pick(parts.byte(), SCHEMA_VERSIONS.len()))
        .copied()
        .unwrap_or(1);
    let plaintext = parts.rest();
    let read = match family % 3 {
        0 => record_of::<Connections>(version, plaintext),
        1 => record_of::<Credentials>(version, plaintext),
        _ => record_of::<SettingsFamily>(version, plaintext),
    };
    if read {
        assert_eq!(version, 1, "a record of a version no family knows was read");
    }
    Outcome::of(read)
}

/// A settings file the user imports (LOC-040, LOC-045, SEC-061, SEC-065). The input is the file,
/// which is read only when it is UTF-8 text, as the settings screen and the CLI hand it over.
///
/// Holds: a file above 16 MiB is refused as too large, one deeper than 64 is never accepted, one
/// that is not JSON is refused with its place; the settings and connections of an accepted file,
/// exported again, read back as the same connections and to the same export, whatever members of
/// a connection the file left at their defaults.
pub fn settings_file(data: &[u8]) -> Outcome {
    let Ok(contents) = std::str::from_utf8(data) else {
        return Outcome::Refused;
    };
    match read_file(contents) {
        Ok(file) => {
            check_within(data, MAX_FILE_BYTES, MAX_FILE_DEPTH);
            // What is read writes back the same, and what is written reads back the same.
            let settings = Settings::from_values(&file.settings.clone().unwrap_or_default());
            let connections = file.connections.clone().unwrap_or_default();
            let exported = export(&settings, &connections);
            let again = match read_file(&exported) {
                Ok(again) => again,
                Err(_) => unreachable_in_harness("an exported settings file is refused"),
            };
            assert_eq!(
                again.connections.as_deref(),
                Some(connections.as_slice()),
                "connections do not read back the same"
            );
            let reexported = export(
                &Settings::from_values(&again.settings.unwrap_or_default()),
                &again.connections.unwrap_or_default(),
            );
            assert_eq!(
                exported, reexported,
                "a settings file does not export back the same"
            );
            Outcome::Accepted
        }
        Err(error) => {
            check_code(&error);
            assert_eq!(
                error.code() == FILE_TOO_LARGE,
                data.len() > MAX_FILE_BYTES,
                "a settings file was refused as too large exactly when it is above 16 MiB"
            );
            if error.code() == FILE_NOT_JSON {
                check_located(data, &error);
            }
            Outcome::Refused
        }
    }
}
