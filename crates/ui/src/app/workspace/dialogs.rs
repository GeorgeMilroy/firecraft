//! The workspace's dialogs: renaming a tab (UX-307), choosing a tab's connection (UX-309), and
//! the one confirmation an action passes through when it would leave an unsaved edit (UX-365).

use egui::{Context, Id, RichText, Ui};
use firecraft_i18n::tr;

use super::model::TabId;
use super::{TabContent, TabCx};
use crate::app::action::Action;
use crate::app::connections;
use crate::app::screens::Screens;
use crate::app::shell::Via;
use crate::components::chip::{Environment, environment_tag};
use crate::components::overlay::{self, Overlay};
use crate::components::{Button, TextField};
use crate::fonts::Type;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

/// The colors of the dialogs' sentences, on the raised ground of a dialog.
pub const INKS: &[Ink] = &[DIALOG_TEXT, DIALOG_DATA];
const DIALOG_TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);
const DIALOG_DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);

/// Renaming a tab (UX-307): the title typed, kept until the dialog closes.
#[derive(Default)]
pub(crate) struct Rename {
    overlay: Overlay,
    tab: Option<TabId>,
    text: String,
    automatic: String,
    /// Whether the title field had the focus at the end of the last frame: Enter there renames.
    in_field: bool,
}

impl Rename {
    /// Opens the dialog for `tab`, with its custom title or, without one, its automatic title.
    pub(crate) fn open(
        &mut self,
        tab: TabId,
        custom: Option<String>,
        automatic: String,
        opener: Option<Id>,
    ) {
        self.tab = Some(tab);
        self.text = custom.unwrap_or_else(|| automatic.clone());
        self.automatic = automatic;
        self.in_field = false;
        self.overlay.open_for(opener);
    }

    /// Whether the dialog is open.
    pub(crate) const fn is_open(&self) -> bool {
        self.overlay.is_open()
    }
}

/// Choosing the connection a tab shows (UX-309).
#[derive(Default)]
pub(crate) struct Chooser {
    overlay: Overlay,
    tab: Option<TabId>,
}

impl Chooser {
    /// Opens the dialog for `tab`.
    pub(crate) fn open(&mut self, tab: TabId, opener: Option<Id>) {
        self.tab = Some(tab);
        self.overlay.open_for(opener);
    }

    /// Whether the dialog is open.
    pub(crate) const fn is_open(&self) -> bool {
        self.overlay.is_open()
    }
}

/// What waits for the confirmation of unsaved edits (UX-365).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum After {
    /// A workspace action, performed once the edits are saved or discarded.
    Action(Action),
    /// Quitting the app.
    Quit,
}

/// The one confirmation of unsaved edits (UX-365).
#[derive(Default)]
pub(crate) struct Guard {
    overlay: Overlay,
    /// What was asked for, and the tabs whose edits it would leave.
    waiting: Option<(After, Vec<TabId>)>,
    /// Whether **Save** is saving, and what failed when it did.
    saving: bool,
    failure: Option<String>,
    /// An action answered: the next time it is performed it passes without asking.
    pub(crate) passed: Option<Action>,
    /// Whether quitting was answered: the app closes without asking again.
    pub(crate) quit: bool,
}

impl Guard {
    /// Asks before `after`, which would leave the unsaved edits of `tabs`.
    pub(crate) fn ask(&mut self, after: After, tabs: Vec<TabId>, opener: Option<Id>) {
        self.waiting = Some((after, tabs));
        self.saving = false;
        self.failure = None;
        self.overlay.open_for(opener);
    }

    /// Whether the confirmation is open.
    pub(crate) const fn is_open(&self) -> bool {
        self.overlay.is_open()
    }
}

/// The content of a tab whose type this version does not have: a tab restored from a session
/// written by a later version. It shows that, and holds nothing.
pub(crate) struct Unknown;

impl TabContent for Unknown {
    fn load(&mut self, _cx: &mut TabCx<'_>) {}

    fn show(&mut self, ui: &mut Ui, cx: &mut TabCx<'_>) {
        cx.page(ui, |ui, _| {
            crate::app::view::nothing_yet(
                ui,
                Icon::File,
                &tr!("This type of tab is not part of this version"),
                &tr!("Close it, or open it again with a version that has it."),
            );
        });
    }

    fn detail(&self) -> super::model::Detail {
        super::model::Detail::default()
    }
}

/// The workspace's dialogs, drawn every frame whatever the window shows.
pub(crate) fn dialogs(ctx: &Context, screens: &mut Screens) {
    rename_dialog(ctx, screens);
    chooser_dialog(ctx, screens);
    guard_dialog(ctx, screens);
}

/// A sentence of a dialog.
fn dialog_text(ui: &mut Ui, text: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Body.wrapped(text).color(DIALOG_TEXT.color(&palette)));
    ui.add_space(space::S);
}

