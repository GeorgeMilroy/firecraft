//! The safety policy (ARC-033, spec 003 section 7): one function that every invocation whose
//! effect is `write` or `destructive` passes before its command's body can run, and the rule
//! that interactive-only commands are refused to other callers (ARC-039).
//!
//! The gate is reached only from the engine's dispatch: a command's `run` needs a
//! [`Context`](crate::Context), which only the engine can make, so no caller holding a command
//! can run its body around the gate.
//!
//! The rules, in the order they are applied:
//!
//! 1. the read-only rule of SEC-050: a connection marked read-only refuses every `write` and
//!    `destructive` invocation; a connection the engine does not know refuses them as well,
//!    because whether it is read-only cannot be told. The engine knows the saved connections
//!    once it has read them from the store: an invocation that arrives before that (the one
//!    command of a CLI run, a command sent while the store is still opening) is judged after
//!    they are read, and still before its confirmation and its body.
//! 2. the read-only rule of SEC-110 for one resource: an invocation that names a resource of its
//!    connection ([`Command::resource`](crate::Command::resource), from its parameters alone,
//!    ARC-032) is refused when that resource carries a read-only mark. The marks are read with
//!    the connection's own, so an invocation that arrives before them is judged by both once
//!    they are read. A Realtime Database instance is named by its name, never a host, so that
//!    the mark holds at every host that reaches the instance.
//! 3. the rule of LOC-041: the interface changes what it read a while ago, and its connection may
//!    lead elsewhere by now, so each of its changes says where it was prepared for
//!    ([`Given::prepared_for`](crate::Given::prepared_for)); one that does not is refused. Whether
//!    the connection still leads there is judged by the record, on the command's task.
//!
//! The confirmations a change needs (SEC-052, JOB-130) are judged on the command's task, once what
//! it changes is known: [`Judged`].
//!
//! The other rules of spec 003 section 7 join this list in the milestones that spec gives them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use firecraft_model::{
    Category, Effect, Error, ErrorCode, FactItem, FactValue, StaticText, error_code, text,
};
use firecraft_store::records::{Resource, ResourceKind};

use crate::command::{ConfirmText, Confirmation};
use crate::spec::CommandMeta;

/// The code of an invocation the safety policy refused because its connection is read-only.
pub const READ_ONLY: ErrorCode = error_code!("safety.read_only");
/// The code of a `write` or `destructive` invocation on a connection the engine does not know.
pub const UNKNOWN_CONNECTION: ErrorCode = error_code!("safety.unknown_connection");
/// The code of a change by the interface that does not say where it was prepared for. It is a fault
/// of the program: nothing is sent, and nothing the user did is the cause.
pub const PLACE_UNSTATED: ErrorCode = error_code!("safety.place_unstated");
/// The code of an interactive-only command invoked by a caller that is not interactive.
pub const INTERACTIVE_ONLY: ErrorCode = error_code!("command.interactive_only");

/// The code of a change that is not sent because its activity entry cannot be written (SEC-055,
/// ARC-045, SEC-125); its fact `cause` holds the store's own code.
pub const LOG_UNAVAILABLE: ErrorCode = error_code!("activity.log_unavailable");

/// The key of the threshold of SEC-052.
pub const PRODUCTION_CONFIRM: &str = "safety.production_confirm_items";
/// Its default.
pub const DEFAULT_PRODUCTION_CONFIRM_ITEMS: u32 = 25;
/// The values a user may set.
pub const PRODUCTION_CONFIRM_ITEMS: std::ops::RangeInclusive<u32> = 1..=1_000;

/// The refusal of a change whose activity entry cannot be written, for the store's error `cause`:
/// its category, and its facts, which name the store's state.
pub(crate) fn log_unavailable(cause: &Error) -> Error {
    let mut error = Error::new(cause.category(), LOG_UNAVAILABLE)
        .with_fact(text!("cause"), cause.code().text());
    if let Some(state) = cause.fact("state") {
        error = error.with_fact(text!("state"), state.clone());
    }
    error
}

/// Why a change will not be undoable (JOB-130).
#[derive(Clone, Copy)]
pub(crate) enum NotUndoable {
    /// As the user or the place decided: asked with any other confirmation, never for itself
    /// (JOB-136, SEC-079).
    Said(StaticText),
    /// Asked before the change, whatever else is (JOB-130).
    Asked(StaticText),
}

