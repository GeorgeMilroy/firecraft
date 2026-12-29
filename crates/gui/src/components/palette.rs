//! The panel of the command palette: a search field, the scopes it can be kept to, what was found
//! in groups, and the keys that act on it.
//!
//! The mark of a scope, typed first, or a press on the scope keeps the search to it. It is then
//! drawn as a chip, which Backspace in the empty field, or another press, removes.
//!
//! The focus stays in the field. Up and Down move the current entry, round and round, Enter
//! chooses it and Escape asks to close. What is current is said by a live region, because the
//! toolkit reports an active descendant only inside of what has the focus. The view searches,
//! gives the groups with [`Palette::set`] and places the panel.

use gpui::accesskit::Live;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, Role, SharedString, Subscription, Window, div, px,
};

use super::button::{Button, Height, Kind};
use super::field::{self, Breaks, TextField};
use super::scroll::ScrollArea;
use super::{entry_ring, is_plain, popup, reveal, step};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, capitals, inert};
use crate::theme::Theme;
use firecraft_i18n::tr;

/// Something to go to or to do.
#[derive(Clone, Debug)]
pub struct Entry {
    id: SharedString,
    label: SharedString,
    icon: Icon,
    detail: SharedString,
    shortcut: SharedString,
}

impl Entry {
    /// `id` is unique in the palette.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, icon: Icon) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon,
            detail: SharedString::default(),
            shortcut: SharedString::default(),
        }
    }

    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Where it is, or what it does.
    #[must_use]
    pub fn detail(self, detail: impl Into<SharedString>) -> Self {
        Self {
            detail: detail.into(),
            ..self
        }
    }

    #[must_use]
    pub fn shortcut(self, keys: impl Into<SharedString>) -> Self {
        Self {
            shortcut: keys.into(),
            ..self
        }
    }
}

/// A part of the entries that the search can be kept to.
#[derive(Clone, Debug)]
pub struct Scope {
    pub label: SharedString,
    /// The character that chooses it when it is typed first.
    pub mark: char,
}

/// Entries under a label.
#[derive(Clone, Debug)]
pub struct Group {
    pub label: SharedString,
    pub entries: Vec<Entry>,
}

/// What the palette asks of the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The words or the scope changed: search again, and give what was found.
    Searched,
    /// The entry with this id was chosen.
    Chosen(SharedString),
    Dismissed,
}

/// See the module documentation.
pub struct Palette {
    name: SharedString,
    search: Entity<TextField>,
    scopes: Vec<Scope>,
    scope: Option<usize>,
    groups: Vec<Group>,
    at: usize,
    /// What there is to say below the entries.
    note: Option<SharedString>,
    _searched: Subscription,
}

impl EventEmitter<Event> for Palette {}

impl Palette {
    pub fn new(
        name: impl Into<SharedString>,
        scopes: Vec<Scope>,
        groups: Vec<Group>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = name.into();
        let search = cx.new(|cx| {
            TextField::new(name.clone(), Breaks::AtEnd, window, cx)
                .search()
                .label_hidden()
                .placeholder(name.clone())
        });
        let searched = cx.subscribe(&search, |this, _, event, cx| match event {
            field::Event::Changed => {
                this.take_mark(cx);
                this.at = 0;
                cx.emit(Event::Searched);
                cx.notify();
            }
            field::Event::Submitted => {
                if let Some(entry) = this.entries().nth(this.at) {
                    cx.emit(Event::Chosen(entry.id.clone()));
                }
            }
            _ => {}
        });
        Self {
            name,
            search,
            scopes,
            scope: None,
            groups,
            at: 0,
            note: None,
            _searched: searched,
        }
    }

    /// Keeps the search to the scope whose mark was typed first, which leaves the field.
    fn take_mark(&mut self, cx: &mut Context<Self>) {
        if self.scope.is_some() {
            return;
        }
        let typed = self.search.read(cx).value();
        let Some(at) = typed
            .chars()
            .next()
            .and_then(|first| self.scopes.iter().position(|scope| scope.mark == first))
        else {
            return;
        };
        let rest: String = typed.chars().skip(1).collect();
        self.scope = Some(at);
        self.search.update(cx, |search, cx| search.set(rest, cx));
    }

