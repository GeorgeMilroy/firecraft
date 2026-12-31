//! Settings, Data: what is saved on this device, clearing it, erasing all of it, and settings
//! files (LOC-002, LOC-040, LOC-045, SEC-092). Its words are [`crate::app::data`]'s.

use std::sync::Arc;

use firecraft_engine::commands::activity::ExportParams as ActivityExport;
use firecraft_engine::commands::data::{
    Clear, ClearOutput, ClearParams, DataFamily, EraseAll, EraseOutput, EraseParams, Summary,
    SummaryOutput, SummaryParams,
};
use firecraft_engine::commands::query_files::QueryChoices;
use firecraft_engine::commands::settings::{
    Export, ExportOutput, ExportParams, FileSection, Import, ImportOutput, ImportParams,
};
use firecraft_engine::{
    Changes, Given, Invocation, Invoker, Notify, Options, STORE_UNAVAILABLE, StoreState,
};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::{FilePicker, Spawner};

use super::firestore::filing::bringing::QueryPicks;
use super::home::Outcome;
use crate::app::data::{
    Chosen, Mailbox, Statement, cleared, erase_failure, exported, failure, file_refusal,
    import_blocked, import_changes, imported, not_read, read_import, statement, suggested_name,
    write_export,
};
use crate::app::exporting_log::{Exported, write_log};
use crate::app::following::{all_ended, ended};
use crate::app::importing::Picks;
use crate::app::view::{self, ErrorReport, Load};
use crate::wire;

/// What clearing or erasing would remove, asked before it is confirmed.
pub struct Asking<T> {
    pub statement: Load<Statement>,
    asking: Option<Invocation<T>>,
}

impl<T> Asking<T> {
    pub(super) const fn new(asking: Invocation<T>) -> Self {
        Self {
            statement: Load::Loading,
            asking: Some(asking),
        }
    }

    const fn answered(statement: Statement) -> Self {
        Self {
            statement: Load::Ready(statement),
            asking: None,
        }
    }

    pub(super) fn follow(&mut self) {
        if let Some(asking) = &mut self.asking
            && let Some(result) = ended(asking)
        {
            self.asking = None;
            self.statement = statement(result);
        }
    }
}

/// A settings file that was read, and what the user chose of it so far.
#[derive(Clone, Debug)]
pub struct Review {
    file: Chosen,
    pub output: ImportOutput,
    pub settings: bool,
    pub connections: bool,
    /// Whether the saved queries of the file are brought in.
    pub queries: bool,
    pub picks: Picks,
    /// The saved queries of the file and what the user chose for them, when it has any (FS-058).
    pub query_picks: Option<QueryPicks>,
    /// The keys of the changes that weaken a protection which the user turned on (SEC-065).
    pub turned_on: Vec<&'static str>,
}

impl Review {
    #[must_use]
    pub fn name(&self) -> &str {
        &self.file.name
    }

    fn new(file: Chosen, mut output: ImportOutput) -> Self {
        let queries = output.queries.as_mut().map(std::mem::take);
        Self {
            file,
            settings: output.settings_in_file
                || (output.connections.is_empty() && queries.is_none()),
            connections: !output.connections.is_empty(),
            queries: queries.is_some(),
            output,
            picks: Picks::default(),
            query_picks: queries.map(QueryPicks::new),
            turned_on: Vec::new(),
        }
    }

    fn picked(&self) -> Option<&Picks> {
        self.connections.then_some(&self.picks)
    }

    fn picked_queries(&self) -> Option<&QueryPicks> {
        self.query_picks.as_ref().filter(|_| self.queries)
    }

    /// Why it cannot be imported yet.
    #[must_use]
    pub fn blocked(&self) -> Option<String> {
        import_blocked(
            &self.output,
            &self.turned_on,
            self.settings,
            self.picked(),
            self.picked_queries(),
        )
    }