impl NotUndoable {
    pub(crate) const fn reason(self) -> StaticText {
        match self {
            Self::Said(reason) | Self::Asked(reason) => reason,
        }
    }
}

/// The text that confirms that a change will not be undoable. It is a text of its own, because the
/// others, a count for one, are the same for a change that can be undone: an answer to a question
/// that did not say it is then no answer to this one.
const NOT_UNDOABLE: StaticText = text!("not_undoable");

/// A change as the confirmation rules of SEC-052 and JOB-130 judge it.
#[derive(Clone, Copy)]
pub(crate) struct Judged<'a> {
    /// The invocation's computed effect (ARC-032).
    pub(crate) effect: Effect,
    /// How many items it changes.
    pub(crate) items: u64,
    /// The item, when it is one: its path relative to its database.
    pub(crate) item: &'a str,
    /// Whether the connection is a Production one, with its project.
    pub(crate) production: bool,
    /// The project's ID.
    pub(crate) project: &'a str,
    /// `safety.production_confirm_items`.
    pub(crate) threshold: u64,
    /// Why the change will not be undoable, when it will not be.
    pub(crate) not_undoable: Option<NotUndoable>,
    /// The change is signed by another principal than the one it undoes (JOB-140).
    pub(crate) other_principal: bool,
    /// How many items are read before the change is asked for, when they are more than PRD-015
    /// lets a command read without asking.
    pub(crate) large_read: Option<u64>,
}

impl Judged<'_> {
    /// The confirmations the change needs, if it needs any: the strongest of those that apply (the
    /// typed project ID, then the count, then the item), which covers the others (SEC-059), and
    /// [`NOT_UNDOABLE`] beside it when the change will not be undoable. A large read is confirmed
    /// by a number of its own, last (PRD-015): nothing less than all of it is of use. The facts of
    /// each say what they cover and why the change cannot be undone.
    pub(crate) fn confirmations(&self) -> Vec<Confirmation> {
        let destructive = self.effect == Effect::Destructive;
        let several = self.items != 1;
        let typed = self.production && destructive && several;
        let count = (destructive && several)
            || (self.production && self.items > self.threshold)
            || matches!(self.not_undoable, Some(NotUndoable::Asked(_)));
        let single = destructive || self.other_principal;
        let text = if typed {
            Some(ConfirmText::Typed {
                kind: text!("project_id"),
                text: self.project.to_owned(),
            })
        } else if count || (single && several) {
            Some(ConfirmText::Count(self.items))
        } else if single {
            Some(ConfirmText::Typed {
                kind: text!("item_path"),
                text: self.item.to_owned(),
            })
        } else {
            None
        };
        // Beside another confirmation alone: `Asked` is one, a count.
        let not_undoable = self.not_undoable.filter(|_| text.is_some());
        let covers = [
            (typed, text!("project_id")),
            (count, text!("count")),
            (single && !several, text!("item")),
            (not_undoable.is_some(), NOT_UNDOABLE),
            (self.other_principal, text!("other_principal")),
            (self.large_read.is_some(), text!("large_read")),
        ];
        let mut facts: Vec<(StaticText, FactValue)> = vec![
            (text!("effect"), self.effect.text().into()),
            (text!("items"), self.items.into()),
            (
                text!("covers"),
                covers
                    .into_iter()
                    .filter(|(applies, _)| *applies)
                    .map(|(_, name)| FactItem::Static(name))
                    .collect::<Vec<_>>()
                    .into(),
            ),
        ];
        if let Some(not_undoable) = not_undoable {
            facts.push((NOT_UNDOABLE, not_undoable.reason().into()));
        }
        if let Some(reads) = self.large_read {
            facts.push((text!("reads"), reads.into()));
        }
        [
            text,
            not_undoable.map(|_| ConfirmText::Fixed(NOT_UNDOABLE)),
            self.large_read.map(ConfirmText::AtLeast),
        ]
        .into_iter()
        .flatten()
        .map(|text| Confirmation {
            text,
            facts: facts.clone(),
        })
        .collect()
    }
}

