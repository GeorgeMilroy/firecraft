//! A query saved to a file that the user chooses, and one opened from a file (FS-214), in
//! `FireCraft`'s query JSON (FS-303). Everything happens on this device.

pub mod bringing;
pub mod queries;

use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::query::{MAX_QUERY_BYTES, read_query, write_query};
use firecraft_model::json::Style;
use firecraft_ports::{FileFilter, FilePicker};

use super::library::{Found, InFront, Library};
use super::query::text::{Unread, unread};
use super::{Firestore, in_front};
use crate::app::connections::Connections;
use crate::app::data::{Chosen, Mailbox, failure, read_chosen};
use crate::app::front::data::Reach;
use crate::app::view::said;
use crate::app::workspace::model::{TabId, Workspace};
use crate::tokens::data::{FILE_NAME_CHARACTERS, FILE_REASONS};
use crate::wire;

/// The label of the picker's filter, which the host translates.
pub const QUERY_FILES: firecraft_i18n::Key = firecraft_i18n::key!("FireCraft query files");

pub(super) type Answer<T> = Mailbox<Result<Option<T>, Error>>;

/// The files that are being chosen, one for each way: the picker is the system's own window.
#[derive(Default)]
pub struct Filing {
    /// With what was in front when it was asked for.
    opening: Option<(Option<InFront>, Answer<Chosen>)>,
    saving: Option<Answer<()>>,
    /// A query of a file is in its tab, until the view has moved the focus to it.
    pub(super) opened: bool,
    queries: queries::Queries,
    /// The saved queries of a file, while the user is asked about them.
    pub importing: Option<queries::Importing>,
}

impl std::fmt::Debug for Filing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("filing"))
            .field(wire!("opening"), &self.opening.is_some())
            .field(wire!("saving"), &self.saving.is_some())
            .finish_non_exhaustive()
    }
}

impl Filing {
    /// Whether a query was just opened from a file, once.
    pub fn was_opened(&mut self) -> bool {
        std::mem::take(&mut self.opened)
    }
}

fn filter() -> Vec<FileFilter> {
    vec![FileFilter {
        label_key: QUERY_FILES.english(),
        extensions: vec![wire!("json")],
    }]
}

/// `id` as a part of the name that is suggested for a file: with nothing in it that a file system
/// may refuse or read as a folder.
pub(super) fn plain_id(id: &str) -> String {
    let plain = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    plain.take(FILE_NAME_CHARACTERS).collect()
}

/// The name that is suggested for the file of a query on the collections `id`.
fn name_for(id: &str) -> String {
    let id = plain_id(id);
    if id.is_empty() {
        tr!(context: "file name", "query.json")
    } else {
        tr!(context: "file name", "query-{id}.json", id = id)
    }
}

pub(super) async fn write(
    picker: &dyn FilePicker,
    name: String,
    filters: Vec<FileFilter>,
    text: String,
) -> Result<Option<()>, Error> {
    let Some(mut sink) = picker.pick_save(name, filters).await? else {
        return Ok(None);
    };
    sink.write(text.into_bytes()).await?;
    sink.finish().await?;
    Ok(Some(()))
}

async fn choose(picker: &dyn FilePicker) -> Result<Option<Chosen>, Error> {
    let mut chosen = picker.pick_open(filter(), false).await?;
    match chosen.pop() {
        // One byte more than it may hold, so that a larger one is known (SEC-061).
        Some(source) => read_chosen(source, MAX_QUERY_BYTES.saturating_add(1))
            .await
            .map(Some),
        None => Ok(None),
    }
}

/// Why the file `name` was not opened.
fn refuse(library: &mut Library, name: &str, reasons: &[Unread]) {
    let mut words = vec![tr!(
        "{name} was not opened, and nothing was changed.",
        name = name
    )];
    words.extend(reasons.iter().take(FILE_REASONS).map(Unread::said));
    let more = reasons.len().saturating_sub(FILE_REASONS);
    if more > 0 {
        words.push(tr!(
            one: "{count} more part cannot be read.",
            other: "{count} more parts cannot be read.",
            count = more
        ));
    }
    library.problem = Some(said(words.join(" ")));
}