    /// How many changes it makes.
    #[must_use]
    pub fn changes(&self) -> usize {
        import_changes(
            &self.output,
            self.settings,
            self.picked(),
            self.picked_queries(),
        )
    }

    /// What to send to learn what becomes of the saved queries as it is chosen now: it depends
    /// on the connections that are brought in with them. Nothing when they are left out.
    fn about_queries(&self) -> Option<ImportParams> {
        let queries = self.picked_queries()?.choices();
        let mut sections = vec![FileSection::SavedQueries];
        let mut connections = Vec::new();
        if self.connections && !self.output.connections.is_empty() {
            sections.push(FileSection::Connections);
            connections = self.picks.choices(&self.output);
        }
        Some(ImportParams {
            contents: String::new(),
            sections,
            apply: false,
            confirmed: Vec::new(),
            connections,
            queries,
        })
    }

    /// What to send for a user who confirmed what is chosen now.
    fn request(&self) -> (ImportParams, Given) {
        let connections = self.connections && !self.output.connections.is_empty();
        let mut sections = Vec::new();
        // A change of a section that is left out confirms nothing.
        let mut confirmed = Vec::new();
        if self.settings {
            sections.push(FileSection::Settings);
            confirmed.extend(self.turned_on.iter().map(|key| (*key).to_owned()));
        }
        let mut choices = Vec::new();
        if connections {
            sections.push(FileSection::Connections);
            confirmed.extend(self.picks.confirmed(&self.output));
            choices = self.picks.choices(&self.output);
        }
        let queries = self.picked_queries().map(QueryPicks::choices);
        if queries.is_some() {
            sections.push(FileSection::SavedQueries);
        }
        // Only the changes shown: the engine refuses when they are others by now (SEC-131).
        let given = Given::of(Vec::new(), self.output.stated(&confirmed));
        let params = ImportParams {
            contents: self.file.contents.clone().unwrap_or_default(),
            sections,
            apply: true,
            confirmed,
            connections: choices,
            queries: queries.unwrap_or_default(),
        };
        (params, given)
    }
}

/// Which sections an exported settings file is to hold, while that is asked (LOC-040).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exporting {
    pub settings: bool,
    pub connections: bool,
    /// They may hold values from the data: they are left out until the user says so.
    pub queries: bool,
}

impl Default for Exporting {
    fn default() -> Self {
        Self {
            settings: true,
            connections: true,
            queries: false,
        }
    }
}

impl Exporting {
    fn sections(self) -> Vec<FileSection> {
        let all = [
            (self.settings, FileSection::Settings),
            (self.connections, FileSection::Connections),
            (self.queries, FileSection::SavedQueries),
        ];
        let all = all.into_iter();
        all.filter_map(|(on, section)| on.then_some(section))
            .collect()
    }

    /// Why there is no file to write.
    #[must_use]
    pub fn refusal(self) -> Option<String> {
        let none = self.sections().is_empty();
        none.then(|| tr!("Choose what the file is to hold."))
    }
}

/// What the file picker and its task need of the host.
pub(super) struct Reach<'a> {
    pub engine: &'a Invoker,
    pub spawner: &'a Arc<dyn Spawner>,
    pub files: Option<&'a Arc<dyn FilePicker>>,
    pub wake: &'a Arc<dyn Notify>,
}

/// A removal that waits for the open tabs to be saved.
enum Held {
    Tabs(Statement),
    /// Everything, with the word that confirms it.
    All(Statement, String),
}

