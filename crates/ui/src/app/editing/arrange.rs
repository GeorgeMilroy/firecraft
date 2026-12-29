//! The user's groups and order (CON-061, UX-003, UX-360): a group is made by moving a
//! connection into a new one, renamed, and removed, its connections staying ungrouped; a
//! connection moves into a group, out of it, and up and down within its place. Each change is
//! one `connections.arrange` with every connection in its new place, and Home and the switcher
//! show the order the engine then lists.
//!
//! Everything is reached from a menu, which the keyboard opens as well as the pointer, and a
//! focused entry also moves with Alt and the up or down arrow.

use egui::{Id, Key, Modifiers, Popup, RichText, Ui, UiBuilder};
use firecraft_engine::Invocation;
use firecraft_engine::commands::connections::{Arrange, ArrangeOutput, ArrangeParams, Placement};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::add::words::text_refusal;

use super::super::connections;
use super::super::kept::ended;
use super::super::screens::Screens;
use super::super::view;
use super::Outcome;
use crate::components::choice::radio_group;
use crate::components::menu::{MenuItem, return_focus_on_close};
use crate::components::overlay::{self, Overlay};
use crate::components::{Button, IconButton, TextField};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, space};

/// The colors the groups draw (UX-064).
pub const INKS: &[Ink] = &[HEADING, TEXT];
/// A group's heading on Home.
const HEADING: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);
/// A sentence of a dialog.
const TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);

/// A move of one connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Move {
    /// One place up within its group, or past the group above when it is in none.
    Up,
    /// One place down, likewise.
    Down,
    /// Into the group named, at its end; a group that does not exist yet is made.
    Into(String),
    /// Out of its group, just after it.
    Out,
}

/// The connections as Home and the switcher show them (CON-061): each group where its first
/// connection is in the order, with its connections in their order.
fn shown(listed: &[ConnectionView]) -> Vec<Placement> {
    let all: Vec<&ConnectionView> = listed.iter().collect();
    connections::sections(&all)
        .into_iter()
        .flat_map(|(_, members)| members)
        .filter_map(|index| all.get(index))
        .map(|view| Placement {
            connection: view.id.clone(),
            group: view.group.clone(),
        })
        .collect()
}

/// The first and last places of the run of `group` that holds `at`.
fn run_of(order: &[Placement], at: usize) -> (usize, usize) {
    let group = order.get(at).and_then(|placement| placement.group.clone());
    let mut first = at;
    while first > 0
        && order
            .get(first.saturating_sub(1))
            .is_some_and(|placement| placement.group == group)
    {
        first = first.saturating_sub(1);
    }
    let mut last = at;
    while order
        .get(last.saturating_add(1))
        .is_some_and(|placement| placement.group == group)
    {
        last = last.saturating_add(1);
    }
    (first, last)
}

/// The order after `change` of `id`, or `None` when it cannot move that way.
pub(crate) fn moved(listed: &[ConnectionView], id: &str, change: &Move) -> Option<Vec<Placement>> {
    let mut order = shown(listed);
    let at = order
        .iter()
        .position(|placement| placement.connection == id)?;
    let group = order.get(at)?.group.clone();
    match change {
        Move::Up => {
            let before = at.checked_sub(1)?;
            if order.get(before)?.group == group {
                order.swap(before, at);
            } else if group.is_some() {
                return None;
            } else {
                // Past the whole group above.
                let (first, _) = run_of(&order, before);
                let placement = order.remove(at);
                order.insert(first, placement);
            }
        }
        Move::Down => {
            let after = at.checked_add(1).filter(|after| *after < order.len())?;
            if order.get(after)?.group == group {
                order.swap(at, after);
            } else if group.is_some() {
                return None;
            } else {
                let (_, last) = run_of(&order, after);
                let placement = order.remove(at);
                order.insert(last, placement);
            }
        }
        Move::Into(target) => {
            let target = target.trim().to_owned();
            if target.is_empty() || group.as_deref() == Some(target.as_str()) {
                return None;
            }
            let mut placement = order.remove(at);
            placement.group = Some(target.clone());
            let end = order
                .iter()
                .rposition(|other| other.group.as_deref() == Some(target.as_str()))
                .map_or(order.len(), |last| last.saturating_add(1));
            order.insert(end, placement);
        }
        Move::Out => {
            group.as_ref()?;
            let (_, last) = run_of(&order, at);
            let mut placement = order.remove(at);
            placement.group = None;
            order.insert(last, placement);
        }
    }
    Some(order)
}

/// The order with the group `from` named `to`.
fn renamed(listed: &[ConnectionView], from: &str, to: &str) -> Vec<Placement> {
    let mut order = shown(listed);
    for placement in &mut order {
        if placement.group.as_deref() == Some(from) {
            placement.group = Some(to.to_owned());
        }
    }
    order
}

/// The order without the group `name`: its connections stay where they are, in no group.
fn ungrouped(listed: &[ConnectionView], name: &str) -> Vec<Placement> {
    let mut order = shown(listed);
    for placement in &mut order {
        if placement.group.as_deref() == Some(name) {
            placement.group = None;
        }
    }
    order
}

