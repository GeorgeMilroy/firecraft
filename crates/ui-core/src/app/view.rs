//! What a view knows about content it asked the engine for (UX-160), and the one place that
//! turns an engine error into what the interface shows (ARC-050).

use std::cell::RefCell;

use firecraft_engine::commands::data::DataFamily;
use firecraft_engine::connections::view::UNKNOWN;
use firecraft_engine::firestore::writes::OUTCOME_UNKNOWN;
use firecraft_i18n::tr;
use firecraft_model::{Category, Error, ErrorCode};

use super::data::family_name;
use crate::wire;

thread_local! {
    /// The errors told in this session, for the diagnostics (ARC-082). The interface is one
    /// thread, and nothing of an error but its category and its code is kept.
    static TOLD: RefCell<Vec<(Category, ErrorCode)>> = const { RefCell::new(Vec::new()) };
}

fn note(source: (Category, ErrorCode)) {
    TOLD.with_borrow_mut(|told| {
        told.retain(|other| *other != source);
        told.insert(0, source);
        told.truncate(crate::tokens::palette::RECENT_ERRORS);
    });
}

/// The errors told in this session, by category and code, the latest first (ARC-082).
#[must_use]
pub fn recent_errors() -> Vec<(Category, ErrorCode)> {
    TOLD.with_borrow(Clone::clone)
}

/// What an error panel says (ARC-050): the kind of error, what happened, what to do next, and
/// the technical detail, folded away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorReport {
    pub category: String,
    pub message: String,
    pub next_step: String,
    pub detail: String,
    /// The error's category and code, when the report is of an engine error: what the
    /// diagnostics bundle counts (ARC-082). Never the message or the detail, which may name a
    /// project or a path.
    pub source: Option<(firecraft_model::Category, firecraft_model::ErrorCode)>,
}

/// What a view knows about content it asked the engine for.
#[derive(Clone, Debug)]
pub enum Load<T> {
    /// The engine is working on it.
    Loading,
    /// It is here.
    Ready(T),
    /// It could not be had; the report says why and what to do.
    Failed(ErrorReport),
}

impl<T> Load<T> {
    /// The content, once it is here.
    #[must_use]
    pub const fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            Self::Loading | Self::Failed(_) => None,
        }
    }

    /// Whether the engine is still working on it.
    #[must_use]
    pub const fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }
}

/// The kind of saved data that `error` names in its fact `family`, in words.
fn family_of(error: &Error) -> Option<String> {
    let named = error.fact(wire!("family"))?.as_text()?;
    let mut all = DataFamily::ALL.into_iter();
    all.find(|family| family.id().as_str() == named)
        .map(family_name)
}

/// The error report of ARC-050 for an engine `error` met while doing `what`: its category in
/// words, what failed, the next step, and the code as the detail.
///
/// This is the one place that turns an engine error into what the interface shows: every error
/// panel is built here or by [`cancelled`]. The detail holds the error's code and nothing the
/// error came with, and the next step at most the name of a kind of saved data, so no payload
/// reaches the screen unredacted: an engine error carries static text and numbers only.
#[must_use]
pub fn report(error: &Error, what: &str) -> ErrorReport {
    note((error.category(), error.code()));
    // Its category is that of what kept the answer away, and says nothing of the change (JOB-260).
    let (category, next_step) = if error.code() == OUTCOME_UNKNOWN {
        let look = tr!("Look at what is there now before you try again.");
        (tr!("Outcome not known"), look)
    } else if error.code() == UNKNOWN {
        // Starting again changes nothing about it (LOC-015).
        let look = tr!(
            "The connection cannot be read, or it is not saved any more. Home lists those that are \
             there."
        );
        (category_name(error.category()), look)
    } else if error.code().as_str() == wire!("store.family.refused") {
        // Neither this platform nor starting again has to do with it (LOC-023).
        let erase = tr!("Erase all data");
        let instead = match family_of(error) {
            Some(kind) => tr!(
                "This version does not read a part of your saved data as it is stored, and leaves \
                 it untouched: {kind}. A newer version may read it; {erase}, in Settings under \
                 Data, removes it together with everything else that FireCraft saved.",
                kind = kind,
                erase = erase
            ),
            None => tr!(
                "This version does not read a part of your saved data as it is stored, and leaves \
                 it untouched. A newer version may read it; {erase}, in Settings under Data, \
                 removes it together with everything else that FireCraft saved.",
                erase = erase
            ),
        };
        (category_name(error.category()), instead)
    } else if error.code().as_str() == wire!("store.family.needs_migration")
        && let Some(kind) = family_of(error)
    {
        // Settings, Data gives the reason for each kind (LOC-021).
        let instead = tr!(
            "A part of your saved data is not used until it is brought up to this version: {kind}. \
             Settings, Data says why that has not ended.",
            kind = kind
        );
        (category_name(error.category()), instead)
    } else {
        (category_name(error.category()), next_step(error.category()))
    };
    ErrorReport {
        category,
        message: what.to_owned(),
        next_step,
        detail: error.code().as_str().to_owned(),
        source: Some((error.category(), error.code())),
    }
}