/// See the module documentation.
#[derive(Default)]
pub struct Data {
    summary: Option<Load<SummaryOutput>>,
    reading: Option<Invocation<SummaryOutput>>,
    stale: bool,
    pub clear: Option<(DataFamily, Asking<ClearOutput>)>,
    clearing: Vec<(DataFamily, Invocation<ClearOutput>)>,
    /// The open tabs are being saved.
    saves_tabs: bool,
    /// What the user confirmed that takes the saved tabs away: it is sent once no saving of them
    /// is under way, which would write them again.
    held: Vec<Held>,
    pub erase: Option<Asking<EraseOutput>>,
    erasing: Vec<(Statement, Invocation<EraseOutput>)>,
    /// A file being chosen and read. One at a time: the picker is the system's own window.
    choosing: Option<Mailbox<Result<Option<Chosen>, Error>>>,
    previewing: Option<(Chosen, Invocation<ImportOutput>)>,
    pub review: Option<Box<Review>>,
    /// What becomes of the saved queries under review is asked anew.
    renewing: Option<Invocation<ImportOutput>>,
    importing: Vec<(String, Invocation<ImportOutput>)>,
    /// Saved queries were brought in, until the lists of them are read again.
    pub(super) brought_queries: bool,
    /// What an exported file is to hold, while that is asked.
    pub export: Option<Exporting>,
    exporting: Option<Mailbox<Result<Option<ExportOutput>, Error>>>,
    /// What the file of the activity log is to hold, while that is asked.
    pub log: Option<ActivityExport>,
    exporting_log: Option<Mailbox<Result<Option<Exported>, Error>>>,
    pub outcomes: Vec<Outcome>,
    /// The one of them that holds only until the store opens: an erasure of which nobody knows yet
    /// whether it took the key.
    unsettled: Option<ErrorReport>,
    /// The last import touched connections, which Home lists with what each needs (LOC-041).
    pub imported_connections: bool,
    /// Where to revoke the Google sign-ins that an erasure deleted without revoking them.
    pub revoke: Option<String>,
}

impl Data {
    /// What is saved, once it was read.
    #[must_use]
    pub const fn summary(&self) -> Option<&Load<SummaryOutput>> {
        self.summary.as_ref()
    }

    /// How many records of `family` are kept; `None` for some that cannot be counted.
    #[must_use]
    pub fn records(&self, family: DataFamily) -> Load<Option<u64>> {
        if self.stale || self.reading.is_some() {
            return Load::Loading;
        }
        match &self.summary {
            None | Some(Load::Loading) => Load::Loading,
            Some(Load::Failed(report)) => Load::Failed(report.clone()),
            Some(Load::Ready(summary)) => Load::Ready(
                summary
                    .families
                    .iter()
                    .find(|one| one.family == family)
                    .and_then(|one| match one.records {
                        0 if one.bytes > 0 => None,
                        records => Some(records),
                    }),
            ),
        }
    }

    /// Why this version cannot clear `family`, where that is because it does not read it or what
    /// changes with it (LOC-023).
    #[must_use]
    pub fn not_read(&self, family: DataFamily) -> Option<String> {
        let summary = self.summary.as_ref()?.ready()?;
        let mut families = summary.families.iter();
        not_read(families.find(|one| one.family == family)?, summary)
    }

    /// Whether this version does not use `family` itself as it is stored: it does not read it
    /// (LOC-023), or has not brought it up to itself yet (LOC-021).
    #[must_use]
    pub fn is_not_used(&self, family: DataFamily) -> bool {
        let summary = self.summary.as_ref().and_then(Load::ready);
        let mut families = summary.into_iter().flat_map(|summary| &summary.families);
        families
            .find(|one| one.family == family)
            .is_some_and(|one| one.refusal.is_some() || one.status == wire!("needs_migration"))
    }

    /// What is saved is read again.
    pub(super) const fn read_again(&mut self) {
        self.stale = true;
    }

    /// Clears `family`, as the user confirmed it with `statement`.
    pub(super) fn send_clear(
        &mut self,
        engine: &Invoker,
        family: DataFamily,
        statement: &Statement,
    ) {
        if family == DataFamily::WorkspaceSession && self.saves_tabs {
            self.held.push(Held::Tabs(statement.clone()));
            return;
        }
        let running = engine.call_confirming::<Clear>(ClearParams { family }, statement.given());
        self.clearing.push((family, running));
    }

