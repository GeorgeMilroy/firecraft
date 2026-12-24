//! The saved queries in a file of their own, a settings file that holds nothing else (FS-058):
//! written where the user chooses, and brought in once the user has seen what that does.

use std::collections::BTreeMap;
use std::sync::Arc;

use firecraft_engine::commands::query_files::{
    self, Ambiguous, CHOICE_MISSING, CONNECTION_REFUSED, ConnectionChoice, Existing, ExportParams,
    ImportOutput, ImportParams, NO_SECTION,
};
use firecraft_engine::commands::saved_queries::{MAX_QUERIES, TOO_MANY};
use firecraft_engine::settings::{self};
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::FilePicker;

use super::super::Firestore;
use super::Answer;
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
    pub review: ImportOutput,
    /// What becomes of those that are saved already: nothing is chosen at first.
    pub existing: Option<Existing>,
    /// The connections that were chosen, by the ID in the file.
    picks: BTreeMap<String, String>,
    /// Counts the questions, so that a view takes each over anew.
    pub number: u64,
    applying: Option<Invocation<ImportOutput>>,
}

/// The file is the user's (SEC-091).
impl std::fmt::Debug for Importing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("importing"))
            .field(wire!("review"), &self.review)
            .field(wire!("existing"), &self.existing)
            .finish_non_exhaustive()
    }
}

impl Importing {
    #[must_use]
    pub const fn is_sending(&self) -> bool {
        self.applying.is_some()
    }

    /// Which of the candidates of `of` was chosen.
    #[must_use]
    pub fn chosen(&self, of: &Ambiguous) -> Option<usize> {
        let id = self.picks.get(&of.from)?;
        of.candidates.iter().position(|it| it.id == *id)
    }

    /// Chooses the candidate `at` for the connection `of` of the file; none leaves it open.
    pub fn choose(&mut self, of: usize, at: Option<usize>) {
        let Some(of) = self.review.ambiguous.get(of) else {
            return;
        };
        match at.and_then(|at| of.candidates.get(at)) {
            Some(candidate) => {
                self.picks.insert(of.from.clone(), candidate.id.clone());
            }
            None => {
                self.picks.remove(&of.from);
            }
        }
    }

    /// How many entries of scopes are left without a connection as it is chosen now.
    #[must_use]
    pub fn unresolved(&self) -> usize {
        let chosen = self.review.ambiguous.iter();
        let chosen = chosen.filter(|of| self.picks.contains_key(&of.from));
        let chosen = chosen.map(|of| of.entries).sum();
        self.review.unresolved.saturating_sub(chosen)
    }

    /// How many are not saved here yet.
    #[must_use]
    pub const fn new_ones(&self) -> usize {
        self.review.total.saturating_sub(self.review.existing)
    }

