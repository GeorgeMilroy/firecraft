//! A change on its way to the server. It holds everything it was made of when the user asked for
//! it: the connection, the database, the document and its version, so that nothing that is opened
//! or read since can turn it to another place. It is never dropped while it runs.

use std::rc::Rc;

use firecraft_engine::commands::activity::{RestoreAnyway, Undo, UndoOutput, UndoParams};
use firecraft_engine::commands::firestore_writes::{
    ChangedDocument, CreateDocument, CreateParams, DeleteDocument, DeleteOutput, DeleteParams,
    DeleteSelected, DeleteSelectedParams, DuplicateDocument, DuplicateOutput, DuplicateParams,
    FieldChange, NamedDocument, UpdateDocument, UpdateMany, UpdateManyParams, UpdateParams,
    ValuesFrom,
};
use firecraft_engine::firestore::writes::WriteOutput;
use firecraft_engine::{Given, LeadsTo};
use firecraft_model::firestore::{DatabaseName, DocumentPath, FieldPath, Map, Timestamp};
use firecraft_model::json::{Style, write};
use firecraft_model::typed_json::encode_fields;

use super::many::{After, Many, One, Steps};
use super::running::{Reader, Running, Step};
use super::spot::Spot;
use super::versions::{Both, Version, only};
use crate::data_views::editors::Edited;

/// What a change does.
#[derive(Clone)]
pub(super) enum Call {
    /// Creates a document with these fields.
    Create(CreateParams, Map),
    /// Leaves the document with these fields; when it was created is known.
    Update(UpdateParams, Map, Option<Timestamp>),
    Duplicate(DuplicateParams),
    Delete(DeleteParams),
    DeleteSelected(DeleteSelectedParams),
    /// Changes a field of several documents, which leaves them as they are told.
    UpdateMany(UpdateManyParams, Rc<Vec<After>>),
    Undo(UndoParams),
}

/// Fields as the engine takes them: the text keeps what a number of JSON would lose.
fn as_text(fields: &Map, this: &DatabaseName) -> String {
    write(&encode_fields(fields, this), Style::Compact)
}

/// A document in the version the user looked at.
pub(super) struct Loaded<'a> {
    pub spot: &'a Spot,
    pub path: &'a DocumentPath,
    pub this: &'a DatabaseName,
    pub version: &'a Version,
    /// Where the values of the change come from.
    pub from: ValuesFrom,
}

impl Loaded<'_> {
    /// Sends only what was changed, on condition that the document is still in this version.
    pub(super) fn save(&self, edited: &Edited) -> Call {
        let fields = only(&edited.fields, &edited.mask);
        let mask = edited.mask.iter().map(FieldPath::format).collect();
        self.update(&fields, Some(mask), edited.fields.clone())
    }

    /// Makes the document hold `fields` and nothing else, on the same condition.
    pub(super) fn overwrite(&self, fields: &Map) -> Call {
        self.update(fields, None, fields.clone())
    }

    fn update(&self, fields: &Map, update_mask: Option<Vec<String>>, after: Map) -> Call {
        let params = UpdateParams {
            connection: self.spot.connection.clone(),
            database: self.spot.database.clone(),
            path: self.path.format(),
            update_time: self.version.updated.format_rfc3339(),
            loaded: Some(self.version.text(self.path, self.this).into()),
            fields: as_text(fields, self.this).into(),
            update_mask,
            values_from: self.from,
        };
        Call::Update(params, after, self.version.created)
    }
}

/// Deletes `documents` of the database at `base`, each in the version that is given. A document
/// that is only known in part is read whole by the engine.
pub(super) fn delete(
    base: &Spot,
    this: &DatabaseName,
    documents: &[(DocumentPath, Version, bool)],
) -> Call {
    let documents = documents.iter().map(|(path, version, partial)| {
        let loaded = (!partial).then(|| version.text(path, this).into());
        NamedDocument {
            path: path.format(),
            update_time: version.updated.format_rfc3339(),
            loaded,
        }
    });
    let mut documents: Vec<NamedDocument> = documents.collect();
    let (connection, database) = (base.connection.clone(), base.database.clone());
    if documents.len() == 1
        && let Some(one) = documents.pop()
    {
        return Call::Delete(DeleteParams {
            connection,
            database,
            path: one.path,
            update_time: one.update_time,
            loaded: one.loaded,
        });
    }
    Call::DeleteSelected(DeleteSelectedParams {
        connection,
        database,
        documents,
    })
}

/// Makes `steps` in the documents of `many`, each in the version that was shown. Those that one
/// change for all leaves as they are go with it, so that the log counts them; a paste names no
/// change for them.
pub(super) fn update_many(many: &Many, steps: &Steps) -> Option<Call> {
    let named = |one: &One, changes: Option<Vec<FieldChange>>| ChangedDocument {
        path: one.path.format(),
        update_time: one.version.updated.format_rfc3339(),
        loaded: Some(one.version.text(&one.path, &many.this).into()),
        change: None,
        changes,
    };
    let (documents, change, values_from) = match steps {
        Steps::Every(step) => {
            let documents = many.documents.iter().map(|one| named(one, None));
            let change = Some(step.change(&many.this)?);
            (documents.collect(), change, ValuesFrom::Typed)
        }
        Steps::Each(_) => {
            let changed = many.plan.changed.iter().map(|at| {
                let changes = steps.of(*at).iter().map(|step| step.change(&many.this));
                Some(named(
                    many.documents.get(*at)?,
                    Some(changes.collect::<Option<_>>()?),
                ))
            });
            let documents = changed.collect::<Option<Vec<_>>>()?;
            (documents, None, ValuesFrom::Pasted)
        }
    };
    let params = UpdateManyParams {
        connection: many.base.connection.clone(),
        database: many.base.database.clone(),
        documents,
        change,
        values_from,
    };
    Some(Call::UpdateMany(params, many.after(steps)))
}

