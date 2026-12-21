//! Home, the list of projects (UX-360, UX-362, UX-364): the first screen, titled **Projects**.
//!
//! It lists the saved connections in the user's groups and order, each with its name, project
//! ID, environment tag, lock, principal and, when it is not ready, its state with the next
//! step. **Add project** is its one primary action. An entry opens its connection by a click, a
//! tap or Enter (UX-361); the arrow keys move between entries; each entry has a menu, reached by
//! its button and by the context menu, with the connection's actions.
//!
//! Showing Home sends no request: what it lists is the engine's listing of the store
//! ([`super::connections`]). Removing a connection asks the engine first and builds its
//! confirmation from the engine's facts, as Settings → Data does; the user never types the
//! connection's name.

use egui::accesskit::Role;
use egui::{
    Align, CornerRadius, Frame, Id, Key, Layout, Margin, Modifiers, Popup, Response, RichText,
    Sense, Stroke, Ui, UiBuilder,
};
use firecraft_engine::commands::connections::{
    Duplicate, DuplicateParams, Remove, RemoveOutput, RemoveParams,
};
use firecraft_engine::connections::view::{ConnectionView, MethodName};
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation, Options, StoreState};
use firecraft_i18n::tr;
use firecraft_model::{Category, Error, FactValue};
use firecraft_ports::PlatformKind;

use super::action::Action as ShellAction;
use super::add::{Add, Start};
use super::connections::{self, Listed};
use super::kept::ended;
use super::screens::Screens;
use super::shell::Via;
use super::view::{self, Load};
use crate::a11y;
use crate::appearance::Look;
use crate::components::chip::{Status, environment_tag};
use crate::components::feedback::ErrorReport;
use crate::components::menu::{MenuItem, context_menu, return_focus_on_close};
use crate::components::overlay::{self, Overlay};
use crate::components::{Button, IconButton, TextField, feedback};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, radius, space, stroke};
use crate::{ident, wire};

/// The colors Home draws (UX-064).
pub const INKS: &[Ink] = &[TITLE, GROUP, NAME, DETAIL, MARK, DIALOG_TEXT, DIALOG_DATA];
/// The screen's title.
const TITLE: Ink = Ink::text(Token::Text, &[Token::Canvas]);
/// A group's heading.
const GROUP: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);
/// An entry's name, on the entry and on the entry under the pointer.
const NAME: Ink = Ink::text(Token::Text, &[Token::Surface, Token::Hover]);
/// An entry's project ID, principal and state.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Surface, Token::Hover]);
/// The lock beside a read-only entry's name.
const MARK: Ink = Ink::graphic(Token::TextSecondary, &[Token::Surface, Token::Hover]);
/// The sentences of a dialog.
const DIALOG_TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);
/// Data in a dialog: a project ID.
const DIALOG_DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);

/// What an action of Home ended in, shown above the list until the next one.
#[derive(Clone, Debug)]
enum Outcome {
    Done(String),
    /// What failed, as the one place that reports errors made it (ARC-050).
    Failed(ErrorReport),
}

/// What the engine said removing a connection would do (CON-054, SEC-007).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Removal {
    /// The credential is destroyed with the connection.
    destroyed: bool,
    /// How many other connections use the credential, which stays.
    others: u64,
    /// A pasted token is discarded.
    token: bool,
    /// A Google sign-in stays until it is signed out.
    sign_in_stays: bool,
}

impl Removal {
    /// The facts of the engine's refusal of a removal sent without its confirmation.
    fn of(error: &Error) -> Option<Self> {
        if error.code() != CONFIRMATION_REQUIRED {
            return None;
        }
        let flag = |name: &str| matches!(error.fact(name), Some(FactValue::Flag(true)));
        let others = match error.fact(wire!("other_connections")) {
            Some(FactValue::Unsigned(count)) => count,
            _ => 0,
        };
        Some(Self {
            destroyed: flag(wire!("credential_destroyed")),
            others,
            token: flag(wire!("token_discarded")),
            sign_in_stays: flag(wire!("google_sign_in_stays")),
        })
    }

