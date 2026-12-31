//! Asking before a change that weakens a protection (SEC-131, SEC-065): which changes the user is
//! asked about, their old and new values, the texts that confirm them, and the steps from sending
//! a change to its answer.
//!
//! Which changes need a confirmation is the engine's to say, and nothing here lists them: for a
//! connection they are the facts of its refusal, for the settings what
//! [`changes_between`] marks. The texts sent are the ones the engine asked for, and only after the
//! user confirmed a statement that names every one of them: a refusal that names something this
//! module cannot describe gives no statement, so that it is reported as a refusal and never
//! confirmed unseen.
//!
//! Nothing here draws or knows the toolkit: the screens show a [`Statement`] with the
//! Confirmation component.

use firecraft_engine::commands::connections::UpdateParams;
use firecraft_engine::connections::view::{ConnectionView, Tag};
use firecraft_engine::settings::{SettingChange, Settings, TABLE, changes_between};
use firecraft_engine::{CONFIRMATION_REQUIRED, Given, StatedChange};
use firecraft_i18n::tr;
use firecraft_model::Error;

use super::deletes;
use crate::app::asked::asked;
use crate::app::data::{Goes, left_out};
use crate::app::importing::environment_of;
use crate::app::kept::setting_of;
use crate::app::preferences::Preferences;
use crate::app::settings::on_off;
use crate::wire;

/// One change the user is asked to confirm.
#[derive(Clone, Debug, PartialEq)]
pub enum Weakened {
    /// A connection's environment tag.
    Environment { from: Tag, to: Tag },
    /// A connection's read-only mark.
    ReadOnly { from: bool, to: bool },
    /// A setting.
    Setting(SettingChange),
}

impl Weakened {
    /// The change in words: what changes, its old value and its new one.
    pub fn words(&self) -> String {
        let (name, from, to) = match self {
            Self::Environment { from, to } => (
                tr!("Environment"),
                environment_of(*from).name(),
                environment_of(*to).name(),
            ),
            Self::ReadOnly { from, to } => (tr!("Read-only"), on_off(*from), on_off(*to)),
            Self::Setting(change) => change_words(change),
        };
        tr!(
            "{setting}: {from} to {to}",
            setting = name.as_str(),
            from = from.as_str(),
            to = to.as_str()
        )
    }

    /// What the change deletes at once, if it lowers a limit on saved data (LOC-044).
    fn deletes(&self) -> Option<String> {
        match self {
            Self::Setting(change) => deletes(change),
            Self::Environment { .. } | Self::ReadOnly { .. } => None,
        }
    }

    /// The change as the engine compares it with the one it is about to save (SEC-131).
    fn stated(&self) -> StatedChange {
        match self {
            Self::Environment { from, to } => StatedChange::environment(*from, *to),
            Self::ReadOnly { from, to } => StatedChange::read_only(*from, *to),
            Self::Setting(change) => StatedChange::setting(change),
        }
    }
}

/// What the user is asked: every change that needs a confirmation, and the texts that give it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Statement {
    pub changes: Vec<Weakened>,
    /// The texts the engine expects, sent once the user confirmed.
    texts: Vec<String>,
    /// What the engine said goes at once with the changes, for each question it was asked.
    goes: Vec<Goes>,
}

impl Statement {
    /// The same with what the engine said goes at once, each once.
    #[must_use]
    pub fn with_goes(mut self, goes: impl IntoIterator<Item = Goes>) -> Self {
        for one in goes {
            if !self.goes.contains(&one) {
                self.goes.push(one);
            }
        }
        self
    }

    /// The changes in words, one line each.
    pub fn lines(&self) -> Vec<String> {
        self.changes.iter().map(Weakened::words).collect()
    }

    /// Several statements asked at once, as one; `None` when there is none.
    pub fn joined(statements: impl Iterator<Item = Self>) -> Option<Self> {
        statements.reduce(|mut all, mut one| {
            all.changes.extend(one.changes);
            all.texts.extend(one.texts);
            all.with_goes(std::mem::take(&mut one.goes))
        })
    }

    pub const fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// What confirming deletes at once: a sentence for each limit it lowers, then everything the
    /// engine said goes, the copy kept before a migration included (LOC-044, LOC-073), and what
    /// stays all the same because this version cannot use it (LOC-023); `None` when it deletes
    /// nothing.
    pub fn deletes(&self) -> Option<String> {
        let mut said: Vec<String> = self.changes.iter().filter_map(Weakened::deletes).collect();
        let goes: Vec<String> = self.goes.iter().flat_map(Goes::sentences).collect();
        if said.is_empty() && goes.is_empty() {
            return None;
        }
        if goes.is_empty() {
            said.push(tr!("That cannot be undone."));
        }
        said.extend(goes);
        let left: Vec<&'static str> = self.goes.iter().flat_map(Goes::leaves).copied().collect();
        said.extend(left_out(&left));
        Some(said.join(" "))
    }

