//! The saved queries in a file of their own, a settings file that holds nothing else (FS-058):
//! written where the user chooses, and brought in once the user has seen what that does.

use std::sync::Arc;

use firecraft_engine::commands::query_files::{
    self, ExportParams, ImportOutput, ImportParams, NO_SECTION,
};
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::FilePicker;

use super::super::Firestore;
use super::super::library::Exported;
use super::Answer;
use super::bringing::{QueryPicks, brought};
use crate::app::data::{
    Chosen, Mailbox, failure, file_refusal_sentence, read_import, settings_filter,
};
use crate::app::following::ended;
use crate::app::front::data::Reach;
use crate::app::view::said;
use crate::wire;

/// What was read of a file, while the user is asked about it.
pub struct Importing {
    /// The name of the file, as it is shown.
    pub name: String,
    contents: String,
    /// What it does, and what the user chose of it.
    pub picks: QueryPicks,
    /// The other sections of the file, which are not brought in here.
    pub others: Vec<&'static str>,
    /// Counts the questions, so that a view takes each over anew.
    pub number: u64,
    /// What it does as it is chosen now is asked.
    renewing: Option<Invocation<ImportOutput>>,
    applying: Option<Invocation<ImportOutput>>,
}

/// The file is the user's (SEC-091).
impl std::fmt::Debug for Importing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("importing"))
            .field(wire!("picks"), &self.picks)
            .finish_non_exhaustive()
    }
}

impl Importing {
    /// Whether it is brought in, or it is found out what that does.
    #[must_use]
    pub const fn is_sending(&self) -> bool {
        self.applying.is_some()
    }

    #[must_use]
    pub const fn is_busy(&self) -> bool {
        self.applying.is_some() || self.renewing.is_some()
    }

    fn params(&self, apply: bool) -> ImportParams {
        ImportParams {
            contents: self.contents.clone(),
            apply,
            queries: self.picks.choices(),
        }
    }

    /// Changes what is chosen, and asks what the file then does.
    fn change(&mut self, engine: &Invoker, how: impl FnOnce(&mut QueryPicks)) {
        if self.is_sending() {
            return;
        }
        let before = self.picks.choices();
        how(&mut self.picks);
        if self.picks.choices() != before {
            self.renewing = Some(engine.call::<query_files::Import>(self.params(false)));
        }
    }
}

/// The file that is read, until it is known what it holds.
struct Reading {
    file: Chosen,
    review: Invocation<ImportOutput>,
}

/// The saved queries on their way to a file and from one.
#[derive(Default)]
pub(super) struct Queries {
    saving: Option<Answer<(usize, usize)>>,
    choosing: Option<Answer<Chosen>>,
    reading: Option<Reading>,
    number: u64,
}

impl Queries {
    const fn is_opening(&self) -> bool {
        self.choosing.is_some() || self.reading.is_some()
    }
}

/// Asks where to save, then writes the file. How many saved queries it holds, and how many could
/// not be in it.
async fn write(
    picker: &dyn FilePicker,
    export: &mut Invocation<query_files::ExportOutput>,
) -> Result<Option<(usize, usize)>, Error> {
    let name = tr!(context: "file name", "firecraft-queries.json");
    let Some(mut sink) = picker.pick_save(name, settings_filter()).await? else {
        export.cancel();
        return Ok(None);
    };
    let file = export.outcome().await?;
    sink.write(file.contents.into_bytes()).await?;
    sink.finish().await?;
    Ok(Some((file.queries, file.left_out)))
}

/// Why the saved queries were not written.
fn not_written(error: &Error) -> String {
    if error.code() == query_files::EXPORT_TOO_LARGE {
        tr!(
            "The saved queries were not written: together they are larger than a settings file \
             may be. Write one folder at a time."
        )
    } else {
        failure(error).message
    }
}

/// Why the file `name` was not brought in.
fn refused(error: &Error, name: &str) -> String {
    if error.code() == NO_SECTION {
        tr!(
            "{name} was not imported: it is a settings file without saved queries.",
            name = name
        )
    } else {
        file_refusal_sentence(error, name)
    }
}

impl Firestore {
    /// Asks where to write the saved queries that are named.
    pub(in crate::app::front) fn save_queries(&mut self, reach: &Reach<'_>, which: Exported) {
        let files = &mut self.filing.queries;
        let Some(picker) = reach.files.cloned().filter(|_| files.saving.is_none()) else {
            return;
        };
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let engine = reach.engine.clone();
        let params = match which {
            Exported::All => ExportParams::default(),
            Exported::Folder(folder) => ExportParams {
                folder: Some(folder),
                query: None,
            },
            Exported::One(id) => ExportParams {
                folder: None,
                query: Some(id),
            },
        };
        let task = reach.spawner.spawn(Box::pin(async move {
            let mut export = engine.call::<query_files::Export>(params);
            answer.put(write(&*picker, &mut export).await);
            wake.notify();
        }));
        match task {
            Ok(()) => files.saving = Some(mailbox),
            Err(error) => self.library.problem = Some(failure(&error)),
        }
    }