/// Who invokes a command (ARC-039).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Caller {
    /// The interface, on the user's action.
    Interface,
    /// The command-line interface, run by the user.
    Cli,
    /// A script (spec 014).
    Script,
    /// An automation client (spec 014).
    Automation,
    /// The assistant (spec 016).
    Assistant,
}

impl Caller {
    /// Whether this caller is the user at the interface or the CLI: the only callers of an
    /// interactive-only command.
    #[must_use]
    pub const fn is_interactive(self) -> bool {
        matches!(self, Self::Interface | Self::Cli)
    }

    fn text(self) -> firecraft_model::StaticText {
        match self {
            Self::Interface => text!("interface"),
            Self::Cli => text!("cli"),
            Self::Script => text!("script"),
            Self::Automation => text!("automation"),
            Self::Assistant => text!("assistant"),
        }
    }
}

/// What the safety policy knows of a connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ConnectionMarks {
    /// The connection is marked read-only (SEC-050).
    pub read_only: bool,
}

/// The resource of its connection an invocation acts on, as its parameters name it (SEC-110,
/// ARC-032): a Firestore database by its ID, a Realtime Database instance by its name (never a
/// host), a bucket by its name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NamedResource<'a> {
    /// The kind.
    pub kind: ResourceKind,
    /// The database ID, the instance's name or the bucket's name.
    pub name: &'a str,
}

/// A resource's name is an identifier (SEC-041): only its kind is shown.
impl std::fmt::Debug for NamedResource<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NamedResource")
            .field("kind", &self.kind)
            .field("name", &"<identifier>")
            .finish()
    }
}

/// The marks of the connections the engine knows, by connection ID. The connection commands
/// keep it current from the store; until they exist it is empty.
#[derive(Debug, Default)]
pub(crate) struct Marks {
    connections: Mutex<BTreeMap<String, ConnectionMarks>>,
    /// The resources marked read-only, by connection ID (SEC-110): set and forgotten with the
    /// connection's own marks.
    resources: Mutex<BTreeMap<String, BTreeSet<Resource>>>,
    /// Whether the saved connections are read into the marks. Until they are, a connection
    /// the marks do not know may be a saved one.
    saved_read: AtomicBool,
}

impl Marks {
    /// Whether the saved connections are read into the marks.
    pub(crate) fn saved_read(&self) -> bool {
        self.saved_read.load(Ordering::Acquire)
    }

    /// Says whether the saved connections are read: when the store's connections are attached,
    /// and when they are forgotten.
    pub(crate) fn set_saved_read(&self, read: bool) {
        self.saved_read.store(read, Ordering::Release);
    }

    pub(crate) fn get(&self, connection: &str) -> Option<ConnectionMarks> {
        self.connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(connection)
            .copied()
    }

    /// Sets the read-only marks of `connection`'s resources (SEC-110), or forgets them.
    pub(crate) fn set_resources(&self, connection: &str, marked: Option<BTreeSet<Resource>>) {
        let mut resources = self
            .resources
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match marked {
            Some(marked) => {
                resources.insert(connection.to_owned(), marked);
            }
            None => {
                resources.remove(connection);
            }
        }
    }

    /// Whether `resource` of `connection` carries a read-only mark.
    pub(crate) fn resource_marked(&self, connection: &str, resource: NamedResource<'_>) -> bool {
        self.resources
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(connection)
            .is_some_and(|marked| {
                marked
                    .iter()
                    .any(|mark| mark.kind == resource.kind && mark.name.as_str() == resource.name)
            })
    }

    pub(crate) fn set(&self, connection: &str, marks: Option<ConnectionMarks>) {
        let mut connections = self
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match marks {
            Some(marks) => {
                connections.insert(connection.to_owned(), marks);
            }
            None => {
                connections.remove(connection);
            }
        }
    }
}

/// One invocation as the policy sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Check<'a> {
    pub(crate) meta: &'a CommandMeta,
    pub(crate) caller: Caller,
    /// The connection the invocation acts on, as its parameters name it.
    pub(crate) connection: Option<&'a str>,
    /// The resource of that connection the invocation acts on, as its parameters name it.
    pub(crate) resource: Option<NamedResource<'a>>,
    /// The caller says where the change was prepared for.
    pub(crate) states_place: bool,
}