pub(super) fn create(path: &DocumentPath, at: &Spot, this: &DatabaseName, fields: Map) -> Call {
    let params = CreateParams {
        connection: at.connection.clone(),
        database: at.database.clone(),
        collection: path.parent().format(),
        id: Some(path.id().to_owned()),
        fields: Some(as_text(&fields, this).into()),
    };
    Call::Create(params, fields)
}

pub(super) fn duplicate(of: &Spot, id: &str) -> Call {
    Call::Duplicate(DuplicateParams {
        connection: of.connection.clone(),
        database: of.database.clone(),
        path: of.path().unwrap_or_default().to_owned(),
        id: Some(id.to_owned()),
    })
}

/// How `activity.undo` is told which documents to restore though they changed since: those the
/// user was shown, in the versions they were shown in.
fn restore_anyway(shown: &[Both]) -> Vec<RestoreAnyway> {
    let shown = shown.iter().map(|both| RestoreAnyway {
        path: both.path.clone(),
        update_time: both
            .now
            .as_ref()
            .map(|now| now.updated.format_rfc3339())
            .into(),
    });
    shown.collect()
}

/// Undoes the change of the activity entry `entry`, and restores `shown` whatever they became.
pub(super) fn undo(connection: &str, database: &str, entry: u64, shown: &[Both]) -> Call {
    Call::Undo(UndoParams {
        connection: connection.to_owned(),
        database: database.to_owned(),
        entry,
        restore_anyway: restore_anyway(shown),
    })
}

impl Call {
    /// When the version of the document at `path` that this deletes was written; none when it does
    /// not say.
    pub(super) fn deleted(&self, path: &str) -> Option<Timestamp> {
        let time = match self {
            Self::Delete(params) => (params.path == path).then_some(&params.update_time),
            Self::DeleteSelected(params) => {
                let mut documents = params.documents.iter();
                let named = documents.find(|it| it.path == path);
                named.map(|it| &it.update_time)
            }
            _ => None,
        };
        Timestamp::parse_rfc3339(time?).ok()
    }

    /// Sends it to where it was prepared for, and nowhere else.
    pub(super) fn send(&self, engine: &Reader, given: Given, place: &LeadsTo) -> Flight {
        match self.clone() {
            Self::Create(params, _) => {
                Flight::Write(engine.change::<CreateDocument>(params, given, place))
            }
            Self::Update(params, ..) => {
                Flight::Write(engine.change::<UpdateDocument>(params, given, place))
            }
            Self::DeleteSelected(params) => {
                Flight::Write(engine.change::<DeleteSelected>(params, given, place))
            }
            Self::Duplicate(params) => {
                Flight::Duplicate(engine.change::<DuplicateDocument>(params, given, place))
            }
            Self::Delete(params) => {
                Flight::Delete(engine.change::<DeleteDocument>(params, given, place))
            }
            Self::UpdateMany(params, _) => {
                Flight::Write(engine.change::<UpdateMany>(params, given, place))
            }
            Self::Undo(params) => Flight::Undo(engine.change::<Undo>(params, given, place)),
        }
    }
}

/// A change that is under way.
pub(super) enum Flight {
    Write(Running<WriteOutput>),
    Duplicate(Running<DuplicateOutput>),
    Delete(Running<DeleteOutput>),
    Undo(Running<UndoOutput>),
}

/// What a change that was made says of itself.
pub(super) struct Made {
    pub change: WriteOutput,
    /// The document has collections below it, which were left alone.
    pub below: bool,
    /// Everything was as before already.
    pub nothing: bool,
}

impl Flight {
    pub(super) fn step(&mut self) -> Option<Step<Made>> {
        fn as_made<T>(step: Step<T>, made: impl FnOnce(T) -> Made) -> Step<Made> {
            match step {
                Step::Part(part) => Step::Part(part),
                Step::Ended(result) => Step::Ended(result.map(made)),
            }
        }
        Some(match self {
            Self::Write(running) => as_made(running.step()?, |change| Made {
                change,
                below: false,
                nothing: false,
            }),
            Self::Duplicate(running) => as_made(running.step()?, |output| Made {
                change: output.change,
                below: output.subcollections_not_copied == Some(true),
                nothing: false,
            }),
            Self::Delete(running) => as_made(running.step()?, |output| Made {
                change: output.change,
                below: output.subcollections_stay,
                nothing: false,
            }),
            Self::Undo(running) => as_made(running.step()?, |output| Made {
                change: output.change,
                below: false,
                nothing: output.nothing_to_undo,
            }),
        })
    }
}
