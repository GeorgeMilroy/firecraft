//! Finding out what became of a change without an answer (JOB-260, FS-302). The log judges it, by
//! its entry and by what the documents are now, and nothing here judges it again: only where the
//! log holds nothing to compare with is the document of an editor read, for the editor to compare
//! it with what is typed there.

use firecraft_engine::LeadsTo;
use firecraft_engine::commands::activity::{LookUp, LookUpOutput, LookUpParams, LookedUpView};
use firecraft_engine::commands::firestore::GetOutput;
use firecraft_engine::firestore::undo;
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::{DatabaseName, Timestamp};

use super::rows;
use super::running::{LargeRead, Reader, Running};
use super::spot::Spot;
use super::versions::Version;
use super::words;
use super::writing::{get_there, not_read, version_in};
use crate::app::view::ErrorReport;
use crate::wire;

/// Asks the log what became of `entry`, a change of `documents` documents at `base`, sent where `to`
/// says. That many reads are what the button named.
pub(super) fn ask(
    engine: &Reader,
    (base, to): (&Spot, &LeadsTo),
    entry: u64,
    documents: usize,
) -> Running<LookUpOutput> {
    let items = u64::try_from(documents).unwrap_or(u64::MAX);
    let named = LargeRead {
        loaded: 0,
        items,
        up_to: items,
    };
    let params = LookUpParams {
        connection: base.connection.clone(),
        database: base.database.clone(),
        entry,
    };
    engine.call_there::<LookUp>(params, Some(named), to)
}

/// The document as it was read; an error when it cannot be read here.
pub(super) fn version_of(read: &LookedUpView, this: &DatabaseName) -> Result<Option<Version>, ()> {
    let Some(json) = &read.now else {
        return Ok(None);
    };
    let document = rows::document(&json.to_string(), this).ok_or(())?;
    Version::of(document).map(|(_, it)| Some(it)).ok_or(())
}

/// The time `at`, as the engine writes it.
pub(super) fn time_of(at: Option<&String>) -> Option<Timestamp> {
    Timestamp::parse_rfc3339(at?).ok()
}

/// That the log does not hold what was found, and why; none when it does or has nothing to hold.
pub(super) fn unkept(open: Option<&str>, code: Option<&str>) -> Option<String> {
    let open = open?;
    if open == wire!("not_stored") {
        Some(tr!(
            "The activity log could not take that, so its entry stays as it was. The code of the \
             error is {code}.",
            code = code.unwrap_or_default()
        ))
    } else if open == wire!("entry_gone") {
        Some(tr!("Its entry is not in the activity log any more."))
    } else {
        None
    }
}

/// `text` with what [`unkept`] says of `output`.
pub(super) fn with_unkept(text: String, output: Option<&LookUpOutput>) -> String {
    let more = output.and_then(|output| unkept(output.open, output.code.as_deref()));
    match more {
        Some(more) => format!("{text} {more}"),
        None => text,
    }
}

/// Why it is still not known, and what to do about it.
pub(super) fn failed(error: &Error, what: &str) -> ErrorReport {
    let mut report = words::refusal(error, what, words::Sought::Documents);
    let code = error.code();
    if code.as_str() == wire!("connections.changed_meanwhile") {
        report.next_step = not_read();
    } else if code == undo::UNDO_TOO_EARLY {
        report.next_step = tr!(
            "The server may still apply what was sent. It can be looked up a few minutes after \
             it was sent."
        );
    } else if let Some(why) = never(error) {
        report.next_step = tr!("It cannot be looked up: {reason}.", reason = why);
    }
    report
}

/// Whether the log can never tell of an entry, for `error`, though its document can be read: the
/// entry is gone or cannot be read, or the saved version is not the one of the change. Any other
/// error of the store may pass, and the entry can be looked up again then.
fn is_of_the_entry(error: &Error) -> bool {
    let code = error.code();
    code == undo::ENTRY_NOT_FOUND
        || code == undo::UNDO_SNAPSHOT_MISMATCH
        || code.as_str() == wire!("store.record.unreadable")
}