    /// Whether the open tabs are being saved, which a removal of them waits for.
    pub(super) fn set_saves_tabs(&mut self, engine: &Invoker, saves: bool) {
        self.saves_tabs = saves;
        if saves {
            return;
        }
        for held in std::mem::take(&mut self.held) {
            match held {
                Held::Tabs(statement) => {
                    self.send_clear(engine, DataFamily::WorkspaceSession, &statement);
                }
                Held::All(statement, typed) => self.send_erase(engine, statement, &typed),
            }
        }
    }

    /// Whether something confirmed waits for the open tabs to be saved.
    #[cfg(test)]
    pub(super) const fn holds_a_removal(&self) -> bool {
        !self.held.is_empty()
    }

    /// Whether the saved tabs are being removed, alone or with everything.
    pub(super) fn removes_tabs(&self) -> bool {
        self.is_clearing(DataFamily::WorkspaceSession) || self.is_erasing()
    }

    #[must_use]
    pub fn is_clearing(&self, family: DataFamily) -> bool {
        let waits = |held: &Held| matches!(held, Held::Tabs(_));
        self.clearing.iter().any(|(other, _)| *other == family)
            || (family == DataFamily::WorkspaceSession && self.held.iter().any(waits))
    }

    #[must_use]
    pub fn is_erasing(&self) -> bool {
        let waits = |held: &Held| matches!(held, Held::All(..));
        !self.erasing.is_empty() || self.held.iter().any(waits)
    }

    fn send_erase(&mut self, engine: &Invoker, statement: Statement, typed: &str) {
        if self.saves_tabs {
            self.held.push(Held::All(statement, typed.to_owned()));
            return;
        }
        let options = Options::default().confirmed(typed);
        let running = engine.call_with::<EraseAll>(EraseParams {}, options);
        self.erasing.push((statement, running));
    }

    /// Whether an import is on its way, from choosing its file to its end.
    #[must_use]
    pub const fn is_importing(&self) -> bool {
        self.choosing.is_some()
            || self.previewing.is_some()
            || self.review.is_some()
            || !self.importing.is_empty()
    }

    #[must_use]
    pub const fn is_exporting(&self) -> bool {
        self.exporting.is_some()
    }

    /// Takes in what the engine did. What is saved is read again while it is `shown`. Returns
    /// whether all data was erased.
    pub(super) fn follow(
        &mut self,
        engine: &Invoker,
        state: &StoreState,
        changes: &Changes,
        previous: &StoreState,
        shown: bool,
    ) -> bool {
        if state.is_open()
            && let Some(said) = self.unsettled.take()
        {
            self.outcomes
                .retain(|outcome| !matches!(outcome, Outcome::Failed(report) if *report == said));
        }
        let connections = &changes.connections;
        if state != previous
            || changes.settings
            || changes.erased
            || changes.retention
            || !changes.cleared.is_empty()
            || !connections.appeared.is_empty()
            || !connections.went.is_empty()
            || connections.reloaded
        {
            self.stale = true;
        }
        if !state.is_open() {
            self.summary = None;
        }
        if let Some(reading) = &mut self.reading
            && let Some(result) = ended(reading)
        {
            self.reading = None;
            self.summary = match result {
                Ok(summary) => Some(Load::Ready(summary)),
                // The state, not an error, says why while the store is not open.
                Err(error) if error.code() == STORE_UNAVAILABLE => None,
                Err(error) => Some(Load::Failed(view::report(
                    &error,
                    &tr!("What is saved on this device could not be read."),
                ))),
            };
        }
        if shown
            && state.is_open()
            && self.reading.is_none()
            && (self.stale || self.summary.is_none())
        {
            self.stale = false;
            if self.summary.is_none() {
                self.summary = Some(Load::Loading);
            }
            self.reading = Some(engine.call::<Summary>(SummaryParams {}));
        }
        self.follow_files(engine);
        self.follow_removals(state)
    }

