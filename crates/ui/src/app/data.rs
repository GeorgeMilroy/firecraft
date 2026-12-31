//! Settings → Data (LOC-040, LOC-041, LOC-042, LOC-045, SEC-065, SEC-092, SEC-124): what
//! FireCraft saved on this device, clearing one kind of it, erasing all of it, and exporting and
//! importing the settings and the connections, never a credential, through the file picker. The
//! connections of an imported file are chosen one by one in [`super::importing`].
//!
//! Every action is an engine command, run as the interface (ARC-034). A command that needs a
//! confirmation is first sent without one: the engine refuses it before anything runs and
//! names the text it wants and the facts of what would be lost, and the dialog is built from
//! that answer. The user never types a family's name; **Erase all data** asks for the word the
//! engine names, `erase` (SEC-124).
//!
//! While the store is not open, the section shows its state, never an empty list.

use std::sync::Arc;

use egui::{Context, Id, RichText, Ui};
use firecraft_engine::commands::data::{
    Clear, ClearOutput, ClearParams, DataFamily, EraseAll, EraseOutput, EraseParams, FamilySummary,
    GOOGLE_PERMISSIONS_PAGE, Summary, SummaryOutput, SummaryParams,
};
use firecraft_engine::commands::settings::{
    Export, ExportOutput, ExportParams, FileSection, Import, ImportOutput, ImportParams,
};
use firecraft_engine::{Changes, Given, Invocation, Options, StoreState};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::Spawner;

use super::action::Action;
use super::add::Links;
use super::confirming::change_words;
use super::importing::{self, Picks};
use super::kept::ended;
use super::screens::Screens;
use super::shell::Via;
use super::stored;
use super::view::{self, Load};
use crate::components::chip::{Status, Tone, chip};
use crate::components::choice::checkbox;
use crate::components::feedback::{self, ErrorReport};
use crate::components::overlay::{self, Overlay};
use crate::components::{Button, TextField};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

pub(crate) use firecraft_ui_core::app::data::*;

/// The colors of Settings → Data (UX-064).
pub const INKS: &[Ink] = &[NAME, DETAIL, DIALOG_TEXT, DIALOG_DATA, DATA_ON_CANVAS];
/// A record family's name.
const NAME: Ink = Ink::text(Token::Text, &[Token::Surface]);
/// What a family holds, how long it is kept, and the sentences of the section.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Surface]);
/// The sentences of a dialog.
pub(super) const DIALOG_TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);
/// Data in a dialog: a setting's values, a web address.
pub(super) const DIALOG_DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);

/// What an action ended in, shown in the section until the next one.
#[derive(Clone, Debug)]
enum Outcome {
    Done(String),
    /// An import applied: what it did, and whether it touched connections, which Home lists
    /// with what each one needs (LOC-041).
    Imported {
        said: String,
        connections: bool,
    },
    /// What failed, as the one place that reports errors made it (ARC-050).
    Failed(ErrorReport),
}

/// Clearing one record family.
#[derive(Default)]
struct ClearFlow {
    overlay: Overlay,
    family: Option<DataFamily>,
    /// The engine's statement of what clearing would remove, or why it cannot be had.
    statement: Option<Load<Statement>>,
    asking: Option<Invocation<ClearOutput>>,
    running: Option<(DataFamily, Invocation<ClearOutput>)>,
}

/// Erasing all data.
#[derive(Default)]
struct EraseFlow {
    overlay: Overlay,
    statement: Option<Load<Statement>>,
    asking: Option<Invocation<EraseOutput>>,
    typed: String,
    running: Option<(Statement, Invocation<EraseOutput>)>,
}

/// Importing a settings file: chosen, previewed, reviewed, applied.
#[derive(Default)]
struct ImportFlow {
    opener: Option<egui::Id>,
    choosing: Option<Mailbox<Result<Option<Chosen>, Error>>>,
    chosen: Option<Chosen>,
    previewing: Option<Invocation<ImportOutput>>,
    review: Option<ImportOutput>,
    /// The section `settings` is chosen (LOC-045: the user chooses the sections).
    settings_section: bool,
    /// The section `connections` is chosen.
    connections_section: bool,
    /// The choice for each connection of the file, and the changes the user confirmed.
    picks: Picks,
    /// The keys of the changes that weaken a protection which the user turned on (SEC-065).
    turned_on: Vec<&'static str>,
    overlay: Overlay,
    applying: Option<Invocation<ImportOutput>>,
}

/// Exporting the settings: where to, then the file.
#[derive(Default)]
struct ExportFlow {
    /// The number of connections the file holds once written, `None` when the user cancelled.
    running: Option<Mailbox<Result<Option<ExportOutput>, Error>>>,
}

