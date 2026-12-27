//! Asking before a change that weakens a protection (SEC-131), without a toolkit: whether an
//! answer is an answer to what the user was shown, and what lowering a limit deletes (LOC-044).
//!
//! The engine judges a change by what is saved when it writes. An interface tells it which changes
//! the user was shown ([`Given::of`](firecraft_engine::Given::of)), so that another change that
//! took their place meanwhile is never saved. What is here keeps an interface from asking about,
//! or taking an answer to, something that no longer holds.

mod statement;

use firecraft_engine::connections::view::{ConnectionView, MethodName, Tag};
use firecraft_engine::settings::SettingChange;
use firecraft_engine::{CONFIRMATION_REQUIRED, LeadsTo, StatedChange};
use firecraft_i18n::tr;
use firecraft_model::Error;

pub use self::statement::{Confirming, Statement, Weakened, change_words};
use crate::wire;

/// A confirmation that is drawn anew in every frame from what is saved then: it remembers what the
/// last frame showed, since a press is on what was drawn before it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Question {
    drawn: Option<Vec<StatedChange>>,
}

impl Question {
    /// Says whether `pressed`, taken in by the frame that draws the changes `now`, confirms them:
    /// only when the frame before drew the same ones. Otherwise the confirmation stays, showing
    /// `now`, and asks again.
    pub fn confirms(&mut self, now: Vec<StatedChange>, pressed: bool) -> bool {
        let same = self.drawn.as_ref() == Some(&now);
        self.drawn = Some(now);
        pressed && same
    }

    /// The confirmation closed: the next one shows nothing yet.
    pub fn close(&mut self) {
        self.drawn = None;
    }
}

/// Whether a confirmation made for the connection `asked` is still true of it as it is `now`,
/// listed under the same ID: the same name, which confirms it, environment tag, read-only state and
/// place it leads to. When it is not, or the connection is gone, the confirmation closes and nothing
/// is saved.
#[must_use]
pub fn still_holds(asked: &ConnectionView, now: Option<&ConnectionView>) -> bool {
    now.is_some_and(|now| {
        now.id == asked.id
            && now.name == asked.name
            && now.environment == asked.environment
            && now.read_only == asked.read_only
            && !leads_elsewhere(asked, now)
    })
}

/// Whether the connection `asked` leads elsewhere as it is `now`: to another project, or to an
/// emulator instead of the real project. What was asked about it was asked of another place, whose
/// databases can have the same names (LOC-041).
#[must_use]
pub fn leads_elsewhere(asked: &ConnectionView, now: &ConnectionView) -> bool {
    now.id == asked.id && LeadsTo::of(now) != LeadsTo::of(asked)
}

/// Whether a question about the connection `asked` still shows it as it is `now`: by its name and
/// its environment tag. When it does not, the question is asked anew, since the user may have
/// answered it for what is Production by now (SEC-051).
#[must_use]
pub fn shows(asked: &ConnectionView, now: &ConnectionView) -> bool {
    now.name == asked.name && now.environment == asked.environment
}

/// What the open questions about a removal are about: a connection, the credential of one, and an
/// account by its ID.
#[derive(Clone, Copy, Default)]
pub struct Asked<'a> {
    pub removal: Option<&'a ConnectionView>,
    pub credential: Option<&'a ConnectionView>,
    pub account: Option<&'a str>,
}

impl Asked<'_> {
    #[must_use]
    pub const fn is_none(self) -> bool {
        self.removal.is_none() && self.credential.is_none() && self.account.is_none()
    }

    /// Whether the question shows the connection `view`, or would if it were asked now.
    fn shows(self, view: &ConnectionView) -> bool {
        let shares = |of: &ConnectionView| {
            // Which connections hold the same pasted token only the engine knows.
            let pasted = MethodName::PastedToken;
            let is_same = of.credential.is_some() && of.credential == view.credential;
            of.id == view.id || is_same || (of.method == pasted && view.method == pasted)
        };
        self.removal.is_some_and(|of| of.id == view.id)
            || self.credential.is_some_and(shares)
            || (self.account.is_some() && self.account == view.credential.as_deref())
    }

    /// Whether the question says for how many other connections the key stays saved (SEC-076), which
    /// each connection with a key can change.
    fn counts(self, view: &ConnectionView) -> bool {
        let key = MethodName::ServiceAccountKey;
        let mut asked = self.removal.into_iter().chain(self.credential);
        view.method == key && asked.any(|of| of.method == key)
    }
}