    /// Asks for a file, and reads what bringing in its saved queries would do.
    pub(in crate::app::front) fn open_queries(&mut self, reach: &Reach<'_>) {
        let files = &mut self.filing.queries;
        let waits = files.is_opening() || self.filing.importing.is_some();
        let Some(picker) = reach.files.cloned().filter(|_| !waits) else {
            return;
        };
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let task = reach.spawner.spawn(Box::pin(async move {
            answer.put(read_import(&*picker).await);
            wake.notify();
        }));
        match task {
            Ok(()) => files.choosing = Some(mailbox),
            Err(error) => self.library.problem = Some(failure(&error)),
        }
    }

    /// Brings in the file that was reviewed, or closes the question.
    pub(in super::super) fn answer_import(&mut self, engine: &Invoker, go_on: bool) {
        if !go_on {
            // What is being saved ends by itself, and is said then.
            self.filing.importing.take_if(|it| !it.is_sending());
            return;
        }
        let importing = self.filing.importing.as_mut();
        let ready = |it: &&mut Importing| !it.is_busy() && it.picks.refusal().is_none();
        if let Some(importing) = importing.filter(ready) {
            let running = engine.call::<query_files::Import>(importing.params(true));
            importing.applying = Some(running);
        }
    }

    /// Changes what is chosen of the file that is asked about.
    pub fn change_import(&mut self, engine: &Invoker, how: impl FnOnce(&mut QueryPicks)) {
        if let Some(importing) = &mut self.filing.importing {
            importing.change(engine, how);
        }
    }

    /// Takes in what became of the files. Whether saved queries were brought in.
    pub(in super::super) fn follow_queries(&mut self, engine: &Invoker) -> bool {
        let files = &mut self.filing.queries;
        if let Some(result) = files.saving.as_ref().and_then(Mailbox::take) {
            files.saving = None;
            match result {
                Ok(Some((queries, left_out))) => {
                    let mut said = tr!(
                        one: "{count} saved query was written to the file.",
                        other: "{count} saved queries were written to the file.",
                        count = queries
                    );
                    if left_out > 0 {
                        said.push(' ');
                        said.push_str(&tr!(
                            one: "{count} that this version cannot read is not in it.",
                            other: "{count} that this version cannot read are not in it.",
                            count = left_out
                        ));
                    }
                    self.library.done = Some(said);
                }
                Ok(None) => {}
                Err(error) => self.library.problem = Some(said(not_written(&error))),
            }
        }
        if let Some(result) = files.choosing.as_ref().and_then(Mailbox::take) {
            files.choosing = None;
            match result {
                Ok(Some(file)) => match &file.contents {
                    Some(contents) => {
                        let params = ImportParams {
                            contents: contents.clone(),
                            ..ImportParams::default()
                        };
                        let review = engine.call::<query_files::Import>(params);
                        files.reading = Some(Reading { file, review });
                    }
                    None => {
                        self.library.problem = Some(said(tr!(
                            "{name} was not imported: it is not text in UTF-8.",
                            name = file.name
                        )));
                    }
                },
                Ok(None) => {}
                Err(error) => self.library.problem = Some(failure(&error)),
            }
        }
        let review = files.reading.as_mut().and_then(|it| ended(&mut it.review));
        if let Some((result, reading)) = review.and_then(|it| Some((it, files.reading.take()?))) {
            let Chosen { name, contents } = reading.file;
            match result {
                Ok(review) => {
                    files.number = files.number.wrapping_add(1);
                    self.filing.importing = Some(Importing {
                        name,
                        contents: contents.unwrap_or_default(),
                        picks: QueryPicks::new(review.queries),
                        others: review.skipped_sections,
                        number: files.number,
                        renewing: None,
                        applying: None,
                    });
                }
                Err(error) => self.library.problem = Some(said(refused(&error, &name))),
            }
        }
        let importing = self.filing.importing.as_mut();
        let renewed = importing.and_then(|it| {
            let result = ended(it.renewing.as_mut()?)?;
            it.renewing = None;
            match result {
                Ok(review) => it.picks.renew(review.queries),
                Err(error) => return Some(said(refused(&error, &it.name))),
            }
            None
        });
        // What is saved here is no longer what was asked about: the question ends.
        if let Some(problem) = renewed {
            self.filing.importing = None;
            self.library.problem = Some(problem);
        }
        let importing = self.filing.importing.as_mut();
        let applied = importing.and_then(|it| ended(it.applying.as_mut()?));
        if let Some((result, asked)) =
            applied.and_then(|it| Some((it, self.filing.importing.take()?)))
        {
            match result {
                Ok(output) => {
                    self.library.done = Some(brought(&output.queries));
                    self.library.read_again();
                    return true;
                }
                Err(error) => self.library.problem = Some(said(refused(&error, &asked.name))),
            }
        }
        false
    }
}