/// Refuses an interactive-only command to a caller that is not interactive (ARC-039).
pub(crate) fn admit_caller(check: &Check<'_>) -> Result<(), Error> {
    if check.meta.interactive_only && !check.caller.is_interactive() {
        return Err(Error::new(Category::Permission, INTERACTIVE_ONLY)
            .with_fact(text!("caller"), check.caller.text()));
    }
    Ok(())
}

/// The safety gate (ARC-033): every invocation whose effect is `write` or `destructive` passes
/// here before its command's body can run; `local` and `read` invocations are outside it.
pub(crate) fn gate(check: &Check<'_>, marks: &Marks) -> Result<(), Error> {
    if check.meta.effect < Effect::Write {
        return Ok(());
    }
    writable(check.meta.effect, check.connection, check.resource, marks)?;
    // One of no connection has no place to be prepared for.
    check
        .connection
        .map_or(Ok(()), |_| place_rule(check.caller, check.states_place))
}

/// LOC-041: a change by the interface says where it was prepared for. The CLI names a connection
/// and reads through it in one go.
pub(crate) fn place_rule(caller: Caller, states_place: bool) -> Result<(), Error> {
    if caller == Caller::Interface && !states_place {
        return Err(Error::new(Category::Internal, PLACE_UNSTATED));
    }
    Ok(())
}

/// The read-only rules for a change of `effect` to `resource` of `connection`, by the marks as they
/// are now: a change judged at the gate is judged again when its entry is written, since a mark can
/// be set while it reads.
pub(crate) fn writable(
    effect: Effect,
    connection: Option<&str>,
    resource: Option<NamedResource<'_>>,
    marks: &Marks,
) -> Result<(), Error> {
    read_only_rule(effect, connection, marks)?;
    read_only_resource_rule(effect, connection, resource, marks)
}

/// SEC-110: a resource marked read-only refuses every `write` and `destructive` invocation that
/// names it, before anything is sent, as SEC-050 refuses them for a connection.
fn read_only_resource_rule(
    effect: Effect,
    connection: Option<&str>,
    resource: Option<NamedResource<'_>>,
    marks: &Marks,
) -> Result<(), Error> {
    let (Some(connection), Some(resource)) = (connection, resource) else {
        return Ok(());
    };
    if marks.resource_marked(connection, resource) {
        return Err(Error::new(Category::Permission, READ_ONLY)
            .with_fact(text!("rule"), text!("read_only_resource"))
            .with_fact(text!("effect"), effect.text())
            .with_fact(text!("resource_kind"), resource_kind_text(resource.kind)));
    }
    Ok(())
}

/// A resource's kind as the parameters and the refusals name it.
pub(crate) const fn resource_kind_text(kind: ResourceKind) -> firecraft_model::StaticText {
    match kind {
        ResourceKind::FirestoreDatabase => text!("firestore_database"),
        ResourceKind::DatabaseInstance => text!("database_instance"),
        ResourceKind::Bucket => text!("bucket"),
    }
}

