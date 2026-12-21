//! The settings of saved data (LOC-044): how long each family of M2 is kept (LOC-032, PRD-051),
//! whether undo snapshots are captured and within which limits (JOB-130, JOB-136), and the size
//! the store is kept under (LOC-033).
//!
//! Each is declared here once, with its key, default and range, and reaches the table of
//! settings, `settings.get`, `settings.set` and the settings file through the few lines of
//! [`super`] that name this module. `undo.capture_mib` is at most half of
//! `store.size_limit_mib`: a value of either that breaks this is refused with
//! `settings.invalid_value`, and so is an import that would break it (LOC-044).
//!
//! A change of a retention period, turning `undo.capture` off, and lowering `undo.capture_items`,
//! `undo.capture_mib` or `store.size_limit_mib` is listed for confirmation in an import
//! (SEC-065), through the `weakens` column of the table.

use firecraft_model::{Error, StaticText, text};
use firecraft_store::retention::Policy;
use serde_json::Value;

use super::{Section, Setting, TimeZone, Weakens, invalid, read};

/// One numeric setting of saved data: its key, default and range.
struct Limit {
    key: &'static str,
    default: u32,
    min: u32,
    max: u32,
}

const LIMITS: [Limit; 9] = [
    limit("retention.query_history_days", 30, 1, 365),
    limit("retention.query_history_items", 100, 10, 1000),
    limit("retention.known_names_days", 30, 1, 365),
    limit("retention.activity_days", 30, 1, 365),
    limit("retention.activity_mib", 500, 10, 10_000),
    limit("retention.usage_history_days", 30, 1, 365),
    limit("undo.capture_items", 500, 1, 10_000),
    limit("undo.capture_mib", 32, 1, 1024),
    limit("store.size_limit_mib", 1024, 64, 1_048_576),
];

const fn limit(key: &'static str, default: u32, min: u32, max: u32) -> Limit {
    Limit {
        key,
        default,
        min,
        max,
    }
}

/// `undo.capture` (JOB-136).
const CAPTURE: &str = "undo.capture";

/// The rows of the table of settings for saved data, shown in Settings → Data, in its order.
/// `undo.capture_mib` comes before `store.size_limit_mib`, so that a reset, which sets each
/// setting in this order, never passes through a pair the rule refuses.
pub(super) const ROWS: [Setting; 10] = [
    row("retention.query_history_days", changed),
    row("retention.query_history_items", changed),
    row("retention.known_names_days", changed),
    row("retention.activity_days", changed),
    row("retention.activity_mib", changed),
    row("retention.usage_history_days", changed),
    row(CAPTURE, turned_off),
    row("undo.capture_items", lowered),
    row("undo.capture_mib", lowered),
    row("store.size_limit_mib", lowered),
];

const fn row(key: &'static str, weakens: Weakens) -> Setting {
    Setting {
        key,
        section: Section::Data,
        weakens: Some(weakens),
        device_local: false,
    }
}

/// A retention period changed either way: a shorter one deletes saved data (LOC-044), a longer
/// one keeps it longer (SEC-065 names retention periods).
fn changed(from: &Value, to: &Value) -> bool {
    from != to
}

/// Capture turned off (SEC-065, JOB-136).
fn turned_off(from: &Value, to: &Value) -> bool {
    from.as_bool() == Some(true) && to.as_bool() == Some(false)
}

/// A limit lowered (SEC-065).
fn lowered(from: &Value, to: &Value) -> bool {
    matches!((from.as_u64(), to.as_u64()), (Some(from), Some(to)) if to < from)
}

/// The values of the settings of saved data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataSettings {
    /// The values of [`LIMITS`], in its order.
    limits: [u32; 9],
    /// `undo.capture`.
    capture: bool,
}

impl Default for DataSettings {
    fn default() -> Self {
        Self {
            limits: LIMITS.map(|limit| limit.default),
            capture: true,
        }
    }
}

fn index(key: &str) -> Option<usize> {
    LIMITS.iter().position(|limit| limit.key == key)
}

/// Whether `key` is a setting of saved data.
pub(super) fn owns(key: &str) -> bool {
    key == CAPTURE || index(key).is_some()
}

