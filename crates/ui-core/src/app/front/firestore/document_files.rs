//! A document saved to a Typed JSON file, and one loaded from such a file into its editor
//! (FS-221). Everything happens on this device: what a file holds is typed for the user, and is
//! sent by the usual way of saving alone, which shows what it changes first.

use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Document, DocumentPath, Edition, Timestamp};
use firecraft_model::json::{Limits, ReadError, Style};
use firecraft_model::typed_json::{
    DecodeError, DecodeRule, FileError, Header, MAX_JSON_DEPTH, Step as Place, TypedJsonFile,
    read_file, write_file,
};
use firecraft_model::{Error, UtcTime};
use firecraft_ports::{FileFilter, FilePicker};

use super::collection::Collection;
use super::document::Found;
use super::edit::Edit;
use super::filing::{Answer, plain_id, write};
use super::spot::Spot;
use super::versions::Version;
use super::{Firestore, writing};
use crate::app::data::{Mailbox, failure, read_bytes};
use crate::app::front::data::Reach;
use crate::app::view::file_name;
use crate::app::workspace::model::TabId;
use crate::data_views::diff::{DiffPath, Step};
use crate::data_views::json::{Problem, TextPlace, decode_text};
use crate::status::Status;
use crate::tokens::data::{
    DOCUMENT_FILE_ENTERPRISE, DOCUMENT_FILE_STANDARD, FILE_STEPS_ABOVE_FIELDS, MICROS_PER_MILLI,
};
use crate::wire;

/// The label of the picker's filter, which the host translates.
pub const DOCUMENT_FILES: firecraft_i18n::Key = firecraft_i18n::key!("Typed JSON files");

/// What is asked of the file of a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDeed {
    /// Saves the document at `spot` to a file as `tab` has read it; in a result of several targets
    /// as the target `line` has it.
    Save {
        tab: TabId,
        line: Option<usize>,
        spot: Spot,
    },
    /// Saves what is typed in the editor with this number to a file.
    SaveTyped(u64),
    /// Loads a file into the editor with this number.
    Load(u64),
}

/// The files that are being chosen, one for each way: the picker is the system's own window.
#[derive(Default)]
pub(super) struct DocumentFiles {
    /// With what is said once it is there.
    saving: Option<(String, Status, Answer<()>)>,
    /// With the number of the editor it is for.
    loading: Option<(u64, Answer<Chosen>)>,
}

/// The document of a file, as it is loaded into an editor.
#[derive(Clone, PartialEq)]
pub struct Loaded {
    /// The name of the file.
    pub name: String,
    pub document: Document,
}

/// Counts only: all of it is the user's data (SEC-091).
impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("loaded"))
            .field(wire!("fields"), &self.document.fields.len())
            .finish_non_exhaustive()
    }
}

/// Why the document of a file cannot be loaded.
enum Unfit {
    /// The file is larger than one of a document may be.
    Large,
    NotText,
    /// It holds this many documents, and not one.
    Many(usize),
    Unread(FileError),
}

struct Chosen {
    name: String,
    document: Result<Document, Unfit>,
}

/// The largest file that is loaded into the editor of a document, in bytes (FS-221).
#[must_use]
pub const fn max_file_bytes(edition: Edition) -> usize {
    match edition {
        Edition::Standard => DOCUMENT_FILE_STANDARD,
        Edition::Enterprise => DOCUMENT_FILE_ENTERPRISE,
    }
}

fn filter() -> Vec<FileFilter> {
    vec![FileFilter {
        label_key: DOCUMENT_FILES.english(),
        extensions: vec![wire!("json")],
    }]
}

fn name_for(id: &str) -> String {
    let id = plain_id(id);
    if id.is_empty() {
        tr!(context: "file name", "document.json")
    } else {
        tr!(context: "file name", "document-{id}.json", id = id)
    }
}