/// What the open questions about a removal say, as far as the list tells it. Once it is something
/// else they are asked anew, and not for a change that they neither show nor count.
#[derive(Clone, PartialEq, Eq)]
pub struct Said {
    /// The questions, by what each is about.
    about: [Option<String>; 3],
    /// Whether some connection cannot be read, which can keep a key saved (LOC-015).
    misses_some: bool,
    /// The connections that they show, by ID, name, tag, credential and place.
    shown: Standing,
    /// The others that they count, by ID and credential.
    counted: Vec<(String, Option<String>)>,
}

impl Said {
    #[must_use]
    pub fn of(asked: Asked<'_>, listed: &[ConnectionView], misses_some: bool) -> Self {
        let id = |view: &ConnectionView| view.id.clone();
        let (shown, others): (Vec<_>, Vec<_>) = listed.iter().partition(|view| asked.shows(view));
        let counted = others.into_iter().filter(|view| asked.counts(view));
        Self {
            about: [
                asked.removal.map(id),
                asked.credential.map(id),
                asked.account.map(str::to_owned),
            ],
            misses_some,
            shown: Standing::of(shown),
            counted: counted
                .map(|view| (view.id.clone(), view.credential.clone()))
                .collect(),
        }
    }

    /// Whether the same questions say something else `now`.
    #[must_use]
    pub fn is_other(&self, now: &Self) -> bool {
        self.about == now.about && self != now
    }
}

/// Connections as far as what a change of a credential does depends on them: which there are, what
/// they are called, their environment tags, which credential each uses and where it leads.
#[derive(Clone, PartialEq, Eq)]
pub struct Standing(Vec<(String, String, Tag, Option<String>, LeadsTo)>);

impl Standing {
    #[must_use]
    pub fn of<'a>(listed: impl IntoIterator<Item = &'a ConnectionView>) -> Self {
        let one = |view: &ConnectionView| {
            let credential = view.credential.clone();
            (
                view.id.clone(),
                view.name.clone(),
                view.environment,
                credential,
                LeadsTo::of(view),
            )
        };
        Self(listed.into_iter().map(one).collect())
    }
}

/// What a question about the connection `name` says when it closed because of [`leads_elsewhere`].
#[must_use]
pub fn closed_elsewhere(name: &str) -> String {
    tr!(
        "{name} leads elsewhere now, so the question about it was closed. Nothing was changed.",
        name = name
    )
}

/// Why the engine did not do what was chosen, when what it was chosen for changed meanwhile: the
/// connection leads elsewhere, or the action would now do something else than was said.
#[must_use]
pub fn overtaken(error: &Error) -> Option<String> {
    if error.code().as_str() == wire!("connections.changed_meanwhile") {
        Some(tr!(
            "Nothing was changed: the connection leads elsewhere now. Look at it, then choose \
             again."
        ))
    } else if error.code() == CONFIRMATION_REQUIRED {
        Some(tr!(
            "Nothing was changed: what this does is not what you were shown any more. Choose it \
             again to see what it does now."
        ))
    } else {
        None
    }
}

/// What a confirmation that closed because of [`still_holds`] says in its place.
#[must_use]
pub fn no_longer_holds() -> String {
    tr!(
        "The connection changed while you were asked, so nothing was saved. Save again to see \
         what your change does now."
    )
}

