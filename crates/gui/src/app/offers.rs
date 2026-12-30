//! Menus that offer the application's actions.

use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::keys::Shortcut;
use firecraft_ui_core::shortcuts;
use gpui::{App, Bounds, Context, ElementId, Pixels, SharedString, WeakEntity, Window};

use super::{AppView, OpenMenu};
use crate::components::button::{Button, Height};
use crate::components::menu::{self, Entry, Item, Menu, Place};
use crate::icons::Icon;
use crate::keys;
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
    /// Whether it is the one of its kind that is chosen, where one is.
    chosen: Option<bool>,
    /// What it is called where it stands away from what it is about, as in the palette, and what
    /// it does there when that is something else.
    away: Option<String>,
    away_act: Option<Act>,
    /// Why it cannot be chosen now.
    reason: Option<String>,
    note: Option<String>,
    actions: Vec<Action>,
    act: Option<Act>,
    inner: Vec<Offer>,
    does: Option<Does>,
}

/// What an entry does where a key asks for it too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Does {
    New,
    Delete,
    RemoveField,
    /// The query as a text, or the active line of a list.
    Copy,
    Paste,
}

impl Does {
    pub(super) const fn shortcut(self, web: bool) -> Shortcut {
        match self {
            Self::New if web => shortcuts::NEW_ITEM_WEB,
            Self::New => shortcuts::NEW_ITEM,
            Self::Delete | Self::RemoveField => shortcuts::DELETE,
            Self::Copy => shortcuts::COPY,
            Self::Paste => shortcuts::PASTE,
        }
    }
}

/// What choosing an entry does.
type Chosen = (Vec<Action>, Option<Act>);

/// The entry of `offers` that does `does`: what choosing it does, or why it cannot be chosen.
pub(super) fn meaning(offers: Vec<Offer>, does: Does) -> Option<Result<Chosen, String>> {
    offers.into_iter().find_map(|offer| match offer {
        Offer::Do(deed) if deed.does == Some(does) => Some(match deed.reason {
            Some(reason) => Err(reason),
            None => Ok((deed.actions, deed.act)),
        }),
        _ => None,
    })
}

/// `offers` with the keys of each that does one of `all`, where these keys mean them.
pub(super) fn with_keys(mut offers: Vec<Offer>, all: &[Does], web: bool) -> Vec<Offer> {
    for does in all {
        // As [`meaning`] has it: the first.
        let mut deeds = offers.iter_mut().filter_map(|offer| match offer {
            Offer::Do(deed) => Some(deed),
            Offer::Line => None,
        });
        if let Some(deed) = deeds.find(|deed| deed.does == Some(*does)) {
            deed.shortcut = Some(keys::shown(does.shortcut(web)));
        }
    }
    offers
}

impl Deed {
    pub(super) const fn new(label: String, icon: Option<Icon>, actions: Vec<Action>) -> Self {
        Self {
            label,
            spoken: None,
            icon,
            shortcut: None,
            danger: false,
            chosen: None,
            away: None,
            away_act: None,
            reason: None,
            note: None,
            actions,
            act: None,
            inner: Vec::new(),
            does: None,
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

    /// Is one of several, of which one is chosen. The one that is has nothing to do in the palette.
    pub(super) const fn one_of(mut self, chosen: bool) -> Self {
        self.chosen = Some(chosen);
        self
    }

    pub(super) fn shortcut(mut self, keys: Option<String>) -> Self {
        self.shortcut = keys;
        self
    }

    /// Is what a key asks for, too.
    pub(super) const fn doing(mut self, does: Does) -> Self {
        self.does = Some(does);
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

    /// Is called `label` away from what it is about.
    pub(super) fn away(mut self, label: String) -> Self {
        self.away = Some(label);
        self
    }

    /// Does this there, where its note is not shown.
    pub(super) fn does_away(
        mut self,
        act: impl Fn(&mut AppView, &mut Window, &mut Context<AppView>) + 'static,
    ) -> Self {
        self.away_act = Some(Rc::new(act));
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

impl Offer {
    /// See [`Deed::away`].
    pub(super) fn away(self, label: String) -> Self {
        match self {
            Self::Do(deed) => deed.away(label).into(),
            Self::Line => Self::Line,
        }
    }

    /// See [`Deed::doing`].
    pub(super) fn doing(self, does: Does) -> Self {
        match self {
            Self::Do(deed) => deed.doing(does).into(),
            Self::Line => Self::Line,
        }
    }

    /// See [`Deed::shortcut`].
    pub(super) fn shortcut(self, keys: Option<String>) -> Self {
        match self {
            Self::Do(deed) => deed.shortcut(keys).into(),
            Self::Line => Self::Line,
        }
    }
}

/// `offers` as they are called away from `name`, which they are about.
pub(super) fn about(name: &str, offers: Vec<Offer>) -> Vec<Offer> {
    let named = offers.into_iter().map(|offer| match offer {
        Offer::Do(deed) if deed.away.is_none() => {
            let label = tr!("{menu}: {entry}", menu = name, entry = deed.label.as_str());
            Offer::from(deed.away(label))
        }
        offer => offer,
    });
    named.collect()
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
        if deed.reason.is_some() || deed.chosen == Some(true) {
            continue;
        }
        let label = match (deed.away, menu) {
            (Some(away), None) => away,
            (away, Some(menu)) => {
                let entry = away.unwrap_or(deed.label);
                tr!("{menu}: {entry}", menu = menu, entry = entry)
            }
            (None, None) => deed.label,
        };
        let does = match deed.away_act {
            Some(act) => (Vec::new(), Some(act)),
            None => (deed.actions, deed.act),
        };
        if deed.inner.is_empty() {
            all.push(Alone {
                label,
                icon: deed.icon,
                shortcut: deed.shortcut,
                does,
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
            if let Some(chosen) = deed.chosen {
                item = item.one_of(chosen);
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
        let from_panel = self.focused_in_panels(window, cx);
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
            if *event == menu::Event::Stranded {
                this.focus_view(window, cx);
            }
            if let Some(opener) = &from_panel {
                this.regain_panel(opener, window, cx);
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
            .on_menu(self.opens_menu(title, offers, cx))
    }

    /// Opens a menu beside the button that is pressed, for [`Button::on_menu`].
    pub(super) fn opens_menu(
        &self,
        title: SharedString,
        offers: impl Fn(&Self) -> Vec<Offer> + 'static,
        cx: &Context<Self>,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) -> Option<WeakEntity<Menu>> + 'static {
        let view = cx.weak_entity();
        move |button, window, cx| {
            view.update(cx, |this, cx| {
                let offers = offers(this);
                this.open_menu(title.clone(), offers, Place::Beside(button), window, cx);
                this.menu.as_ref().map(|open| open.menu.downgrade())
            })
            .ok()
            .flatten()
        }
    }
}