    fn follow_removals(&mut self, state: &StoreState) -> bool {
        if let Some((_, asking)) = &mut self.clear {
            asking.follow();
        }
        if let Some(asking) = &mut self.erase {
            asking.follow();
        }
        for (family, result) in all_ended(&mut self.clearing) {
            match result {
                Ok(output) => {
                    let said = Outcome::Done(cleared(family, output.removed));
                    self.outcomes.push(said);
                }
                Err(error) => match Statement::of(&error) {
                    // What it removes changed since: it is asked again, unless the user is asked
                    // about something else by now.
                    Some(statement) if self.clear.is_none() => {
                        self.clear = Some((family, Asking::answered(statement)));
                    }
                    _ => self.outcomes.push(Outcome::Failed(failure(&error))),
                },
            }
        }
        let mut erased = false;
        for (said, result) in all_ended(&mut self.erasing) {
            match result {
                Ok(_) => {
                    erased = true;
                    self.outcomes.clear();
                    self.revoke = said.sign_ins_sentence().and(said.revoke_at);
                }
                Err(error) => {
                    let (report, unsettled) = erase_failure(&error, state);
                    self.unsettled = unsettled.then(|| report.clone());
                    self.outcomes.push(Outcome::Failed(report));
                }
            }
        }
        erased
    }

    fn follow_files(&mut self, engine: &Invoker) {
        if let Some(result) = self.choosing.as_ref().and_then(Mailbox::take) {
            self.choosing = None;
            match result {
                // A cancel in the picker changes nothing and says nothing.
                Ok(None) => {}
                Ok(Some(file)) => self.preview(engine, file),
                Err(error) => self.outcomes.push(Outcome::Failed(failure(&error))),
            }
        }
        if let Some((_, previewing)) = &mut self.previewing
            && let Some(result) = ended(previewing)
            && let Some((file, _)) = self.previewing.take()
        {
            match result {
                Ok(output) => {
                    self.renewing = None;
                    self.review = Some(Box::new(Review::new(file, output)));
                }
                Err(error) => {
                    let report = file_refusal(&error, &file.name);
                    self.outcomes.push(Outcome::Failed(report));
                }
            }
        }
        if let Some(result) = self.renewing.as_mut().and_then(ended) {
            self.renewing = None;
            match (result, self.review.take()) {
                (_, None) => {}
                (Ok(output), Some(mut review)) => {
                    if let (Some(picks), Some(queries)) = (&mut review.query_picks, output.queries)
                    {
                        picks.renew(queries);
                    }
                    self.review = Some(review);
                }
                // What is saved here is no longer what was asked about: the question ends.
                (Err(error), Some(review)) => {
                    let report = file_refusal(&error, review.name());
                    self.outcomes.push(Outcome::Failed(report));
                }
            }
        }
        for (name, result) in all_ended(&mut self.importing) {
            self.outcomes.push(match result {
                Ok(output) => {
                    let (said, connections) = imported(&output, &name);
                    self.imported_connections = connections;
                    self.brought_queries |= output.queries.is_some();
                    Outcome::Done(said)
                }
                Err(error) => Outcome::Failed(file_refusal(&error, &name)),
            });
        }
        if let Some(result) = self.exporting_log.as_ref().and_then(Mailbox::take) {
            self.exporting_log = None;
            match result {
                Ok(Some(exported)) => self.outcomes.push(Outcome::Done(exported.words())),
                Ok(None) => {}
                Err(error) => self.outcomes.push(Outcome::Failed(failure(&error))),
            }
        }
        if let Some(result) = self.exporting.as_ref().and_then(Mailbox::take) {
            self.exporting = None;
            match result {
                Ok(Some(file)) => self.outcomes.push(Outcome::Done(exported(&file))),
                Ok(None) => {}
                Err(error) => self.outcomes.push(Outcome::Failed(failure(&error))),
            }
        }
    }