    /// What happens to the credential, in a sentence.
    fn sentence(&self) -> String {
        if self.token {
            tr!("Its pasted token is discarded with it.")
        } else if self.destroyed {
            tr!("Its service account key is destroyed with it: no other connection uses it.")
        } else if self.others > 0 {
            tr!(
                one: "Its credential is kept, because {count} other connection uses it.",
                other: "Its credential is kept, because {count} other connections use it.",
                count = self.others,
            )
        } else if self.sign_in_stays {
            tr!("The Google sign-in it uses stays until you sign the account out.")
        } else {
            tr!("No credential is removed with it.")
        }
    }
}

/// Removing one connection (CON-109's single-connection case).
#[derive(Default)]
struct RemoveFlow {
    overlay: Overlay,
    /// The connection, as Home showed it when Remove was chosen.
    target: Option<ConnectionView>,
    statement: Option<Load<Removal>>,
    asking: Option<Invocation<RemoveOutput>>,
    running: Option<(String, Invocation<RemoveOutput>)>,
}

/// Everything Home keeps between frames.
#[derive(Default)]
pub(crate) struct Home {
    /// The text of the search, shown above more than eight entries.
    search: String,
    remove: RemoveFlow,
    duplicating: Option<(String, Invocation<ConnectionView>)>,
    outcome: Option<Outcome>,
    /// The **Add project** button, which gets the focus back when Add connection closes.
    add_button: Option<Id>,
    /// Add connection was open in the last frame Home was drawn.
    was_adding: bool,
}

/// An action chosen in an entry's menu.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    Open,
    Test,
    AddProject,
    Credential,
    Duplicate,
    Remove,
    /// Settings, order and groups, and removing the credential.
    Editing(super::editing::Chosen),
}

impl Home {
    /// The **Add project** button, once Home has drawn it.
    pub(crate) const fn add_button(&self) -> Option<Id> {
        self.add_button
    }

    /// Takes in the actions that have ended.
    pub(crate) fn follow(&mut self) {
        if let Some(asking) = &mut self.remove.asking
            && let Some(result) = ended(asking)
        {
            self.remove.asking = None;
            let what = tr!("What removing it would do could not be read.");
            self.remove.statement = Some(match result {
                Err(error) => Removal::of(&error)
                    .map_or_else(|| Load::Failed(view::report(&error, &what)), Load::Ready),
                // The engine removes only with the confirmation; it never ran here.
                Ok(_) => Load::Failed(view::report(
                    &Error::new(Category::Internal, CONFIRMATION_REQUIRED),
                    &what,
                )),
            });
        }
        if let Some((name, running)) = &mut self.remove.running
            && let Some(result) = ended(running)
        {
            let name = name.clone();
            self.remove.running = None;
            self.outcome = Some(match result {
                Ok(output) if output.kept_for_unreadable => {
                    Outcome::Done(super::editing::kept_for_unreadable(&name))
                }
                Ok(_) => Outcome::Done(tr!("{name} was removed.", name = name)),
                Err(error) => Outcome::Failed(failure(&error)),
            });
        }
        if let Some((name, duplicating)) = &mut self.duplicating
            && let Some(result) = ended(duplicating)
        {
            let name = name.clone();
            self.duplicating = None;
            self.outcome = Some(match result {
                Ok(_) => Outcome::Done(tr!(
                    "{name} was duplicated: the copy shares its credential.",
                    name = name
                )),
                Err(error) => Outcome::Failed(failure(&error)),
            });
        }
    }
}

/// What a failed action says.
fn failure(error: &Error) -> ErrorReport {
    view::stated(
        error,
        tr!(
            "This did not work: {problem}, code {code}.",
            problem = view::category_name(error.category()).to_lowercase(),
            code = error.code().as_str()
        ),
    )
}

