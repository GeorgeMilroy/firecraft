//! The harnesses of the model's parsers (`firecraft-model`): Typed JSON, as one value and as a
//! file of documents, Firestore's paths and names, the text each typed editor reads, and a
//! query as FireCraft's query JSON and as it is pasted.
//!
//! Typed JSON comes from files and the clipboard, paths from what the user types and what the
//! REST API answers, the editors' text from the user, and queries from files, the clipboard and
//! saved records: all of it outside input (SEC-061).

use firecraft_model::Error;
use firecraft_model::firestore::query::{
    MAX_QUERY_BYTES, MAX_QUERY_DEPTH, Query, QueryTextError, check_query, read_pasted, read_query,
    write_query,
};
use firecraft_model::firestore::{
    AnyPath, CollectionPath, DatabaseName, DocumentPath, Edition, FieldPath, MAX_FIELD_PATH_BYTES,
    Timestamp, same_double,
};
use firecraft_model::json::{Limits, ReadError, Style};
use firecraft_model::typed_json::{
    self, FileError, MAX_JSON_DEPTH, canonical_value, read_file, read_lines, read_value,
    write_file, write_lines, write_value,
};

use super::{Outcome, check_code, check_located, check_place, check_within};

/// The limits a harness gives the readers of Typed JSON: the largest document of any edition
/// (16 MiB, FS-093) and a depth above the readers' own ceiling, which they must then apply.
pub const TYPED_JSON_LIMITS: Limits = Limits {
    max_bytes: 16 * 1024 * 1024,
    max_depth: 4 * MAX_JSON_DEPTH,
};

/// The database the harnesses read and write references relative to.
fn this() -> DatabaseName {
    match DatabaseName::new("demo-project", "(default)") {
        Some(name) => name,
        None => super::unreachable_in_harness("the harnesses' database has no name"),
    }
}

/// The byte-order mark of UTF-8, which a reader of a file skips once at its start.
const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";

/// Checks the refusal of a reader of Typed JSON: a stable code, and a place within the input
/// where it names one; a line alone (a document of Typed JSON Lines) is a line of the input.
fn check_refusal(input: &[u8], refusal: &FileError) {
    assert_eq!(
        matches!(refusal, FileError::Read(ReadError::TooLarge)),
        input.len() > TYPED_JSON_LIMITS.max_bytes,
        "a text was refused as too large exactly when it is above its limit"
    );
    let error: Error = refusal.to_error();
    check_code(&error);
    if error.fact("column").is_some() {
        check_located(input, &error);
    } else if let Some(firecraft_model::FactValue::Unsigned(line)) = error.fact("line") {
        check_place(input, line, 1);
    }
}

/// Checks that text a reader of Typed JSON accepted is within its limits: its size, and its
/// depth within the readers' ceiling whatever the larger limit given.
fn check_accepted(input: &[u8]) {
    let text = input.strip_prefix(BYTE_ORDER_MARK).unwrap_or(input);
    assert!(
        input.len() <= TYPED_JSON_LIMITS.max_bytes,
        "a text above its size limit was accepted"
    );
    check_within(text, TYPED_JSON_LIMITS.max_bytes, MAX_JSON_DEPTH);
}

/// One Typed JSON value (JOB-040, JOB-041), as the clipboard gives it: read strictly, within the
/// readers' ceilings.
///
/// Holds: a refusal has a stable code and a place in the text where it names one; what is
/// accepted is within the limits, encodes to Typed JSON that decodes to an equal value, and its
/// canonical form (JOB-262) is the same before and after.
pub fn typed_json_value(data: &[u8]) -> Outcome {
    let this = this();
    match read_value(data, TYPED_JSON_LIMITS, &this) {
        Ok(value) => {
            check_accepted(data);
            let canonical = canonical_value(&value, &this);
            for style in [Style::Compact, Style::Indented] {
                let text = write_value(&value, &this, style);
                let again = read_value(text.as_bytes(), TYPED_JSON_LIMITS, &this);
                assert!(
                    again.as_ref() == Ok(&value),
                    "a value read back differently once written out"
                );
            }
            let again = read_value(canonical.as_bytes(), TYPED_JSON_LIMITS, &this);
            match again {
                Ok(again) => assert!(
                    canonical_value(&again, &this) == canonical,
                    "a value's canonical form changed once read back"
                ),
                Err(_) => {
                    super::unreachable_in_harness("a value's canonical form does not read back")
                }
            }
            Outcome::Accepted
        }
        Err(refusal) => {
            check_refusal(data, &refusal);
            Outcome::Refused
        }
    }
}