/// Everything Settings → Data keeps between frames.
#[derive(Default)]
pub(crate) struct Data {
    summary: Option<Load<SummaryOutput>>,
    reading: Option<Invocation<SummaryOutput>>,
    stale: bool,
    clear: ClearFlow,
    erase: EraseFlow,
    import: ImportFlow,
    export: ExportFlow,
    outcome: Option<Outcome>,
    /// That outcome, when it holds only until the store opens: an erasure of which nobody knows
    /// yet whether it took the key.
    unsettled: Option<ErrorReport>,
    /// After an erasure that deleted Google sign-ins: where to revoke them, until dismissed.
    pub revoke: Option<String>,
}

impl Data {
    /// Takes in what the engine reports for this frame. Returns whether all data was erased,
    /// so that the app shows its first-run state.
    pub(crate) fn follow(
        &mut self,
        state: &StoreState,
        changes: &Changes,
        previous: &StoreState,
    ) -> bool {
        if state.is_open()
            && let Some(said) = self.unsettled.take()
            && matches!(&self.outcome, Some(Outcome::Failed(report)) if *report == said)
        {
            self.outcome = None;
        }
        // A connection saved or removed, by an import among others, changes what is saved.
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
            self.summary = Some(match result {
                Ok(summary) => Load::Ready(summary),
                // The state, not an error panel, says why while the store is not open.
                Err(error) if error.code() == firecraft_engine::STORE_UNAVAILABLE => {
                    self.stale = true;
                    return self.follow_actions(state);
                }
                Err(error) => Load::Failed(view::report(
                    &error,
                    &tr!("What is saved on this device could not be read."),
                )),
            });
        }
        self.follow_actions(state)
    }

    fn follow_actions(&mut self, state: &StoreState) -> bool {
        let mut erased = false;
        if let Some(asking) = &mut self.clear.asking
            && let Some(result) = ended(asking)
        {
            self.clear.asking = None;
            self.clear.statement = Some(statement(result));
        }
        if let Some((family, running)) = &mut self.clear.running
            && let Some(result) = ended(running)
        {
            let family = *family;
            self.clear.running = None;
            match result {
                Ok(output) => {
                    self.outcome = Some(Outcome::Done(cleared(family, output.removed)));
                }
                Err(error) => match Statement::of(&error) {
                    // What it removes changed since the question: it is asked again, unless the
                    // user is asked about something else by now.
                    Some(said) if self.clear.asking.is_none() && !self.clear.overlay.is_open() => {
                        self.clear.family = Some(family);
                        self.clear.statement = Some(Load::Ready(said));
                        self.clear.overlay.open_for(None);
                    }
                    _ => self.outcome = Some(Outcome::Failed(failure(&error))),
                },
            }
        }
        if let Some(asking) = &mut self.erase.asking
            && let Some(result) = ended(asking)
        {
            self.erase.asking = None;
            self.erase.statement = Some(statement(result));
        }
        if let Some((said, running)) = &mut self.erase.running
            && let Some(result) = ended(running)
        {
            let said = said.clone();
            self.erase.running = None;
            match result {
                Ok(_) => {
                    erased = true;
                    self.outcome = None;
                    self.revoke = said.sign_ins_sentence().and(said.revoke_at.clone());
                }
                Err(error) => {
                    let (report, unsettled) = erase_failure(&error, state);
                    self.unsettled = unsettled.then(|| report.clone());
                    self.outcome = Some(Outcome::Failed(report));
                }
            }
        }
        if let Some(previewing) = &mut self.import.previewing
            && let Some(result) = ended(previewing)
        {
            self.import.previewing = None;
            match result {
                Ok(output) => {
                    self.import.connections_section = !output.connections.is_empty();
                    self.import.picks = Picks::default();
                    self.import.review = Some(output);
                    self.import.turned_on.clear();
                    if let Some(opener) = self.import.opener {
                        self.import.overlay.open_for(Some(opener));
                    }
                }
                Err(error) => {
                    let name = self
                        .import
                        .chosen
                        .take()
                        .map(|chosen| chosen.name)
                        .unwrap_or_default();
                    self.outcome = Some(Outcome::Failed(file_refusal(&error, &name)));
                }
            }
        }
        if let Some(applying) = &mut self.import.applying
            && let Some(result) = ended(applying)
        {
            self.import.applying = None;
            let name = self
                .import
                .chosen
                .take()
                .map(|chosen| chosen.name)
                .unwrap_or_default();
            self.outcome = Some(match result {
                Ok(output) => {
                    let (said, connections) = imported(&output, &name);
                    Outcome::Imported { said, connections }
                }
                Err(error) => Outcome::Failed(file_refusal(&error, &name)),
            });
        }
        if let Some(export) = &self.export.running
            && let Some(result) = export.take()
        {
            self.export.running = None;
            match result {
                Ok(Some(file)) => self.outcome = Some(Outcome::Done(exported(&file))),
                // The user cancelled the picker: nothing changes, nothing is said.
                Ok(None) => {}
                Err(error) => self.outcome = Some(Outcome::Failed(failure(&error))),
            }
        }
        erased
    }
}