/// Reads the one document of `bytes`, which is within the limit of its size.
fn read(bytes: &[u8], max_bytes: usize, this: &DatabaseName) -> Result<Document, Unfit> {
    if std::str::from_utf8(bytes).is_err() {
        return Err(Unfit::NotText);
    }
    let limits = Limits {
        max_bytes,
        max_depth: MAX_JSON_DEPTH,
    };
    let mut file = read_file(bytes, limits, this).map_err(Unfit::Unread)?;
    match (file.documents.pop(), file.documents.len()) {
        (Some(document), 0) => Ok(document),
        (last, more) => Err(Unfit::Many(
            more.saturating_add(usize::from(last.is_some())),
        )),
    }
}

/// Asks for a file and reads the document in it. One that is too large is refused by its size,
/// before it is read when the system knows that, and always before it is parsed (SEC-061).
async fn choose(
    picker: &dyn FilePicker,
    max_bytes: usize,
    this: &DatabaseName,
) -> Result<Option<Chosen>, Error> {
    let mut chosen = picker.pick_open(filter(), false).await?;
    let Some(source) = chosen.pop() else {
        return Ok(None);
    };
    let larger = |size: u64| usize::try_from(size).map_or(true, |size| size > max_bytes);
    if source.size().is_some_and(larger) {
        return Ok(Some(Chosen {
            name: file_name(source.name()),
            document: Err(Unfit::Large),
        }));
    }
    // One byte more than it may hold, so that a larger one is known.
    let (name, bytes) = read_bytes(source, max_bytes.saturating_add(1)).await?;
    let document = if bytes.len() > max_bytes {
        Err(Unfit::Large)
    } else {
        read(&bytes, max_bytes, this)
    };
    Ok(Some(Chosen { name, document }))
}

/// What Typed JSON says is wrong in a file, and where, in words.
fn unread_words(error: &FileError, max_bytes: usize) -> String {
    let at = |place: &firecraft_model::json::Location, message: String| {
        let number = |it: u64| usize::try_from(it).unwrap_or(usize::MAX);
        let place = TextPlace {
            line: number(place.line),
            column: number(place.column),
            offset: 0,
        };
        Problem {
            message,
            at: Some(place),
            field: None,
        }
        .said()
    };
    match error {
        FileError::Read(ReadError::TooLarge) => large_words(max_bytes),
        FileError::Read(ReadError::NotJson(place)) => {
            at(place, tr!("This is not valid JSON here."))
        }
        FileError::Read(ReadError::TooDeep(place)) => {
            at(place, tr!("The JSON is nested too deep here."))
        }
        FileError::Read(ReadError::RepeatedName(place)) => at(
            place,
            tr!("This name is already a member of the same object."),
        ),
        FileError::NewerVersion { .. } => {
            tr!("A newer version of FireCraft wrote it. Update FireCraft to load it.")
        }
        FileError::Decode { error, .. } => decode_words(error),
    }
}

fn decode_words(error: &DecodeError) -> String {
    match error.rule() {
        DecodeRule::HeaderInvalid
        | DecodeRule::NotExport
        | DecodeRule::ServiceUnknown
        | DecodeRule::VersionInvalid
        | DecodeRule::DocumentsInvalid => {
            tr!("It does not begin as a Typed JSON file of Firestore documents does.")
        }
        DecodeRule::EnvelopeInvalid
        | DecodeRule::PathInvalid
        | DecodeRule::DataInvalid
        | DecodeRule::TimeInvalid => {
            tr!("The document in it does not have a path, its data and its times as it should.")
        }
        _ => {
            // Within the document: what is above it is the same in every file.
            let mut steps = error.path();
            // A marker is a way of writing the value, which the reason names.
            let is_marker =
                |step: &Place| matches!(step, Place::Member(name) if name.starts_with('$'));
            while steps.pop_if(|step| is_marker(step)).is_some() {}
            let steps = steps.into_iter().skip(FILE_STEPS_ABOVE_FIELDS);
            let steps = steps.map(|step| match step {
                Place::Member(name) => Step::Field(name),
                Place::Index(index) => Step::Index(index),
            });
            let path = DiffPath(steps.collect());
            let field = (!path.0.is_empty()).then(|| path.text());
            Problem {
                message: decode_text(error),
                at: None,
                field,
            }
            .said()
        }
    }
}

fn large_words(max_bytes: usize) -> String {
    tr!(
        "It is larger than {limit}, the most that is loaded for a document of this database.",
        limit = crate::dates::size(max_bytes as u64)
    )
}

