//! The byte layout of the store, fixed by ADR-0013 and the rows LOC-011, LOC-012, LOC-060,
//! LOC-063 and LOC-064: the envelope of a stored record, its associated data, the store keys, and
//! the encodings of the store's own records.
//!
//! Everything here is a pure function of its arguments, so that a reader can compute by hand
//! what the store writes. Changing any of it changes the envelope version or the store format
//! version (LOC-019), and needs a migration (LOC-021).

use firecraft_ports::Table;
use firecraft_ports::keys::{NONCE_LEN, TAG_LEN};

/// The envelope version of a record written by this layout: its first byte (LOC-060).
pub const ENVELOPE_VERSION: u8 = 1;

/// How much longer a stored record is than its plaintext: the version byte, the nonce and the
/// tag, 29 bytes (LOC-060).
pub const ENVELOPE_OVERHEAD: usize = 1 + NONCE_LEN + TAG_LEN;

/// The store format version this build writes, and the newest it reads, held by
/// `_meta/g<m>/format` (LOC-064): 2, which adds the record `_meta/g<m>/highest/<family id>`
/// (LOC-072, ADR-0017, ADR-0018).
pub const STORE_FORMAT: u32 = 2;

/// The store format version of ADR-0013, which M1 builds wrote: this build reads it and brings
/// it to [`STORE_FORMAT`] before it writes anything else (LOC-072, ADR-0018).
pub const FIRST_STORE_FORMAT: u32 = 1;

/// The step in which seal counts are reserved (LOC-012).
pub const COUNT_STEP: u64 = 4096;

/// The count a key's reserved seals must never reach: 2^31 (LOC-012, LOC-061).
pub const COUNT_BOUND: u64 = 1 << 31;

/// The family identifier in the associated data of the store's own records, which the grammar of
/// LOC-020 cannot produce (LOC-064).
pub const META_FAMILY: &str = "_meta";

/// The schema version in the associated data of the store's own records (LOC-064).
pub const META_SCHEMA: u32 = 1;

/// The one table of the `KvStore` port that holds every record, the store's own included
/// (LOC-063).
pub const RECORDS: Table = Table::new("records");

/// The prefix of every key of the store's own records, before the meta generation (LOC-064).
pub const META_KEY_PREFIX: &str = "_meta/g";

/// The associated data of a record (LOC-011): four parts, each preceded by its length in bytes as
/// a 32-bit unsigned big-endian integer: the envelope version, the family identifier, the store
/// key and the schema version (itself 32-bit big-endian).
#[must_use]
pub fn associated_data(family: &str, store_key: &str, schema_version: u32) -> Vec<u8> {
    let parts: [&[u8]; 4] = [
        &[ENVELOPE_VERSION],
        family.as_bytes(),
        store_key.as_bytes(),
        &schema_version.to_be_bytes(),
    ];
    let mut data = Vec::new();
    for part in parts {
        // A family identifier or store key longer than 2^32 - 1 bytes cannot be made by this
        // crate: both are built from short identifiers and fixed-length suffixes.
        let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
        data.extend_from_slice(&length.to_be_bytes());
        data.extend_from_slice(part);
    }
    data
}

/// The stored form of a record (LOC-060): the envelope version, the nonce, then what
/// `KeyProtector::seal` returned, the ciphertext followed by the tag.
#[must_use]
pub fn envelope(nonce: &[u8; NONCE_LEN], sealed: &[u8]) -> Vec<u8> {
    let mut record = Vec::with_capacity(
        1_usize
            .saturating_add(NONCE_LEN)
            .saturating_add(sealed.len()),
    );
    record.push(ENVELOPE_VERSION);
    record.extend_from_slice(nonce);
    record.extend_from_slice(sealed);
    record
}