/// Why nothing can be added or changed now, or `None` when the store keeps changes.
pub(crate) fn unchangeable(state: &StoreState, platform: PlatformKind) -> Option<String> {
    match state {
        StoreState::Ready { .. } => None,
        StoreState::Absent => Some(match platform {
            PlatformKind::Web => {
                tr!("FireCraft keeps nothing in this browser, so it cannot save a project.")
            }
            PlatformKind::Desktop => {
                tr!("This copy of FireCraft keeps no saved data, so it cannot save a project.")
            }
        }),
        StoreState::Closed | StoreState::Opening => Some(tr!("Your saved data is being opened.")),
        _ => Some(tr!(
            "Your saved data cannot be changed now; the notice above says why."
        )),
    }
}

/// Draws Home.
pub(crate) fn show(ui: &mut Ui, screens: &mut Screens) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let state = screens.store.state().clone();
    let blocked = unchangeable(&state, screens.platform);
    // Add connection opens with no control to give the focus back to: Home gives it back to
    // **Add project** when it closes without opening a connection.
    let adding = screens.adding.is_some();
    if screens.home.was_adding
        && !adding
        && screens.active.is_none()
        && let Some(button) = screens.home.add_button
    {
        crate::focus::give_back(ui.ctx(), button);
    }
    screens.home.was_adding = adding;
    take_dropped_files(ui, screens, blocked.as_deref());

    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(tr!("Projects"))
                .text_style(Type::Title.style())
                .color(TITLE.color(&palette)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let add = Button::primary(tr!("Add project"))
                .icon(Icon::Plus)
                .disabled_if(blocked.clone())
                .show(ui);
            screens.home.add_button = Some(add.id);
            if add.clicked() {
                screens
                    .asked
                    .push((super::action::Action::AddConnection, Via::opened_by(&add)));
            }
        });
    });
    ui.add_space(space::M);
    if screens.platform == PlatformKind::Web {
        // A page that lacks what keeping data needs saves nothing, and says so first (SEC-125).
        if state == StoreState::Absent
            && let Some(notice) =
                super::capability::session_only_notice(&screens.capabilities, screens.not_canonical)
        {
            feedback::banner(ui, Status::Warning, &notice, None);
            ui.add_space(space::S);
        }
        // What the browser answered when asked to keep the data, at the first save (SEC-077).
        if let Some(answer) = screens.persist.answer() {
            feedback::banner(ui, Status::Info, &answer, None);
            ui.add_space(space::S);
        }
        feedback::banner(ui, Status::Info, &super::page::accessibility_notice(), None);
        ui.add_space(space::M);
    }
    if let Some(outcome) = &screens.home.outcome {
        match outcome {
            Outcome::Done(text) => {
                let _ = feedback::banner(ui, Status::Success, text, None);
            }
            Outcome::Failed(report) => view::banner(ui, Status::Danger, report),
        }
        ui.add_space(space::S);
    }

    let load = screens.connections.load().cloned();
    match load {
        None => not_open(ui, screens, &state),
        Some(Load::Loading) => view::loading(ui, &tr!("Reading your projects")),
        Some(Load::Failed(report)) => {
            let _ = feedback::error_panel(ui, &report);
        }
        Some(Load::Ready(listed)) => {
            list(ui, screens, &listed, blocked.as_deref(), &palette);
            super::emulators::section(ui, screens);
        }
    }
}

/// What Home shows while the store is not open: its state, never an empty list.
fn not_open(ui: &mut Ui, screens: &Screens, state: &StoreState) {
    match state {
        StoreState::Absent => view::nothing_yet(
            ui,
            Icon::Database,
            &tr!("No projects yet"),
            &match screens.platform {
                PlatformKind::Web => tr!(
                    "FireCraft keeps nothing in this browser, so it has no saved project to \
                     list."
                ),
                PlatformKind::Desktop => tr!(
                    "This copy of FireCraft keeps no saved data, so it has no saved project to \
                     list."
                ),
            },
        ),
        // A quick opening shows nothing; a slow one says so, as the status bar does.
        StoreState::Closed | StoreState::Opening => {
            if screens.opening_shown {
                view::loading(ui, &tr!("Opening your saved data"));
            }
        }
        _ => view::nothing_yet(
            ui,
            Icon::Database,
            &tr!("Your projects cannot be listed"),
            &tr!("Your saved data is not open; the notice above says why and what to do."),
        ),
    }
}

