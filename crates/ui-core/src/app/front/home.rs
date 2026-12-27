//! What Home keeps between frames: a removal and a duplicate under way, and what the last action
//! ended in (UX-360, CON-053, CON-054).
//!
//! Moved from `firecraft-ui`'s `app/home.rs`, without what draws.

use firecraft_engine::commands::connections::{
    Duplicate, DuplicateParams, RemoveConnection, RemoveConnectionParams, RemoveOutput,
};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{CONFIRMATION_REQUIRED, Given, Invocation, Invoker, LeadsTo, StatedChange};
use firecraft_i18n::tr;
use firecraft_model::{Category, Error};

use crate::app::following::{all_ended, ended};
use crate::app::home::{Removal, failure};
use crate::app::old_key::once_removed;
use crate::app::view::{self, ErrorReport, Load};

/// What an action on a connection ended in, shown until the next one begins.
#[derive(Clone, Debug)]
pub enum Outcome {
    Done(String),
    /// What failed, as the one place that reports errors made it (ARC-050).
    Failed(ErrorReport),
}

/// Removing a connection: what it would do is read first, then confirmed (CON-054).
#[derive(Default)]
pub struct Removing {
    pub target: Option<ConnectionView>,
    pub statement: Option<Load<Removal>>,
    /// The user chose to delete its entries in the activity log too (CON-136).
    pub delete_activity: bool,
    asking: Option<Invocation<RemoveOutput>>,
    running: Vec<(String, Invocation<RemoveOutput>)>,
}

/// See the module documentation.
#[derive(Default)]
pub struct Home {
    pub removing: Removing,
    duplicating: Vec<(String, Invocation<ConnectionView>)>,
    /// More than one when they ended after each other's start.
    pub outcomes: Vec<Outcome>,
}

impl Home {
    /// Takes in what has ended.
    pub fn follow(&mut self) {
        if let Some(asking) = &mut self.removing.asking
            && let Some(result) = ended(asking)
        {
            self.removing.asking = None;
            let what = tr!("What removing it would do could not be read.");
            self.removing.statement = Some(match result {
                Err(error) => Removal::of(&error)
                    .map_or_else(|| Load::Failed(view::report(&error, &what)), Load::Ready),
                // The engine removes only with the confirmation; it never ran here.
                Ok(_) => Load::Failed(view::report(
                    &Error::new(Category::Internal, CONFIRMATION_REQUIRED),
                    &what,
                )),
            });
        }
        for (name, result) in all_ended(&mut self.removing.running) {
            self.outcomes.push(match result {
                Ok(output) if output.kept_for_unreadable => {
                    Outcome::Done(kept_for_unreadable(&name))
                }
                Ok(output) => {
                    let key = output.key.as_ref();
                    let stays = key.and_then(|key| once_removed(&name, key));
                    Outcome::Done(stays.unwrap_or_else(|| tr!("{name} was removed.", name = name)))
                }
                Err(error) => Outcome::Failed(failure(&error)),
            });
        }
        for (name, result) in all_ended(&mut self.duplicating) {
            self.outcomes.push(match result {
                Ok(_) => Outcome::Done(tr!(
                    "{name} was duplicated: the copy shares its credential.",
                    name = name
                )),
                Err(error) => Outcome::Failed(failure(&error)),
            });
        }
    }

    /// Copies `view` to a connection that shares its credential (CON-053).
    pub fn duplicate(&mut self, engine: &Invoker, view: &ConnectionView) {
        self.outcomes.clear();
        self.duplicating.push((
            view.name.clone(),
            engine.call_confirming::<Duplicate>(
                DuplicateParams {
                    connection: view.id.clone(),
                    name: None,
                    read_only: None,
                    environment: None,
                },
                Given::default().prepared_for(LeadsTo::of(view)),
            ),
        ));
    }

    /// Asks the engine what removing `view` would do, for the dialog that confirms it.
    pub fn ask_remove(&mut self, engine: &Invoker, view: &ConnectionView) {
        self.removing.delete_activity = false;
        self.removing.target = Some(view.clone());
        self.outcomes.clear();
        self.ask_again(engine, view);
    }

    /// Asks once more what the open question says, since what it depends on changed. `view` is the
    /// connection as it is now.
    pub(super) fn ask_again(&mut self, engine: &Invoker, view: &ConnectionView) {
        let params = RemoveConnectionParams {
            connection: view.id.clone(),
            delete_activity: false,
        };
        let given = Given::default().prepared_for(LeadsTo::of(view));
        self.removing.target = Some(view.clone());
        self.removing.asking = Some(engine.call_confirming::<RemoveConnection>(params, given));
        self.removing.statement = Some(Load::Loading);
    }

    /// Removes the connection of the open dialog, once its statement was read.
    pub fn remove(&mut self, engine: &Invoker) {
        if let (Some(target), Some(Load::Ready(removal))) =
            (&self.removing.target, &self.removing.statement)
        {
            let key = StatedChange::key_given_up(removal.key.as_ref());
            let given = Given::of(vec![target.name.clone()], vec![key]);
            let given = given.prepared_for(LeadsTo::of(target));
            let given = given.tagged(target.environment);
            let running = engine.call_confirming::<RemoveConnection>(
                RemoveConnectionParams {
                    connection: target.id.clone(),
                    delete_activity: self.removing.delete_activity,
                },
                given,
            );
            self.removing.running.push((target.name.clone(), running));
            self.cancel_remove();
        }
    }

    /// Closes the question whether to remove.
    pub fn cancel_remove(&mut self) {
        self.removing.target = None;
        self.removing.statement = None;
        self.removing.asking = None;
    }
}

/// What Home says when it removed `name` but kept its key, because a saved connection that
/// cannot be read may still use it (SEC-007, LOC-015).
pub fn kept_for_unreadable(name: &str) -> String {
    tr!(
        "{name} was removed. Its service account key was kept, because a saved connection that \
         cannot be read may still use it. Settings → Data lists what cannot be read.",
        name = name
    )
}
