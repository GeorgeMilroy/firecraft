//! The read-only mark of a database and the databases added by hand (SEC-110, CON-042, CON-104).
//!
//! Marking protects and is done at once. Taking a mark away is a weakening: it is asked about
//! first, on its own and with a database that is removed from the list.

use firecraft_engine::commands::connections::{
    RemoveResource, RemoveResourceParams, ResourceOutput, SetReadOnlyMark, SetReadOnlyMarkParams,
};
use firecraft_engine::connections::view::{ConnectionView, ResourceKindName, ResourceView, Tag};
use firecraft_engine::{CONFIRMATION_REQUIRED, Given, Invocation, Invoker, LeadsTo};
use firecraft_i18n::tr;
use firecraft_model::Error;

use super::home::Outcome;
use crate::app::confirming::{closed_elsewhere, overtaken};
use crate::app::connections::Connections;
use crate::app::following::all_ended;
use crate::app::view;
use crate::data_views::value::inert;

/// What is done to a database in the list of its connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkDeed {
    /// FireCraft refuses every change in it from now on.
    Mark,
    Unmark,
    /// Takes a database added by hand off the list, with its mark.
    Remove,
}

/// A deed on one database, by its ID.
#[derive(Clone, PartialEq, Eq)]
pub struct OnDatabase {
    pub connection: String,
    pub database: String,
    /// Where the connection led when the deed was offered. Another project can have a database of
    /// the same name, whose mark is another one (LOC-041).
    pub leads: LeadsTo,
    pub deed: MarkDeed,
}

/// Without the database's ID (SEC-091).
impl std::fmt::Debug for OnDatabase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.deed)
            .finish_non_exhaustive()
    }
}

/// The database `id` among the resources that are marked or were added by hand.
fn held<'a>(view: &'a ConnectionView, id: &str) -> Option<&'a ResourceView> {
    let of_firestore = |one: &&ResourceView| one.kind == ResourceKindName::FirestoreDatabase;
    let mut held = view.resources.iter().filter(of_firestore);
    held.find(|one| one.name == id)
}

/// Whether the database `id` itself carries a mark, whatever its connection does.
#[must_use]
pub fn is_marked(view: &ConnectionView, id: &str) -> bool {
    held(view, id).is_some_and(|one| one.read_only)
}

/// Whether the user added the database `id` by hand.
#[must_use]
pub fn is_added(view: &ConnectionView, id: &str) -> bool {
    held(view, id).is_some_and(|one| one.added_by_hand)
}

/// What the question whether to take a mark away shows of its connection.
#[derive(Clone, PartialEq, Eq)]
struct Shown {
    name: String,
    environment: Tag,
    /// Whether the connection refuses changes itself, as the question then says.
    read_only: bool,
}

impl Shown {
    fn of(view: &ConnectionView) -> Self {
        Self {
            name: view.name.clone(),
            environment: view.environment,
            read_only: view.read_only,
        }
    }
}

/// See the module documentation.
#[derive(Default)]
pub struct Marking {
    /// The deed that takes a mark away and waits for the answer.
    pub asked: Option<OnDatabase>,
    /// What the question shows of the connection.
    shown: Option<Shown>,
    running: Vec<(OnDatabase, Invocation<ResourceOutput>)>,
    /// How the last ones ended, until the view has said it.
    pub outcomes: Vec<Outcome>,
}

impl Marking {
    /// Does it, or asks first when it takes the mark of the database away.
    pub fn begin(&mut self, engine: &Invoker, view: &ConnectionView, on: OnDatabase) {
        if on.leads != LeadsTo::of(view) {
            self.closed(&view.name);
        } else if on.deed != MarkDeed::Mark && is_marked(view, &on.database) {
            self.asked = Some(on);
            self.shown = Some(Shown::of(view));
        } else {
            self.send(engine, on, Vec::new());
        }
    }

    /// Whether the open question has to be put again, since its connection has another name or
    /// environment tag than it showed, or is no longer read-only, or is now.
    pub(super) fn asks_anew(&mut self, connections: &Connections) -> bool {
        let of = self.asked.as_ref().map(|on| &on.connection);
        let Some(now) = of.and_then(|id| connections.get(id)) else {
            return false;
        };
        let now = Shown::of(now);
        let before = self.shown.replace(now.clone());
        before.is_some_and(|before| before != now)
    }

    /// Does what was asked about.
    pub fn confirm(&mut self, engine: &Invoker) {
        if let Some(on) = self.asked.take() {
            let confirmed = vec![on.database.clone()];
            self.send(engine, on, confirmed);
        }
    }

    /// Says that nothing was asked or done, since the connection `name` leads elsewhere.
    pub(super) fn closed(&mut self, name: &str) {
        let said = view::said(closed_elsewhere(name));
        self.outcomes.push(Outcome::Failed(said));
    }

    fn send(&mut self, engine: &Invoker, on: OnDatabase, confirmed: Vec<String>) {
        // A press on what is already on its way is the same wish.
        if self.running.iter().any(|(running, _)| *running == on) {
            return;
        }
        let kind = ResourceKindName::FirestoreDatabase;
        let is_answer = !confirmed.is_empty();
        let mut given = Given::from(confirmed).prepared_for(on.leads.clone());
        if let Some(shown) = self.shown.take().filter(|_| is_answer) {
            given = given.tagged(shown.environment).read_only(shown.read_only);
        }
        let (connection, name) = (on.connection.clone(), on.database.clone());
        let running = if on.deed == MarkDeed::Remove {
            let params = RemoveResourceParams {
                connection,
                kind,
                name,
            };
            engine.call_confirming::<RemoveResource>(params, given)
        } else {
            let params = SetReadOnlyMarkParams {
                connection,
                kind,
                name,
                read_only: on.deed == MarkDeed::Mark,
            };
            engine.call_confirming::<SetReadOnlyMark>(params, given)
        };
        self.running.push((on, running));
    }

    /// Takes in what has ended, and gives back what was removed from a list.
    pub fn follow(&mut self) -> Vec<OnDatabase> {
        let mut removed = Vec::new();
        for (on, result) in all_ended(&mut self.running) {
            match result {
                Ok(_) => {
                    self.outcomes.push(Outcome::Done(done(&on)));
                    if on.deed == MarkDeed::Remove {
                        removed.push(on);
                    }
                }
                // Another window marked it meanwhile: now it takes a mark away, and asks.
                Err(error) if error.code() == CONFIRMATION_REQUIRED && self.asked.is_none() => {
                    self.asked = Some(on);
                    self.shown = None;
                }
                Err(error) => self.outcomes.push(Outcome::Failed(failed(&on, &error))),
            }
        }
        removed
    }
}

fn done(on: &OnDatabase) -> String {
    let database = inert(&on.database).0;
    match on.deed {
        MarkDeed::Mark => tr!(
            "{database} is read-only now: FireCraft refuses changes in it.",
            database = database
        ),
        MarkDeed::Unmark => tr!(
            "{database} has no read-only mark any more.",
            database = database
        ),
        MarkDeed::Remove => tr!("{database} was taken off the list.", database = database),
    }
}

fn failed(on: &OnDatabase, error: &Error) -> view::ErrorReport {
    if let Some(overtaken) = overtaken(error) {
        return view::stated_alone(error, overtaken);
    }
    let what = match on.deed {
        MarkDeed::Mark => tr!("The database was not marked read-only."),
        MarkDeed::Unmark => tr!("The read-only mark was not removed."),
        MarkDeed::Remove => tr!("The database was not taken off the list."),
    };
    view::report(error, &what)
}