/// Takes the files dropped on the window this frame (UX-362): a JSON file starts Add connection
/// with it, unread; any other file is refused with the reason.
fn take_dropped_files(ui: &Ui, screens: &mut Screens, blocked: Option<&str>) {
    if screens.adding.is_some() {
        return;
    }
    let dropped = ui
        .ctx()
        .input_mut(|input| core::mem::take(&mut input.raw.dropped_files));
    let mut files = dropped.into_iter();
    let Some(file) = files.next() else {
        return;
    };
    // Shown in the messages below, cleaned and cut (SEC-128).
    let name = view::file_name(
        &file
            .path()
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    let json = file
        .path()
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(wire!("json")));
    screens.home.outcome = if files.next().is_some() {
        Some(Outcome::Failed(view::said(tr!(
            "The files were not opened: drop one file at a time."
        ))))
    } else if !json {
        Some(Outcome::Failed(view::said(tr!(
            "{name} was not opened: only a JSON file, such as a service account key, starts \
             adding a project.",
            name = name
        ))))
    } else if let Some(reason) = blocked {
        Some(Outcome::Failed(view::said(tr!(
            "{name} was not opened: {reason}",
            name = name,
            reason = reason
        ))))
    } else {
        screens.adding = Some(Add::new(Start::Dropped(file)));
        None
    };
}

/// The saved connections, with search above more than eight of them.
fn list(
    ui: &mut Ui,
    screens: &mut Screens,
    listed: &Listed,
    blocked: Option<&str>,
    palette: &Palette,
) {
    if listed.unreadable > 0 {
        let _ = view::partial(
            ui,
            &tr!(
                one: "{count} saved connection cannot be read, so it is not listed.",
                other: "{count} saved connections cannot be read, so they are not listed.",
                count = listed.unreadable,
            ),
            None,
        );
        ui.add_space(space::S);
    }
    // What signing an account out ended in, said even when nothing is left (CON-106).
    super::google::outcome(ui, screens);
    super::editing::outcome(ui, screens);
    // With an account and no connection, Home is not empty (UX-362).
    if listed.connections.is_empty() && screens.accounts.listed().is_empty() {
        view::nothing_yet(
            ui,
            Icon::Database,
            &tr!("No projects yet"),
            &tr!(
                "Connect to a Firebase project or to the emulators on this machine to browse \
                 and edit its data: choose Add project."
            ),
        );
        return;
    }
    if let Some(said) = connections::whole_list_state(&listed.connections) {
        feedback::banner(
            ui,
            said.status,
            &tr!(
                "{state}. {next_step}",
                state = said.state,
                next_step = said.next_step
            ),
            None,
        );
        ui.add_space(space::S);
    }
    // The accounts and the projects listed under them are entries too (UX-364).
    let count = listed
        .connections
        .len()
        .saturating_add(super::google::entry_count(screens));
    if count > tokens::SEARCH_ABOVE {
        let _ = TextField::search(tr!("Search projects"), &mut screens.home.search).show(ui);
        ui.add_space(space::S);
    }
    let search = if count > tokens::SEARCH_ABOVE {
        screens.home.search.clone()
    } else {
        String::new()
    };
    let shown: Vec<&ConnectionView> = listed
        .connections
        .iter()
        .filter(|view| connections::matches(view, &search))
        .collect();
    if shown.is_empty() && !super::google::any_match(screens, &search) {
        view::nothing_yet(
            ui,
            Icon::Search,
            &tr!("No project matches"),
            &tr!(
                "Nothing matches “{search}” in a name, a project ID, a tag or an account.",
                search = search.trim()
            ),
        );
        return;
    }
    let mut entries: Vec<(Response, usize)> = Vec::new();
    let mut chosen: Option<(usize, Action, Response)> = None;
    for (group, members) in connections::sections(&shown) {
        if let Some(group) = &group {
            ui.add_space(space::S);
            super::editing::arrange::heading(ui, screens, group, palette);
        }
        for index in members {
            let Some(view) = shown.get(index) else {
                continue;
            };
            let times = connections::state_clock_times(view, super::overview::formatting(screens));
            let (response, action) = entry(
                ui,
                view,
                &listed.connections,
                blocked,
                times.as_deref(),
                palette,
            );
            if let Some(action) = action {
                chosen = Some((index, action, response.clone()));
            }
            entries.push((response, index));
            ui.add_space(space::XS);
        }
    }
    let accounts = super::google::section(ui, screens, &search, blocked, palette);
    entries.extend(accounts.into_iter().map(|response| (response, usize::MAX)));
    // Alt and an arrow move the focused connection; the arrows alone move the focus.
    let focused = entries
        .iter()
        .find(|(response, _)| response.has_focus())
        .and_then(|(_, index)| shown.get(*index).copied());
    super::editing::arrange::keys(ui, screens, focused);
    arrow_keys(ui, &entries);
    if let Some((index, action, response)) = chosen
        && let Some(view) = shown.get(index)
    {
        let view = (*view).clone();
        act(ui, screens, &view, action, &response);
    }
}