/// SEC-050: a read-only connection refuses every `write` and `destructive` invocation, before
/// anything is sent.
fn read_only_rule(effect: Effect, connection: Option<&str>, marks: &Marks) -> Result<(), Error> {
    let Some(connection) = connection else {
        return Ok(());
    };
    match marks.get(connection) {
        Some(ConnectionMarks { read_only: false }) => Ok(()),
        Some(ConnectionMarks { read_only: true }) => {
            Err(Error::new(Category::Permission, READ_ONLY)
                .with_fact(text!("rule"), text!("read_only"))
                .with_fact(text!("effect"), effect.text()))
        }
        None => Err(Error::new(Category::NotFound, UNKNOWN_CONNECTION)
            .with_fact(text!("rule"), text!("read_only"))
            .with_fact(text!("effect"), effect.text())),
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::*;

    const DESTRUCTIVE: Judged<'static> = Judged {
        effect: Effect::Destructive,
        items: 1,
        item: "users/alice",
        production: true,
        project: "demo-project",
        threshold: 25,
        not_undoable: None,
        other_principal: false,
        large_read: None,
    };

    fn asked(judged: Judged<'_>) -> Option<String> {
        let texts: Vec<String> = judged
            .confirmations()
            .into_iter()
            .map(|wanted| match wanted.text {
                ConfirmText::Typed { kind, .. } => kind.as_str().to_owned(),
                ConfirmText::Count(items) => items.to_string(),
                ConfirmText::Fixed(text) => text.as_str().to_owned(),
                other => format!("{other:?}"),
            })
            .collect();
        (!texts.is_empty()).then(|| texts.join(" "))
    }

    /// Every row of SEC-052, the strongest where several apply, and nothing for the rest.
    #[test]
    fn the_strongest_confirmation_that_applies_is_asked_alone() {
        covers!("SEC-052");
        let write = Judged {
            effect: Effect::Write,
            ..DESTRUCTIVE
        };
        let elsewhere = |judged| Judged {
            production: false,
            ..judged
        };
        let of = |items, judged| Judged { items, ..judged };
        assert_eq!(asked(DESTRUCTIVE).as_deref(), Some("item_path"));
        assert_eq!(asked(of(2, DESTRUCTIVE)).as_deref(), Some("project_id"));
        assert_eq!(asked(of(26, DESTRUCTIVE)).as_deref(), Some("project_id"));
        assert_eq!(asked(elsewhere(DESTRUCTIVE)).as_deref(), Some("item_path"));
        assert_eq!(asked(of(2, elsewhere(DESTRUCTIVE))).as_deref(), Some("2"));
        assert_eq!(asked(of(25, write)), None);
        assert_eq!(asked(of(26, write)).as_deref(), Some("26"));
        assert_eq!(asked(of(500, elsewhere(write))), None);
        // One that cannot be undone, or by another principal, is asked whatever it does.
        let kept_out = Judged {
            not_undoable: Some(NotUndoable::Asked(text!("capture_items"))),
            ..elsewhere(write)
        };
        assert_eq!(asked(of(3, kept_out)).as_deref(), Some("3 not_undoable"));
        let other = Judged {
            other_principal: true,
            ..elsewhere(write)
        };
        assert_eq!(asked(other).as_deref(), Some("item_path"));
        assert_eq!(asked(of(2, other)).as_deref(), Some("2"));
    }

    /// A large read has a number of its own, beside whatever the change needs.
    #[test]
    fn a_large_read_is_confirmed_beside_the_change() {
        covers!("PRD-015");
        let large = |judged| Judged {
            large_read: Some(1_200),
            ..judged
        };
        let write = Judged {
            effect: Effect::Write,
            production: false,
            not_undoable: Some(NotUndoable::Said(text!("capture_off"))),
            ..DESTRUCTIVE
        };
        assert_eq!(asked(large(write)).as_deref(), Some("AtLeast(1200)"));
        // What the user turned off is still not asked for itself, nor said to be covered.
        let alone = large(write).confirmations();
        assert!(
            alone[0]
                .facts
                .iter()
                .all(|(name, _)| *name != "not_undoable")
        );
        assert_eq!(
            asked(large(DESTRUCTIVE)).as_deref(),
            Some("item_path AtLeast(1200)")
        );
    }

    /// What confirms a change that can be undone never confirms alone one that cannot be.
    #[test]
    fn a_change_that_cannot_be_undone_has_a_text_of_its_own_to_confirm() {
        covers!("SEC-052");
        for not_undoable in [
            NotUndoable::Said(text!("capture_off")),
            NotUndoable::Asked(text!("store_full")),
        ] {
            for (items, production) in [(1, false), (2, false), (1, true), (2, true)] {
                let judged = Judged {
                    items,
                    production,
                    not_undoable: Some(not_undoable),
                    ..DESTRUCTIVE
                };
                let wanted = judged.confirmations();
                assert_eq!(wanted.len(), 2);
                assert!(wanted[1].text.is("not_undoable"));
                for one in &wanted {
                    let why = one.facts.iter().find(|(name, _)| *name == "not_undoable");
                    assert_eq!(
                        why.map(|(_, why)| why.as_text()),
                        Some(Some(not_undoable.reason().as_str()))
                    );
                }
            }
        }
        // What the user turned off is not asked for itself.
        let said = Judged {
            effect: Effect::Write,
            production: false,
            not_undoable: Some(NotUndoable::Said(text!("capture_off"))),
            ..DESTRUCTIVE
        };
        assert_eq!(asked(said), None);
    }
}
