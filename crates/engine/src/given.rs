//! What an invocation confirms: the texts of SEC-124, and the changes the user was shown when they
//! were asked (SEC-131).

use firecraft_clients::EmulatorService;
use firecraft_model::Error;
use firecraft_store::records::{ConnectionRecord, Method};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::commands::connections::OldKey;
use crate::commands::connections::edit::CheckCredentialOutput;
use crate::connections::emulators::{AddressView, EmulatorView, addresses};
use crate::connections::view::{ConnectionView, MethodName, QuotaProject, ServiceName, Tag};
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

    /// Whether a connection counts documents by itself (FS-202).
    #[must_use]
    pub fn automatic_counts(before: bool, after: bool) -> Self {
        Self {
            what: "automatic_counts".to_owned(),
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
    /// account and the label of its credential and of the new one, how the two compare, and what
    /// becomes of the key it uses now.
    #[must_use]
    pub fn credential(checked: &CheckCredentialOutput) -> Self {
        let value = |shown| serde_json::to_value(shown).unwrap_or_default();
        Self {
            what: "credential".to_owned(),
            before: serde_json::json!({
                "method": checked.old_method, "principal": value(&checked.old),
                "key": checked.old_key,
                "claimed": checked.claimed.as_ref().map(|address| &address.details),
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

    /// Removing a credential with the connections `going` that use it (CON-109, CON-106): which they
    /// are, by ID, and the name of each, where it leads and its environment tag (SEC-051).
    #[must_use]
    pub fn removed_with_credential(going: &[Going]) -> Self {
        let connections: serde_json::Map<String, Value> = going
            .iter()
            .map(|one| (one.connection.clone(), one.stated()))
            .collect();
        Self {
            what: "connections_removed".to_owned(),
            before: connections.into(),
            after: Value::Null,
        }
    }

    /// Removing a connection (CON-054): what becomes of the service account key it uses, if it uses
    /// one, as [`OldKey::asked`] gives it.
    #[must_use]
    pub fn key_given_up(key: Option<&OldKey>) -> Self {
        Self {
            what: "key".to_owned(),
            before: serde_json::json!(key),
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

/// Where a connection leads: which project, and whether that is the real one or an emulator's, with
/// the address of its Firestore emulator. An import can turn a connection into another project's,
/// or an emulator's into a real one's, under the same ID (LOC-041), so the ID alone does not say
/// where what was read of it came from.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LeadsTo {
    /// The project's ID.
    project: String,
    /// Whether it is the real project or an emulator's.
    place: Place,
}

/// Whether a connection leads to a real project or to an emulator's.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Place {
    /// The real project.
    Google,
    /// An emulator's, with the address of its Firestore emulator, or none when it names none.
    Emulator(Option<AddressView>),
}

impl LeadsTo {
    /// Where the connection of `view` leads.
    #[must_use]
    pub fn of(view: &ConnectionView) -> Self {
        let firestore = |it: &&EmulatorView| it.service == ServiceName::Firestore;
        Self {
            project: view.project_id.clone(),
            place: if view.method == MethodName::Emulator {
                let emulator = view.emulators.iter().find(firestore);
                Place::Emulator(emulator.map(|it| it.address.clone()))
            } else {
                Place::Google
            },
        }
    }

    /// Where the connection of `record` leads.
    pub(crate) fn of_record(record: &ConnectionRecord) -> Self {
        Self {
            project: record.project_id.clone(),
            place: if record.method == Method::Emulator {
                let emulators = addresses(record);
                let firestore = emulators
                    .iter()
                    .find(|(service, _)| *service == EmulatorService::Firestore);
                Place::Emulator(firestore.map(|(_, address)| AddressView::of(address)))
            } else {
                Place::Google
            },
        }
    }

    /// The real project `id`.
    #[cfg(test)]
    pub(crate) fn real(id: &str) -> Self {
        Self {
            project: id.to_owned(),
            place: Place::Google,
        }
    }

    /// The same as a value to compare.
    fn stated(&self) -> Value {
        let emulator = match &self.place {
            Place::Google => Value::Null,
            Place::Emulator(address) => serde_json::json!({ "firestore": address }),
        };
        serde_json::json!({ "project": self.project, "emulator": emulator })
    }

    /// The project's ID.
    #[must_use]
    pub fn project(&self) -> &str {
        &self.project
    }

    /// Where its Firestore emulator listens; `None` for the real project.
    #[must_use]
    pub const fn emulator(&self) -> Option<&AddressView> {
        match &self.place {
            Place::Emulator(address) => address.as_ref(),
            Place::Google => None,
        }
    }

    /// Whether it is an emulator.
    #[must_use]
    pub const fn is_emulator(&self) -> bool {
        matches!(self.place, Place::Emulator(_))
    }
}

/// The project's ID is an identifier (SEC-041).
impl std::fmt::Debug for LeadsTo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LeadsTo")
            .field("emulator", &self.is_emulator())
            .finish_non_exhaustive()
    }
}

/// A connection that goes with a credential, as the question about the credential names it.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Going {
    /// Its ID.
    pub connection: String,
    /// Its name.
    pub name: String,
    /// Where it leads.
    pub leads: LeadsTo,
    /// Its environment tag (SEC-051).
    pub environment: Tag,
}

impl Going {
    /// The connection of `view`.
    #[must_use]
    pub fn of(view: &ConnectionView) -> Self {
        Self {
            connection: view.id.clone(),
            name: view.name.clone(),
            leads: LeadsTo::of(view),
            environment: view.environment,
        }
    }

    /// The connection of `record`.
    pub(crate) fn of_record(record: &ConnectionRecord) -> Self {
        Self {
            connection: record.id.as_str().to_owned(),
            name: record.name.clone(),
            leads: LeadsTo::of_record(record),
            environment: Tag::from(record.environment),
        }
    }

    /// Its name, where it leads and its tag, as a value to compare.
    fn stated(&self) -> Value {
        serde_json::json!({
            "name": self.name, "leads": self.leads.stated(), "environment": self.environment,
        })
    }
}

/// The name is the user's (SEC-041).
impl std::fmt::Debug for Going {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Going")
            .field("connection", &self.connection)
            .field("leads", &self.leads)
            .field("environment", &self.environment)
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
    prepared_for: Option<LeadsTo>,
    named: Option<String>,
    tagged: Option<Tag>,
    read_only: Option<bool>,
    quota: Option<QuotaProject>,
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
            prepared_for: None,
            named: None,
            tagged: None,
            read_only: None,
            quota: None,
        }
    }

    /// The same for a change that was prepared from what was read where `place` says. It is refused
    /// when its connection leads elsewhere by the time it is to be sent, so that what was read of
    /// one project never changes another.
    #[must_use]
    pub fn prepared_for(mut self, place: LeadsTo) -> Self {
        self.prepared_for = Some(place);
        self
    }

    /// The same for a choice that showed the connection with the name `name`. It is refused as
    /// unconfirmed when the connection has another name by then: what the user knows by that name
    /// may be another connection now.
    #[must_use]
    pub fn named(mut self, name: String) -> Self {
        self.named = Some(name);
        self
    }

    /// The same for an answer to a question that showed the connection with the environment tag
    /// `tag`. It is refused as unconfirmed when the connection has another tag by then: a
    /// connection that became Production is asked about once more (SEC-051).
    #[must_use]
    pub const fn tagged(mut self, tag: Tag) -> Self {
        self.tagged = Some(tag);
        self
    }

    /// The same for an answer to a question that said whether the connection is read-only. It is
    /// refused as unconfirmed when that is not so any more: a connection that can be written to by
    /// then no longer protects what the answer gives up (SEC-110).
    #[must_use]
    pub const fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = Some(read_only);
        self
    }

    /// The same for an answer to a question that said against which project the requests of the
    /// connection count. It is refused as unconfirmed when that is another by then (CON-023).
    #[must_use]
    pub fn quota(mut self, project: QuotaProject) -> Self {
        self.quota = Some(project);
        self
    }

    /// Whether the connection of `record` has the name and the tag it says, is read-only as it says
    /// and has the quota project it says; true where it says nothing.
    pub(crate) fn fits_shown(&self, record: &ConnectionRecord) -> bool {
        let tag = Tag::from(record.environment);
        let named = self.named.as_ref();
        named.is_none_or(|shown| *shown == record.name)
            && self.tagged.is_none_or(|shown| shown == tag)
            && self.read_only.is_none_or(|shown| shown == record.read_only)
            && self
                .quota
                .as_ref()
                .is_none_or(|shown| *shown == QuotaProject::from(&record.user_project))
    }

    /// Whether it says where what it is given for was prepared for.
    pub(crate) const fn states_place(&self) -> bool {
        self.prepared_for.is_some()
    }

    /// Whether the connection of `record` leads to where it says; true where it says nothing.
    pub(crate) fn fits(&self, record: &ConnectionRecord) -> bool {
        let place = self.prepared_for.as_ref();
        place.is_none_or(|place| *place == LeadsTo::of_record(record))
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
        Self {
            texts,
            ..Self::default()
        }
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
            .field("prepared_for", &self.prepared_for)
            .field("named", &self.named.is_some())
            .field("tagged", &self.tagged)
            .field("read_only", &self.read_only)
            .field("quota", &self.quota.is_some())
            .finish()
    }
}