/// The arrow keys move the focus between entries, in the order shown (UX-364).
fn arrow_keys(ui: &Ui, entries: &[(Response, usize)]) {
    let Some(at) = entries
        .iter()
        .position(|(response, _)| response.has_focus())
    else {
        return;
    };
    let pressed = |key: Key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    let target = if pressed(Key::ArrowDown) {
        entries.get(at.saturating_add(1))
    } else if pressed(Key::ArrowUp) {
        at.checked_sub(1).and_then(|before| entries.get(before))
    } else if pressed(Key::Home) {
        entries.first()
    } else if pressed(Key::End) {
        entries.last()
    } else {
        None
    };
    if let Some((response, _)) = target {
        response.request_focus();
        response.scroll_to_me(None);
        // egui would also move the focus to the nearest control in the arrow's direction, which
        // may be another entry's menu button: the order shown decides instead.
        ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
}

/// One entry: drawn, with its menu. Returns its response and the action chosen in its menu or by
/// opening it.
fn entry(
    ui: &mut Ui,
    view: &ConnectionView,
    all: &[ConnectionView],
    blocked: Option<&str>,
    times: Option<&str>,
    palette: &Palette,
) -> (Response, Option<Action>) {
    let said = connections::said(view);
    let name = super::editing::colour::named(connections::accessible_name(view), view.colour);
    let mut action = None;
    let scope = ui.scope_builder(
        UiBuilder::new()
            // An id of its own, not one counted from its place, so that an entry keeps its
            // focus and its menu when it moves (CON-061).
            .scope_id(Id::unique((ident!("home-entry"), view.id.as_str())))
            .sense(Sense::click())
            .accessibility_role(Role::Button)
            .accessibility_label(name.as_str()),
        |ui| {
            let hovered = ui.response().hovered() || ui.response().has_focus();
            let fill = if hovered {
                palette.hover
            } else {
                palette.surface
            };
            Frame::new()
                .fill(fill)
                .stroke(Stroke::new(stroke::HAIRLINE, palette.border))
                .corner_radius(CornerRadius::same(radius::CONTROL))
                .inner_margin(Margin::same(tokens::margin(space::M)))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        let menu_width = Look::of(ui.ctx()).control_height();
                        ui.allocate_ui_with_layout(
                            egui::Vec2::new(
                                (ui.available_width() - menu_width - space::S).max(0.0),
                                0.0,
                            ),
                            Layout::top_down(Align::Min),
                            |ui| details(ui, view, palette),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            action = actions_button(ui, view, all, blocked);
                        });
                    });
                    if let Some(said) = &said {
                        state(ui, said, times, palette);
                    }
                });
        },
    );
    let response = scope.response;
    // egui gives a scope's node the bounds it had when the scope began, before its size was
    // known: the entry's place on screen is set once it is drawn.
    a11y::node(&response, |node| {
        node.set_bounds(a11y::bounds(response.rect))
    });
    if response.clicked() {
        action = Some(Action::Open);
    }
    let _ = context_menu(ui, &response, |ui| {
        if let Some(chosen) = menu_items(ui, view, all, blocked) {
            action = Some(chosen);
            ui.close();
        }
    });
    (response, action)
}