/// Draws Settings → Data.
pub(crate) fn show(ui: &mut Ui, screens: &mut Screens) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let state = screens.store.state().clone();
    let detail = |ui: &mut Ui, text: String| {
        ui.label(Type::Small.wrapped(text).color(DETAIL.color(&palette)));
    };

    if state == StoreState::Absent {
        detail(
            ui,
            nothing_kept(
                screens.platform,
                &screens.capabilities,
                screens.not_canonical,
            ),
        );
        return;
    }

    // The same facts as the banner above the workspace; its Try again stays there, once.
    if let Some(notice) = stored::notice(&state, screens.platform) {
        detail(ui, notice.message);
    }
    if state == StoreState::Opening {
        detail(ui, tr!("Your saved data is being opened."));
    }
    if let Some(outcome) = &screens.data.outcome {
        match outcome {
            Outcome::Done(text) => {
                let _ = feedback::banner(ui, Status::Success, text, None);
            }
            Outcome::Imported { said, connections } => {
                let _ = feedback::banner(ui, Status::Success, said, None);
                // Home lists each connection with what it needs (LOC-041).
                if *connections {
                    ui.add_space(space::S);
                    let home = ui
                        .horizontal_wrapped(|ui| Button::new(Action::GoHome.title()).show(ui))
                        .inner;
                    if home.clicked() {
                        screens.asked.push((Action::GoHome, Via::opened_by(&home)));
                    }
                }
            }
            Outcome::Failed(report) => view::banner(ui, Status::Danger, report),
        }
        ui.add_space(space::S);
    }
    if screens.store.unreadable() {
        let _ = view::partial(ui, &settings_unreadable(), None);
    }

    if state.is_open() {
        summary(ui, screens, &palette);
    }

    // Whether the browser keeps what is saved here, with the warning of SEC-077; nothing on
    // desktop, whose host gives no persistent storage.
    if screens.persist.offered() {
        screens.persist.read_again(&screens.spawner);
        ui.add_space(space::M);
        section_heading(ui, &palette, tr!("Keeping data in this browser"));
        for sentence in screens.persist.sentences() {
            detail(ui, sentence);
        }
    }

    ui.add_space(space::M);
    section_heading(ui, &palette, tr!("Export and import"));
    // What the file will hold, said before the picker opens (LOC-040).
    detail(ui, file_holds(screens.connections.listed().len()));
    transfer(ui, screens, &state);

    ui.add_space(space::M);
    section_heading(ui, &palette, tr!("Erase all data"));
    detail(ui, erase_says());
    let reason = match &state {
        StoreState::HeldElsewhere => Some(tr!(
            "Another FireCraft is using your saved data; this window changes nothing saved."
        )),
        StoreState::Opening => Some(tr!("Your saved data is being opened.")),
        _ if screens.data.erase.running.is_some() => Some(tr!("Erasing.")),
        _ => None,
    };
    ui.horizontal_wrapped(|ui| {
        let button = Button::danger(tr!("Erase all data"))
            .icon(Icon::Trash)
            .disabled_if(reason)
            .show(ui);
        if button.clicked() {
            screens
                .asked
                .push((Action::EraseAllData, Via::opened_by(&button)));
        }
    });
}

fn section_heading(ui: &mut Ui, palette: &Palette, text: String) {
    ui.label(
        Type::Body
            .wrapped(text)
            .family(fonts::bold())
            .color(NAME.color(palette)),
    );
}

/// What is saved, family by family, with a way to clear each (LOC-042).
fn summary(ui: &mut Ui, screens: &mut Screens, palette: &Palette) {
    let data = &mut screens.data;
    // Read when something changed, and the first time the section is drawn: the store may
    // have opened before the app was built, which changes nothing the section sees.
    if (data.stale || data.summary.is_none()) && data.reading.is_none() {
        data.stale = false;
        data.reading = Some(screens.engine.call::<Summary>(SummaryParams {}));
        if data.summary.is_none() {
            data.summary = Some(Load::Loading);
        }
    }
    let Some(load) = data.summary.clone() else {
        return;
    };
    let writable = screens.store.keeps();
    let _ = view::show(ui, &tr!("Reading what is saved"), &load, |ui, summary| {
        if is_nothing_saved(summary) {
            view::nothing_yet(
                ui,
                Icon::Database,
                &tr!("Nothing is saved yet"),
                &tr!("Settings you change are kept here, and connections once you add one."),
            );
            return;
        }
        for family in &summary.families {
            ui.add_space(space::S);
            ui.push_id(family.family.id().as_str(), |ui| {
                family_row(ui, screens, (family, summary), writable, palette);
            });
        }
        kept_apart(ui, screens, summary, writable, palette);
    });
}