    /// The file was read: the engine says what it would change, before anything does.
    fn preview(&mut self, engine: &Invoker, file: Chosen) {
        let Some(contents) = file.contents.clone() else {
            self.outcomes.push(Outcome::Failed(view::said(tr!(
                "{name} was not imported: it is not text.",
                name = file.name.as_str()
            ))));
            return;
        };
        let previewing = engine.call::<Import>(ImportParams {
            contents,
            sections: vec![
                FileSection::Settings,
                FileSection::Connections,
                FileSection::SavedQueries,
            ],
            apply: false,
            confirmed: Vec::new(),
            connections: Vec::new(),
            queries: QueryChoices::default(),
        });
        self.previewing = Some((file, previewing));
    }

    pub(super) fn forget_outcomes(&mut self) {
        self.outcomes.clear();
        self.imported_connections = false;
    }

    /// Asks what clearing `family` would remove.
    pub(super) fn ask_clear(&mut self, engine: &Invoker, family: DataFamily) {
        self.forget_outcomes();
        let asking = engine.call::<Clear>(ClearParams { family });
        self.clear = Some((family, Asking::new(asking)));
    }

    /// The user confirmed clearing, once it was said what that removes.
    pub fn confirm_clear(&mut self, engine: &Invoker) {
        if let Some((family, asking)) = self
            .clear
            .take_if(|(_, asking)| asking.statement.ready().is_some())
            && let Load::Ready(statement) = &asking.statement
        {
            // Only what the question said: the engine refuses when it is something else by now.
            self.send_clear(engine, family, statement);
        }
    }

    /// Asks what erasing all data would remove.
    pub(super) fn ask_erase(&mut self, engine: &Invoker) {
        if self.is_erasing() {
            return;
        }
        self.forget_outcomes();
        self.erase = Some(Asking::new(engine.call::<EraseAll>(EraseParams {})));
    }

    /// The user confirmed erasing with the word `typed`, which is what is sent.
    pub fn confirm_erase(&mut self, engine: &Invoker, typed: &str) {
        if let Some(asking) = &self.erase
            && let Load::Ready(statement) = &asking.statement
            && typed.trim() == statement.confirm
        {
            let statement = statement.clone();
            self.erase = None;
            self.send_erase(engine, statement, typed.trim());
        }
    }

    /// Asks which sections the file is to hold (LOC-040).
    pub(super) fn ask_export(&mut self) {
        if !self.is_exporting() {
            self.forget_outcomes();
            self.export = Some(Exporting::default());
        }
    }

    pub(super) fn start_export(&mut self, reach: &Reach<'_>) {
        let Some(picker) = reach.files.cloned().filter(|_| !self.is_exporting()) else {
            return;
        };
        let Some(asked) = self.export.take_if(|asked| asked.refusal().is_none()) else {
            return;
        };
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let mut export = reach.engine.call::<Export>(ExportParams {
            sections: Some(asked.sections()),
        });
        let name = suggested_name();
        let task = reach.spawner.spawn(Box::pin(async move {
            answer.put(write_export(&*picker, name, &mut export).await);
            wake.notify();
        }));
        match task {
            Ok(()) => self.exporting = Some(mailbox),
            Err(error) => self.outcomes.push(Outcome::Failed(failure(&error))),
        }
    }

    /// Asks what the file of the activity log is to hold. Neither values nor earlier versions,
    /// unless the user says so (JOB-122).
    pub(super) fn ask_log_export(&mut self) {
        if !self.is_exporting_log() {
            self.forget_outcomes();
            self.log = Some(ActivityExport::default());
        }
    }

    #[must_use]
    pub const fn is_exporting_log(&self) -> bool {
        self.exporting_log.is_some()
    }