/// Words in an entry, not selectable: the entry is one button, and a click anywhere on it opens
/// it, or its menu with a secondary click (UX-364); a selectable label would take the click.
fn words(ui: &mut Ui, text: impl Into<egui::WidgetText>) {
    ui.add(egui::Label::new(text).selectable(false));
}

/// An entry's details: name, lock, tag, project ID and principal.
fn details(ui: &mut Ui, view: &ConnectionView, palette: &Palette) {
    ui.horizontal_wrapped(|ui| {
        words(
            ui,
            Type::Body
                .wrapped(view.name.as_str())
                .family(fonts::bold())
                .color(NAME.color(palette)),
        );
        environment_tag(ui, connections::environment(view));
        // The colour beside the tag, never in its place (CON-112, SEC-051).
        let _ = super::editing::colour::mark(ui, view.colour);
        super::emulators::marker(ui, view);
        if view.read_only {
            a11y::icon_label(ui, Icon::Lock, tokens::icon::XS, MARK.color(palette));
            words(
                ui,
                RichText::new(tr!("Read-only"))
                    .text_style(Type::Caption.style())
                    .color(DETAIL.color(palette)),
            );
        }
    });
    ui.horizontal_wrapped(|ui| {
        words(
            ui,
            RichText::new(view.project_id.as_str())
                .text_style(Type::Mono.style())
                .color(DETAIL.color(palette)),
        );
        // Marked, never removed (CON-110).
        if view.project_gone {
            a11y::icon_label(
                ui,
                Icon::TriangleAlert,
                tokens::icon::XS,
                MARK.color(palette),
            );
            words(
                ui,
                RichText::new(tr!("Not in the last project list"))
                    .text_style(Type::Caption.style())
                    .color(DETAIL.color(palette)),
            );
        }
    });
    words(
        ui,
        Type::Small
            .wrapped(connections::principal(view))
            .color(DETAIL.color(palette)),
    );
    // A Google Cloud CLI connection whose account is not known yet, when a token now names one
    // (CON-021): the overview asks whether to use it.
    if view.principal.is_none()
        && let Some(offered) = view
            .gcloud
            .as_ref()
            .and_then(|gcloud| gcloud.offered_principal.as_ref())
    {
        words(
            ui,
            Type::Small
                .wrapped(tr!(
                    "The Google Cloud CLI now names {address}: open the connection to use it as \
                     its account.",
                    address = offered.shown.as_str()
                ))
                .color(DETAIL.color(palette)),
        );
    }
}

/// An entry's state when it is not ready, under its details and as wide as the card: the icon,
/// then the words as one block beside it, with the clock's `times` where the refusal names the
/// clock (CON-015). In a wrapping row the words' later lines would start under the icon, and
/// beside the details they would leave the menu button's width unused all the way down.
fn state(ui: &mut Ui, said: &connections::Said, times: Option<&str>, palette: &Palette) {
    ui.horizontal_top(|ui| {
        a11y::icon_label(
            ui,
            said.status.icon(),
            tokens::icon::XS,
            said.status.color(palette),
        );
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            words(
                ui,
                Type::Small
                    .wrapped(tr!(
                        "{state}: {next_step}",
                        state = said.state.as_str(),
                        next_step = said.next_step.as_str()
                    ))
                    .color(NAME.color(palette)),
            );
            if let Some(times) = times {
                words(ui, Type::Small.wrapped(times).color(NAME.color(palette)));
            }
        });
    });
}