/// What the summary says beside the families (LOC-033, LOC-073, SEC-079): below the root of
/// the origin, that clean-up waits for the app at the root; what the last retention pass
/// removed; and the copy kept before a migration, with why it is kept and a way to delete it.
fn kept_apart(
    ui: &mut Ui,
    screens: &mut Screens,
    summary: &SummaryOutput,
    writable: bool,
    palette: &Palette,
) {
    let detail = |ui: &mut Ui, text: String| {
        ui.label(Type::Small.wrapped(text).color(DETAIL.color(palette)));
    };
    if summary.below_root {
        ui.add_space(space::S);
        detail(ui, below_root());
    }
    if let Some(report) = &summary.retention
        && let Some(sentence) = retention_sentence(report)
    {
        ui.add_space(space::S);
        detail(ui, sentence);
    }
    if let Some(sentence) = unknown_kinds(summary) {
        ui.add_space(space::S);
        detail(ui, sentence);
    }
    let Some(copy) = &summary.copy else {
        return;
    };
    ui.add_space(space::S);
    ui.push_id(DataFamily::PremigrationCopy.id().as_str(), |ui| {
        ui.label(
            Type::Body
                .wrapped(family_name(DataFamily::PremigrationCopy))
                .family(fonts::bold())
                .color(NAME.color(palette)),
        );
        let why = copy_kept(copy);
        detail(ui, why);
        let reason = if !writable {
            Some(tr!(
                "Your saved data cannot be changed now; the notice above says why."
            ))
        } else if screens.data.clear.running.is_some() {
            Some(tr!("Clearing."))
        } else {
            None
        };
        ui.horizontal_wrapped(|ui| {
            let button = Button::new(clear_action(DataFamily::PremigrationCopy))
                .disabled_if(reason)
                .show(ui);
            if button.clicked() {
                screens.asked.push((
                    Action::ClearData(DataFamily::PremigrationCopy),
                    Via::opened_by(&button),
                ));
            }
        });
    });
}

fn family_row(
    ui: &mut Ui,
    screens: &mut Screens,
    (summary, saved): (&FamilySummary, &SummaryOutput),
    writable: bool,
    palette: &Palette,
) {
    let family = summary.family;
    ui.label(
        Type::Body
            .wrapped(family_name(family))
            .family(fonts::bold())
            .color(NAME.color(palette)),
    );
    ui.label(
        Type::Small
            .wrapped(tr!(
                one: "{count} record, {bytes} bytes. {kept}",
                other: "{count} records, {bytes} bytes. {kept}",
                count = summary.records,
                bytes = summary.bytes,
                kept = retention(summary.retention),
            ))
            .color(DETAIL.color(palette)),
    );
    for problem in family_problems(summary, saved) {
        let _ = view::partial(ui, &problem, None);
    }
    let reason = if !writable {
        Some(tr!(
            "Your saved data cannot be changed now; the notice above says why."
        ))
    } else if let Some(blocked) = not_cleared(summary, saved) {
        Some(blocked)
    } else if screens.data.clear.running.is_some() {
        Some(tr!("Clearing."))
    } else {
        None
    };
    ui.horizontal_wrapped(|ui| {
        let button = Button::new(clear_action(family))
            .disabled_if(reason)
            .show(ui);
        if button.clicked() {
            screens
                .asked
                .push((Action::ClearData(family), Via::opened_by(&button)));
        }
    });
}

/// Export and Import, through the file picker (LOC-040).
fn transfer(ui: &mut Ui, screens: &mut Screens, state: &StoreState) {
    let busy = screens.data.export.running.is_some()
        || screens.data.import.choosing.is_some()
        || screens.data.import.previewing.is_some()
        || screens.data.import.applying.is_some();
    let no_picker = screens
        .files
        .is_none()
        .then(|| tr!("This platform cannot show a file picker."));
    let export_reason = no_picker.clone().or_else(|| {
        (!state.is_open())
            .then(|| tr!("Your saved settings cannot be read now; the notice above says why."))
    });
    let import_reason = no_picker.or_else(|| {
        (!screens.store.keeps())
            .then(|| tr!("Your saved settings cannot be changed now; the notice above says why."))
    });
    let (export_reason, import_reason) = if busy {
        (
            Some(tr!("Wait for the file being handled.")),
            Some(tr!("Wait for the file being handled.")),
        )
    } else {
        (export_reason, import_reason)
    };
    ui.horizontal_wrapped(|ui| {
        let export = Button::new(tr!("Export settings"))
            .disabled_if(export_reason)
            .show(ui);
        if export.clicked() {
            screens
                .asked
                .push((Action::ExportSettings, Via::opened_by(&export)));
        }
        let import = Button::new(tr!("Import settings"))
            .disabled_if(import_reason)
            .show(ui);
        if import.clicked() {
            screens
                .asked
                .push((Action::ImportSettings, Via::opened_by(&import)));
        }
    });
    // A file chosen and read: the engine previews it before anything is applied.
    if let Some(choosing) = &screens.data.import.choosing
        && let Some(result) = choosing.take()
    {
        screens.data.import.choosing = None;
        match result {
            // A cancel in the picker changes nothing and shows nothing.
            Ok(None) => {}
            Ok(Some(Chosen {
                name,
                contents: None,
            })) => {
                screens.data.outcome = Some(Outcome::Failed(view::said(tr!(
                    "{name} was not imported: it is not text.",
                    name = name
                ))));
            }
            Ok(Some(chosen)) => {
                screens.data.import.settings_section = true;
                // Every connection of the file is listed, none chosen (LOC-045).
                screens.data.import.previewing =
                    Some(screens.engine.call::<Import>(ImportParams {
                        contents: chosen.contents.clone().unwrap_or_default(),
                        sections: vec![FileSection::Settings, FileSection::Connections],
                        apply: false,
                        confirmed: Vec::new(),
                        connections: Vec::new(),
                        queries: Default::default(),
                    }));
                screens.data.import.chosen = Some(chosen);
            }
            Err(error) => screens.data.outcome = Some(Outcome::Failed(failure(&error))),
        }
    }
}