    pub(super) fn start_log_export(&mut self, reach: &Reach<'_>) {
        let Some(asked) = self.log.take() else {
            return;
        };
        let Some(picker) = reach.files.cloned() else {
            return;
        };
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let engine = reach.engine.clone();
        let task = reach.spawner.spawn(Box::pin(async move {
            answer.put(write_log(&*picker, &engine, asked).await);
            wake.notify();
        }));
        match task {
            Ok(()) => self.exporting_log = Some(mailbox),
            Err(error) => self.outcomes.push(Outcome::Failed(failure(&error))),
        }
    }

    pub(super) fn start_import(&mut self, reach: &Reach<'_>) {
        let Some(picker) = reach.files.cloned().filter(|_| !self.is_importing()) else {
            return;
        };
        self.forget_outcomes();
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(reach.wake));
        let task = reach.spawner.spawn(Box::pin(async move {
            answer.put(read_import(&*picker).await);
            wake.notify();
        }));
        match task {
            Ok(()) => self.choosing = Some(mailbox),
            Err(error) => self.outcomes.push(Outcome::Failed(failure(&error))),
        }
    }

    /// Whether it is being found out what the import does as it is chosen now.
    #[must_use]
    pub const fn is_renewing(&self) -> bool {
        self.renewing.is_some()
    }

    /// Changes what is chosen of the file under review. What becomes of its saved queries is
    /// asked anew when it can be something else now.
    pub fn change_review(&mut self, engine: &Invoker, how: impl FnOnce(&mut Review)) {
        let Some(review) = &mut self.review else {
            return;
        };
        let before = review.about_queries();
        how(review);
        let now = review.about_queries();
        if now == before {
            return;
        }
        self.renewing = now.map(|params| {
            engine.call::<Import>(ImportParams {
                contents: review.file.contents.clone().unwrap_or_default(),
                ..params
            })
        });
    }

    /// The user confirmed the import as it is chosen now.
    pub fn confirm_import(&mut self, engine: &Invoker) {
        if self.is_renewing() {
            return;
        }
        if let Some(review) = self.review.take_if(|review| review.blocked().is_none()) {
            let (params, given) = review.request();
            let running = engine.call_confirming::<Import>(params, given);
            self.importing.push((review.file.name, running));
        }
    }
}

#[cfg(test)]
mod tests {
    use firecraft_engine::commands::data::{DataFamily, FamilySummary, SummaryOutput};
    use firecraft_testkit::covers;

    use super::Data;
    use crate::app::front::capturing::follows;
    use crate::app::view::Load;

    /// A kind that waits for its migration is as little used as one that is refused, and what
    /// follows from a log that is not used is said of both.
    #[test]
    fn a_kind_that_is_refused_or_waits_for_its_migration_is_not_used() {
        covers!("LOC-021", "LOC-023");
        let holding = |status: &'static str, refusal: Option<&'static str>| Data {
            summary: Some(Load::Ready(SummaryOutput {
                store: "ready",
                families: vec![FamilySummary {
                    family: DataFamily::Activity,
                    records: 0,
                    bytes: 40,
                    unreadable: 0,
                    status,
                    refusal,
                    stopped: None,
                    retention: "until_changed",
                }],
                copy: None,
                retention: None,
                unknown: 0,
                below_root: false,
            })),
            ..Data::default()
        };
        for (status, refusal, not_used) in [
            ("ready", None, false),
            ("empty", None, false),
            ("refused", Some("unreadable_pointer"), true),
            ("needs_migration", None, true),
        ] {
            let data = holding(status, refusal);
            assert_eq!(data.is_not_used(DataFamily::Activity), not_used, "{status}");
            assert!(!data.is_not_used(DataFamily::UndoSnapshots), "{status}");
            let said = follows(&data).contains("No document can be changed for now");
            assert_eq!(said, not_used, "{status}");
        }
        assert!(!Data::default().is_not_used(DataFamily::Activity));
    }
}