/// What the change deletes at once, naming the data (LOC-044); `None` when it lowers no limit on
/// saved data. The limits of one capture for Undo hold for the captures to come (JOB-130), so
/// lowering them deletes nothing.
#[must_use]
pub fn deletes(change: &SettingChange) -> Option<String> {
    let lowered = matches!(
        (change.from.as_u64(), change.to.as_u64()),
        (Some(from), Some(to)) if to < from
    );
    if !lowered {
        return None;
    }
    let key = change.key;
    Some(if key == wire!("retention.query_history_days") {
        tr!("Every query in the history that is older than the new period is deleted at once.")
    } else if key == wire!("retention.query_history_items") {
        tr!("The oldest queries in the history beyond the new number are deleted at once.")
    } else if key == wire!("retention.known_names_days") {
        tr!("Every name seen that is older than the new period is deleted at once.")
    } else if key == wire!("retention.usage_history_days") {
        tr!("The usage history of the days before the new period is deleted at once.")
    } else if key == wire!("retention.activity_days") {
        tr!(
            "Every activity entry older than the new period is deleted at once, with what was \
             kept to undo it."
        )
    } else if key == wire!("retention.activity_mib") {
        tr!(
            "The oldest activity entries beyond the new size are deleted at once, with what was \
             kept to undo them."
        )
    } else if key == wire!("store.size_limit_mib") {
        tr!(
            "When the saved data is near the new limit, what was kept to undo the oldest changes \
             is deleted at once, so they can no longer be undone, and then the oldest activity \
             entries."
        )
    } else {
        return None;
    })
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "a test reports a failed unwrap as its failure"
)]
mod tests {
    use firecraft_engine::settings::{Section, Settings, TABLE, changes_between};
    use firecraft_testkit::covers;

    use super::*;

    #[test]
    fn a_press_confirms_only_what_the_frame_before_it_drew() {
        covers!("SEC-131");
        let days = |from: u32| {
            vec![StatedChange::setting(&SettingChange {
                key: "retention.activity_days",
                from: from.into(),
                to: 30.into(),
                weakens: true,
            })]
        };
        let mut question = Question::default();
        assert!(!question.confirms(days(60), true), "nothing was drawn yet");
        assert!(!question.confirms(days(60), false));
        assert!(question.confirms(days(60), true));
        // Another value, one change more, and none: each is drawn once before it is confirmed.
        for now in [days(90), [days(90), days(60)].concat(), Vec::new()] {
            assert!(!question.confirms(now.clone(), true));
            assert!(question.confirms(now, true));
        }
        question.close();
        assert!(!question.confirms(Vec::new(), true));
    }

    /// Every setting of saved data that can be lowered names what goes; the capture limits of
    /// Undo delete nothing.
    #[test]
    fn a_lowered_limit_names_the_data_it_deletes() {
        covers!("LOC-044");
        let mut before = Settings::default();
        let after = Settings::default();
        let limits: Vec<_> = TABLE
            .iter()
            .filter(|row| row.section == Section::Data && row.weakens.is_some())
            .filter_map(|row| Some((row.key, after.get(row.key).ok()?.as_u64()?)))
            .collect();
        for (key, value) in &limits {
            before.set(key, &value.saturating_add(1).into()).unwrap();
        }
        let mut said = Vec::new();
        for change in changes_between(&before, &after, TABLE) {
            let sentence = deletes(&change);
            assert_eq!(
                sentence.is_none(),
                change.key.starts_with("undo"),
                "{}",
                change.key
            );
            let raised = SettingChange {
                from: change.to.clone(),
                to: change.from.clone(),
                ..change
            };
            assert_eq!(deletes(&raised), None);
            said.extend(sentence);
        }
        assert_eq!(said.len(), 7);
        said.sort_unstable();
        said.dedup();
        assert_eq!(said.len(), 7, "two settings say the same");
        let size = said.iter().find(|said| said.contains("new limit")).unwrap();
        let undo = size.find("can no longer be undone").unwrap();
        assert!(undo < size.find("activity entries").unwrap());
    }
}