/// The groups of `listed`, in the order shown.
pub(crate) fn groups(listed: &[ConnectionView]) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for placement in shown(listed) {
        if let Some(group) = placement.group
            && !groups.contains(&group)
        {
            groups.push(group);
        }
    }
    groups
}

/// A name being typed: of a group to move a connection into, or of a group being renamed.
#[derive(Clone, Debug)]
enum Naming {
    Into {
        connection: Box<ConnectionView>,
        /// The index of the group chosen among those listed, or their count for a new one.
        chosen: usize,
        typed: String,
    },
    Rename {
        group: String,
        typed: String,
    },
}

/// The arrangement on its way, and the dialog that names a group.
#[derive(Default)]
pub(crate) struct Arranging {
    running: Option<(String, Invocation<ArrangeOutput>)>,
    overlay: Overlay,
    naming: Option<Naming>,
    problem: Option<String>,
}

impl Arranging {
    /// Takes in an arrangement that ended.
    pub(crate) fn follow(&mut self) -> Option<Outcome> {
        let (done, running) = self.running.as_mut()?;
        let result = ended(running)?;
        let done = done.clone();
        self.running = None;
        Some(match result {
            Ok(_) => Outcome::Done(done),
            Err(error) => Outcome::Failed(view::stated(
                &error,
                text_refusal(&error).map_or_else(
                    || {
                        tr!(
                            "The order was not changed: {problem}, code {code}.",
                            problem = view::category_name(error.category()).to_lowercase(),
                            code = error.code().as_str()
                        )
                    },
                    |refused| tr!("Nothing was changed: {failure}.", failure = refused),
                ),
            )),
        })
    }

    /// Whether an arrangement is on its way: another waits for it.
    pub(crate) const fn busy(&self) -> bool {
        self.running.is_some()
    }
}

/// Sends `order`, saying `done` once it is saved.
fn send(screens: &mut Screens, order: Vec<Placement>, done: String) {
    if screens.editing.arrange.busy() {
        return;
    }
    let running = screens.engine.call::<Arrange>(ArrangeParams { order });
    screens.editing.arrange.running = Some((done, running));
}

/// Moves `view` as `change` says, if it can.
pub(crate) fn apply(screens: &mut Screens, view: &ConnectionView, change: &Move) {
    let listed = screens.connections.listed().to_vec();
    let Some(order) = moved(&listed, &view.id, change) else {
        return;
    };
    let name = view.name.as_str();
    let done = match change {
        Move::Up => tr!("{name} was moved up.", name = name),
        Move::Down => tr!("{name} was moved down.", name = name),
        Move::Into(group) => tr!(
            "{name} was moved to the group {group}.",
            name = name,
            group = group.trim()
        ),
        Move::Out => tr!("{name} was taken out of its group.", name = name),
    };
    send(screens, order, done);
}

/// Opens the dialog that moves `view` into a group, an existing one or a new one.
pub(crate) fn ask_group(screens: &mut Screens, view: &ConnectionView, opener: Option<egui::Id>) {
    let arrange = &mut screens.editing.arrange;
    arrange.naming = Some(Naming::Into {
        connection: Box::new(view.clone()),
        chosen: groups(screens.connections.listed())
            .into_iter()
            .filter(|group| view.group.as_ref() != Some(group))
            .count(),
        typed: String::new(),
    });
    arrange.problem = None;
    arrange.overlay.open_for(opener);
}

/// Alt and the up or down arrow move the focused entry `focused` (UX-364).
pub(crate) fn keys(ui: &Ui, screens: &mut Screens, focused: Option<&ConnectionView>) {
    let Some(view) = focused else {
        return;
    };
    let pressed = |key: Key| ui.input_mut(|input| input.consume_key(Modifiers::ALT, key));
    let change = if pressed(Key::ArrowUp) {
        Move::Up
    } else if pressed(Key::ArrowDown) {
        Move::Down
    } else {
        return;
    };
    // egui would also move the focus in the arrow's direction: the entry keeps it.
    ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    let view = view.clone();
    apply(screens, &view, &change);
    ui.ctx().request_repaint();
}

/// What a group's menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupAction {
    Rename,
    Remove,
}

