//! What Home keeps between frames: a removal and a duplicate under way, and what the last action
//! ended in (UX-360, CON-053, CON-054).
//!
//! Moved from `firecraft-ui`'s `app/home.rs`, without what draws.

use firecraft_engine::commands::connections::{
    Duplicate, DuplicateParams, Remove, RemoveOutput, RemoveParams,
};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation, Invoker, Options};
use firecraft_i18n::tr;
use firecraft_model::{Category, Error};

use crate::app::following::ended;
use crate::app::home::{Removal, failure};
use crate::app::view::{self, ErrorReport, Load};

/// What an action on a connection ended in, shown until the next one.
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
    asking: Option<Invocation<RemoveOutput>>,
    running: Option<(String, Invocation<RemoveOutput>)>,
}

/// See the module documentation.
#[derive(Default)]
pub struct Home {
    pub removing: Removing,
    duplicating: Option<(String, Invocation<ConnectionView>)>,
    pub outcome: Option<Outcome>,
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
        if let Some((name, running)) = &mut self.removing.running
            && let Some(result) = ended(running)
        {
            let name = name.clone();
            self.removing.running = None;
            self.outcome = Some(match result {
                Ok(output) if output.kept_for_unreadable => {
                    Outcome::Done(kept_for_unreadable(&name))
                }
                Ok(_) => Outcome::Done(tr!("{name} was removed.", name = name)),
                Err(error) => Outcome::Failed(failure(&error)),
            });
        }
        if let Some((name, duplicating)) = &mut self.duplicating
            && let Some(result) = ended(duplicating)
        {
            let name = name.clone();
            self.duplicating = None;
            self.outcome = Some(match result {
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
        self.outcome = None;
        self.duplicating = Some((
            view.name.clone(),
            engine.call::<Duplicate>(DuplicateParams {
                connection: view.id.clone(),
                name: None,
                read_only: None,
                environment: None,
            }),
        ));
    }

    /// Asks the engine what removing `view` would do, for the dialog that confirms it.
    pub fn ask_remove(&mut self, engine: &Invoker, view: &ConnectionView) {
        self.removing.asking = Some(engine.call::<Remove>(RemoveParams {
            connection: view.id.clone(),
        }));
        self.removing.target = Some(view.clone());
        self.removing.statement = Some(Load::Loading);
        self.outcome = None;
    }

    /// Removes the connection of the open dialog, once its statement was read.
    pub fn remove(&mut self, engine: &Invoker) {
        if let (Some(target), Some(Load::Ready(_))) =
            (&self.removing.target, &self.removing.statement)
        {
            let options = Options::default().confirmed(target.name.clone());
            let running = engine.call_with::<Remove>(
                RemoveParams {
                    connection: target.id.clone(),
                },
                options,
            );
            self.removing.running = Some((target.name.clone(), running));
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