/// What the first bytes of a stored record say about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Envelope<'a> {
    /// A version 1 record: its nonce, and the ciphertext followed by the tag.
    V1 {
        /// The nonce.
        nonce: [u8; NONCE_LEN],
        /// The ciphertext followed by the tag.
        sealed: &'a [u8],
    },
    /// A record whose first byte names an envelope this build does not know, which is never read
    /// as version 1 (LOC-060, LOC-023).
    Unknown,
    /// A version 1 record too short to hold a nonce and a tag: it cannot authenticate (LOC-015).
    Truncated,
}

/// Reads the envelope of a stored record without decrypting anything.
#[must_use]
pub fn parse_envelope(record: &[u8]) -> Envelope<'_> {
    match record.split_first() {
        Some((&ENVELOPE_VERSION, rest)) => match rest.split_first_chunk::<NONCE_LEN>() {
            Some((nonce, sealed)) if sealed.len() >= TAG_LEN => Envelope::V1 {
                nonce: *nonce,
                sealed,
            },
            _ => Envelope::Truncated,
        },
        Some(_) => Envelope::Unknown,
        None => Envelope::Truncated,
    }
}

/// The prefix of every store key of one generation of a family: `<family id>/g<generation>/`
/// (LOC-063).
#[must_use]
pub fn generation_prefix(family: &str, generation: u32) -> String {
    format!("{family}/g{generation}/")
}

/// The store key of a record found by its natural key: the generation prefix and the 64
/// lower-case hexadecimal digits of the keyed hash (LOC-063).
#[must_use]
pub fn hashed_key(family: &str, generation: u32, hash: &[u8; 32]) -> String {
    let mut key = generation_prefix(family, generation);
    for byte in hash {
        key.push_str(&format!("{byte:02x}"));
    }
    key
}

/// The natural key of several parts (spec 004, section 2): the parts in order, each as its bytes
/// preceded by its length in bytes as a 32-bit unsigned big-endian integer, so that no two sets
/// of parts give the same bytes. A part longer than `u32::MAX` bytes cannot be framed, and gives
/// `None`.
#[must_use]
pub fn natural_key(parts: &[&[u8]]) -> Option<Vec<u8>> {
    let mut key = Vec::new();
    for part in parts {
        let len = u32::try_from(part.len()).ok()?;
        key.extend_from_slice(&len.to_be_bytes());
        key.extend_from_slice(part);
    }
    Some(key)
}

/// The store key of a record of a family read in order: the generation prefix and the 16
/// lower-case hexadecimal digits of its sequence number, most significant first (LOC-063).
#[must_use]
pub fn ordered_key(family: &str, generation: u32, sequence: u64) -> String {
    format!("{}{sequence:016x}", generation_prefix(family, generation))
}

/// The sequence number of an ordered suffix: exactly 16 lower-case hexadecimal digits.
#[must_use]
pub fn parse_sequence(suffix: &str) -> Option<u64> {
    let digits = suffix.len() == 16
        && suffix
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if digits {
        u64::from_str_radix(suffix, 16).ok()
    } else {
        None
    }
}

/// The prefix of every own record of meta generation `meta`: `_meta/g<m>/` (LOC-064).
#[must_use]
pub fn meta_prefix(meta: u32) -> String {
    format!("{META_KEY_PREFIX}{meta}/")
}

/// One of the store's own records (LOC-064), by what it holds; its key depends on the meta
/// generation.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OwnRecord {
    /// `_meta/g<m>/format`: the store format version.
    Format,
    /// `_meta/g<m>/count`: the reserved seal count of the meta generation.
    Count,
    /// `_meta/g<m>/epoch`: the epoch of the browser tab that holds the store (ARC-045).
    Epoch,
    /// `_meta/g<m>/current/<family id>`: the family's live generation.
    Current(String),
    /// `_meta/g<m>/next/<family id>`: the generation a migration or rewrite is writing.
    Next(String),
    /// `_meta/g<m>/highest/<family id>`: the highest sequence number ever given in a family read
    /// in order, from store format 2 (LOC-072).
    Highest(String),
}