/// A Typed JSON file and Typed JSON Lines (JOB-041), the same bytes given to both readers, as a
/// file chosen by the user is read: one byte-order mark at the start skipped.
///
/// Holds: a refusal has a stable code and a place, or a line, of the input; what either reader
/// accepts is within the limits, and written out again in its own form reads back equal.
pub fn typed_json_file(data: &[u8]) -> Outcome {
    let this = this();
    let file = match read_file(data, TYPED_JSON_LIMITS, &this) {
        Ok(file) => {
            check_accepted(data);
            for style in [Style::Compact, Style::Indented] {
                let text = write_file(&file, &this, style);
                assert!(
                    read_file(text.as_bytes(), TYPED_JSON_LIMITS, &this).as_ref() == Ok(&file),
                    "a file read back differently once written out"
                );
            }
            true
        }
        Err(refusal) => {
            check_refusal(data, &refusal);
            false
        }
    };
    let lines = match read_lines(data, TYPED_JSON_LIMITS, &this) {
        Ok((header, documents)) => {
            check_accepted(data);
            let text = write_lines(&header, &documents, &this);
            assert!(
                read_lines(text.as_bytes(), TYPED_JSON_LIMITS, &this) == Ok((header, documents)),
                "Typed JSON Lines read back differently once written out"
            );
            true
        }
        Err(refusal) => {
            check_refusal(data, &refusal);
            false
        }
    };
    Outcome::of(file || lines)
}

/// Firestore's paths and names (FS-007, FS-084, KC-480, KC-517): the text given to the readers
/// of a path of any kind, of a document, of a collection, of a field, and of a document's full
/// resource name, as the user types them and the REST API answers them.
///
/// Holds: a refusal names a rule and a place within the text; what is read is within its
/// limits, and formatted reads back equal.
pub fn firestore_paths(data: &[u8]) -> Outcome {
    let Ok(text) = std::str::from_utf8(data) else {
        return Outcome::Refused;
    };
    let segments = text.split('/').count();
    let mut accepted = false;
    match AnyPath::parse(text) {
        Ok(path) => {
            assert!(
                path.format() == text,
                "a path is not written as it was read"
            );
            assert!(
                AnyPath::parse(&path.format()) == Ok(path),
                "a path read back differently"
            );
            accepted = true;
        }
        Err(error) => assert!(
            error.segment >= 1 && error.segment <= segments,
            "a path's refusal names no segment of it"
        ),
    }
    if let Ok(path) = DocumentPath::parse(text) {
        assert!(
            path.segments().len() % 2 == 0,
            "a document path of odd length"
        );
        assert!(
            DocumentPath::parse(&path.format()) == Ok(path),
            "a document path read back differently"
        );
        accepted = true;
    }
    if let Ok(path) = CollectionPath::parse(text) {
        assert!(
            path.segments().len() % 2 == 1,
            "a collection path of even length"
        );
        assert!(
            CollectionPath::parse(&path.format()) == Ok(path),
            "a collection path read back differently"
        );
        accepted = true;
    }
    match FieldPath::parse(text) {
        Ok(path) => {
            assert!(
                path.byte_len() <= MAX_FIELD_PATH_BYTES,
                "a field path above its limit was read"
            );
            assert!(
                FieldPath::parse(&path.format()) == Ok(path),
                "a field path read back differently"
            );
            accepted = true;
        }
        Err(error) => {
            let characters = text.chars().count();
            assert!(
                error.at >= 1 && error.at <= characters.saturating_add(1),
                "a field path's refusal is placed outside the text"
            );
        }
    }
    if let Some((database, path)) = DatabaseName::split_document_name(text) {
        let name = database.resource_name(&path.to_any());
        assert!(
            DatabaseName::split_document_name(&name) == Some((database, path)),
            "a document's full name read back differently"
        );
        accepted = true;
    }
    Outcome::of(accepted)
}

/// Checks the refusal of an editor's text: `InvalidInput` with a stable code.
fn check_text_refusal(error: &typed_json::text::TextError) {
    let error = error.to_error();
    check_code(&error);
    assert!(
        matches!(
            error.code().as_str(),
            "firestore.value_text_invalid" | "firestore.value_out_of_range"
        ),
        "an editor's text was refused with another code"
    );
}