/// Spawns `task` on the host's spawner, off the interface thread (ARC-040).
fn spawn(
    spawner: &Arc<dyn Spawner>,
    task: firecraft_ports::BoxFuture<'static, ()>,
) -> Result<(), Error> {
    spawner.spawn(task)
}

/// Asks the engine what erasing all data would remove, and opens the confirmation; `opener`
/// gets the focus back when it closes (LOC-050).
pub(crate) fn ask_erase(screens: &mut Screens, opener: Option<egui::Id>) {
    let erase = &mut screens.data.erase;
    erase.typed.clear();
    erase.statement = Some(Load::Loading);
    erase.asking = Some(screens.engine.call::<EraseAll>(EraseParams {}));
    erase.overlay.open_for(opener);
}

/// Asks the engine what clearing `family` would remove, and opens the confirmation (LOC-002).
pub(crate) fn ask_clear(screens: &mut Screens, family: DataFamily, opener: Option<egui::Id>) {
    let clear = &mut screens.data.clear;
    clear.family = Some(family);
    clear.statement = Some(Load::Loading);
    clear.asking = Some(screens.engine.call::<Clear>(ClearParams { family }));
    clear.overlay.open_for(opener);
}

/// Chooses a settings file to import; its review opens with the focus coming back to `opener`.
pub(crate) fn ask_import(screens: &mut Screens, ctx: &Context, opener: Option<egui::Id>) {
    screens.data.outcome = None;
    screens.data.import.opener = opener;
    start_import(screens, ctx);
}

pub(crate) fn start_export(screens: &mut Screens, ctx: &Context) {
    let Some(picker) = screens.files.clone() else {
        return;
    };
    screens.data.outcome = None;
    let mailbox = Mailbox::new();
    let answer = mailbox.clone();
    let mut export = screens.engine.call::<Export>(ExportParams::default());
    let ctx = ctx.clone();
    let name = suggested_name();
    let task = Box::pin(async move {
        let result = write_export(&*picker, name, &mut export).await;
        answer.put(result);
        ctx.request_repaint();
    });
    match spawn(&screens.spawner, task) {
        Ok(()) => screens.data.export.running = Some(mailbox),
        Err(error) => screens.data.outcome = Some(Outcome::Failed(failure(&error))),
    }
}

fn start_import(screens: &mut Screens, ctx: &Context) {
    let Some(picker) = screens.files.clone() else {
        return;
    };
    let mailbox = Mailbox::new();
    let answer = mailbox.clone();
    let ctx = ctx.clone();
    let task = Box::pin(async move {
        let result = read_import(&*picker).await;
        answer.put(result);
        ctx.request_repaint();
    });
    match spawn(&screens.spawner, task) {
        Ok(()) => screens.data.import.choosing = Some(mailbox),
        Err(error) => screens.data.outcome = Some(Outcome::Failed(failure(&error))),
    }
}

/// The dialogs of Settings → Data, drawn every frame whatever the screen shows, so that one
/// that is open stays open.
pub(crate) fn dialogs(ctx: &Context, screens: &mut Screens) {
    clear_dialog(ctx, screens);
    erase_dialog(ctx, screens);
    import_dialog(ctx, screens);
}

/// The statement of a dialog while the engine is asked, or why it could not be had.
fn statement_body<'a>(ui: &mut Ui, load: Option<&'a Load<Statement>>) -> Option<&'a Statement> {
    match load {
        None | Some(Load::Loading) => {
            view::loading(ui, &tr!("Reading what this would remove"));
            None
        }
        Some(Load::Failed(report)) => {
            let _ = feedback::error_panel(ui, report);
            None
        }
        Some(Load::Ready(statement)) => Some(statement),
    }
}

/// A sentence of a dialog.
fn dialog_text(ui: &mut Ui, text: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Body.wrapped(text).color(DIALOG_TEXT.color(&palette)));
    ui.add_space(space::S);
}

/// The page where the user revokes FireCraft's access at Google, shown as every address the
/// interface shows (CON-100's function): in full, to select and copy, and opened in the system
/// browser where the platform can.
fn revoke_page(ui: &mut Ui, links: &Links, page: &str, ink: Ink) {
    super::add::address(ui, links, page, ink);
}