/// Why it can never be looked up; none when it may be, later.
pub(super) fn never(error: &Error) -> Option<String> {
    let code = error.code();
    if code == undo::ENTRY_NOT_FOUND {
        Some(tr!("its entry is not in the activity log any more"))
    } else if code.as_str() == wire!("store.record.unreadable") {
        Some(tr!("its entry in the activity log cannot be read"))
    } else if code == undo::UNDO_TARGET_CHANGED {
        Some(tr!(
            "the connection does not reach what it reached when it was made"
        ))
    } else if code == undo::UNDO_SNAPSHOT_MISMATCH {
        Some(tr!(
            "the version that was kept is not the one of this change"
        ))
    } else {
        None
    }
}

/// What became of the one document of an editor.
pub(super) struct Checked {
    /// What the log says: made, not made, or neither.
    pub told: Told,
    pub now: Option<Version>,
    /// When it was not there, where it is not.
    pub gone: Option<Timestamp>,
    /// What the log found; none when it holds no such entry, or none that can be read.
    pub output: Option<LookUpOutput>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Told {
    Made,
    NotMade,
    /// The document is neither what it was nor what it was to be.
    Neither,
    /// The log holds nothing to tell it by.
    Nothing,
}

/// The document of an editor is looked up.
pub(super) enum Check {
    Log(Running<LookUpOutput>),
    /// The log did not read it.
    Document(Option<Box<LookUpOutput>>, Running<GetOutput>),
}

/// Why it is still not known; none where the document came in a form that is not known here.
pub(super) type Failure = Option<Error>;

impl Check {
    /// Of the document at `spot`, whose change was sent where `to` says.
    pub(super) fn begin(engine: &Reader, (spot, to): (&Spot, &LeadsTo), entry: u64) -> Self {
        Self::Log(ask(engine, (spot, to), entry, 1))
    }

    /// What was found, once that is known. The document is read only where the change was sent: the
    /// one at the same path elsewhere says nothing of it.
    pub(super) fn ended(
        &mut self,
        engine: &Reader,
        (spot, to): (&Spot, &LeadsTo),
        this: &DatabaseName,
    ) -> Option<Result<Checked, Failure>> {
        let read = |found| Self::Document(found, get_there(engine, spot, to));
        match self {
            Self::Log(running) => match running.ended()? {
                Ok(output) => {
                    let Some(document) = output.documents.first() else {
                        *self = read(Some(Box::new(output)));
                        return None;
                    };
                    let told = match output.made {
                        Some(true) => Told::Made,
                        Some(false) => Told::NotMade,
                        None if document.state == wire!("not_told") => Told::Nothing,
                        None => Told::Neither,
                    };
                    Some(match version_of(document, this) {
                        Ok(now) => Ok(Checked {
                            told,
                            now,
                            gone: time_of(output.gone_at.as_ref()),
                            output: Some(output),
                        }),
                        Err(()) => Err(None),
                    })
                }
                Err(error) if is_of_the_entry(&error) => {
                    *self = read(None);
                    None
                }
                Err(error) => Some(Err(Some(error))),
            },
            Self::Document(found, running) => {
                let result = running.ended()?;
                let output = found.take().map(|output| *output);
                let told = match output.as_ref().and_then(|output| output.made) {
                    Some(true) => Told::Made,
                    Some(false) => Told::NotMade,
                    None => Told::Nothing,
                };
                let read = result.map(|read| (version_in(&read, this), read.gone_at));
                Some(match read {
                    Ok((Ok(now), gone)) => Ok(Checked {
                        told,
                        now,
                        gone: time_of(gone.as_ref()),
                        output,
                    }),
                    Ok((Err(()), _)) => Err(None),
                    Err(error) => Err(Some(error)),
                })
            }
        }
    }
}