/// The button that opens an entry's menu, always shown, so that nothing is reached by hover
/// alone (UX-364).
fn actions_button(
    ui: &mut Ui,
    view: &ConnectionView,
    all: &[ConnectionView],
    blocked: Option<&str>,
) -> Option<Action> {
    let button = IconButton::new(
        Icon::EllipsisVertical,
        tr!("Actions for {name}", name = view.name.as_str()),
    )
    .show(ui);
    let mut chosen = None;
    let _ = Popup::menu(&button).show(|ui| {
        ui.set_min_width(tokens::shape::MENU_WIDTH);
        if let Some(action) = menu_items(ui, view, all, blocked) {
            chosen = Some(action);
            ui.close();
        }
    });
    return_focus_on_close(ui, &button, Popup::default_response_id(&button));
    chosen
}

/// The actions of a connection that exist at this stage (UX-364).
fn menu_items(
    ui: &mut Ui,
    view: &ConnectionView,
    all: &[ConnectionView],
    blocked: Option<&str>,
) -> Option<Action> {
    let mut chosen = None;
    let mut item = |ui: &mut Ui, item: MenuItem, action: Action| {
        if item.show(ui).clicked() {
            chosen = Some(action);
        }
    };
    let changing = |item: MenuItem| match blocked {
        Some(reason) => item.disabled(reason),
        None => item,
    };
    item(
        ui,
        MenuItem::new(tr!("Open")).icon(Icon::ChevronRight),
        Action::Open,
    );
    let test = MenuItem::new(tr!("Test connection")).icon(Icon::RefreshCw);
    let test = if connections::usable(view) {
        test
    } else {
        test.disabled(tr!(
            "It cannot be tested until its state allows: see the entry."
        ))
    };
    item(ui, test, Action::Test);
    if view.method != MethodName::Emulator {
        item(
            ui,
            changing(MenuItem::new(tr!("Add another project")).icon(Icon::Plus)),
            Action::AddProject,
        );
        let credential = super::overview::credential_label(view);
        item(
            ui,
            changing(MenuItem::new(credential).icon(Icon::Pencil)),
            Action::Credential,
        );
    }
    item(
        ui,
        changing(MenuItem::new(tr!("Duplicate")).icon(Icon::Copy)),
        Action::Duplicate,
    );
    ui.separator();
    let editing = super::editing::menu_items(ui, view, all, blocked);
    ui.separator();
    item(
        ui,
        changing(MenuItem::new(tr!("Remove")).icon(Icon::Trash).danger()),
        Action::Remove,
    );
    chosen.or_else(|| editing.map(Action::Editing))
}

/// Asks the shell for what was chosen for `view` (ARC-034): each choice acts on the connection,
/// so it goes through [`ShellAction`] and the shell performs it; `entry` gets the focus back when
/// a dialog it opens closes.
fn act(ui: &Ui, screens: &mut Screens, view: &ConnectionView, action: Action, entry: &Response) {
    use super::editing::Chosen;
    use super::editing::arrange::Move;
    let id = view.id.clone();
    let asked = match action {
        Action::Open => vec![ShellAction::OpenConnection(id)],
        Action::Test => vec![
            ShellAction::OpenConnection(id.clone()),
            ShellAction::TestConnection(id),
        ],
        Action::AddProject => vec![ShellAction::AddProjectWith(id)],
        Action::Credential => vec![ShellAction::GiveCredential(id)],
        Action::Duplicate => vec![ShellAction::DuplicateConnection(id)],
        Action::Remove => vec![ShellAction::RemoveConnection(id)],
        Action::Editing(Chosen::Settings) => vec![ShellAction::ConnectionSettings(id)],
        Action::Editing(Chosen::Move(Move::Up)) => vec![ShellAction::MoveUp(id)],
        Action::Editing(Chosen::Move(Move::Down)) => vec![ShellAction::MoveDown(id)],
        Action::Editing(Chosen::Move(Move::Out)) => vec![ShellAction::MoveOutOfGroup(id)],
        // The menu offers no move into a group by name: that is the dialog of Move to group.
        Action::Editing(Chosen::Move(Move::Into(_)) | Chosen::ToGroup) => {
            vec![ShellAction::MoveToGroup(id)]
        }
        Action::Editing(Chosen::RemoveCredential) => vec![ShellAction::RemoveCredential(id)],
    };
    let via = Via::opened_by(entry);
    screens
        .asked
        .extend(asked.into_iter().map(|action| (action, via)));
    ui.ctx().request_repaint();
}