impl Unfit {
    fn words(&self, max_bytes: usize) -> String {
        match self {
            Self::Large => large_words(max_bytes),
            Self::NotText => tr!("It is not text in UTF-8."),
            Self::Many(count) => tr!(
                one: "It holds {count} document, and the editor takes a file of one.",
                other: "It holds {count} documents, and the editor takes a file of one.",
                count = *count
            ),
            Self::Unread(error) => unread_words(error, max_bytes),
        }
    }
}

/// `document` as the text of a file, and whether it can be loaded back.
fn written(document: Document, this: &DatabaseName, now: UtcTime, max: usize) -> (String, bool) {
    let file = TypedJsonFile {
        header: Header {
            exported_at: Timestamp::from_micros(
                now.millis_since_epoch()
                    .saturating_mul(i64::from(MICROS_PER_MILLI)),
            ),
            ..Header::default()
        },
        documents: vec![document],
    };
    let mut text = write_file(&file, this, Style::Indented);
    text.push('\n');
    if text.len() > max {
        text = write_file(&file, this, Style::Compact);
    }
    let fits = text.len() <= max;
    (text, fits)
}

fn waits_words() -> String {
    tr!("Another file is being chosen, in the window of your system. Finish that first.")
}

impl Firestore {
    /// Why no document can be saved to a file now: the picker is open for another one.
    #[must_use]
    pub fn why_not_saved_to_file(&self) -> Option<String> {
        self.files.saving.is_some().then(waits_words)
    }

    /// Why no file can be loaded into an editor now.
    #[must_use]
    pub fn why_no_file_loaded(&self) -> Option<String> {
        self.files.loading.is_some().then(waits_words)
    }

    pub(in super::super) fn file_document(
        &mut self,
        reach: &Reach<'_>,
        deed: &FileDeed,
        now: UtcTime,
    ) {
        match deed {
            FileDeed::Save { tab, line, spot } => match self.as_read(*tab, *line, spot) {
                Ok((document, this)) => self.save_document(reach, spot, document, &this, now),
                Err(why) => self.writing.say(Status::Warning, why),
            },
            FileDeed::SaveTyped(number) => {
                let Some(edit) = self.writing.edit(*number) else {
                    return;
                };
                let (spot, this) = (edit.spot().clone(), edit.this());
                match as_typed(edit) {
                    Ok(document) => self.save_document(reach, &spot, document, &this, now),
                    Err(why) => self.writing.say(Status::Warning, why),
                }
            }
            FileDeed::Load(number) => self.load_document(reach, *number),
        }
    }

    /// The whole document at `spot` as it was read.
    ///
    /// # Errors
    ///
    /// Why there is none, in words.
    fn as_read(
        &self,
        tab: TabId,
        line: Option<usize>,
        spot: &Spot,
    ) -> Result<(Document, DatabaseName), String> {
        let partial = match self.several(tab) {
            Some(several) => several.is_partial(),
            None => self.collection(tab).is_some_and(Collection::is_partial),
        };
        if partial {
            return Err(tr!(
                "Only some fields of the document were read, so it was not saved to a file. Open \
                 the document, and save it from there."
            ));
        }
        let found = self.known_in(tab, line, spot);
        let this = match self.several(tab) {
            Some(several) => several.this_at(line, spot),
            None => {
                let collection = self.collection(tab).map(Collection::this);
                collection
                    .or_else(|| self.document(tab).map(super::document::Document::this))
                    .cloned()
            }
        };
        let version = match found {
            Some(Found::Document(row)) => Version::of_row(&row),
            _ => None,
        };
        let path = spot.path().and_then(DocumentPath::from_text);
        let (Some(version), Some(this), Some(path)) = (version, this, path) else {
            return Err(writing::not_shown());
        };
        Ok((version.document(&path), this))
    }