/// The report of an engine `error` that a screen says in a sentence of its own, `sentence`,
/// where a short banner fits better than the error panel: the sentence is the message, and the
/// error's category and code are its source, as for [`report`].
#[must_use]
pub fn stated(error: &Error, sentence: String) -> ErrorReport {
    report(error, &sentence)
}

/// The same where the sentence says what to do, so that the general next step of the error is
/// left out.
#[must_use]
pub fn stated_alone(error: &Error, sentence: String) -> ErrorReport {
    ErrorReport {
        category: String::new(),
        next_step: String::new(),
        ..stated(error, sentence)
    }
}

/// The report of something a screen refused by itself, with no engine error: nothing to count.
#[must_use]
pub fn said(sentence: String) -> ErrorReport {
    ErrorReport {
        category: String::new(),
        message: sentence,
        next_step: String::new(),
        detail: String::new(),
        source: None,
    }
}

/// The error report for a request that was cancelled before it finished.
#[must_use]
pub fn cancelled(what: &str) -> ErrorReport {
    ErrorReport {
        category: category_name(Category::Cancelled),
        message: what.to_owned(),
        next_step: next_step(Category::Cancelled),
        detail: tr!("The request was cancelled before it finished."),
        source: None,
    }
}

pub fn category_name(category: Category) -> String {
    match category {
        Category::Auth => tr!("Sign-in problem"),
        Category::Permission => tr!("Permission problem"),
        Category::NotFound => tr!("Not found"),
        Category::Conflict => tr!("Conflict"),
        Category::Quota => tr!("Limit reached"),
        Category::Network => tr!("Network problem"),
        Category::InvalidInput => tr!("Invalid input"),
        Category::Unsupported => tr!("Not supported here"),
        Category::Cancelled => tr!("Cancelled"),
        Category::Internal => tr!("Internal error"),
    }
}

fn next_step(category: Category) -> String {
    match category {
        Category::Network => tr!("Check the connection and try again."),
        Category::Cancelled => tr!("Open this view again to retry."),
        Category::Unsupported => tr!("This platform cannot do this; the reason is in the details."),
        Category::Auth
        | Category::Permission
        | Category::NotFound
        | Category::Conflict
        | Category::Quota
        | Category::InvalidInput
        | Category::Internal => {
            tr!("Restart FireCraft. If this happens again, report it with the details below.")
        }
    }
}

/// What may be behind a failure `code` of a request to Google's hosts that ended before TLS: a
/// network with a proxy, which this version does not use (SEC-028). None for another failure.
#[must_use]
pub fn proxy_hint(code: &str) -> Option<String> {
    let before_tls = [wire!("network.connect"), wire!("network.timeout")];
    before_tls.contains(&code).then(|| {
        tr!(
            "One possible cause is a network that requires a proxy, which FireCraft does not \
             support until release 0.2."
        )
    })
}

/// A file's name as the system or the browser gives it, made safe to show and to speak: every
/// control and format character (a right-to-left override among them) replaced by a visible
/// mark, as [`OutsideText`](firecraft_model::OutsideText) does, and cut at
/// [`FILE_NAME_CHARACTERS`](crate::tokens::FILE_NAME_CHARACTERS) with an ellipsis (SEC-128). Whoever named the file is outside
/// FireCraft.
pub fn file_name(raw: &str) -> String {
    let cleaned = firecraft_model::OutsideText::clean(raw);
    let shown = cleaned.shown();
    if shown
        .chars()
        .nth(crate::tokens::FILE_NAME_CHARACTERS)
        .is_none()
    {
        return shown.to_owned();
    }
    let mut cut: String = shown
        .chars()
        .take(crate::tokens::FILE_NAME_CHARACTERS)
        .collect();
    cut.push(firecraft_model::outside::ELLIPSIS);
    cut
}

