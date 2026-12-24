//! Menus that offer the application's actions.

use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use gpui::{App, ClickEvent, Context, ElementId, SharedString, Window};

use super::{AppView, OpenMenu};
use crate::components::button::{Button, Height};
use crate::components::menu::{self, Entry, Item, Menu, Place};
use crate::icons::Icon;
use gpui::AppContext as _;

/// What the view does itself, without asking the state.
pub(super) type Act = Rc<dyn Fn(&mut AppView, &mut Window, &mut Context<AppView>)>;

/// An entry of a menu, with what choosing it does.
#[derive(Clone)]
pub(super) enum Offer {
    Do(Box<Deed>),
    Line,
}

#[derive(Clone)]
pub(super) struct Deed {
    label: String,
    /// The whole name, where the label is a part of it.
    spoken: Option<String>,
    icon: Option<Icon>,
    shortcut: Option<String>,
    danger: bool,
    /// Why it cannot be chosen now.
    reason: Option<String>,
    note: Option<String>,
    actions: Vec<Action>,
    act: Option<Act>,
    inner: Vec<Offer>,
}

impl Deed {
    pub(super) const fn new(label: String, icon: Option<Icon>, actions: Vec<Action>) -> Self {
        Self {
            label,
            spoken: None,
            icon,
            shortcut: None,
            danger: false,
            reason: None,
            note: None,
            actions,
            act: None,
            inner: Vec::new(),
        }
    }

    /// An entry that the view carries out itself, such as a copy.
    pub(super) fn does(
        label: String,
        icon: Option<Icon>,
        act: impl Fn(&mut AppView, &mut Window, &mut Context<AppView>) + 'static,
    ) -> Self {
        Self {
            act: Some(Rc::new(act)),
            ..Self::new(label, icon, Vec::new())
        }
    }

    /// Says `name` to assistive technology, of which the label is a part.
    pub(super) fn spoken(mut self, name: String) -> Self {
        self.spoken = Some(name);
        self
    }

    pub(super) fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub(super) fn shortcut(mut self, keys: Option<String>) -> Self {
        self.shortcut = keys;
        self
    }

    /// Cannot be chosen when there is a reason.
    pub(super) fn unless(mut self, reason: Option<String>) -> Self {
        self.reason = self.reason.or(reason);
        self
    }

    /// What choosing it means, said under its label.
    pub(super) fn note(mut self, note: String) -> Self {
        self.note = Some(note);
        self
    }

    /// Opens a menu of its own.
    pub(super) fn inner(mut self, inner: Vec<Offer>) -> Self {
        self.inner = inner;
        self
    }
}

impl From<Deed> for Offer {
    fn from(deed: Deed) -> Self {
        Self::Do(Box::new(deed))
    }
}

/// What an entry of a menu is where it stands alone.
pub(super) struct Alone {
    pub label: String,
    pub icon: Option<Icon>,
    pub shortcut: Option<String>,
    pub does: (Vec<Action>, Option<Act>),
}

/// The entries that can be chosen now, those of inner menus with the name of their menu first.
pub(super) fn alone(offers: Vec<Offer>, menu: Option<&str>) -> Vec<Alone> {
    let mut all = Vec::new();
    for offer in offers {
        let Offer::Do(deed) = offer else {
            continue;
        };
        if deed.reason.is_some() {
            continue;
        }
        let label = match menu {
            Some(menu) => tr!("{menu}: {entry}", menu = menu, entry = deed.label.as_str()),
            None => deed.label,
        };
        if deed.inner.is_empty() {
            all.push(Alone {
                label,
                icon: deed.icon,
                shortcut: deed.shortcut,
                does: (deed.actions, deed.act),
            });
        } else {
            all.extend(alone(deed.inner, Some(&label)));
        }
    }
    all
}

/// The entries as the menu takes them. An entry's identity is its place in `deeds`.
fn entries(offers: Vec<Offer>, deeds: &mut Vec<(Vec<Action>, Option<Act>)>) -> Vec<Entry> {
    offers
        .into_iter()
        .map(|offer| {
            let Offer::Do(deed) = offer else {
                return Entry::Separator;
            };
            let mut item = Item::new(deeds.len().to_string(), deed.label);
            deeds.push((deed.actions, deed.act));
            if let Some(name) = deed.spoken {
                item = item.spoken(name);
            }
            if let Some(icon) = deed.icon {
                item = item.icon(icon);
            }
            if let Some(keys) = deed.shortcut {
                item = item.shortcut(keys);
            }
            if deed.danger {
                item = item.danger();
            }
            if let Some(note) = deed.note {
                item = item.note(note);
            }
            if let Some(reason) = deed.reason {
                item = item.disabled(reason);
            }
            item.entries(entries(deed.inner, deeds)).into()
        })
        .collect()
}

impl AppView {
    pub(super) fn open_menu(
        &mut self,
        name: impl Into<SharedString>,
        offers: Vec<Offer>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut deeds = Vec::new();
        let entries = entries(offers, &mut deeds);
        let menu = cx.new(|cx| Menu::open(name, entries, window, cx));
        let events = cx.subscribe_in(&menu, window, move |this, _, event, window, cx| {
            this.menu = None;
            if let menu::Event::Chosen(id) = event
                && let Some((actions, act)) = id.parse().ok().and_then(|at: usize| deeds.get(at))
            {
                if let Some(act) = act {
                    act(this, window, cx);
                }
                for action in actions.clone() {
                    this.perform(action, window, cx);
                }
            }
            cx.notify();
        });
        self.menu = Some(OpenMenu {
            menu,
            place,
            _events: events,
        });
        cx.notify();
    }

    /// The button that opens the menu of something. `offers` are made when it is pressed.
    pub(super) fn menu_button(
        &self,
        id: impl Into<ElementId>,
        name: String,
        offers: impl Fn(&Self) -> Vec<Offer> + 'static,
        cx: &Context<Self>,
    ) -> Button {
        let title = SharedString::from(name.clone());
        Button::icon_only(id, Icon::EllipsisVertical, name)
            .height(Height::Compact)
            .on_click(self.opens_menu(title, offers, cx))
    }

    pub(super) fn opens_menu(
        &self,
        title: SharedString,
        offers: impl Fn(&Self) -> Vec<Offer> + 'static,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, event: &ClickEvent, window, cx| {
            let offers = offers(this);
            this.open_menu(
                title.clone(),
                offers,
                Place::At(event.position()),
                window,
                cx,
            );
        })
    }
}
