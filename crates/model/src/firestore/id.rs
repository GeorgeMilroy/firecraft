//! Document, collection and database IDs: their rules, and the generated document ID.

use crate::error::{Category, Error};
use crate::literal::StaticText;

use super::field::is_reserved_name;
use super::limits::MAX_NAME_BYTES;

/// The rule of KC-517 (and FS-080) that a document or collection ID breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IdRule {
    /// The ID is empty.
    Empty,
    /// More than 1,500 bytes of UTF-8.
    TooLong,
    /// The ID holds a `/`.
    Slash,
    /// The ID is exactly `.`.
    Dot,
    /// The ID is exactly `..`.
    DotDot,
    /// The ID matches `__.*__`, which Firestore reserves.
    Reserved,
}

impl IdRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::Empty => crate::text!("id_empty"),
            Self::TooLong => crate::text!("id_too_long"),
            Self::Slash => crate::text!("id_slash"),
            Self::Dot => crate::text!("id_dot"),
            Self::DotDot => crate::text!("id_dot_dot"),
            Self::Reserved => crate::text!("id_reserved"),
        }
    }
}

/// Checks a document or collection ID against KC-517: not empty, at most 1,500 bytes of UTF-8,
/// no `/`, not `.` or `..`, not matching `__.*__`. The first rule broken, in that order.
///
/// IDs of the form `__id[0-9]+__` that a Datastore import creates (KC-482) are refused here as
/// any other reserved ID: FireCraft never writes one. A path read from the server is not
/// checked (see [`DocumentPath::from_segments`](super::DocumentPath::from_segments)).
///
/// # Errors
///
/// The [`IdRule`] broken.
pub fn check_id(id: &str) -> Result<(), IdRule> {
    if id.is_empty() {
        Err(IdRule::Empty)
    } else if id.len() > MAX_NAME_BYTES {
        Err(IdRule::TooLong)
    } else if id.contains('/') {
        Err(IdRule::Slash)
    } else if id == "." {
        Err(IdRule::Dot)
    } else if id == ".." {
        Err(IdRule::DotDot)
    } else if is_reserved_name(id) {
        Err(IdRule::Reserved)
    } else {
        Ok(())
    }
}

/// The rule of KC-522 that a database ID breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DatabaseIdRule {
    /// Fewer than 4 or more than 63 characters.
    Length,
    /// A character other than a lower-case letter, a digit or a hyphen.
    Character,
    /// Does not start with a letter.
    Start,
    /// Does not end with a letter or a digit.
    End,
    /// Has the shape of a UUID.
    Uuid,
}

impl DatabaseIdRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::Length => crate::text!("database_id_length"),
            Self::Character => crate::text!("database_id_character"),
            Self::Start => crate::text!("database_id_start"),
            Self::End => crate::text!("database_id_end"),
            Self::Uuid => crate::text!("database_id_uuid"),
        }
    }
}

/// The ID of the database every project may have.
pub const DEFAULT_DATABASE_ID: &str = "(default)";

/// Checks a database ID against KC-522: `(default)`, or 4 to 63 lower-case letters, digits and
/// hyphens that start with a letter, end with a letter or a digit, and do not have the shape of
/// a UUID (8-4-4-4-12 hexadecimal digits, the one reading of "resemble" the register gives
/// room for).
///
/// # Errors
///
/// The [`DatabaseIdRule`] broken.
pub fn check_database_id(id: &str) -> Result<(), DatabaseIdRule> {
    if id == DEFAULT_DATABASE_ID {
        return Ok(());
    }
    if !(4..=63).contains(&id.len()) {
        return Err(DatabaseIdRule::Length);
    }
    if !id
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(DatabaseIdRule::Character);
    }
    if !id
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase())
    {
        return Err(DatabaseIdRule::Start);
    }
    if !id.bytes().last().is_some_and(|byte| byte != b'-') {
        return Err(DatabaseIdRule::End);
    }
    let groups: Vec<&str> = id.split('-').collect();
    let uuid = groups.iter().map(|group| group.len()).eq([8, 4, 4, 4, 12])
        && groups
            .iter()
            .all(|group| group.bytes().all(|byte| byte.is_ascii_hexdigit()));
    if uuid {
        return Err(DatabaseIdRule::Uuid);
    }
    Ok(())
}

/// The characters of a generated document ID (FS-080): `A`–`Z`, `a`–`z`, `0`–`9`.
pub const GENERATED_ID_ALPHABET: &[u8; 62] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// The length of a generated document ID (FS-080).
pub const GENERATED_ID_LENGTH: usize = 20;

/// The bytes kept: below 248, the largest multiple of 62 that a byte holds, so that each of the
/// 62 characters is drawn from exactly four byte values and every character is equally likely.
const ACCEPTED_BELOW: u8 = 248;

/// The most times the source is asked for bytes. Each byte is refused with probability 8/256,
/// so a working source finishes in the first fill all but never; only a broken one that returns
/// refused bytes over and over reaches this bound.
const MAX_FILLS: usize = 16;

/// A document ID of FS-080: 20 characters drawn uniformly from [`GENERATED_ID_ALPHABET`] by
/// rejection sampling of the bytes `fill` writes (the `Random` port's `fill`): a byte below 248
/// gives the character at its value modulo 62, a byte of 248 or more is dropped.
///
/// # Errors
///
/// The error of `fill`; or, when the source gave too few bytes below 248 in 16 fills of 32
/// bytes, `Internal` with `firestore.generated_id_failed`.
pub fn generate_document_id(
    mut fill: impl FnMut(&mut [u8]) -> Result<(), Error>,
) -> Result<String, Error> {
    let mut id = String::with_capacity(GENERATED_ID_LENGTH);
    let mut buffer = [0_u8; 32];
    for _ in 0..MAX_FILLS {
        fill(&mut buffer)?;
        for byte in buffer {
            if id.len() == GENERATED_ID_LENGTH {
                return Ok(id);
            }
            if byte < ACCEPTED_BELOW
                && let Some(character) = GENERATED_ID_ALPHABET.get(usize::from(byte % 62))
            {
                id.push(char::from(*character));
            }
        }
        if id.len() == GENERATED_ID_LENGTH {
            return Ok(id);
        }
    }
    Err(Error::new(
        Category::Internal,
        crate::error_code!("firestore.generated_id_failed"),
    ))
}
