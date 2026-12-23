//! Finding out what became of a change without an answer (JOB-260, FS-302). The log judges it, by
//! its entry and by what the documents are now, and nothing here judges it again: only where the
//! log holds nothing to compare with is the document of an editor read, for the editor to compare
//! it with what is typed there.

use firecraft_engine::commands::activity::{
    EntryView, LookUp, LookUpOutput, LookUpParams, LookedUpView, OutcomeName,
};
use firecraft_engine::commands::firestore::GetOutput;
use firecraft_engine::firestore::undo;
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::DatabaseName;

use super::rows;
use super::running::{LargeRead, Reader, Running};
use super::spot::Spot;
use super::versions::Version;
use super::words;
use super::writing::{get, version_in};
use crate::app::view::ErrorReport;

/// Asks the log what became of `entry`, a change of `documents` documents at `base`. That many
/// reads are what the button named.
pub(super) fn ask(
    engine: &Reader,
    base: &Spot,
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
    engine.call_confirming::<LookUp>(params, Some(named))
}

/// The document as it was read; an error when it cannot be read here.
pub(super) fn version_of(read: &LookedUpView, this: &DatabaseName) -> Result<Option<Version>, ()> {
    let Some(json) = &read.now else {
        return Ok(None);
    };
    let document = rows::document(&json.to_string(), this).ok_or(())?;
    Version::of(document).map(|(_, it)| Some(it)).ok_or(())
}

/// Whether the change of `entry` was made, as the log knows by now; none when it does not.
pub(super) const fn was_made(entry: &EntryView) -> Option<bool> {
    match entry.outcome {
        OutcomeName::Succeeded => Some(true),
        OutcomeName::Failed | OutcomeName::Cancelled => Some(false),
        OutcomeName::Unknown => None,
    }
}

/// Why it is still not known, and what to do about it.
pub(super) fn failed(error: &Error, what: &str) -> ErrorReport {
    let mut report = words::refusal(error, what, words::Sought::Documents);
    let code = error.code();
    if code == undo::UNDO_TOO_EARLY {
        report.next_step = tr!(
            "The server may still apply what was sent. It can be looked up a few minutes after \
             it was sent."
        );
    } else if let Some(why) = never(error) {
        report.next_step = tr!("It cannot be looked up: {reason}.", reason = why);
    }
    report
}

/// Why it can never be looked up; none when it may be, later.
pub(super) fn never(error: &Error) -> Option<String> {
    let code = error.code();
    if code == undo::ENTRY_NOT_FOUND {
        Some(tr!("its entry is not in the activity log any more"))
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
    pub entry: Option<EntryView>,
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
    Document(Option<Box<EntryView>>, Running<GetOutput>),
}

/// Why it is still not known; none where the document came in a form that is not known here.
pub(super) type Failure = Option<Error>;

impl Check {
    pub(super) fn begin(engine: &Reader, spot: &Spot, entry: u64) -> Self {
        Self::Log(ask(engine, spot, entry, 1))
    }

    /// What was found, once that is known.
    pub(super) fn ended(
        &mut self,
        engine: &Reader,
        spot: &Spot,
        this: &DatabaseName,
    ) -> Option<Result<Checked, Failure>> {
        let read = |entry| Self::Document(entry, get(engine, spot));
        match self {
            Self::Log(running) => match running.ended()? {
                Ok(output) => {
                    let Some(document) = output.documents.first() else {
                        *self = read(Some(Box::new(output.change)));
                        return None;
                    };
                    let told = match was_made(&output.change) {
                        Some(true) => Told::Made,
                        Some(false) => Told::NotMade,
                        None if document.state == crate::wire!("not_told") => Told::Nothing,
                        None => Told::Neither,
                    };
                    Some(match version_of(document, this) {
                        Ok(now) => Ok(Checked {
                            told,
                            now,
                            entry: Some(output.change),
                        }),
                        Err(()) => Err(None),
                    })
                }
                // The log was cleared: the document can be read all the same.
                Err(error) if error.code() == undo::ENTRY_NOT_FOUND => {
                    *self = read(None);
                    None
                }
                Err(error) => Some(Err(Some(error))),
            },
            Self::Document(entry, running) => {
                let result = running.ended()?;
                let entry = entry.take().map(|entry| *entry);
                let told = match entry.as_ref().and_then(was_made) {
                    Some(true) => Told::Made,
                    Some(false) => Told::NotMade,
                    None => Told::Nothing,
                };
                Some(match result.map(|output| version_in(&output, this)) {
                    Ok(Ok(now)) => Ok(Checked { told, now, entry }),
                    Ok(Err(())) => Err(None),
                    Err(error) => Err(Some(error)),
                })
            }
        }
    }
}