/// What clearing `family` removes, with everything that goes with it (LOC-042, LOC-044).
fn clear_body(ui: &mut Ui, links: &Links, family: DataFamily, statement: &Statement) {
    if let Some(again) = statement.again_sentence() {
        let _ = feedback::banner(ui, Status::Warning, &again, None);
        ui.add_space(space::S);
    }
    dialog_text(ui, &family_clears(family));
    if let Some(deletes) = statement.deletes_sentence() {
        let _ = feedback::banner(ui, Status::Warning, &deletes, None);
        ui.add_space(space::S);
    }
    dialog_text(ui, &tr!("This cannot be undone."));
    if statement.deletes_copy && family != DataFamily::PremigrationCopy {
        dialog_text(ui, &copy_goes_too());
    }
    if let Some(sentence) = statement.sign_ins_sentence() {
        dialog_text(ui, &sentence);
        if let Some(page) = &statement.revoke_at {
            revoke_page(ui, links, page, DIALOG_DATA);
        }
    }
}

fn clear_dialog(ctx: &Context, screens: &mut Screens) {
    let links = screens.links();
    let clear = &mut screens.data.clear;
    let Some(family) = clear.family else {
        return;
    };
    let statement = clear.statement.clone();
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("data-clear-dialog")),
        &clear_title(family),
        &mut clear.overlay,
        |ui| {
            if let Some(statement) = statement_body(ui, statement.as_ref()) {
                clear_body(ui, &links, family, statement);
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let ready = matches!(statement, Some(Load::Ready(_)));
            let confirm = Button::danger(clear_action(family))
                .icon(Icon::Trash)
                .disabled_if((!ready).then(|| unconfirmed(statement.as_ref())))
                .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        return;
    };
    if confirmed && let Some(Load::Ready(statement)) = &clear.statement {
        // Only what the question said: the engine refuses when it is something else by now.
        let running = screens
            .engine
            .call_confirming::<Clear>(ClearParams { family }, statement.given());
        clear.running = Some((family, running));
        screens.data.outcome = None;
    }
    if confirmed || cancelled {
        clear.overlay.close(ctx);
        clear.asking = None;
    }
}

fn erase_dialog(ctx: &Context, screens: &mut Screens) {
    let links = screens.links();
    let erase = &mut screens.data.erase;
    let statement = erase.statement.clone();
    // Decided on what was typed up to this frame, before the field takes this frame's keys.
    let reason = match &statement {
        Some(Load::Ready(said)) if erase.typed.trim() == said.confirm => None,
        Some(Load::Ready(said)) => Some(tr!("Type {word} first.", word = said.confirm.as_str())),
        _ => Some(tr!("Wait until it says what is removed.")),
    };
    let typed = &mut erase.typed;
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("data-erase-dialog")),
        &tr!("Erase all data?"),
        &mut erase.overlay,
        |ui| {
            if let Some(statement) = statement_body(ui, statement.as_ref()) {
                dialog_text(ui, &erase_removes());
                if let Some(sentence) = statement.sign_ins_sentence() {
                    dialog_text(ui, &sentence);
                    if let Some(page) = &statement.revoke_at {
                        revoke_page(ui, &links, page, DIALOG_DATA);
                    }
                }
                let _ = TextField::new(
                    tr!("Type {word} to confirm", word = statement.confirm.as_str()),
                    typed,
                )
                .show(ui);
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let confirm = Button::danger(tr!("Erase all data"))
                .icon(Icon::Trash)
                .disabled_if(reason)
                .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        return;
    };
    if confirmed
        && let Some(Load::Ready(statement)) = &erase.statement
        && erase.typed.trim() == statement.confirm
    {
        // What the user typed is what is sent: the engine compares it with its own word.
        let options = Options::default().confirmed(erase.typed.trim());
        let running = screens
            .engine
            .call_with::<EraseAll>(EraseParams {}, options);
        erase.running = Some((statement.clone(), running));
        screens.data.outcome = None;
    }
    if confirmed || cancelled {
        erase.overlay.close(ctx);
        erase.asking = None;
        erase.typed.clear();
    }
}

