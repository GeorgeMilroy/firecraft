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

use egui::{Response, Ui};
use firecraft_engine::connections::view::{ConnectionView, Tag};
use firecraft_i18n::tr;

use super::screens::Screens;
use crate::components::chip::{Environment, Status};
use crate::components::feedback;
use crate::components::menu::MenuItem;
use crate::icons::Icon;
use crate::tokens::space;

/// What a change ended in, shown above Home's list and on the overview until the next one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Done(String),
    Failed(String),
}

/// How the switcher groups its list (CON-108).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Grouping {
    /// The user's own groups (CON-061).
    #[default]
    Groups,
    /// By credential, with each credential's principal as its heading.
    Credential,
}

/// What changing connections keeps between frames.
#[derive(Default)]
pub(crate) struct Editing {
    pub settings: settings_of::Flow,
    pub credential: credential::Flow,
    pub arrange: arrange::Arranging,
    /// How the switcher groups its list. Kept for the run: the engine's settings have no key
    /// for it yet.
    pub grouping: Grouping,
    outcome: Option<Outcome>,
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
        editing.credential.follow(),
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
    let (status, text) = match outcome {
        Outcome::Done(text) => (Status::Success, text.as_str()),
        Outcome::Failed(text) => (Status::Danger, text.as_str()),
    };
    feedback::banner(ui, status, text, None);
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

/// Does what was chosen for `view`; `opener` gets the focus back when a dialog closes.
pub(crate) fn act(
    ui: &Ui,
    screens: &mut Screens,
    view: &ConnectionView,
    chosen: &Chosen,
    opener: Option<&Response>,
) {
    screens.editing.outcome = None;
    match chosen {
        Chosen::Settings => screens.editing.settings.open(view, opener),
        Chosen::Move(change) => arrange::apply(screens, view, change),
        Chosen::ToGroup => arrange::ask_group(screens, view, opener),
        Chosen::RemoveCredential => credential::start(ui.ctx(), screens, view, opener),
    }
    ui.ctx().request_repaint();
}

/// The switcher's list in sections by credential (CON-108): each credential's connections under
/// its principal, in the order of its first connection; a connection without a credential to
/// share is a section of its own.
pub(crate) fn by_credential(listed: &[&ConnectionView]) -> Vec<(Option<String>, Vec<usize>)> {
    let mut sections: Vec<(Option<String>, Option<String>, Vec<usize>)> = Vec::new();
    for (index, view) in listed.iter().enumerate() {
        let found = view.credential.as_ref().and_then(|credential| {
            sections
                .iter_mut()
                .find(|(key, _, _)| key.as_ref() == Some(credential))
        });
        match found {
            Some((_, _, members)) => members.push(index),
            None => sections.push((
                view.credential.clone(),
                Some(super::connections::principal(view)),
                vec![index],
            )),
        }
    }
    sections
        .into_iter()
        .map(|(_, heading, members)| (heading, members))
        .collect()
}