    /// The changes as they are drawn, for the engine and for a
    /// [`Question`](super::Question).
    pub fn stated(&self) -> Vec<StatedChange> {
        self.changes.iter().map(Weakened::stated).collect()
    }

    /// What to send for a user who confirmed this statement: its texts, for these changes alone.
    pub fn into_given(self) -> Given {
        let stated = self.stated();
        Given::of(self.texts, stated)
    }

    /// The settings that weaken a protection between `before` and `after`, as the engine judges
    /// them, in the order of their keys. Each is confirmed with its key.
    pub fn of_settings(before: &Settings, after: &Settings) -> Self {
        let mut changes: Vec<SettingChange> = changes_between(before, after, TABLE)
            .into_iter()
            .filter(|change| change.weakens)
            .collect();
        changes.sort_unstable_by_key(|change| change.key);
        Self {
            texts: changes.iter().map(|change| change.key.to_owned()).collect(),
            changes: changes.into_iter().map(Weakened::Setting).collect(),
            goes: Vec::new(),
        }
    }

    /// What the engine's refusal `error` of a change of settings from `before` to `after` asks
    /// to confirm; `None` when it is another refusal, or names a setting that `after` does not
    /// change.
    pub fn of_refused_settings(error: &Error, before: &Settings, after: &Settings) -> Option<Self> {
        let texts = asked(error, wire!("confirm"))?;
        if texts.is_empty() {
            return None;
        }
        let changed = changes_between(before, after, TABLE);
        let changes = texts
            .iter()
            .map(|text| {
                changed
                    .iter()
                    .find(|change| change.key == *text)
                    .cloned()
                    .map(Weakened::Setting)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            changes,
            texts: texts.into_iter().map(str::to_owned).collect(),
            goes: vec![Goes::of(error)],
        })
    }

    /// What the engine's refusal `error` of the change `params` of the connection `before` asks
    /// to confirm; `None` when it is another refusal, or asks for something else than the
    /// connection's name for changes that `params` makes.
    pub fn of_refused_connection(
        error: &Error,
        before: &ConnectionView,
        params: &UpdateParams,
    ) -> Option<Self> {
        let kinds = asked(error, wire!("confirm_with"))?;
        if kinds != [wire!("connection_name")] {
            return None;
        }
        let changes = facts(error, wire!("change"))?
            .into_iter()
            .map(|what| {
                if what == wire!("environment") {
                    params.environment.map(|to| Weakened::Environment {
                        from: before.environment,
                        to,
                    })
                } else if what == wire!("read_only") {
                    params.read_only.map(|to| Weakened::ReadOnly {
                        from: before.read_only,
                        to,
                    })
                } else {
                    None
                }
            })
            .collect::<Option<Vec<_>>>()?;
        (!changes.is_empty()).then(|| Self {
            changes,
            texts: vec![before.name.clone()],
            goes: Vec::new(),
        })
    }
}

/// The texts of every fact `name` of the statement of `error`, a refusal for want of a confirmation; `None` for
/// another error, and when one of them is not text.
fn facts(error: &Error, name: &str) -> Option<Vec<&'static str>> {
    if error.code() != CONFIRMATION_REQUIRED {
        return None;
    }
    error
        .facts()
        .iter()
        .filter(|fact| fact.name.as_str() == name)
        .map(|fact| fact.value.as_text())
        .collect()
}

/// Where a change stands: not sent, sent, or waiting for the user's answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Confirming<R> {
    #[default]
    Idle,
    /// Sent to the engine.
    Sent(R),
    /// Refused for want of a confirmation: the user is asked.
    Asking(R, Statement),
}

impl<R: Clone> Confirming<R> {
    /// Sends `request` with no confirmation: the engine says whether it needs one.
    pub fn send(&mut self, request: R) {
        *self = Self::Sent(request);
    }

    /// The request on its way.
    pub const fn sent(&self) -> Option<&R> {
        match self {
            Self::Sent(request) => Some(request),
            Self::Idle | Self::Asking(..) => None,
        }
    }

    /// What the user is asked now.
    pub const fn asked(&self) -> Option<(&R, &Statement)> {
        match self {
            Self::Asking(request, statement) => Some((request, statement)),
            Self::Idle | Self::Sent(_) => None,
        }
    }

