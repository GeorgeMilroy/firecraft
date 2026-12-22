//! Resetting the settings (LOC-051): the question, what the engine answered, and what is said
//! of it. The settings themselves are kept by [`EngineStore`](crate::app::kept::EngineStore).

use firecraft_engine::commands::settings::{Reset, ResetParams, SettingsOutput};
use firecraft_engine::settings::{Section as Kept, TABLE};
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::Error;

use super::home::Outcome;
use crate::app::confirming::Statement;
use crate::app::following::all_ended;
use crate::app::kept::{EngineStore, setting_of};
use crate::app::settings::{Section, Setting};
use crate::app::view;

/// What a reset covers: one section, or every setting.
pub type Scope = Option<Section>;

/// A reset the user confirmed. A section can be kept as two, each with a reset of its own: it is
/// told once, when both have ended.
struct Sent {
    scope: Scope,
    running: Vec<(Option<Kept>, Invocation<SettingsOutput>)>,
    failed: Vec<(Option<Kept>, Error)>,
    succeeded: bool,
}

/// See the module documentation.
#[derive(Default)]
pub struct Resetting {
    /// The reset the user is asked about.
    pub asked: Option<Scope>,
    sent: Vec<Sent>,
    pub outcomes: Vec<Outcome>,
}

/// What is said once the settings are reset: those saved, or, when not `kept`, the session's.
#[must_use]
pub fn reset_done(kept: bool) -> String {
    if kept {
        tr!("The settings are back to their defaults.")
    } else {
        tr!(
            "The settings are back to their defaults for this session. Nothing that is saved \
             changed."
        )
    }
}

impl Sent {
    fn follow(&mut self) {
        for (part, result) in all_ended(&mut self.running) {
            match result {
                Ok(_) => self.succeeded = true,
                Err(error) => self.failed.push((part, error)),
            }
        }
    }

    /// The labels of the settings that were not reset, when others were.
    fn left(&self) -> Option<String> {
        let settings = self.scope.filter(|_| self.succeeded)?.settings();
        let kept = |setting: &Setting| {
            TABLE
                .iter()
                .find(|row| setting_of(row.key) == Some(*setting))
                .map(|row| row.section)
        };
        let labels: Vec<String> = settings
            .iter()
            .filter(|setting| self.failed.iter().any(|(part, _)| *part == kept(setting)))
            .map(|setting| setting.label())
            .collect();
        (!labels.is_empty()).then(|| labels.join(", "))
    }

    fn outcome(&self) -> Outcome {
        let left = self.left();
        // The settings changed between the question and the answer: nothing is confirmed for the
        // user.
        let changed = |(_, error): &&(Option<Kept>, Error)| error.code() == CONFIRMATION_REQUIRED;
        let other = self.failed.iter().find(|failed| !changed(failed));
        Outcome::Failed(match (other.or(self.failed.first()), left) {
            (None, _) => return Outcome::Done(reset_done(true)),
            (Some((_, error)), None) if other.is_some() => {
                view::report(error, &tr!("The settings were not reset."))
            }
            (Some((_, error)), Some(left)) if other.is_some() => view::report(
                error,
                &tr!(
                    "Only some of the settings were reset. These were not: {settings}.",
                    settings = left
                ),
            ),
            (Some(_), None) => view::said(tr!(
                "The settings changed while you were asked, so they were not reset. \
                 Reset them again to see what it changes now."
            )),
            (Some(_), Some(left)) => view::said(tr!(
                "Some settings changed while you were asked, so these were not reset: \
                 {settings}. Reset them again to see what it changes now.",
                settings = left
            )),
        })
    }
}

impl Resetting {
    pub fn follow(&mut self) {
        self.sent.iter_mut().for_each(Sent::follow);
        let outcomes = &mut self.outcomes;
        self.sent.retain(|sent| {
            let runs = !sent.running.is_empty();
            outcomes.extend((!runs).then(|| sent.outcome()));
            runs
        });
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
        let mut running = Vec::new();
        let mut reset = |section, given| {
            let params = ResetParams { section };
            running.push((section, engine.call_confirming::<Reset>(params, given)));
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
        self.sent.push(Sent {
            scope,
            running,
            failed: Vec::new(),
            succeeded: false,
        });
    }

    /// The settings of the session were reset without the engine.
    pub(super) fn was_done(&mut self) {
        self.asked = None;
        self.outcomes = vec![Outcome::Done(reset_done(false))];
    }
}

/// The title of the question, and what the reset does and leaves. When the settings are not
/// `kept`, only those of the session go back.
#[must_use]
pub fn reset_words(scope: Scope, deletes: bool, kept: bool) -> (String, String) {
    match scope {
        None if !kept => (
            tr!("Reset all settings?"),
            tr!(
                "For this session, every setting that can be changed now goes back to its default. \
                 Nothing that is saved changes."
            ),
        ),
        Some(section) if !kept => (
            tr!("Reset the {section} settings?", section = section.title()),
            tr!(
                "For this session, every {section} setting that can be changed now goes back to \
                 its default. Nothing that is saved changes.",
                section = section.title()
            ),
        ),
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