fn rename_dialog(ctx: &Context, screens: &mut Screens) {
    let rename = &mut screens.workspace.rename;
    let Some(tab) = rename.tab else {
        return;
    };
    let automatic = rename.automatic.clone();
    let text = &mut rename.text;
    let in_field = &mut rename.in_field;
    let submitted = core::cell::Cell::new(false);
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("workspace-rename-dialog")),
        &tr!("Rename tab"),
        &mut rename.overlay,
        |ui| {
            dialog_text(
                ui,
                &tr!(
                    "Without a title of its own the tab is called {automatic}.",
                    automatic = automatic.as_str()
                ),
            );
            let field = TextField::new(tr!("Title"), text).show(ui);
            if !field.has_focus() && ui.memory(|memory| memory.focused().is_none()) {
                field.request_focus();
            }
            // Enter in the field renames, as **Rename** does.
            let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
            submitted.set(enter && (*in_field || field.has_focus() || field.lost_focus()));
            *in_field = field.has_focus();
        },
        |ui, _| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            let reset = Button::new(tr!("Use the automatic title")).show(ui);
            let rename = Button::primary(tr!("Rename")).show(ui);
            (
                rename.clicked() || submitted.get(),
                reset.clicked(),
                cancel.clicked(),
            )
        },
    );
    let Some((renamed, reset, cancelled)) = answer else {
        if !rename.overlay.is_open() {
            rename.tab = None;
        }
        return;
    };
    if renamed {
        let title = rename.text.clone();
        screens.workspace.model.rename(tab, Some(&title));
    } else if reset {
        screens.workspace.model.rename(tab, None);
    }
    if renamed || reset || cancelled {
        let rename = &mut screens.workspace.rename;
        rename.overlay.close(ctx);
        rename.tab = None;
    }
}

/// The connections a tab can change to, in the order the chooser lists them (UX-309): those of
/// the same project first, then local ones, then the rest, each group in the saved order.
fn choices(screens: &Screens, current: &str) -> Vec<(String, String, Environment, String)> {
    let listed = screens.connections.listed();
    let project = screens
        .connections
        .get(current)
        .map(|view| view.project_id.clone());
    // `false` sorts first: the same project, then a local connection.
    let rank = |view: &firecraft_engine::connections::view::ConnectionView| {
        (
            project.as_deref() != Some(view.project_id.as_str()),
            connections::environment(view) != Environment::Local,
        )
    };
    let mut kept: Vec<_> = listed.iter().filter(|view| view.id != current).collect();
    kept.sort_by_key(|view| rank(view));
    kept.into_iter()
        .map(|view| {
            (
                view.id.clone(),
                view.name.clone(),
                connections::environment(view),
                view.project_id.clone(),
            )
        })
        .collect()
}

fn chooser_dialog(ctx: &Context, screens: &mut Screens) {
    let Some(tab) = screens.workspace.chooser.tab else {
        return;
    };
    let Some(current) = screens
        .workspace
        .model
        .tab(tab)
        .map(|kept| kept.visit().place.connection.clone())
    else {
        screens.workspace.chooser.overlay.close(ctx);
        screens.workspace.chooser.tab = None;
        return;
    };
    let choices = choices(screens, &current);
    let chooser = &mut screens.workspace.chooser;
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("workspace-connection-dialog")),
        &tr!("Change connection"),
        &mut chooser.overlay,
        |ui| {
            dialog_text(
                ui,
                &tr!(
                    "The tab shows the same place with the connection you choose, not loaded until you load it."
                ),
            );
        },
        |ui, first| {
            let mut chosen = None;
            ui.vertical(|ui| {
                let palette = *Palette::of(ui.visuals().dark_mode);
                for (index, (id, name, environment, project)) in choices.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        let button = Button::new(name.as_str()).icon(environment.icon()).show(ui);
                        if first && index == 0 {
                            button.request_focus();
                        }
                        if button.clicked() {
                            chosen = Some(id.clone());
                        }
                        let _ = environment_tag(ui, *environment);
                        ui.label(
                            RichText::new(project.as_str())
                                .text_style(Type::Mono.style())
                                .color(DIALOG_DATA.color(&palette)),
                        );
                    });
                }
                ui.add_space(space::S);
                let cancel = Button::new(tr!("Cancel")).show(ui);
                if first && choices.is_empty() {
                    cancel.request_focus();
                }
                (chosen, cancel.clicked())
            })
            .inner
        },
    );
    let Some((chosen, cancelled)) = answer else {
        if !chooser.overlay.is_open() {
            chooser.tab = None;
        }
        return;
    };
    if chosen.is_some() || cancelled {
        chooser.overlay.close(ctx);
        chooser.tab = None;
    }
    if let Some(connection) = chosen {
        screens.asked.push((
            Action::SetTabConnection(tab, connection),
            Via {
                opener: None,
                keyboard: true,
            },
        ));
    }
}