    fn keep_to(&mut self, scope: Option<usize>, cx: &mut Context<Self>) {
        self.scope = scope;
        self.at = 0;
        cx.emit(Event::Searched);
        cx.notify();
    }

    /// Shows the entries there are now, without a new search: what is current stays so, wherever
    /// it is by now.
    pub fn refresh(&mut self, groups: Vec<Group>, note: Option<String>, cx: &mut Context<Self>) {
        let current = self.entries().nth(self.at).map(|entry| entry.id.clone());
        self.note = note.map(Into::into);
        self.groups = groups;
        let place = current.and_then(|id| self.entries().position(|entry| entry.id == id));
        self.at = place.unwrap_or(0);
        cx.notify();
    }

    /// Shows what was found.
    pub fn set(&mut self, groups: Vec<Group>, cx: &mut Context<Self>) {
        self.groups = groups;
        self.at = self.at.min(self.entries().count().saturating_sub(1));
        cx.notify();
    }

    /// The words searched for.
    #[must_use]
    pub fn words<'a>(&self, cx: &'a App) -> &'a str {
        self.search.read(cx).value()
    }

    /// The place of the scope that the search is kept to, if any.
    #[must_use]
    pub const fn scope(&self) -> Option<usize> {
        self.scope
    }

    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.groups.iter().flat_map(|group| &group.entries)
    }

    /// Backspace with nothing left to delete removes the scope.
    fn backspace(&mut self, _: &field::Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.scope.is_some()
            && self.search.focus_handle(cx).is_focused(window)
            && self.search.read(cx).value().is_empty()
        {
            cx.stop_propagation();
            self.keep_to(None, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if !is_plain(event) {
            return;
        }
        if key == "escape" {
            cx.stop_propagation();
            cx.emit(Event::Dismissed);
        } else if matches!(key, "up" | "down")
            && self.search.focus_handle(cx).is_focused(window)
            && let Some(to) = step(key, self.at, self.entries().count(), Some(false))
        {
            cx.stop_propagation();
            self.at = to;
            cx.notify();
        }
    }

    fn entry(
        &self,
        at: usize,
        entry: &Entry,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let here = at == self.at;
        let id = entry.id.clone();
        div()
            .id(entry.id.clone())
            .semantics(Role::ListBoxOption, entry.label.clone(), States::default())
            .when(!entry.detail.is_empty(), |el| {
                el.described(entry.detail.clone())
            })
            .when(!entry.shortcut.is_empty(), |el| {
                el.with_shortcut(entry.shortcut.clone())
            })
            .aria_selected(here)
            // The list scrolls to what bears this mark.
            .when(here, |el| {
                el.relative()
                    .child(reveal::mark())
                    .children(entry_ring(theme, theme.radius_control, window))
            })
            .flex_none()
            .w_full()
            .min_h(theme.control_large)
            .flex()
            .items_center()
            .gap(theme.space.m)
            .px(theme.space.s)
            .rounded(theme.radius_control)
            .cursor_pointer()
            .map(|el| {
                if here {
                    el.bg(c.selected)
                } else {
                    el.hover(move |style| style.bg(c.hover))
                }
            })
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Event::Chosen(id.clone()))))
            .child(
                div()
                    .flex_none()
                    .size(theme.control_compact)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme.radius_row)
                    .bg(c.surface)
                    .border(theme.hairline)
                    .border_color(c.border)
                    .child(entry.icon.draw(theme.icon_s, c.text_secondary)),
            )
            .child(
                div()
                    // It gives way to the keys, and only when nothing is left of what is beside it.
                    .min_w_0()
                    .truncate()
                    .typeset(Type::Small, theme)
                    .child(inert(&entry.label)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .typeset(Type::Caption, theme)
                    .text_color(c.text_muted)
                    .child(inert(&entry.detail)),
            )
            .child(
                div()
                    .flex_none()
                    .typeset(Type::Caption, theme)
                    .text_color(c.text_muted)
                    .child(inert(&entry.shortcut)),
            )
            .into_any_element()
    }

    fn list(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut at = 0_usize;
        for group in &self.groups {
            rows.push(
                div()
                    .flex_none()
                    .px(theme.space.s)
                    .pt(theme.space.s)
                    .pb(theme.space.xs)
                    .typeset(Type::Label, theme)
                    .text_color(theme.colors.text_muted)
                    .child(inert(&capitals(&group.label)))
                    .into_any_element(),
            );
            for entry in &group.entries {
                rows.push(self.entry(at, entry, theme, window, cx));
                at = at.saturating_add(1);
            }
        }
        rows
    }

    /// The keys, and where the current entry is.
    fn foot(&self, theme: &Theme) -> impl IntoElement + use<> {
        let c = theme.colors;
        let count = self.entries().count();
        let (label, place) = match self.entries().nth(self.at) {
            Some(entry) => {
                let place = tr!(
                    "{at} of {total}",
                    at = self.at.saturating_add(1),
                    total = count
                );
                (format!("{}, {place}", entry.label), place)
            }
            None => (tr!("Nothing was found."), String::new()),
        };
        let hint = |icons: &[Icon], what: String| {
            div()
                .flex()
                .items_center()
                .gap(theme.space.xs)
                .children(
                    icons
                        .iter()
                        .map(|icon| icon.draw(theme.icon_xs, c.text_muted)),
                )
                .child(what)
        };
        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.l)
            .px(theme.space.l)
            .py(theme.space.s)
            .border_t(theme.hairline)
            .border_color(c.border)
            .typeset(Type::Caption, theme)
            .text_color(c.text_muted)
            .child(hint(&[Icon::ArrowUp, Icon::ArrowDown], tr!("Move")))
            .child(hint(&[], tr!("Enter: open")))
            .child(hint(&[], tr!("Esc: close")))
            .child(
                div()
                    .id("current")
                    .semantics(
                        Role::Status,
                        label,
                        States {
                            live: Some(Live::Polite),
                            ..States::default()
                        },
                    )
                    .ml_auto()
                    .child(place),
            )
    }
}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let none = self.entries().next().is_none();
        let rows = self.list(&theme, window, cx);
        let scopes = self.scopes.iter().enumerate().map(|(at, scope)| {
            let on = self.scope == Some(at);
            let chip = Button::new(("scope", at), scope.label.clone())
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .pressed(on);
            let chip = if on {
                chip.trailing(Icon::X)
            } else {
                chip.shown(format!("{} {}", scope.mark, scope.label))
            };
            chip.on_click(cx.listener(move |this, _, window, cx| {
                this.keep_to((!on).then_some(at), cx);
                let field = this.search.focus_handle(cx);
                window.focus(&field, cx);
            }))
        });
        let scopes = div()
            .id("scopes")
            .semantics(Role::Group, tr!("Search in"), States::default())
            .flex()
            .flex_wrap()
            .gap(theme.space.xs)
            .children(scopes);
        popup::panel(&theme)
            .id("palette")
            .semantics(Role::Dialog, self.name.clone(), States::default())
            .capture_action(cx.listener(Self::backspace))
            .on_key_down(cx.listener(Self::key))
            .w(px(theme.widths.palette))
            .max_w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_color(c.text)
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.s)
                    .p(theme.space.s)
                    .border_b(theme.hairline)
                    .border_color(c.border)
                    .child(self.search.clone())
                    .child(scopes),
            )
            .child(
                div()
                    .id("found")
                    .semantics(Role::ListBox, self.name.clone(), States::default())
                    .w_full()
                    .max_h(popup::list_height(&theme, window))
                    .flex()
                    .flex_col()
                    .child(
                        ScrollArea::new(
                            "found-rows",
                            [tr!("Results").into(), tr!("Results, across").into()],
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .p(theme.space.s)
                                .children(rows)
                                .when(none, |el| {
                                    el.child(
                                        div()
                                            .p(theme.space.s)
                                            .typeset(Type::Small, &theme)
                                            .text_color(c.text_muted)
                                            .child(tr!("Nothing was found.")),
                                    )
                                })
                                .children(self.note.clone().map(|note| {
                                    div()
                                        .id("note")
                                        .semantics(Role::Label, note.clone(), States::default())
                                        .p(theme.space.s)
                                        .typeset(Type::Caption, &theme)
                                        .text_color(c.text_muted)
                                        .child(inert(&note))
                                })),
                        )
                        .down_only(),
                    ),
            )
            .child(self.foot(&theme))
    }
}