fn import_dialog(ctx: &Context, screens: &mut Screens) {
    let import = &mut screens.data.import;
    let Some(review) = import.review.clone() else {
        return;
    };
    let name = import
        .chosen
        .as_ref()
        .map(|chosen| chosen.name.clone())
        .unwrap_or_default();
    // Decided on the choices up to this frame, before the dialog takes this frame's clicks.
    let picked = import.connections_section.then_some(&import.picks);
    let reason = import_blocked(
        &review,
        &import.turned_on,
        import.settings_section,
        picked,
        None,
    );
    let count = import_changes(&review, import.settings_section, picked, None);
    let said = reason.clone().filter(|_| !review.connections.is_empty());
    let turned_on = &mut import.turned_on;
    let settings_section = &mut import.settings_section;
    let connections_section = &mut import.connections_section;
    let picks = &mut import.picks;
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("data-import-dialog")),
        &importing::title(&review, &name),
        &mut import.overlay,
        |ui| {
            import_body(ui, &review, settings_section, turned_on);
            importing::section(ui, &review, picks, connections_section);
            // With connections to choose, why Import waits is said in words above it, not only
            // when it is hovered or focused.
            if let Some(why) = said.as_deref() {
                ui.add_space(space::S);
                let palette = *Palette::of(ui.visuals().dark_mode);
                ui.label(Type::Small.wrapped(why).color(DIALOG_DATA.color(&palette)));
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let confirm = Button::primary(tr!(
                one: "Import {count} change",
                other: "Import {count} changes",
                count = count,
            ))
            .disabled_if(reason)
            .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        if !import.overlay.is_open() {
            // Closed by Escape or the backdrop: nothing is applied.
            import.review = None;
            import.chosen = None;
        }
        return;
    };
    if confirmed && let Some(chosen) = &import.chosen {
        let mut sections = Vec::new();
        if import.settings_section {
            sections.push(FileSection::Settings);
        }
        let with_connections = import.connections_section && !review.connections.is_empty();
        if with_connections {
            sections.push(FileSection::Connections);
        }
        // A change of a section that is left out confirms nothing.
        let mut confirmed: Vec<String> = import
            .turned_on
            .iter()
            .filter(|_| import.settings_section)
            .map(|key| (*key).to_owned())
            .collect();
        let mut connections = Vec::new();
        if with_connections {
            confirmed.extend(import.picks.confirmed(&review));
            connections = import.picks.choices(&review);
        }
        // Only the changes this dialog showed: the engine refuses when they are others by now
        // (SEC-131).
        let given = Given::of(Vec::new(), review.stated(&confirmed));
        import.applying = Some(screens.engine.call_confirming::<Import>(
            ImportParams {
                contents: chosen.contents.clone().unwrap_or_default(),
                sections,
                apply: true,
                confirmed,
                connections,
                queries: Default::default(),
            },
            given,
        ));
    }
    if confirmed || cancelled {
        import.overlay.close(ctx);
        import.review = None;
        if cancelled {
            import.chosen = None;
        }
    }
}

/// What an import would change, item by item (LOC-045, SEC-065).
fn import_body(
    ui: &mut Ui,
    review: &ImportOutput,
    settings_section: &mut bool,
    turned_on: &mut Vec<&'static str>,
) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    dialog_text(
        ui,
        &tr!("Nothing changes until you import. Imported settings replace the ones you have."),
    );
    let _ = checkbox(ui, settings_section, &tr!("Settings"), false, None);
    ui.add_space(space::S);
    if review.changes.is_empty() {
        dialog_text(ui, &tr!("The file changes no setting."));
    }
    if *settings_section {
        for deletes in import_deletes(review) {
            let _ = feedback::banner(ui, Status::Warning, &deletes, None);
            ui.add_space(space::S);
        }
    }
    for change in &review.changes {
        let (label, from, to) = change_words(change);
        ui.push_id(change.key, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    Type::Body
                        .wrapped(tr!(
                            "{setting}: {from} to {to}",
                            setting = label.as_str(),
                            from = from.as_str(),
                            to = to.as_str()
                        ))
                        .color(DIALOG_TEXT.color(&palette)),
                );
                if change.weakens {
                    let _ = chip(
                        ui,
                        &tr!("Less safe"),
                        Some(Icon::TriangleAlert),
                        Tone::Status(Status::Warning),
                    );
                }
            });
            if change.weakens {
                let mut on = turned_on.contains(&change.key);
                let _ = checkbox(
                    ui,
                    &mut on,
                    &tr!("Apply this change to {setting}", setting = label.as_str()),
                    false,
                    None,
                );
                turned_on.retain(|key| *key != change.key);
                if on {
                    turned_on.push(change.key);
                }
            }
        });
    }
    if !review.skipped_sections.is_empty() {
        dialog_text(ui, &import_skips());
        ui.label(
            RichText::new(review.skipped_sections.join(", "))
                .text_style(Type::Mono.style())
                .color(DIALOG_DATA.color(&palette)),
        );
        ui.add_space(space::S);
    }
    for said in import_leaves_out(review) {
        dialog_text(ui, &said);
    }
}

/// The notice after an erasure that deleted Google sign-ins without revoking them (SEC-092):
/// where to revoke them, as text to copy. Returns whether the user dismissed it.
pub(crate) fn revoke_notice(ui: &mut Ui, links: &Links, page: &str) -> bool {
    let _ = feedback::banner(ui, Status::Warning, &revoke_says(page), None);
    revoke_page(ui, links, page, DATA_ON_CANVAS);
    let dismissed = ui
        .horizontal_wrapped(|ui| Button::quiet(tr!("Dismiss")).show(ui).clicked())
        .inner;
    ui.add_space(space::S);
    dismissed
}

/// The address of the notice above the workspace.
const DATA_ON_CANVAS: Ink = Ink::text(Token::Text, &[Token::Canvas]);