    /// The engine answered the request on its way: with `asks`, it wants that confirmed first.
    pub fn answered(&mut self, asks: Option<Statement>) {
        *self = match (std::mem::take(self), asks) {
            (Self::Sent(request), Some(statement)) => Self::Asking(request, statement),
            _ => Self::Idle,
        };
    }

    /// The user confirmed what was asked: the request to send again, with its confirmation. `None`
    /// when nothing is asked.
    pub fn confirm(&mut self) -> Option<(R, Given)> {
        match std::mem::take(self) {
            Self::Asking(request, statement) => {
                *self = Self::Sent(request.clone());
                Some((request, statement.into_given()))
            }
            other => {
                *self = other;
                None
            }
        }
    }

    /// The user declined: nothing is sent.
    pub fn cancel(&mut self) {
        if matches!(self, Self::Asking(..)) {
            *self = Self::Idle;
        }
    }
}

/// A change of a setting in words: the setting, and its value before and after.
pub fn change_words(change: &SettingChange) -> (String, String, String) {
    let Some(setting) = setting_of(change.key) else {
        let [from, to] = [&change.from, &change.to]
            .map(|value| value.as_bool().map_or_else(|| value.to_string(), on_off));
        return (change.key.to_owned(), from, to);
    };
    let words = |value| {
        let mut engine = Settings::default();
        if engine.set(change.key, value).is_ok() {
            setting.value_text(&Preferences::from_settings(&engine))
        } else {
            value.to_string()
        }
    };
    (setting.label(), words(&change.from), words(&change.to))
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "a test reports a failed unwrap as its failure"
)]
mod tests {
    use firecraft_engine::connections::view::{ConnectionState, MethodName, QuotaProject};
    use firecraft_engine::settings;
    use firecraft_model::{Category, FactItem, StaticText, error_code, text};
    use firecraft_testkit::covers;

    use super::*;

    /// A name that would turn the direction of the text around it, were it shown as it is.
    const HOSTILE: &str = "Shop \u{202e}dorp";

    fn view() -> ConnectionView {
        ConnectionView {
            id: "c1".to_owned(),
            name: HOSTILE.to_owned(),
            project_id: "demo-project".to_owned(),
            method: MethodName::ServiceAccountKey,
            environment: Tag::Production,
            read_only: true,
            read_only_by: None,
            principal: None,
            principal_label: None,
            credential: None,
            key_ending: None,
            quota_project: QuotaProject::ConnectionProject,
            group: None,
            position: 0,
            colour: None,
            notes: String::new(),
            default_database: String::new(),
            request_concurrency: 1,
            automatic_counts: false,
            state: ConnectionState::NeedsAttention {
                category: "auth",
                code: "test.refused",
                next: None,
                device_time: None,
                google_time: None,
            },
            project_gone: false,
            last_test: None,
            gcloud: None,
            emulators: Vec::new(),
            added: None,
            last_used: None,
            project_number: None,
            resources: Vec::new(),
            resource_set: Vec::new(),
        }
    }

    fn params(environment: Option<Tag>, read_only: Option<bool>) -> UpdateParams {
        UpdateParams {
            connection: "c1".to_owned(),
            name: Some("Renamed".to_owned()),
            environment,
            read_only,
            quota_project: None,
            colour: None,
            notes: None,
            default_database: None,
            request_concurrency: None,
            automatic_counts: None,
            principal_label: None,
        }
    }

    /// The engine's refusal: `confirm` and `confirm_with` as its two lists (SEC-059), the other
    /// facts each on its own.
    fn refusal(facts: &[(StaticText, StaticText)]) -> Error {
        let lists = [text!("confirm"), text!("confirm_with")];
        let refusal = lists.iter().fold(
            Error::new(Category::InvalidInput, CONFIRMATION_REQUIRED),
            |error, list| {
                let items: Vec<FactItem> = facts
                    .iter()
                    .filter(|(name, _)| name == list)
                    .map(|(_, value)| (*value).into())
                    .collect();
                error.with_fact(*list, items)
            },
        );
        facts
            .iter()
            .filter(|(name, _)| !lists.contains(name))
            .fold(refusal, |error, (name, value)| {
                error.with_fact(*name, *value)
            })
    }

    /// The settings with `key` set to `value`.
    fn with(mut settings: Settings, key: &str, value: u32) -> Settings {
        settings.set(key, &value.into()).unwrap();
        settings
    }