#[cfg(test)]
mod tests {
    use firecraft_model::{Category, Error, error_code, text};

    use firecraft_engine::commands::data::DataFamily;

    use super::{OUTCOME_UNKNOWN, UNKNOWN, cancelled, proxy_hint, report};
    use crate::app::data::family_name;

    /// Whatever kept the answer away, a change that may have been made is not headed as a refusal,
    /// and nobody is told to send it again.
    #[test]
    fn an_outcome_that_is_not_known_has_a_heading_of_its_own() {
        firecraft_testkit::covers!("ARC-050");
        for category in Category::ALL {
            let shown = report(&Error::new(category, OUTCOME_UNKNOWN), "It is not known.");
            assert_eq!(shown.category, "Outcome not known", "{category:?}");
            assert!(shown.next_step.starts_with("Look at what is there"));
            assert_eq!(shown.source, Some((category, OUTCOME_UNKNOWN)));
        }
    }

    /// Starting again does not bring back a connection that cannot be read.
    #[test]
    fn a_connection_that_is_not_there_is_looked_for_and_not_restarted_for() {
        firecraft_testkit::covers!("ARC-050", "LOC-015");
        let shown = report(
            &Error::new(Category::NotFound, UNKNOWN),
            "It was not removed.",
        );
        assert!(
            shown
                .next_step
                .contains("cannot be read, or it is not saved")
        );
        assert!(!shown.next_step.contains("Restart"));
        assert_eq!(shown.detail, "connections.unknown");
    }

    /// Where the error names the kind of saved data that is not used, so does the next step.
    #[test]
    fn a_kind_of_saved_data_that_is_not_used_is_named_where_the_error_names_it() {
        firecraft_testkit::covers!("ARC-050", "LOC-023", "CON-136");
        let refused = Error::new(Category::Unsupported, error_code!("store.family.refused"));
        let waits = Error::new(
            Category::Conflict,
            error_code!("store.family.needs_migration"),
        );
        let start = "This version does not read a part of your saved data";
        for family in DataFamily::ALL {
            let name = family_name(family);
            let of = |error: &Error| {
                let error = error.clone().with_fact(text!("family"), family.id());
                report(&error, "It was not removed.").next_step
            };
            assert!(of(&refused).starts_with(start), "{name}");
            assert!(of(&refused).contains(&format!(": {name}. ")), "{name}");
            assert!(of(&waits).contains(&format!(": {name}. ")), "{name}");
            assert!(of(&waits).contains("Settings, Data"), "{name}");
        }
        let unnamed = report(&refused, "It was not removed.").next_step;
        assert!(unnamed.starts_with(start));
        assert!(!unnamed.contains(':'), "{unnamed}");
    }

    #[test]
    fn a_failure_before_tls_names_a_proxy_among_the_causes_and_no_other_does() {
        firecraft_testkit::covers!("SEC-028");
        for code in ["network.connect", "network.timeout"] {
            let hint = proxy_hint(code).unwrap_or_default();
            assert!(hint.contains("proxy"), "{code}");
            assert!(hint.contains("release 0.2"), "{code}");
        }
        for code in ["network.tls", "network.tls_certificate", "network.body", ""] {
            assert_eq!(proxy_hint(code), None, "{code}");
        }
    }

    #[test]
    fn every_category_is_shown_with_its_name_a_message_and_a_next_step_and_only_the_code() {
        firecraft_testkit::covers!("ARC-050");
        let mut names = Vec::new();
        for category in Category::ALL {
            let error = Error::new(category, error_code!("demo.failed"));
            let shown = report(&error, "The list could not be read.");
            assert!(!shown.category.trim().is_empty(), "{category:?}");
            assert_eq!(shown.message, "The list could not be read.");
            assert!(!shown.next_step.trim().is_empty(), "{category:?}");
            // The detail is the code alone: nothing else the error came with.
            assert_eq!(shown.detail, "demo.failed", "{category:?}");
            assert_eq!(shown.source, Some((category, error.code())));
            names.push(shown.category);
        }
        // Each category has a name of its own, so that what is shown tells them apart.
        let mut distinct = names.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), names.len(), "{names:?}");
        let stopped = cancelled("The list could not be read.");
        assert!(!stopped.category.is_empty() && !stopped.next_step.is_empty());
        assert!(stopped.source.is_none());
    }
}