impl Firestore {
    /// Asks where to save the query that is written in `tab`, and writes it there.
    pub(in super::super) fn save_file(&mut self, reach: &Reach<'_>, tab: TabId) {
        let edition = self.edition_in(tab);
        let Some(picker) = reach
            .files
            .cloned()
            .filter(|_| self.filing.saving.is_none())
        else {
            return;
        };
        let Some(collection) = self.collection(tab) else {
            return;
        };
        let checked = collection.builder.checked(edition);
        let Some(query) = &checked.query else {
            return;
        };
        let mut text = write_query(query, Style::Indented);
        text.push('\n');
        // One above the limit could not be opened again: it is written without the white space.
        if text.len() > MAX_QUERY_BYTES {
            text = write_query(query, Style::Compact);
        }
        if text.len() > MAX_QUERY_BYTES {
            self.library.problem = Some(said(tr!(
                "The query was not saved: it is larger than the 1 MiB that a file of a query may \
                 have."
            )));
            return;
        }
        let name = name_for(&query.target.collection_id);
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let task = reach.spawner.spawn(Box::pin(async move {
            answer.put(write(&*picker, name, filter(), text).await);
            wake.notify();
        }));
        match task {
            Ok(()) => self.filing.saving = Some(mailbox),
            Err(error) => self.library.problem = Some(failure(&error)),
        }
    }

    /// Asks for a file and reads the query in it.
    pub(in super::super) fn open_file(&mut self, reach: &Reach<'_>, workspace: &Workspace) {
        let Some(picker) = reach
            .files
            .cloned()
            .filter(|_| self.filing.opening.is_none())
        else {
            return;
        };
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let task = reach.spawner.spawn(Box::pin(async move {
            answer.put(choose(&*picker).await);
            wake.notify();
        }));
        match task {
            Ok(()) => self.filing.opening = Some((in_front(workspace), mailbox)),
            Err(error) => self.library.problem = Some(failure(&error)),
        }
    }

    /// Takes in what became of the files. The query that one holds, to be opened: nothing of the
    /// user's is replaced before all of it was read.
    pub(super) fn follow_files(&mut self, connections: &Connections) -> Option<Found> {
        if let Some(result) = self.filing.saving.as_ref().and_then(Mailbox::take) {
            self.filing.saving = None;
            match result {
                Ok(Some(())) => {
                    self.library.done = Some(tr!("The query was saved to the file."));
                }
                // A cancel in the picker changes nothing and says nothing.
                Ok(None) => {}
                Err(error) => self.library.problem = Some(failure(&error)),
            }
        }
        let result = self.filing.opening.as_ref()?.1.take()?;
        let (front, _) = self.filing.opening.take()?;
        let file = match result {
            Ok(file) => file?,
            Err(error) => {
                self.library.problem = Some(failure(&error));
                return None;
            }
        };
        let name = file.name;
        let Some(text) = file.contents else {
            let message = tr!("It is not text in UTF-8.");
            refuse(&mut self.library, &name, &[Unread { at: None, message }]);
            return None;
        };
        let mut query = match read_query(text.as_bytes()) {
            Ok(query) => query,
            Err(error) => {
                refuse(&mut self.library, &name, &unread(&text, &error));
                return None;
            }
        };
        // It runs where the user looks, on the database that it names, if it names one.
        let first = || tr!("Open the collection that it is for first.");
        let here = front.as_ref().ok_or_else(first);
        let here = here.and_then(|it| connections.view(&it.connection).map(|_| it));
        let here = match here {
            Ok(here) => here,
            Err(message) => {
                refuse(&mut self.library, &name, &[Unread { at: None, message }]);
                return None;
            }
        };
        let database = query.database.take();
        let database = database.or_else(|| Some(here.spot.as_ref()?.database.clone()));
        Some(Found {
            query,
            answers: None,
            connection: here.connection.clone(),
            database,
            front,
            origin: None,
            run: false,
            scope: None,
        })
    }
}
