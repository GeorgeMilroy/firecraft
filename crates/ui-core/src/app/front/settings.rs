//! Resetting the settings (LOC-051): the question, what the engine answered, and what is said
//! of it. The settings themselves are kept by [`EngineStore`](crate::app::kept::EngineStore).

use firecraft_engine::commands::settings::{Reset, ResetParams, SettingsOutput};
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation, Invoker};
use firecraft_i18n::tr;

use super::home::Outcome;
use crate::app::confirming::Statement;
use crate::app::following::all_ended;
use crate::app::kept::EngineStore;
use crate::app::settings::Section;
use crate::app::view;

/// What a reset covers: one section, or every setting.
pub type Scope = Option<Section>;

/// See the module documentation.
#[derive(Default)]
pub struct Resetting {
    /// The reset the user is asked about.
    pub asked: Option<Scope>,
    running: Vec<(Scope, Invocation<SettingsOutput>)>,
    pub outcomes: Vec<Outcome>,
}

fn done() -> Outcome {
    Outcome::Done(tr!("The settings are back to their defaults."))
}

impl Resetting {
    pub fn follow(&mut self) {
        for (scope, result) in all_ended(&mut self.running) {
            match result {
                // One section may be kept as two, each with a reset of its own.
                Ok(_) if self.running.iter().any(|(other, _)| *other == scope) => {}
                Ok(_) => self.outcomes.push(done()),
                // The settings changed between the question and the answer: nothing is confirmed
                // for the user.
                Err(error) if error.code() == CONFIRMATION_REQUIRED => {
                    self.outcomes.push(Outcome::Failed(view::said(tr!(
                        "The settings changed while you were asked, so they were not reset. \
                         Reset them again to see what it changes now."
                    ))));
                }
                Err(error) => self.outcomes.push(Outcome::Failed(view::report(
                    &error,
                    &tr!("The settings were not reset."),
                ))),
            }
        }
    }

    /// The changes the reset asked about makes that need a confirmation (SEC-131).
    #[must_use]
    pub fn statement(&self, settings: &EngineStore) -> Statement {
        self.asked.map_or_else(Statement::default, |scope| {
            settings.reset_statement(scope.map(Section::kept_as))
        })
    }

    /// The user confirmed: sends the reset, for the changes shown and no others.
    pub(super) fn send(&mut self, engine: &Invoker, settings: &EngineStore) {
        let Some(scope) = self.asked.take() else {
            return;
        };
        self.outcomes.clear();
        let mut reset = |section, given| {
            let running = engine.call_confirming::<Reset>(ResetParams { section }, given);
            self.running.push((scope, running));
        };
        match scope {
            None => reset(None, settings.reset_statement(None).into_given()),
            Some(section) => {
                for section in section.kept_as() {
                    let statement = settings.reset_statement(Some(&[*section]));
                    reset(Some(*section), statement.into_given());
                }
            }
        }
    }

    /// The settings of the session were reset without the engine.
    pub(super) fn was_done(&mut self) {
        self.asked = None;
        self.outcomes = vec![done()];
    }
}

/// The title of the question, and what the reset does and leaves.
#[must_use]
pub fn reset_words(scope: Scope, deletes: bool) -> (String, String) {
    match scope {
        // Lowering a limit deletes saved data, so the sentence does not say that all of it stays.
        None if deletes => (
            tr!("Reset all settings?"),
            tr!(
                "Every setting goes back to its default. Your connections and credentials stay as \
                 they are."
            ),
        ),
        None => (
            tr!("Reset all settings?"),
            tr!(
                "Every setting goes back to its default. Your connections, credentials and \
                 other saved data stay as they are."
            ),
        ),
        Some(section) if deletes => (
            tr!("Reset the {section} settings?", section = section.title()),
            tr!(
                "Every {section} setting goes back to its default. Your other settings, \
                 connections and credentials stay as they are.",
                section = section.title()
            ),
        ),
        Some(section) => (
            tr!("Reset the {section} settings?", section = section.title()),
            tr!(
                "Every {section} setting goes back to its default. Your other settings, \
                 connections, credentials and other saved data stay as they are.",
                section = section.title()
            ),
        ),
    }
}