/// The page of the Google Account where access is revoked, for tests and the CLI to compare.
#[must_use]
pub fn google_permissions_page() -> &'static str {
    GOOGLE_PERMISSIONS_PAGE.as_str()
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "a failed unwrap or assertion is how a test reports"
    )]

    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use firecraft_engine::commands::settings::ImportOutput;
    use firecraft_engine::settings::{SettingChange, Settings};
    use firecraft_engine::{CONFIRMATION_REQUIRED, RemovedRecords, RetentionReport};
    use firecraft_model::{Category, Error, text};

    use super::{DataFamily, Links, Statement, clear_body, import_blocked, import_body};
    use crate::app::kept::key_of;
    use crate::app::settings::Setting;

    /// A review of an import that turns finding emulators at start off, marked as a change
    /// that weakens a protection. No setting of this version weakens one, so the engine never
    /// marks one: the review is made here, as a later version's engine would answer.
    fn weakening_review() -> (ImportOutput, &'static str) {
        let key = key_of(Setting::FindEmulators).unwrap();
        let mut after = Settings::default();
        after.find_emulators_at_start = false;
        let review = ImportOutput {
            applied: false,
            changes: vec![SettingChange {
                key,
                from: Settings::default().get(key).unwrap(),
                to: after.get(key).unwrap(),
                weakens: true,
            }],
            deletes: None,
            settings_in_file: true,
            unknown_settings: 0,
            skipped_sections: Vec::new(),
            unknown_sections: 0,
            connections: Vec::new(),
            added: 0,
            copied: 0,
            replaced: 0,
            left_out: 0,
            queries: None,
        };
        (review, key)
    }

    #[test]
    fn a_change_that_weakens_a_protection_is_marked_and_off_until_turned_on() {
        firecraft_testkit::covers!("SEC-065");
        let (review, key) = weakening_review();
        // Off: the import cannot be applied, and says why.
        assert!(import_blocked(&review, &[], true, None, None).is_some());
        assert!(import_blocked(&review, &[key], true, None, None).is_none());
        // No section chosen: nothing to import.
        assert!(import_blocked(&review, &[key], false, None, None).is_some());

        let mut harness = Harness::new_ui_state(
            move |ui, (section, turned_on): &mut (bool, Vec<&'static str>)| {
                crate::install(ui.ctx());
                import_body(ui, &review, section, turned_on);
            },
            (true, Vec::new()),
        );
        harness.run();
        assert!(
            harness.query_by_label("Less safe").is_some(),
            "the change is marked"
        );
        let label = "Apply this change to Find emulators at start";
        let checkbox = harness.get_by_role_and_label(Role::CheckBox, label);
        assert_eq!(
            checkbox.accesskit_node().toggled(),
            Some(egui::accesskit::Toggled::False),
            "off until the user turns it on"
        );
        checkbox.click();
        harness.run();
        assert_eq!(harness.state().1, vec![key]);
    }

    const DELETED: &str = "Saved data past the new periods and limits is deleted at once: 2 \
                           queries in the history, 1 known name. That cannot be undone.";

    #[test]
    fn an_import_says_by_family_what_its_settings_delete() {
        firecraft_testkit::covers!(UI: "LOC-044");
        let (mut review, _) = weakening_review();
        let removed = |family, reason, records| RemovedRecords {
            family,
            reason,
            records,
        };
        review.deletes = Some(RetentionReport {
            removed: vec![
                removed("query_history", "age", 1),
                removed("known_names", "age", 1),
                removed("query_history", "items", 1),
            ],
            ..RetentionReport::default()
        });
        let mut harness = Harness::new_ui_state(
            move |ui, (section, turned_on): &mut (bool, Vec<&'static str>)| {
                crate::install(ui.ctx());
                import_body(ui, &review, section, turned_on);
            },
            (true, Vec::new()),
        );
        harness.run();
        assert!(harness.query_all_by_label(DELETED).next().is_some());
        // Without its settings the file deletes nothing.
        harness.state_mut().0 = false;
        harness.run();
        assert!(harness.query_all_by_label(DELETED).next().is_none());
    }

    #[test]
    fn clearing_the_settings_says_by_family_what_the_defaults_delete() {
        firecraft_testkit::covers!(UI: "LOC-044");
        let question = Error::new(Category::InvalidInput, CONFIRMATION_REQUIRED)
            .with_fact(
                text!("confirm"),
                vec![firecraft_model::FactItem::Static(text!("settings"))],
            )
            .with_fact(text!("deletes_query_history"), 2_u64)
            .with_fact(text!("deletes_known_names"), 1_u64);
        let statement = Statement::of(&question).unwrap();
        let links = Links {
            opener: None,
            spawner: std::sync::Arc::new(firecraft_ports::fakes::FakeSpawner::new()),
        };
        let mut harness = Harness::new_ui(move |ui| {
            crate::install(ui.ctx());
            clear_body(ui, &links, DataFamily::Settings, &statement);
        });
        harness.run();
        assert!(harness.query_all_by_label(DELETED).next().is_some());
    }
}