/// What one concerned tab says in the confirmation: its documents, and where they are.
fn concerned_lines(
    screens: &Screens,
    tabs: &[TabId],
) -> Vec<(String, String, Option<Environment>)> {
    tabs.iter()
        .filter_map(|tab| {
            let kept = screens.workspace.model.tab(*tab)?;
            let place = &kept.visit().place;
            let view = screens.connections.get(&place.connection);
            let connection =
                view.map_or_else(|| place.connection.clone(), |view| view.name.clone());
            let documents = screens.workspace.unsaved(*tab).join(", ");
            let at = match &place.database {
                Some(database) => tr!(
                    "{connection}, database {database}",
                    connection = connection,
                    database = database.as_str()
                ),
                None => connection,
            };
            Some((documents, at, view.map(connections::environment)))
        })
        .collect()
}

fn guard_dialog(ctx: &Context, screens: &mut Screens) {
    let Some((after, tabs)) = screens.workspace.guard.waiting.clone() else {
        return;
    };
    // Saving runs in the tabs' contents; once every one has saved, what waited goes ahead.
    if screens.workspace.guard.saving {
        let mut running = false;
        let mut failed = None;
        for tab in &tabs {
            if let Some(visit) = screens
                .workspace
                .model
                .tab(*tab)
                .map(|kept| kept.visit().clone())
            {
                match super::with_content(screens, *tab, visit, |content, _| content.saving()) {
                    Some(super::Saving::Running) => running = true,
                    Some(super::Saving::Failed(why)) => failed = Some(why),
                    Some(super::Saving::Done) | None => {}
                }
            }
        }
        if let Some(why) = failed {
            screens.workspace.guard.saving = false;
            screens.workspace.guard.failure = Some(why);
        } else if !running {
            go_ahead(ctx, screens, after, &tabs, false);
            return;
        }
    }
    let lines = concerned_lines(screens, &tabs);
    let guard = &mut screens.workspace.guard;
    let saving = guard.saving;
    let failure = guard.failure.clone();
    let title = match after {
        After::Quit => tr!("Quit with unsaved changes?"),
        After::Action(_) => tr!("Leave unsaved changes?"),
    };
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("workspace-unsaved-dialog")),
        &title,
        &mut guard.overlay,
        |ui| {
            let palette = *Palette::of(ui.visuals().dark_mode);
            dialog_text(ui, &tr!("These edits are not saved:"));
            for (documents, at, environment) in &lines {
                ui.label(
                    RichText::new(documents.as_str())
                        .text_style(Type::Mono.style())
                        .color(DIALOG_TEXT.color(&palette)),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        Type::Body
                            .wrapped(at.as_str())
                            .color(DIALOG_DATA.color(&palette)),
                    );
                    if let Some(environment) = environment {
                        let _ = environment_tag(ui, *environment);
                    }
                });
                ui.add_space(space::S);
            }
            if let Some(why) = &failure {
                dialog_text(ui, &tr!("Saving failed: {why}", why = why.as_str()));
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let discard = Button::danger(tr!("Discard changes"))
                .disabled_if(saving.then(|| tr!("Saving is under way")))
                .show(ui);
            let save = Button::primary(tr!("Save"))
                .busy(saving)
                .disabled_if(saving.then(|| tr!("Saving is under way")))
                .show(ui);
            (save.clicked(), discard.clicked(), cancel.clicked())
        },
    );
    let Some((save, discard, cancelled)) = answer else {
        if !screens.workspace.guard.overlay.is_open() {
            screens.workspace.guard.waiting = None;
            screens.workspace.guard.saving = false;
        }
        return;
    };
    if cancelled {
        let guard = &mut screens.workspace.guard;
        guard.overlay.close(ctx);
        guard.waiting = None;
        guard.saving = false;
    } else if discard {
        go_ahead(ctx, screens, after, &tabs, true);
    } else if save {
        for tab in &tabs {
            if let Some(visit) = screens
                .workspace
                .model
                .tab(*tab)
                .map(|kept| kept.visit().clone())
            {
                let _ = super::with_content(screens, *tab, visit, |content, cx| content.save(cx));
            }
        }
        let guard = &mut screens.workspace.guard;
        guard.saving = true;
        guard.failure = None;
        ctx.request_repaint();
    }
}

/// Goes ahead with what waited, the edits of `tabs` saved or, with `discard`, dropped.
fn go_ahead(ctx: &Context, screens: &mut Screens, after: After, tabs: &[TabId], discard: bool) {
    if discard {
        for tab in tabs {
            if let Some(visit) = screens
                .workspace
                .model
                .tab(*tab)
                .map(|kept| kept.visit().clone())
            {
                let _ = super::with_content(screens, *tab, visit, |content, _| content.discard());
            }
        }
    }
    let guard = &mut screens.workspace.guard;
    guard.overlay.close(ctx);
    guard.waiting = None;
    guard.saving = false;
    match after {
        After::Action(action) => {
            guard.passed = Some(action.clone());
            screens.asked.push((
                action,
                Via {
                    opener: None,
                    keyboard: true,
                },
            ));
        }
        After::Quit => {
            guard.quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    super::follow(screens);
}