    #[test]
    fn a_connections_refusal_names_each_change_with_both_values_and_the_saved_name() {
        covers!("SEC-131");
        let error = refusal(&[
            (text!("confirm_with"), text!("connection_name")),
            (text!("change"), text!("environment")),
            (text!("change"), text!("read_only")),
        ]);
        let params = params(Some(Tag::Development), Some(false));
        let asked = Statement::of_refused_connection(&error, &view(), &params).unwrap();
        assert_eq!(
            asked.lines(),
            [
                "Environment: Production to Development",
                "Read-only: On to Off"
            ]
        );
        assert!(asked.deletes().is_none());
        // The text is the saved name as it is, not the new one and not a cleaned one.
        assert_eq!(asked.into_given().texts(), [HOSTILE]);
    }

    #[test]
    fn a_refusal_that_cannot_be_described_is_never_offered_for_confirmation() {
        covers!("SEC-131");
        let of = |error: &Error, params: &UpdateParams| {
            Statement::of_refused_connection(error, &view(), params)
        };
        let named = (text!("confirm_with"), text!("connection_name"));
        let tag = (text!("change"), text!("environment"));
        let sent = params(Some(Tag::Staging), None);
        assert!(of(&refusal(&[named, tag]), &sent).is_some());
        // Another refusal, a change this build has no words for, one that was not sent, none
        // named, and another text than the connection's name.
        let other = Error::new(Category::InvalidInput, error_code!("test.other"))
            .with_fact(named.0, named.1)
            .with_fact(tag.0, tag.1);
        assert_eq!(of(&other, &sent), None);
        let unknown = (text!("change"), text!("hosts"));
        assert_eq!(of(&refusal(&[named, tag, unknown]), &sent), None);
        assert_eq!(of(&refusal(&[named, tag]), &params(None, None)), None);
        assert_eq!(of(&refusal(&[named]), &sent), None);
        let project = (text!("confirm_with"), text!("project_id"));
        assert_eq!(of(&refusal(&[project, tag]), &sent), None);
    }

    #[test]
    fn the_settings_asked_about_are_the_ones_the_engine_marks_in_the_order_of_their_keys() {
        covers!("SEC-131", "SEC-065");
        let mut before = with(Settings::default(), "undo.capture_items", 900);
        before = with(before, "retention.activity_days", 7);
        before = with(before, "safety.large_read_items", 5000);
        before.theme = settings::Theme::Dark;
        // Back to the defaults: a longer period and a lower limit are asked about; the theme and
        // a threshold lowered are not.
        let asked = Statement::of_settings(&before, &Settings::default());
        assert_eq!(
            asked.lines(),
            [
                "Days the activity log is kept: 7 to 30",
                "Items one change keeps for Undo: 900 to 500"
            ]
        );
        assert!(asked.deletes().is_none());
        assert_eq!(
            asked.into_given().texts(),
            ["retention.activity_days", "undo.capture_items"]
        );
        // The other way, only what weakens there.
        let asked = Statement::of_settings(&Settings::default(), &before);
        assert!(asked.deletes().is_some());
        assert_eq!(
            asked.into_given().texts(),
            ["retention.activity_days", "safety.large_read_items"]
        );
        // A longer period alone deletes nothing.
        let longer = with(Settings::default(), "retention.activity_days", 60);
        let asked = Statement::of_settings(&Settings::default(), &longer);
        assert!(!asked.is_empty() && asked.deletes().is_none());
        assert!(Statement::of_settings(&before, &before).is_empty());
    }

    #[test]
    fn a_settings_refusal_is_asked_about_only_when_every_text_is_a_setting_that_changes() {
        covers!("SEC-131");
        let before = Settings::default();
        let after = with(
            with(before.clone(), "retention.activity_days", 1),
            "undo.capture_items",
            10,
        );
        let of = |error: &Error| Statement::of_refused_settings(error, &before, &after);
        let days = (text!("confirm"), text!("retention.activity_days"));
        let items = (text!("confirm"), text!("undo.capture_items"));
        let empty = (text!("confirm_with"), text!(""));
        assert_eq!(
            of(&refusal(&[days, empty])).unwrap().into_given().texts(),
            ["retention.activity_days"]
        );
        // Several: the list that does not apply is empty (SEC-059).
        let both = of(&refusal(&[days, empty, items, empty])).unwrap();
        assert_eq!(both.changes.len(), 2);
        assert_eq!(
            both.into_given().texts(),
            ["retention.activity_days", "undo.capture_items"]
        );
        let other = (text!("confirm"), text!("store.size_limit_mib"));
        assert_eq!(of(&refusal(&[days, empty, other, empty])), None);
        assert_eq!(of(&refusal(&[(text!("confirm"), text!(""))])), None);
        assert_eq!(of(&refusal(&[])), None);
    }

