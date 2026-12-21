//! Changing saved connections: their settings (CON-060), their colour (CON-112), their groups
//! and order (CON-061), and removing a credential with its connections (CON-109).
//!
//! Home and the overview reach all of it through a connection's menu and its buttons; what is
//! kept between frames lives in [`Editing`], and the dialogs are drawn every frame by
//! [`dialogs`], whatever the workspace shows.

pub(crate) mod arrange;
pub(crate) mod colour;
pub(crate) mod credential;
pub(crate) mod settings_of;

use egui::Ui;
use firecraft_engine::connections::view::{ConnectionView, MethodName, Tag};
use firecraft_i18n::tr;

use super::screens::Screens;
use crate::components::chip::{Environment, Status};
use crate::components::feedback;
use crate::components::menu::MenuItem;
use crate::icons::Icon;
use crate::tokens::space;

/// What a change ended in, shown above Home's list and on the overview until the next one.
#[derive(Clone, Debug)]
pub(crate) enum Outcome {
    Done(String),
    /// What failed, as the one place that reports errors made it (ARC-050).
    Failed(crate::components::feedback::ErrorReport),
}

/// What changing connections keeps between frames.
#[derive(Default)]
pub(crate) struct Editing {
    pub settings: settings_of::Flow,
    pub credential: credential::Flow,
    pub arrange: arrange::Arranging,
    pub(crate) outcome: Option<Outcome>,
}

/// The environment `tag` as the chips draw it (SEC-051).
pub(crate) const fn environment_of(tag: Tag) -> Environment {
    match tag {
        Tag::Production => Environment::Production,
        Tag::Staging => Environment::Staging,
        Tag::Development => Environment::Development,
        Tag::Local => Environment::Local,
    }
}

/// Takes in what ended, then draws the dialogs that are open.
pub(crate) fn dialogs(ctx: &egui::Context, screens: &mut Screens) {
    let editing = &mut screens.editing;
    let ended = [
        editing.settings.follow(ctx),
        editing.credential.follow(screens.connections.listed()),
        editing.arrange.follow(),
    ];
    for outcome in ended.into_iter().flatten() {
        editing.outcome = Some(outcome);
        ctx.request_repaint();
    }
    settings_of::dialog(ctx, screens);
    credential::dialog(ctx, screens);
    arrange::dialog(ctx, screens);
}

/// What Home says when it removed `name` but kept its key, because a saved connection that
/// cannot be read may still use it (SEC-007, LOC-015).
pub(crate) fn kept_for_unreadable(name: &str) -> String {
    tr!(
        "{name} was removed. Its service account key was kept, because a saved connection that \
         cannot be read may still use it. Settings → Data lists what cannot be read.",
        name = name
    )
}

/// What the last change ended in, as a banner.
pub(crate) fn outcome(ui: &mut Ui, screens: &Screens) {
    let Some(outcome) = &screens.editing.outcome else {
        return;
    };
    match outcome {
        Outcome::Done(text) => {
            let _ = feedback::banner(ui, Status::Success, text, None);
        }
        Outcome::Failed(report) => super::view::banner(ui, Status::Danger, report),
    }
    ui.add_space(space::S);
}

/// An action of this module, chosen in a connection's menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Chosen {
    Settings,
    Move(arrange::Move),
    ToGroup,
    RemoveCredential,
}

/// The menu items of this module for `view`, of the saved connections `listed`; `blocked` is why
/// nothing can be changed now, if so.
pub(crate) fn menu_items(
    ui: &mut Ui,
    view: &ConnectionView,
    listed: &[ConnectionView],
    blocked: Option<&str>,
) -> Option<Chosen> {
    let mut chosen = None;
    let changing = |item: MenuItem| match blocked {
        Some(reason) => item.disabled(reason),
        None => item,
    };
    let mut item = |ui: &mut Ui, item: MenuItem, action: Chosen| {
        if item.show(ui).clicked() {
            chosen = Some(action);
        }
    };
    item(
        ui,
        changing(MenuItem::new(tr!("Settings")).icon(Icon::Settings)),
        Chosen::Settings,
    );
    let movable = |change: &arrange::Move, label: String, icon: Icon, reason: String| {
        let item = changing(MenuItem::new(label).icon(icon));
        if arrange::moved(listed, &view.id, change).is_some() {
            item
        } else {
            item.disabled(reason)
        }
    };
    item(
        ui,
        movable(
            &arrange::Move::Up,
            tr!("Move up"),
            Icon::ChevronUp,
            tr!("It is first in its place."),
        ),
        Chosen::Move(arrange::Move::Up),
    );
    item(
        ui,
        movable(
            &arrange::Move::Down,
            tr!("Move down"),
            Icon::ChevronDown,
            tr!("It is last in its place."),
        ),
        Chosen::Move(arrange::Move::Down),
    );
    item(
        ui,
        changing(MenuItem::new(tr!("Move to group…")).icon(Icon::Folder)),
        Chosen::ToGroup,
    );
    if view.group.is_some() {
        item(
            ui,
            changing(MenuItem::new(tr!("Remove from group")).icon(Icon::X)),
            Chosen::Move(arrange::Move::Out),
        );
    }
    if let Some(removal) = credential::Removal::of(view) {
        item(
            ui,
            changing(MenuItem::new(removal.action()).icon(Icon::Trash).danger()),
            Chosen::RemoveCredential,
        );
    }
    chosen
}

/// The switcher's list in sections by credential (CON-108), in the order of each section's first
/// connection: each credential's connections under its principal; every pasted-token connection
/// under "Pasted tokens", whatever its token (CON-029); every emulator connection under
/// "Emulators". Any other connection without a credential to share is a section of its own,
/// under its principal.
pub(crate) fn by_credential(listed: &[&ConnectionView]) -> Vec<(Option<String>, Vec<usize>)> {
    /// What puts connections in one section.
    #[derive(PartialEq, Eq)]
    enum Shared {
        Credential(String),
        PastedTokens,
        Emulators,
    }
    let mut sections: Vec<(Option<Shared>, String, Vec<usize>)> = Vec::new();
    for (index, view) in listed.iter().enumerate() {
        let shared = match view.method {
            MethodName::PastedToken => Some(Shared::PastedTokens),
            MethodName::Emulator => Some(Shared::Emulators),
            _ => view.credential.clone().map(Shared::Credential),
        };
        let found = shared.as_ref().and_then(|shared| {
            sections
                .iter_mut()
                .find(|(key, _, _)| key.as_ref() == Some(shared))
        });
        if let Some((_, _, members)) = found {
            members.push(index);
            continue;
        }
        let heading = match shared {
            Some(Shared::PastedTokens) => tr!("Pasted tokens"),
            Some(Shared::Emulators) => tr!("Emulators"),
            Some(Shared::Credential(_)) | None => super::connections::principal(view),
        };
        sections.push((shared, heading, vec![index]));
    }
    sections
        .into_iter()
        .map(|(_, heading, members)| (Some(heading), members))
        .collect()
}