impl OwnRecord {
    /// The store key of this record under meta generation `meta`.
    #[must_use]
    pub fn key(&self, meta: u32) -> String {
        let prefix = meta_prefix(meta);
        match self {
            Self::Format => format!("{prefix}format"),
            Self::Count => format!("{prefix}count"),
            Self::Epoch => format!("{prefix}epoch"),
            Self::Current(family) => format!("{prefix}current/{family}"),
            Self::Next(family) => format!("{prefix}next/{family}"),
            Self::Highest(family) => format!("{prefix}highest/{family}"),
        }
    }
}

/// A generation number as the layout writes it: decimal, without leading zeros, from 1
/// (LOC-019, LOC-063).
#[must_use]
pub fn parse_generation(text: &str) -> Option<u32> {
    let canonical = !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && !text.starts_with('0');
    if canonical { text.parse().ok() } else { None }
}

/// What a store key names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreKey<'a> {
    /// An own record of meta generation `meta`: `record` is what follows `_meta/g<m>/`.
    Own {
        /// The meta generation.
        meta: u32,
        /// The rest of the key.
        record: &'a str,
    },
    /// A key that begins with `_meta/g` but has no generation the layout can write: a store
    /// this build must not open (LOC-023).
    MalformedOwn,
    /// A record of generation `generation` of the family `family`, with the suffix after the
    /// generation prefix.
    Family {
        /// The family identifier, as found: it may be one the build does not know.
        family: &'a str,
        /// The generation.
        generation: u32,
        /// The keyed hash or sequence number in hexadecimal.
        suffix: &'a str,
    },
    /// Anything else, which the store leaves alone.
    Other,
}

/// Reads a store key.
#[must_use]
pub fn parse_key(key: &[u8]) -> StoreKey<'_> {
    let Ok(key) = std::str::from_utf8(key) else {
        return StoreKey::Other;
    };
    if let Some(rest) = key.strip_prefix(META_KEY_PREFIX) {
        return match rest.split_once('/') {
            Some((generation, record)) => {
                parse_generation(generation).map_or(StoreKey::MalformedOwn, |meta| StoreKey::Own {
                    meta,
                    record,
                })
            }
            None => StoreKey::MalformedOwn,
        };
    }
    let mut parts = key.splitn(3, '/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(family), Some(generation), Some(suffix)) if crate::family::is_family_id(family) => {
            match generation.strip_prefix('g').and_then(parse_generation) {
                Some(generation) => StoreKey::Family {
                    family,
                    generation,
                    suffix,
                },
                None => StoreKey::Other,
            }
        }
        _ => StoreKey::Other,
    }
}

/// The record `_meta/g<m>/current/<f>` or `next/<f>` holds (LOC-064): a generation, that
/// generation's schema version and its reserved seal count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointer {
    /// The generation, from 1.
    pub generation: u32,
    /// The schema version of the generation's records, from 1.
    pub schema_version: u32,
    /// The reserved seal count of the generation's key.
    pub count: u64,
}

impl Pointer {
    /// The 16-byte plaintext: the three values, unsigned big-endian, in this order.
    #[must_use]
    pub fn encode(self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(16);
        bytes.extend_from_slice(&self.generation.to_be_bytes());
        bytes.extend_from_slice(&self.schema_version.to_be_bytes());
        bytes.extend_from_slice(&self.count.to_be_bytes());
        bytes
    }

    /// The pointer `bytes` hold, if they are 16 bytes with a generation and a schema version of
    /// at least 1.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (generation, rest) = bytes.split_first_chunk::<4>()?;
        let (schema_version, rest) = rest.split_first_chunk::<4>()?;
        let count: [u8; 8] = rest.try_into().ok()?;
        let pointer = Self {
            generation: u32::from_be_bytes(*generation),
            schema_version: u32::from_be_bytes(*schema_version),
            count: u64::from_be_bytes(count),
        };
        (pointer.generation >= 1 && pointer.schema_version >= 1).then_some(pointer)
    }
}

/// A 32-bit unsigned big-endian value of exactly 4 bytes.
#[must_use]
pub fn decode_u32(bytes: &[u8]) -> Option<u32> {
    bytes.try_into().ok().map(u32::from_be_bytes)
}