/// A group's heading on Home, with the menu that renames or removes the group.
pub(crate) fn heading(ui: &mut Ui, screens: &mut Screens, group: &str, palette: &Palette) {
    let mut chosen = None;
    let mut opener = None;
    // An id of its own, so that the group's menu stays its own when the list above changes.
    let builder = UiBuilder::new()
        .scope_id(Id::unique((ident!("group-heading"), group)))
        .layout(egui::Layout::left_to_right(egui::Align::Center));
    let _ = ui.scope_builder(builder, |ui| {
        ui.label(
            RichText::new(group)
                .text_style(Type::Caption.style())
                .family(fonts::bold())
                .color(HEADING.color(palette)),
        );
        let button = IconButton::new(
            Icon::EllipsisVertical,
            tr!("Actions for the group {group}", group = group),
        )
        .show(ui);
        let _ = Popup::menu(&button).show(|ui| {
            ui.set_min_width(tokens::shape::MENU_WIDTH);
            if MenuItem::new(tr!("Rename group"))
                .icon(Icon::Pencil)
                .show(ui)
                .clicked()
            {
                chosen = Some(GroupAction::Rename);
                ui.close();
            }
            if MenuItem::new(tr!("Remove group"))
                .icon(Icon::Trash)
                .show(ui)
                .clicked()
            {
                chosen = Some(GroupAction::Remove);
                ui.close();
            }
        });
        return_focus_on_close(ui, &button, Popup::default_response_id(&button));
        opener = Some(button);
    });
    match chosen {
        Some(GroupAction::Rename) => {
            let arrange = &mut screens.editing.arrange;
            arrange.naming = Some(Naming::Rename {
                group: group.to_owned(),
                typed: group.to_owned(),
            });
            arrange.problem = None;
            match &opener {
                Some(opener) => arrange.overlay.open(opener),
                None => arrange.overlay.open_for(None),
            }
        }
        Some(GroupAction::Remove) => {
            let order = ungrouped(screens.connections.listed(), group);
            send(
                screens,
                order,
                tr!(
                    "The group {group} was removed; its connections are kept, in no group.",
                    group = group
                ),
            );
        }
        None => {}
    }
}

fn sentence(ui: &mut Ui, text: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Body.wrapped(text).color(TEXT.color(&palette)));
    ui.add_space(space::S);
}

/// The dialog that names a group: to move a connection into, or to rename.
pub(crate) fn dialog(ctx: &egui::Context, screens: &mut Screens) {
    let listed = screens.connections.listed().to_vec();
    let arrange = &mut screens.editing.arrange;
    let Some(mut naming) = arrange.naming.clone() else {
        return;
    };
    let problem = arrange.problem.clone();
    let title = match &naming {
        Naming::Into { connection, .. } => {
            tr!("Move {name} to a group", name = connection.name.as_str())
        }
        Naming::Rename { group, .. } => tr!("Rename the group {group}", group = group.as_str()),
    };
    let others: Vec<String> = match &naming {
        Naming::Into { connection, .. } => groups(&listed)
            .into_iter()
            .filter(|group| connection.group.as_ref() != Some(group))
            .collect(),
        Naming::Rename { .. } => Vec::new(),
    };
    let label = match &naming {
        Naming::Into { .. } => tr!("Move"),
        Naming::Rename { .. } => tr!("Rename"),
    };
    let answer = overlay::dialog(
        ctx,
        Id::unique(ident!("group-dialog")),
        &title,
        &mut arrange.overlay,
        |ui| match &mut naming {
            Naming::Into { chosen, typed, .. } => {
                sentence(
                    ui,
                    &tr!("Groups are one level deep, and a connection is in one group at most."),
                );
                let mut options = others.clone();
                options.push(tr!("A new group"));
                let _ = radio_group(ui, &tr!("Group"), chosen, &options, None);
                if *chosen >= others.len() {
                    let _ = TextField::new(tr!("Name of the new group"), typed)
                        .error(problem.clone())
                        .show(ui);
                }
            }
            Naming::Rename { typed, .. } => {
                sentence(ui, &tr!("Its connections stay in it, in their order."));
                let _ = TextField::new(tr!("Name of the group"), typed)
                    .error(problem.clone())
                    .show(ui);
            }
        },
        |ui| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            let act = Button::primary(label.as_str()).show(ui);
            (act.clicked(), cancel.clicked())
        },
    );
    arrange.naming = Some(naming.clone());
    let Some((acted, cancelled)) = answer else {
        if !arrange.overlay.is_open() {
            arrange.naming = None;
        }
        return;
    };
    if cancelled {
        arrange.overlay.close(ctx);
        arrange.naming = None;
        return;
    }
    if !acted {
        return;
    }
    let (target, order) = match &naming {
        Naming::Into {
            connection,
            chosen,
            typed,
        } => {
            let target = others
                .get(*chosen)
                .cloned()
                .unwrap_or_else(|| typed.trim().to_owned());
            (
                target.clone(),
                moved(&listed, &connection.id, &Move::Into(target.clone())).map(|order| {
                    (
                        order,
                        tr!(
                            "{name} was moved to the group {group}.",
                            name = connection.name.as_str(),
                            group = target.as_str()
                        ),
                    )
                }),
            )
        }
        Naming::Rename { group, typed } => {
            let target = typed.trim().to_owned();
            let order = (target != *group).then(|| {
                (
                    renamed(&listed, group, &target),
                    tr!(
                        "The group {group} is now called {name}.",
                        group = group.as_str(),
                        name = target.as_str()
                    ),
                )
            });
            (target, order)
        }
    };
    if target.is_empty() {
        arrange.problem = Some(tr!("Give the group a name."));
        return;
    }
    arrange.overlay.close(ctx);
    arrange.naming = None;
    arrange.problem = None;
    if let Some((order, done)) = order {
        send(screens, order, done);
    }
}
