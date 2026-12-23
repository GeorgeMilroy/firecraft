//! What an invocation confirms: the texts of SEC-124, and the changes the user was shown when they
//! were asked (SEC-131).

use firecraft_model::Error;
use serde_json::Value;

use crate::commands::connections::edit::CheckCredentialOutput;
use crate::connections::view::Tag;
use crate::dispatch::Options;
use crate::local::retention::RetentionReport;
use crate::settings::SettingChange;

/// One change that weakens a protection, as a confirmation states it (SEC-131, SEC-065): what
/// changes, and its value before and after. Two are equal only when all three are.
#[derive(Clone, PartialEq, Eq)]
pub struct StatedChange {
    what: String,
    before: Value,
    after: Value,
}

impl StatedChange {
    /// A connection's environment tag.
    #[must_use]
    pub fn environment(before: Tag, after: Tag) -> Self {
        let value = |tag| serde_json::to_value(tag).unwrap_or_default();
        Self {
            what: "environment".to_owned(),
            before: value(before),
            after: value(after),
        }
    }

    /// A connection's read-only state.
    #[must_use]
    pub fn read_only(before: bool, after: bool) -> Self {
        Self {
            what: "read_only".to_owned(),
            before: before.into(),
            after: after.into(),
        }
    }

    /// A setting.
    #[must_use]
    pub fn setting(change: &SettingChange) -> Self {
        Self {
            what: change.key.to_owned(),
            before: change.from.clone(),
            after: change.to.clone(),
        }
    }

    /// A change of a connection that an import confirms with `key` (SEC-065).
    #[must_use]
    pub fn imported(key: &str, before: &Value, after: &Value) -> Self {
        Self {
            what: key.to_owned(),
            before: before.clone(),
            after: after.clone(),
        }
    }

    /// Replacing a connection's credential (CON-101): every fact the question shows, as
    /// `connections.check_credential` gives them. That is how the connection signs in now, the
    /// account and the label of its credential and of the new one, and how the two compare.
    #[must_use]
    pub fn credential(checked: &CheckCredentialOutput) -> Self {
        let value = |shown| serde_json::to_value(shown).unwrap_or_default();
        Self {
            what: "credential".to_owned(),
            before: serde_json::json!({
                "method": checked.old_method, "principal": value(&checked.old),
            }),
            after: serde_json::json!({
                "principal": value(&checked.new), "principals": checked.principals,
            }),
        }
    }

    /// Removing the web passphrase (SEC-130): the credentials that go with it, those of the
    /// connections `connections` by ID and `unnamed` more, as `vault.status` gives them.
    #[must_use]
    pub fn passphrase_removed(connections: &[String], unnamed: u64) -> Self {
        Self {
            what: "passphrase".to_owned(),
            before: serde_json::json!({ "connections": connections, "unnamed": unnamed }),
            after: Value::Null,
        }
    }

    /// Clearing a kind of saved data: everything its question says it removes, as the engine's
    /// refusal `question` gives it (SEC-124, LOC-044). The records a setting's default lets go
    /// are among it, by family.
    #[must_use]
    pub fn cleared(question: &Error) -> Self {
        // These say how to answer the question, not what it removes.
        const ASKED: [&str; 4] = ["confirm", "confirm_with", "given", "outdated"];
        let removed: serde_json::Map<String, Value> = question
            .facts()
            .iter()
            .filter(|fact| !ASKED.contains(&fact.name.as_str()))
            .map(|fact| (fact.name.as_str().to_owned(), fact.value.to_string().into()))
            .collect();
        Self {
            what: "cleared".to_owned(),
            before: removed.into(),
            after: Value::Null,
        }
    }

    /// What the retention pass that follows a change deletes, by family (LOC-044).
    #[must_use]
    pub(crate) fn deleted(report: &RetentionReport) -> Self {
        let families: serde_json::Map<String, Value> = report
            .facts()
            .into_iter()
            .map(|(name, records)| (name.as_str().to_owned(), records.to_string().into()))
            .collect();
        Self {
            what: "deleted".to_owned(),
            before: serde_json::json!({ "families": families, "copy": report.copy_removed }),
            after: Value::Null,
        }
    }
}

/// The values can name an account (SEC-041): only what changes is shown.
impl std::fmt::Debug for StatedChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatedChange")
            .field("what", &self.what)
            .finish_non_exhaustive()
    }
}

/// What an invocation confirms. The CLI and automation clients give the texts alone; the
/// interface also says which changes the user was shown, so that a confirmation of one change
/// never confirms another that took its place meanwhile (SEC-131).
#[derive(Clone, Default, PartialEq)]
pub struct Given {
    texts: Vec<String>,
    shown: Option<Vec<StatedChange>>,
}

impl Given {
    /// The confirmation with `texts` of exactly the changes `shown`, in the order the engine
    /// states them: a connection's environment tag before its read-only state, and settings in the
    /// order of their keys.
    #[must_use]
    pub const fn of(texts: Vec<String>, shown: Vec<StatedChange>) -> Self {
        Self {
            texts,
            shown: Some(shown),
        }
    }

    /// The texts.
    #[must_use]
    pub fn texts(&self) -> &[String] {
        &self.texts
    }

    /// The same without the text at `index`, which answered something else.
    pub(crate) fn without(&self, index: usize) -> Self {
        let mut given = self.clone();
        if index < given.texts.len() {
            given.texts.remove(index);
        }
        given
    }

    /// The changes the user was shown; `None` when the caller did not say.
    #[must_use]
    pub fn shown(&self) -> Option<&[StatedChange]> {
        self.shown.as_deref()
    }
}

impl From<Vec<String>> for Given {
    fn from(texts: Vec<String>) -> Self {
        Self { texts, shown: None }
    }
}

impl From<Options> for Given {
    fn from(options: Options) -> Self {
        Self::from(options.confirm.into_iter().collect::<Vec<_>>())
    }
}

/// The texts can be a connection's name, which is the user's (SEC-041).
impl std::fmt::Debug for Given {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Given")
            .field("texts", &self.texts.len())
            .field("shown", &self.shown)
            .finish()
    }
}