/// A 64-bit unsigned big-endian value of exactly 8 bytes.
#[must_use]
pub fn decode_u64(bytes: &[u8]) -> Option<u64> {
    bytes.try_into().ok().map(u64::from_be_bytes)
}

/// The smallest multiple of [`COUNT_STEP`] that covers `used` seals already made and `needed`
/// more (LOC-012), or `None` if it does not fit in 64 bits.
#[must_use]
pub fn reserve(used: u64, needed: u64) -> Option<u64> {
    let total = used.checked_add(needed)?;
    let steps = total.div_ceil(COUNT_STEP);
    steps.checked_mul(COUNT_STEP)
}

#[cfg(test)]
mod tests {
    use super::{
        COUNT_BOUND, ENVELOPE_OVERHEAD, Envelope, OwnRecord, Pointer, StoreKey, associated_data,
        envelope, hashed_key, ordered_key, parse_envelope, parse_generation, parse_key,
        parse_sequence, reserve,
    };
    use firecraft_testkit::covers;

    #[test]
    fn associated_data_is_four_length_framed_parts() {
        covers!("LOC-011");
        assert_eq!(
            associated_data("ab", "ab/g1/x", 2),
            [
                &[0, 0, 0, 1, 1][..],
                &[0, 0, 0, 2],
                b"ab",
                &[0, 0, 0, 7],
                b"ab/g1/x",
                &[0, 0, 0, 4],
                &[0, 0, 0, 2],
            ]
            .concat()
        );
        // The framing keeps apart inputs that a plain join would merge.
        assert_ne!(associated_data("ab", "c", 1), associated_data("a", "bc", 1));
    }

    #[test]
    fn the_envelope_is_version_nonce_ciphertext_and_tag() {
        covers!("LOC-060");
        let nonce = [7_u8; 12];
        let sealed = [9_u8; 20];
        let record = envelope(&nonce, &sealed);
        assert_eq!(record.len(), 4 + ENVELOPE_OVERHEAD);
        assert_eq!(record[0], 1);
        assert_eq!(&record[1..13], &nonce);
        assert_eq!(
            parse_envelope(&record),
            Envelope::V1 {
                nonce,
                sealed: &sealed
            }
        );
        // Another first byte is never read as version 1.
        let mut other = record.clone();
        other[0] = 2;
        assert_eq!(parse_envelope(&other), Envelope::Unknown);
        other[0] = 0;
        assert_eq!(parse_envelope(&other), Envelope::Unknown);
        assert_eq!(parse_envelope(&record[..28]), Envelope::Truncated);
        assert_eq!(parse_envelope(&[]), Envelope::Truncated);
        assert!(matches!(parse_envelope(&record[..29]), Envelope::V1 { .. }));
    }

    #[test]
    fn store_keys_follow_the_layout() {
        covers!("LOC-063");
        let hash: [u8; 32] =
            std::array::from_fn(|index| u8::try_from(index).unwrap().wrapping_mul(8));
        let key = hashed_key("connections", 12, &hash);
        assert_eq!(
            key,
            "connections/g12/0008101820283038404850586068707880889098a0a8b0b8c0c8d0d8e0e8f0f8"
        );
        assert_eq!(ordered_key("jobs", 1, 1), "jobs/g1/0000000000000001");
        assert_eq!(ordered_key("jobs", 1, u64::MAX), "jobs/g1/ffffffffffffffff");
        // Byte order is numeric order.
        assert!(ordered_key("jobs", 1, 9) < ordered_key("jobs", 1, 10));
        assert!(ordered_key("jobs", 1, 0xff) < ordered_key("jobs", 1, 0x100));
        assert_eq!(parse_sequence("000000000000000a"), Some(10));
        for bad in [
            "000000000000000A",
            "00000000000000a",
            "0000000000000000a",
            "-00000000000000a",
        ] {
            assert_eq!(parse_sequence(bad), None, "{bad}");
        }
        assert_eq!(
            parse_key(key.as_bytes()),
            StoreKey::Family {
                family: "connections",
                generation: 12,
                suffix: key.strip_prefix("connections/g12/").unwrap()
            }
        );
    }