/// The key as static text, for the fact of an error.
pub(super) fn key_text(key: &str) -> Option<StaticText> {
    Some(match key {
        "retention.query_history_days" => text!("retention.query_history_days"),
        "retention.query_history_items" => text!("retention.query_history_items"),
        "retention.known_names_days" => text!("retention.known_names_days"),
        "retention.activity_days" => text!("retention.activity_days"),
        "retention.activity_mib" => text!("retention.activity_mib"),
        "retention.usage_history_days" => text!("retention.usage_history_days"),
        "undo.capture" => text!("undo.capture"),
        "undo.capture_items" => text!("undo.capture_items"),
        "undo.capture_mib" => text!("undo.capture_mib"),
        "store.size_limit_mib" => text!("store.size_limit_mib"),
        _ => return None,
    })
}

/// The JSON Schema of the value of `key`, a setting of saved data.
pub(super) fn value_schema(key: &str) -> Value {
    match index(key).and_then(|index| LIMITS.get(index)) {
        Some(limit) => {
            serde_json::json!({ "type": "integer", "minimum": limit.min, "maximum": limit.max })
        }
        None => serde_json::json!({ "type": "boolean" }),
    }
}

/// The key of the row of `key`, as `'static`, for an error's fact.
fn static_key(key: &str) -> &'static str {
    ROWS.iter()
        .find(|row| row.key == key)
        .map_or("unknown", |row| row.key)
}

impl DataSettings {
    /// The value of `key`, a setting of saved data.
    pub(super) fn get(&self, key: &str) -> Option<Value> {
        if key == CAPTURE {
            return Some(Value::from(self.capture));
        }
        let value = self.limits.get(index(key)?)?;
        Some(Value::from(*value))
    }

    /// Sets `key`, a setting of saved data, to `value` within its range, without the rule that
    /// joins two of them ([`DataSettings::together`]).
    pub(super) fn set(&mut self, key: &str, value: &Value) -> Result<(), Error> {
        let key = static_key(key);
        if key == CAPTURE {
            self.capture = read(key, value)?;
            return Ok(());
        }
        let (Some(index), number) = (index(key), read::<u32>(key, value)?) else {
            return Err(invalid(key));
        };
        let (Some(limit), Some(slot)) = (LIMITS.get(index), self.limits.get_mut(index)) else {
            return Err(invalid(key));
        };
        if number < limit.min || number > limit.max {
            return Err(invalid(key));
        }
        *slot = number;
        Ok(())
    }

    fn value(&self, key: &str) -> u32 {
        index(key)
            .and_then(|index| self.limits.get(index))
            .copied()
            .unwrap_or(0)
    }

    /// Checks that `undo.capture_mib` is at most half of `store.size_limit_mib` (LOC-044). The
    /// error names `key` when it is one of the two, and `undo.capture_mib` otherwise.
    pub(super) fn together(&self, key: &str) -> Result<(), Error> {
        let capture = u64::from(self.value("undo.capture_mib"));
        let size = u64::from(self.value("store.size_limit_mib"));
        if capture.saturating_mul(2) <= size {
            return Ok(());
        }
        let named = if key == "store.size_limit_mib" {
            "store.size_limit_mib"
        } else {
            "undo.capture_mib"
        };
        Err(invalid(named))
    }

    /// Whether undo snapshots are captured (JOB-136).
    #[must_use]
    pub const fn capture(&self) -> bool {
        self.capture
    }

    /// The limits of one capture: items and MiB (JOB-130).
    #[must_use]
    pub fn capture_limits(&self) -> (u32, u32) {
        (
            self.value("undo.capture_items"),
            self.value("undo.capture_mib"),
        )
    }

    /// What a retention pass follows under these settings, in `time_zone` (LOC-032, LOC-033).
    /// The engine does not know the offset of the system's time zone, so that a day of usage
    /// history is then kept until the earliest time zone has left it (PRD-051).
    #[must_use]
    pub fn policy(&self, time_zone: TimeZone) -> Policy {
        Policy {
            query_history_days: self.value("retention.query_history_days"),
            query_history_items: self.value("retention.query_history_items"),
            known_names_days: self.value("retention.known_names_days"),
            activity_days: self.value("retention.activity_days"),
            activity_mib: self.value("retention.activity_mib"),
            usage_history_days: self.value("retention.usage_history_days"),
            size_limit_mib: self.value("store.size_limit_mib"),
            offset_minutes: match time_zone {
                TimeZone::Utc => Some(0),
                TimeZone::System => None,
            },
        }
    }
}