/// Duplicates `view` (CON-060); Home says when it is done.
pub(crate) fn duplicate(screens: &mut Screens, view: &ConnectionView) {
    screens.home.outcome = None;
    screens.home.duplicating = Some((
        view.name.clone(),
        screens.engine.call::<Duplicate>(DuplicateParams {
            connection: view.id.clone(),
            name: None,
            read_only: None,
            environment: None,
        }),
    ));
}

/// Asks the engine what removing `view` would do, and opens the confirmation (CON-109);
/// `opener` gets the focus back when it closes.
pub(crate) fn ask_remove(screens: &mut Screens, view: &ConnectionView, opener: Option<Id>) {
    let remove = &mut screens.home.remove;
    remove.target = Some(view.clone());
    remove.statement = Some(Load::Loading);
    remove.asking = Some(screens.engine.call::<Remove>(RemoveParams {
        connection: view.id.clone(),
    }));
    remove.overlay.open_for(opener);
    screens.home.outcome = None;
}

/// The dialogs of Home, drawn every frame whatever the workspace shows, so that one that is
/// open stays open.
pub(crate) fn dialogs(ctx: &egui::Context, screens: &mut Screens) {
    remove_dialog(ctx, screens);
}

/// A sentence of a dialog.
fn dialog_text(ui: &mut Ui, text: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Body.wrapped(text).color(DIALOG_TEXT.color(&palette)));
    ui.add_space(space::S);
}

/// The confirmation of removing one connection (CON-109, SEC-124): it states the connection by
/// name, project and tag, and what happens to its credential as the engine says; Cancel has the
/// first focus, and the confirmation sent is the one the engine asked for.
fn remove_dialog(ctx: &egui::Context, screens: &mut Screens) {
    let remove = &mut screens.home.remove;
    let Some(target) = remove.target.clone() else {
        return;
    };
    let statement = remove.statement.clone();
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("home-remove-dialog")),
        &tr!("Remove {name}?", name = target.name.as_str()),
        &mut remove.overlay,
        |ui| {
            let palette = *Palette::of(ui.visuals().dark_mode);
            dialog_text(
                ui,
                &tr!(
                    "This removes the connection {name} from this device, with its settings.",
                    name = target.name.as_str()
                ),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(target.project_id.as_str())
                        .text_style(Type::Mono.style())
                        .color(DIALOG_DATA.color(&palette)),
                );
                environment_tag(ui, connections::environment(&target));
            });
            ui.add_space(space::S);
            match &statement {
                None | Some(Load::Loading) => {
                    view::loading(ui, &tr!("Reading what removing it would do"));
                }
                Some(Load::Failed(report)) => {
                    let _ = feedback::error_panel(ui, report);
                }
                Some(Load::Ready(removal)) => {
                    dialog_text(ui, &removal.sentence());
                    dialog_text(ui, &tr!("This cannot be undone."));
                }
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let ready = matches!(statement, Some(Load::Ready(_)));
            let confirm = Button::danger(tr!("Remove connection"))
                .icon(Icon::Trash)
                .disabled_if((!ready).then(|| tr!("Wait until it says what is removed.")))
                .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        if !remove.overlay.is_open() {
            remove.target = None;
            remove.asking = None;
        }
        return;
    };
    if confirmed && matches!(remove.statement, Some(Load::Ready(_))) {
        // The engine asks for the connection's name; the user does not type it (SEC-124).
        let options = Options::default().confirmed(target.name.clone());
        let running = screens.engine.call_with::<Remove>(
            RemoveParams {
                connection: target.id.clone(),
            },
            options,
        );
        remove.running = Some((target.name.clone(), running));
    }
    if confirmed || cancelled {
        remove.overlay.close(ctx);
        remove.asking = None;
        remove.target = None;
    }
}