    /// Why it cannot be brought in as it is chosen now.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        if self.review.total == 0 {
            return Some(tr!("The file holds no saved query."));
        }
        if self.review.existing > 0 && self.existing.is_none() {
            return Some(tr!(
                "Choose what becomes of the queries that are saved here already."
            ));
        }
        (self.new_ones() == 0 && self.existing == Some(Existing::Skip))
            .then(|| tr!("Nothing would be brought in."))
    }

    fn params(&self, apply: bool) -> ImportParams {
        let picks = self.picks.iter();
        ImportParams {
            contents: self.contents.clone(),
            apply,
            existing: self.existing,
            connections: picks
                .map(|(from, to)| ConnectionChoice {
                    from: from.clone(),
                    to: to.clone(),
                })
                .collect(),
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
    let code = error.code();
    let text = |fact: &str| {
        let fact = error.fact(fact)?;
        fact.as_text().map(str::to_owned)
    };
    let number = |fact: &str| {
        error
            .fact(fact)
            .map_or_else(String::new, |it| it.to_string())
    };
    let of_queries = text(wire!("section")).as_deref() == Some(settings::saved_queries::SECTION);
    if code == NO_SECTION {
        tr!(
            "{name} was not imported: it is a settings file without saved queries.",
            name = name
        )
    } else if code == CHOICE_MISSING || code == CONNECTION_REFUSED {
        tr!(
            "{name} was not imported: what is saved here changed after it was read. Nothing was \
             changed; import it again.",
            name = name
        )
    } else if code == TOO_MANY {
        tr!(
            "{name} was not imported: there would be more than {limit} saved queries. Nothing \
             was changed.",
            name = name,
            limit = MAX_QUERIES.to_string()
        )
    } else if code == settings::FILE_INVALID_SECTION && of_queries {
        let problem = text(wire!("problem"));
        let member = text(wire!("member"));
        match (problem.as_deref(), member) {
            (Some(it), _) if it == wire!("too_many") => tr!(
                "{name} was not imported: it holds more than {limit} saved queries.",
                name = name,
                limit = number(wire!("limit"))
            ),
            (Some(it), _) if it == wire!("not_a_list") => tr!(
                "{name} was not imported: its savedQueries section is not a list.",
                name = name
            ),
            (Some(it), _) if it == wire!("duplicate") => tr!(
                "{name} was not imported: saved query {item} has the same ID as one before it.",
                name = name,
                item = number(wire!("item"))
            ),
            (_, Some(member)) => tr!(
                "{name} was not imported: saved query {item} has a value it cannot have, in \
                 {member}. Nothing was changed.",
                name = name,
                item = number(wire!("item")),
                member = member
            ),
            _ => tr!(
                "{name} was not imported: saved query {item} is not one that this version reads.",
                name = name,
                item = number(wire!("item"))
            ),
        }
    } else {
        file_refusal_sentence(error, name)
    }
}

/// What was brought in.
fn done(output: &ImportOutput) -> String {
    let mut parts = Vec::new();
    let mut part = |count: usize, words: fn(usize) -> String| {
        if count > 0 {
            parts.push(words(count));
        }
    };
    part(
        output.added,
        |count| tr!(one: "{count} added", other: "{count} added", count = count),
    );
    part(
        output.copied,
        |count| tr!(one: "{count} added as a copy", other: "{count} added as copies", count = count),
    );
    part(
        output.replaced,
        |count| tr!(one: "{count} replaced", other: "{count} replaced", count = count),
    );
    part(
        output.skipped,
        |count| tr!(one: "{count} left out", other: "{count} left out", count = count),
    );
    part(output.renamed, |count| {
        tr!(
            one: "{count} got a number, as its name was taken",
            other: "{count} got a number, as their names were taken",
            count = count
        )
    });
    let mut said = vec![tr!("Saved queries: {list}.", list = parts.join(", "))];
    said.extend(unresolved_words(output.unresolved));
    said.join(" ")
}

/// How many entries have no connection here; nothing when each has one.
#[must_use]
pub fn unresolved_words(count: usize) -> Option<String> {
    (count > 0).then(|| {
        tr!(
            one: "{count} database or connection that they are saved for has no match here: it \
                  stays named, and no query runs on it.",
            other: "{count} databases or connections that they are saved for have no match here: \
                    they stay named, and no query runs on them.",
            count = count
        )
    })
}

impl Firestore {
    /// Asks where to write the saved queries, those of `folder` or all of them.
    pub(in crate::app::front) fn save_queries(
        &mut self,
        reach: &Reach<'_>,
        folder: Option<String>,
    ) {
        let files = &mut self.filing.queries;
        let Some(picker) = reach.files.cloned().filter(|_| files.saving.is_none()) else {
            return;
        };
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let engine = reach.engine.clone();
        let task = reach.spawner.spawn(Box::pin(async move {
            let mut export = engine.call::<query_files::Export>(ExportParams { folder });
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
        if let Some(importing) = importing.filter(|it| !it.is_sending() && it.refusal().is_none()) {
            let running = engine.call::<query_files::Import>(importing.params(true));
            importing.applying = Some(running);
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
                        review,
                        existing: None,
                        picks: BTreeMap::new(),
                        number: files.number,
                        applying: None,
                    });
                }
                Err(error) => self.library.problem = Some(said(refused(&error, &name))),
            }
        }
        let importing = self.filing.importing.as_mut();
        let applied = importing.and_then(|it| ended(it.applying.as_mut()?));
        if let Some((result, asked)) =
            applied.and_then(|it| Some((it, self.filing.importing.take()?)))
        {
            match result {
                Ok(output) => {
                    self.library.done = Some(done(&output));
                    self.library.read_again();
                    return true;
                }
                Err(error) => self.library.problem = Some(said(refused(&error, &asked.name))),
            }
        }
        false
    }
}