    fn save_document(
        &mut self,
        reach: &Reach<'_>,
        spot: &Spot,
        document: Document,
        this: &DatabaseName,
        now: UtcTime,
    ) {
        if let Some(why) = self.why_not_saved_to_file() {
            self.writing.say(Status::Warning, why);
            return;
        }
        let Some(picker) = reach.files.cloned() else {
            return;
        };
        let max = max_file_bytes(self.edition(spot));
        let (text, fits) = written(document, this, now, max);
        let said = if fits {
            (tr!("The document was saved to the file."), Status::Success)
        } else {
            let limit = crate::dates::size(max as u64);
            let said = tr!(
                "The document was saved to the file. The file is larger than {limit}, so it cannot \
                 be loaded back into the editor.",
                limit = limit
            );
            (said, Status::Warning)
        };
        let name = name_for(spot.id());
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let task = reach.spawner.spawn(Box::pin(async move {
            answer.put(write(&*picker, name, filter(), text).await);
            wake.notify();
        }));
        match task {
            Ok(()) => self.files.saving = Some((said.0, said.1, mailbox)),
            Err(error) => self.writing.warn(failure(&error)),
        }
    }

    fn load_document(&mut self, reach: &Reach<'_>, number: u64) {
        let Some(edit) = self.writing.edit(number) else {
            return;
        };
        if let Some(why) = why_not_loaded(edit).or_else(|| self.why_no_file_loaded()) {
            self.writing.say(Status::Warning, why);
            return;
        }
        let Some(picker) = reach.files.cloned() else {
            return;
        };
        let (max, this) = (
            max_file_bytes(edit.drafts().borrow().edition()),
            edit.this(),
        );
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let task = reach.spawner.spawn(Box::pin(async move {
            answer.put(choose(&*picker, max, &this).await);
            wake.notify();
        }));
        match task {
            Ok(()) => self.files.loading = Some((number, mailbox)),
            Err(error) => self.writing.warn(failure(&error)),
        }
    }

    /// Takes in what became of the files. What is typed is not replaced before all of the file was
    /// read, nor without a question.
    pub(super) fn follow_document_files(&mut self) {
        let saving = self.files.saving.as_ref();
        if let Some(result) = saving.and_then(|(.., answer)| answer.take())
            && let Some((said, status, _)) = self.files.saving.take()
        {
            match result {
                Ok(Some(())) => self.writing.say(status, said),
                // A cancel in the picker changes nothing and says nothing.
                Ok(None) => {}
                Err(error) => self.writing.warn(failure(&error)),
            }
        }
        let loading = self.files.loading.as_ref();
        let Some(result) = loading.and_then(|(_, answer)| answer.take()) else {
            return;
        };
        let Some((number, _)) = self.files.loading.take() else {
            return;
        };
        let file = match result {
            Ok(Some(file)) => file,
            Ok(None) => return,
            Err(error) => {
                self.writing.warn(failure(&error));
                return;
            }
        };
        let name = file.name;
        let loaded = match file.document {
            Ok(document) => Ok(Loaded {
                name: name.clone(),
                document,
            }),
            Err(unfit) => {
                let edit = self.writing.edit(number);
                let edition = edit.map(|edit| edit.drafts().borrow().edition());
                Err(unfit.words(max_file_bytes(edition.unwrap_or_default())))
            }
        };
        if let Err(why) = loaded.and_then(|loaded| self.writing.take_file(number, loaded)) {
            self.writing.say_not_loaded(&name, &why);
        }
    }
}

/// What is typed in `edit`, as a document. Its times are those of the version that was read only
/// while it is that version.
fn as_typed(edit: &Edit) -> Result<Document, String> {
    let verdict = edit.verdict();
    let Some(fields) = verdict.fields.clone() else {
        let why = verdict.fault.as_ref().map(|fault| fault.said.clone());
        return Err(tr!(
            "What is typed cannot be read yet, so it was not saved to a file. {reason}",
            reason = why.unwrap_or_default()
        ));
    };
    let opened = edit.opened();
    let same = !verdict.changed;
    Ok(Document {
        path: edit.path().clone(),
        fields,
        create_time: opened.created,
        update_time: same.then_some(opened.updated),
    })
}

/// Why no file is loaded into `edit` now.
#[must_use]
pub fn why_not_loaded(edit: &Edit) -> Option<String> {
    if edit.is_elsewhere() {
        return edit.problem().map(|problem| problem.message.clone());
    }
    (!edit.is_open())
        .then(|| tr!("Something about saving this document is not settled yet. Settle that first."))
}