    /// What the pass deletes is the engine's to say: records of every family, and the copy.
    #[test]
    fn everything_the_engine_says_goes_is_named_once() {
        covers!("LOC-044", "LOC-073");
        for key in [
            text!("retention.query_history_days"),
            text!("retention.known_names_days"),
            text!("retention.usage_history_days"),
            text!("retention.activity_days"),
            text!("retention.activity_mib"),
            text!("store.size_limit_mib"),
        ] {
            let after = Settings::default();
            let highest = after.get(key.as_str()).unwrap().as_u64().unwrap();
            let highest = highest.saturating_add(1);
            let before = with(after.clone(), key.as_str(), u32::try_from(highest).unwrap());
            let asked = refusal(&[(text!("confirm"), key), (text!("confirm_with"), text!(""))]);
            let of = |error: &Error| {
                let statement = Statement::of_refused_settings(error, &before, &after);
                statement.and_then(|asked| asked.deletes())
            };
            let said = of(&asked
                .with_fact(text!("deletes_activity"), 3_u64)
                .with_fact(text!("deletes_query_history"), 2_u64)
                .with_fact(text!("deletes_premigration_copy"), true));
            let said = said.unwrap();
            assert!(said.contains('3') && said.contains('2'), "{said}");
            assert_eq!(
                said.matches(&crate::app::data::copy_goes_too()).count(),
                1,
                "{key}: {said}"
            );
        }
    }

    /// A sentence about what a lowered limit deletes is followed by what stays all the same.
    #[test]
    fn what_a_lowered_limit_leaves_out_is_said_after_what_it_deletes() {
        covers!("LOC-044", "LOC-023");
        let after = Settings::default();
        let days = "retention.activity_days";
        let facts = [
            (text!("confirm"), text!("retention.activity_days")),
            (text!("confirm_with"), text!("")),
        ];
        let asked = refusal(&facts).with_fact(text!("leaves_activity"), true);
        let deletes = |before: u32| {
            let before = with(after.clone(), days, before);
            Statement::of_refused_settings(&asked, &before, &after)
                .unwrap()
                .deletes()
        };
        let said = deletes(60).unwrap();
        assert!(said.ends_with("as it is stored: Activity log."), "{said}");
        // A longer period deletes nothing, so nothing is said to stay.
        assert_eq!(deletes(7), None);
    }

    /// Only names are written here; which settings weaken a protection is the engine's table.
    #[test]
    fn every_setting_the_engine_asks_about_has_a_name_in_words() {
        covers!("SEC-131");
        for row in TABLE.iter().filter(|row| row.weakens.is_some()) {
            let value = Settings::default().get(row.key).unwrap();
            let (name, _, _) = change_words(&SettingChange {
                key: row.key,
                from: value.clone(),
                to: value,
                weakens: true,
            });
            assert_ne!(name, row.key, "no name in words");
        }
        let mut off = Settings::default();
        off.set("undo.capture", &false.into()).unwrap();
        assert_eq!(
            Statement::of_settings(&Settings::default(), &off).lines(),
            ["Keep what a change replaces, for Undo: On to Off"]
        );
    }

    #[test]
    fn texts_are_sent_only_after_the_user_confirmed_what_was_asked() {
        covers!("SEC-131");
        let statement = |text: &str| Statement {
            changes: vec![Weakened::ReadOnly {
                from: true,
                to: false,
            }],
            texts: vec![text.to_owned()],
            goes: Vec::new(),
        };
        let mut save = Confirming::default();
        // Nothing asked: nothing to confirm.
        assert_eq!(save.confirm(), None);
        save.send(1);
        assert_eq!(save.sent(), Some(&1));
        assert_eq!(save.confirm(), None, "confirmed before anything was asked");
        assert_eq!(save.sent(), Some(&1), "the request on its way was lost");
        save.answered(Some(statement("Alpha")));
        assert_eq!(save.asked(), Some((&1, &statement("Alpha"))));
        assert_eq!(save.sent(), None);
        // Declined: idle, and nothing left to confirm.
        save.cancel();
        assert_eq!(save, Confirming::Idle);
        assert_eq!(save.confirm(), None);
        // Confirmed: sent with the texts. Refused again, as after a rename: asked again.
        save.send(2);
        save.answered(Some(statement("Alpha")));
        assert_eq!(save.confirm(), Some((2, statement("Alpha").into_given())));
        save.answered(Some(statement("Beta")));
        assert_eq!(save.confirm(), Some((2, statement("Beta").into_given())));
        save.answered(None);
        assert_eq!(save, Confirming::Idle);
    }
}
