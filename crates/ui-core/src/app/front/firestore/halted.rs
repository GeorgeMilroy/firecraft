//! A read that was asked for and brought nothing: it was refused, stopped, or not agreed to. What
//! was there before it stays, and this says what is missing and what to do.

use firecraft_engine::LeadsTo;
use firecraft_i18n::tr;
use firecraft_model::{Category, Error};

use super::query::index::{Index, Refusal};
use super::words::{Sought, after_too_large, refusal};
use crate::app::view::{ErrorReport, said};
use crate::wire;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The user said no to the question before a large read (PRD-015).
    Declined,
    Stopped,
    Refused,
}

/// Whether `said` is what the emulator says of an order that it does not serve (KC-544).
fn is_of_key_scans(said: &str) -> bool {
    let words = [wire!("descending"), wire!("key"), wire!("scans")];
    said.contains(&words.join(" "))
}

/// See the module documentation.
#[derive(Clone, Debug)]
pub struct Halted {
    pub why: Why,
    /// What was not read, and what to do about it.
    pub report: ErrorReport,
    /// What the server said to a refusal, cleaned: shown as inert text.
    pub said: Option<String>,
    /// The web address in that, whole even where `said` is cut. It is opened after a question
    /// alone (SEC-032).
    pub link: Option<Result<String, String>>,
    /// The index that a refused query may need.
    pub index: Option<Index>,
}

impl Halted {
    /// With what came with the refusal.
    pub(super) fn with(self, refusal: Refusal) -> Self {
        let Refusal { said, link, index } = refusal;
        Self {
            said,
            link,
            index,
            ..self
        }
    }

    pub(super) fn declined(what: String) -> Self {
        let next = tr!("You chose not to read that much. Choose Try again to be asked once more.");
        Self::of(Why::Declined, what, next)
    }

    pub(super) fn stopped(what: String) -> Self {
        let next = tr!("Reading was stopped. Choose Try again to read it.");
        Self::of(Why::Stopped, what, next)
    }

    /// The server ended its answer early.
    pub(super) fn stopped_by_server(what: String, next_step: String) -> Self {
        Self::of(Why::Refused, what, next_step)
    }

    /// A document was changed, and what it is now could not be read.
    pub(super) fn change_not_read() -> Self {
        let what = tr!(
            "A document that was changed could not be read again, so what is shown may be from \
             before."
        );
        let next = tr!("Choose Try again to read the documents again.");
        Self::of(Why::Refused, what, next)
    }

    /// The last document of a page cannot be read as far as the next page needs (FS-044).
    pub(super) fn next_page_unknown() -> Self {
        let what = tr!("The next page cannot be asked for. What arrived is shown.");
        let next = tr!(
            "The page ends with a document whose value in a field that the query orders by cannot \
             be read here, so it is not known where the next page begins. Order by another field, \
             or choose Try again once that document has been changed, which reads the documents \
             from the first page on."
        );
        Self::of(Why::Refused, what, next)
    }

    /// What was read is of the project that the connection was of before.
    pub(super) fn another_project() -> Self {
        let what = tr!(
            "The connection is of another project now, so what was read of the one before is not \
             shown any more."
        );
        let next = tr!("Choose Try again to run the query on the project it is of now.");
        Self::of(Why::Refused, what, next)
    }

    /// What was read is of where the connection led before, `was`, and it leads to `now`.
    pub(super) fn leads_elsewhere(was: &LeadsTo, now: &LeadsTo) -> Self {
        if was.project() != now.project() {
            let next = tr!("Choose Try again to read it in the project it is of now.");
            let mut halted = Self::another_project();
            halted.report.next_step = next;
            return halted;
        }
        let what = match (was.is_emulator(), now.is_emulator()) {
            (false, _) => tr!(
                "The connection leads to an emulator now, so what was read of the real project is \
                 not shown any more."
            ),
            (true, false) => tr!(
                "The connection leads to the real project now, so what was read of the emulator is \
                 not shown any more."
            ),
            (true, true) => tr!(
                "The connection leads to an emulator at another address now, so what was read of \
                 the one before is not shown any more."
            ),
        };
        let next = tr!("Choose Try again to read it where the connection leads now.");
        Self::of(Why::Refused, what, next)
    }

    fn of(why: Why, what: String, next_step: String) -> Self {
        Self {
            why,
            report: ErrorReport {
                next_step,
                ..said(what)
            },
            said: None,
            link: None,
            index: None,
        }
    }

    /// `error` refused what was `asked` for.
    pub(super) fn refused(error: &Error, what: &str, asked: Sought) -> Self {
        Self {
            why: Why::Refused,
            report: refusal(error, what, asked),
            said: None,
            link: None,
            index: None,
        }
    }

    /// What to do about a refusal of the emulator that a real database may not give: it reads no
    /// documents downwards by their ID alone (FS-305, KC-544, KC-565).
    #[must_use]
    pub fn on_emulator(&self) -> Option<String> {
        let said = self.said.as_ref()?;
        (self.why == Why::Refused && is_of_key_scans(said)).then(|| {
            tr!(
                "The emulator does not serve a descending order on the document ID alone. Add an \
                 order on a field before it, then run the query again."
            )
        })
    }

    /// `error` refused a query, whose text the user can change.
    pub(super) fn refused_query(error: &Error, what: &str, asked: Sought) -> Self {
        let mut refused = Self::refused(error, what, asked);
        let of_the_query = matches!(
            error.category(),
            Category::InvalidInput | Category::Conflict
        );
        if of_the_query && after_too_large(error, asked).is_none() {
            refused.report.next_step =
                tr!("The details hold what the server said. Change the query, then run it again.");
        }
        refused
    }
}