/// The text each typed editor reads (FS-081, FS-085): a boolean, an integer, a double, a
/// timestamp, a reference, a geopoint, bytes in base64 and in hexadecimal, and RFC 3339 as
/// Firestore's REST API writes a time. The text is given to every reader.
///
/// Holds: a refusal is an error with a stable code; what a reader takes, its editor writes as
/// text that reads back to an equal value (JOB-040's equality for doubles).
pub fn firestore_value_text(data: &[u8]) -> Outcome {
    use typed_json::text::{
        format_boolean, format_bytes, format_bytes_hex, format_double, format_geopoint,
        format_integer, format_reference, format_timestamp, parse_boolean, parse_bytes,
        parse_bytes_hex, parse_double, parse_geopoint, parse_integer, parse_reference,
        parse_timestamp,
    };
    let Ok(text) = std::str::from_utf8(data) else {
        return Outcome::Refused;
    };
    let this = this();
    let mut accepted = false;
    let mut took = |taken: bool| accepted |= taken;
    match parse_boolean(text) {
        Ok(value) => {
            assert!(
                parse_boolean(&format_boolean(value)) == Ok(value),
                "a boolean read back differently"
            );
            took(true);
        }
        Err(error) => check_text_refusal(&error),
    }
    match parse_integer(text) {
        Ok(value) => {
            assert!(
                parse_integer(&format_integer(value)) == Ok(value),
                "an integer read back differently"
            );
            took(true);
        }
        Err(error) => check_text_refusal(&error),
    }
    match parse_double(text) {
        Ok(value) => {
            assert!(
                parse_double(&format_double(value)).is_ok_and(|again| same_double(again, value)),
                "a double read back differently"
            );
            took(true);
        }
        Err(error) => check_text_refusal(&error),
    }
    match parse_timestamp(text) {
        Ok(value) => {
            assert!(
                parse_timestamp(&format_timestamp(value)) == Ok(value),
                "a timestamp read back differently"
            );
            took(true);
        }
        Err(error) => check_text_refusal(&error),
    }
    match parse_reference(text, &this) {
        Ok(value) => {
            assert!(
                parse_reference(&format_reference(&value, &this), &this).as_ref() == Ok(&value),
                "a reference read back differently"
            );
            took(true);
        }
        Err(error) => check_text_refusal(&error),
    }
    match parse_geopoint(text) {
        Ok(value) => {
            assert!(
                parse_geopoint(&format_geopoint(value)) == Ok(value),
                "a geopoint read back differently"
            );
            took(true);
        }
        Err(error) => check_text_refusal(&error),
    }
    match parse_bytes(text) {
        Ok(value) => {
            assert!(
                parse_bytes(&format_bytes(&value)).as_ref() == Ok(&value),
                "bytes in base64 read back differently"
            );
            took(true);
        }
        Err(error) => check_text_refusal(&error),
    }
    match parse_bytes_hex(text) {
        Ok(value) => {
            assert!(
                parse_bytes_hex(&format_bytes_hex(&value)).as_ref() == Ok(&value),
                "bytes in hexadecimal read back differently"
            );
            took(true);
        }
        Err(error) => check_text_refusal(&error),
    }
    if let Ok(value) = Timestamp::parse_rfc3339(text) {
        assert!(
            Timestamp::parse_rfc3339(&value.format_rfc3339()) == Ok(value),
            "a time read back differently"
        );
        took(true);
    }
    Outcome::of(accepted)
}

/// Checks the refusal of a query text: a stable code; `too_large` exactly when the text is above
/// 1 MiB; a place within the text where the refusal names one.
fn check_query_refusal(input: &[u8], refusal: &QueryTextError) {
    assert_eq!(
        matches!(refusal, QueryTextError::Read(ReadError::TooLarge)),
        input.len() > MAX_QUERY_BYTES,
        "a query text was refused as too large exactly when it is above its limit"
    );
    let error = refusal.to_error();
    check_code(&error);
    assert!(
        matches!(
            error.code().as_str(),
            "queries.paste_invalid" | "queries.version_newer"
        ),
        "a query text was refused with another code"
    );
    super::check_located_if_placed(input, &error);
}

/// Checks a query read from `input`: the text was within its limits, and the query JSON written
/// from it, compact and indented, reads back as the same query (FS-303). A paste may gain a level
/// or some length when it is written as query JSON, and then pass the reader's limits: such a query
/// must be one the check before sending refuses, so that it is never saved.
fn check_query_read(input: &[u8], query: &Query) {
    check_within(input, MAX_QUERY_BYTES, MAX_QUERY_DEPTH);
    for style in [Style::Compact, Style::Indented] {
        let text = write_query(query, style);
        match read_query(text.as_bytes()) {
            Ok(again) => assert!(
                again == *query,
                "a query read back differently once written out as query JSON"
            ),
            Err(QueryTextError::Read(ReadError::TooLarge | ReadError::TooDeep(_))) => assert!(
                check_query(query, Edition::Enterprise).is_err(),
                "a query whose query JSON is beyond its limits passed the check before sending"
            ),
            Err(_) => super::unreachable_in_harness("query JSON that FireCraft wrote is refused"),
        }
    }
}

/// FireCraft's query JSON (FS-303), as a file, a history entry or a saved query gives it.
///
/// Holds: a refusal has a stable code and a place in the text where it names one; what is read
/// was within 1 MiB and 64 levels, and written out again reads back equal, or is refused by the
/// check before sending when it no longer fits those limits.
pub fn firestore_query_json(data: &[u8]) -> Outcome {
    match read_query(data) {
        Ok(query) => {
            check_query_read(data, &query);
            Outcome::Accepted
        }
        Err(refusal) => {
            check_query_refusal(data, &refusal);
            Outcome::Refused
        }
    }
}

/// A query the user pasted (FS-210): the query JSON, a REST `structuredQuery` alone, or a
/// `runQuery` body with its `parent`, read on the harnesses' database.
///
/// Holds: as [`firestore_query_json`]; what is read, and passes the check before sending, becomes
/// query JSON that reads back as the same query, so that the paste can be saved.
pub fn firestore_pasted_query(data: &[u8]) -> Outcome {
    match read_pasted(data, &this()) {
        Ok(query) => {
            check_query_read(data, &query);
            Outcome::Accepted
        }
        Err(refusal) => {
            check_query_refusal(data, &refusal);
            Outcome::Refused
        }
    }
}