    #[test]
    fn generations_are_decimal_without_leading_zeros_from_one() {
        covers!("LOC-063", "LOC-019");
        assert_eq!(parse_generation("1"), Some(1));
        assert_eq!(parse_generation("4294967295"), Some(u32::MAX));
        for bad in ["", "0", "01", "4294967296", "+1", "1a", " 1"] {
            assert_eq!(parse_generation(bad), None, "{bad:?}");
        }
        assert_eq!(parse_key(b"settings/g01/x"), StoreKey::Other);
        assert_eq!(parse_key(b"settings/g0/x"), StoreKey::Other);
        assert_eq!(parse_key(b"Settings/g1/x"), StoreKey::Other);
        assert_eq!(parse_key(b"settings/1/x"), StoreKey::Other);
        assert_eq!(parse_key(b"\xff/g1/x"), StoreKey::Other);
    }

    #[test]
    fn own_records_lie_under_their_meta_generation() {
        covers!("LOC-064", "LOC-072");
        assert_eq!(OwnRecord::Format.key(1), "_meta/g1/format");
        assert_eq!(OwnRecord::Count.key(2), "_meta/g2/count");
        assert_eq!(OwnRecord::Epoch.key(3), "_meta/g3/epoch");
        assert_eq!(
            OwnRecord::Current("settings".into()).key(10),
            "_meta/g10/current/settings"
        );
        assert_eq!(
            OwnRecord::Next("settings".into()).key(1),
            "_meta/g1/next/settings"
        );
        assert_eq!(
            OwnRecord::Highest("activity".into()).key(4),
            "_meta/g4/highest/activity"
        );
        assert_eq!(
            parse_key(b"_meta/g10/current/settings"),
            StoreKey::Own {
                meta: 10,
                record: "current/settings"
            }
        );
        for malformed in [
            &b"_meta/g/format"[..],
            b"_meta/g0/format",
            b"_meta/g01/count",
            b"_meta/gx",
        ] {
            assert_eq!(parse_key(malformed), StoreKey::MalformedOwn);
        }
        // `_meta` is not a family identifier, so nothing else can claim its keys.
        assert_eq!(parse_key(b"_meta/x/y"), StoreKey::Other);
    }

    #[test]
    fn a_pointer_is_sixteen_bytes_big_endian() {
        covers!("LOC-064");
        let pointer = Pointer {
            generation: 2,
            schema_version: 3,
            count: 8192,
        };
        assert_eq!(
            pointer.encode(),
            [0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0x20, 0]
        );
        assert_eq!(Pointer::decode(&pointer.encode()), Some(pointer));
        assert_eq!(Pointer::decode(&[0; 15]), None);
        assert_eq!(Pointer::decode(&[0; 17]), None);
        assert_eq!(Pointer::decode(&[0; 16]), None);
        // Generation 0 alone, or schema version 0 alone, is not a pointer the layout writes.
        let zero_generation = Pointer {
            generation: 0,
            ..pointer
        };
        assert_eq!(Pointer::decode(&zero_generation.encode()), None);
        let zero_schema = Pointer {
            schema_version: 0,
            ..pointer
        };
        assert_eq!(Pointer::decode(&zero_schema.encode()), None);
    }

    #[test]
    fn counts_are_reserved_in_whole_steps() {
        covers!("LOC-012");
        assert_eq!(reserve(0, 0), Some(0));
        assert_eq!(reserve(0, 1), Some(4096));
        assert_eq!(reserve(0, 2), Some(4096));
        assert_eq!(reserve(4096, 1), Some(8192));
        assert_eq!(reserve(4095, 1), Some(4096));
        assert_eq!(reserve(1, 8192), Some(12288));
        assert_eq!(reserve(u64::MAX, 1), None);
        assert_eq!(COUNT_BOUND % 4096, 0);
    }
}
