//! Menus, with submenus, and the button that opens one.
//!
//! An open menu holds the focus itself and reports its current item to assistive technology. Up
//! and Down move, Right and Enter open a submenu, Left closes it, letters find an item, Escape
//! closes the menu and gives the focus back.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyDownEvent, MouseMoveEvent, Pixels, Point, Role, ScrollHandle,
    SharedString, Size, Subscription, Task, Window, anchored, canvas, deferred, div, point, px,
};

use super::button::Button;
use super::popup::{self, Opener, room, typeahead};
use super::{Elapsed, Use, entry_ring, from_now, is_plain, step};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert, spoken};
use crate::theme::{OUTSIDE, Theme};

/// How long letters typed one after another count as one word.
pub(crate) const TYPING: Duration = Duration::from_secs(1);

/// A line of a menu.
#[derive(Clone, Debug)]
pub enum Entry {
    Item(Item),
    /// A line between groups.
    Separator,
}

/// Something a menu offers.
#[derive(Clone, Debug)]
pub struct Item {
    id: SharedString,
    label: SharedString,
    spoken: Option<SharedString>,
    icon: Option<Icon>,
    shortcut: Option<SharedString>,
    checked: Option<bool>,
    one_of: bool,
    danger: bool,
    usable: Use,
    note: Option<SharedString>,
    entries: Vec<Entry>,
}

impl Item {
    /// `id` is what [`Event::Chosen`] carries.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            spoken: None,
            icon: None,
            shortcut: None,
            checked: None,
            one_of: false,
            danger: false,
            usable: Use::default(),
            note: None,
            entries: Vec::new(),
        }
    }

    #[must_use]
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The whole name, for assistive technology, where the label is a part of it.
    #[must_use]
    pub fn spoken(mut self, name: impl Into<SharedString>) -> Self {
        self.spoken = Some(name.into());
        self
    }

    fn name(&self) -> SharedString {
        spoken(self.spoken.as_ref().unwrap_or(&self.label))
    }

    /// The keys that do the same, as the user reads them.
    #[must_use]
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// Makes the item one that is on or off.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// Makes the item one of several, of which one is chosen.
    #[must_use]
    pub fn one_of(self, chosen: bool) -> Self {
        Self {
            one_of: true,
            ..self.checked(chosen)
        }
    }

    /// Deletes something.
    #[must_use]
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// What choosing it means, under the label. A reason why it cannot be chosen stands in its
    /// place.
    #[must_use]
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Cannot be chosen; `reason` is shown under the label.
    #[must_use]
    pub fn disabled(mut self, reason: impl Into<SharedString>) -> Self {
        self.usable = Use::Disabled(reason.into());
        self
    }

    /// Opens a submenu with `entries`.
    #[must_use]
    pub fn entries(mut self, entries: Vec<Entry>) -> Self {
        self.entries = entries;
        self
    }
}

impl From<Item> for Entry {
    fn from(item: Item) -> Self {
        Self::Item(item)
    }
}

/// What a menu tells the view that opened it. The view drops the menu on both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The item with this id.
    Chosen(SharedString),
    Closed,
    /// It closed because its button is not drawn in a window of another size, and nor is what had the
    /// focus before it.
    Stranded,
}

/// An open menu or submenu.
struct Level {
    /// The place, in the level above, of the item that opened this one.
    opener: usize,
    current: Option<usize>,
    scroll: ScrollHandle,
    /// Where its items were drawn, for the submenu one opens.
    places: Vec<Option<Bounds<Pixels>>>,
    /// Where the pointer was when it opened this level, and how long ago that is.
    pointed: Option<(Point<Pixels>, Elapsed)>,
}

impl Level {
    fn new(opener: usize, current: Option<usize>) -> Self {
        Self {
            opener,
            current,
            scroll: ScrollHandle::new(),
            places: Vec::new(),
            pointed: None,
        }
    }
}

/// An open menu. The view that opens it keeps it, draws [`overlay`], and listens to [`Event`].
pub struct Menu {
    name: SharedString,
    entries: Vec<Entry>,
    focus: FocusHandle,
    opener: Opener,
    /// Where the button that opened it is drawn now.
    button: Option<Bounds<Pixels>>,
    /// Whether that button was drawn in the frame that is drawn now.
    is_beside: bool,
    /// How large the window was when that button was drawn last.
    window: Option<Size<Pixels>>,
    levels: Vec<Level>,
    typed: String,
    forget: Option<Task<()>>,
    done: bool,
    _blur: Subscription,
}

impl EventEmitter<Event> for Menu {}

fn items(entries: &[Entry]) -> impl Iterator<Item = (usize, &Item)> + Clone {
    entries
        .iter()
        .enumerate()
        .filter_map(|(place, entry)| match entry {
            Entry::Item(item) => Some((place, item)),
            Entry::Separator => None,
        })
}

impl Menu {
    /// Opens a menu and moves the focus into it. With the keyboard its first item is current.
    pub fn open(
        name: impl Into<SharedString>,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let opener = Opener::remember(window, cx);
        window.focus(&focus, cx);
        popup::opens(&focus, cx);
        let first = window
            .last_input_was_keyboard()
            .then(|| items(&entries).next().map(|(place, _)| place))
            .flatten();
        let blur = cx.on_blur(&focus, window, |this, _, cx| this.finish(Event::Closed, cx));
        Self {
            name: name.into(),
            entries,
            focus,
            opener,
            button: None,
            is_beside: false,
            window: None,
            levels: vec![Level::new(0, first)],
            typed: String::new(),
            forget: None,
            done: false,
            _blur: blur,
        }
    }

    /// The entries of the open level `depth`, and the item that opened it.
    fn level(&self, depth: usize) -> Option<(&[Entry], Option<&Item>)> {
        let mut entries = self.entries.as_slice();
        let mut opener = None;
        for level in self.levels.get(1..=depth)? {
            let Some(Entry::Item(item)) = entries.get(level.opener) else {
                return None;
            };
            entries = &item.entries;
            opener = Some(item);
        }
        Some((entries, opener))
    }

    /// The button that opened it is drawn at `place`, which may be another one in a window that got
    /// another size.
    pub(crate) fn stands_beside(&mut self, place: Bounds<Pixels>, cx: &mut Context<Self>) {
        self.is_beside = true;
        if self
            .button
            .replace(place)
            .is_some_and(|before| before != place)
        {
            popup::follows(cx.weak_entity(), cx);
        }
    }

    /// Closes the menu when the window got another size and has no button any more that the menu
    /// stands beside. One that goes for another reason leaves it: the choice says then what became of
    /// that. Called once all that lies under the menu is drawn.
    fn leaves_with_its_button(&mut self, window: &Window, cx: &mut Context<Self>) {
        let size = window.viewport_size();
        if std::mem::take(&mut self.is_beside) {
            self.window = Some(size);
        }
        if self.window.is_none_or(|before| before == size) || self.done {
            return;
        }
        cx.defer_in(window, |this, window, cx| {
            if this.opener.is_drawn(window) {
                this.close(window, cx);
            } else {
                this.finish(Event::Stranded, cx);
            }
        });
    }

    /// Whether it was neither closed nor chosen from yet.
    pub(crate) const fn is_open(&self) -> bool {
        !self.done
    }

    fn finish(&mut self, event: Event, cx: &mut Context<Self>) {
        if !self.done {
            self.done = true;
            cx.emit(event);
        }
    }

    /// Closes the menu and gives the focus back to what opened it.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.opener.give_back(window, cx);
        self.finish(Event::Closed, cx);
    }

    fn choose(&mut self, depth: usize, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((entries, _)) = self.level(depth) else {
            return;
        };
        let Some(Entry::Item(item)) = entries.get(place) else {
            return;
        };
        if !item.usable.is_ready() {
            return;
        }
        if item.entries.is_empty() {
            let id = item.id.clone();
            self.opener.give_back(window, cx);
            self.finish(Event::Chosen(id), cx);
        } else {
            self.enter(depth, place, true, cx);
        }
    }

    /// Opens the submenu of the item at `place`, with its first item current when `first`.
    fn enter(&mut self, depth: usize, place: usize, first: bool, cx: &mut Context<Self>) {
        self.levels.truncate(depth.saturating_add(1));
        self.levels.push(Level::new(place, None));
        let below = depth.saturating_add(1);
        let current = self
            .level(below)
            .filter(|_| first)
            .and_then(|(entries, _)| items(entries).next())
            .map(|(place, _)| place);
        if let Some(level) = self.levels.last_mut() {
            level.current = current;
        }
        cx.notify();
    }

    /// Whether a press at `at` was meant for the item under the submenu `depth`: where a narrow
    /// window has no room beside that item, the submenu can open over it, under the pointer.
    fn was_for_the_opener(&self, depth: usize, at: Point<Pixels>, cx: &App) -> bool {
        let pointed = self.levels.get(depth).and_then(|it| it.pointed.as_ref());
        pointed.is_some_and(|(from, since)| {
            let theme = Theme::of(cx);
            let near = f32::from(theme.row) / 2.0;
            let away = (f32::from(at.x) - f32::from(from.x)).abs();
            let along = (f32::from(at.y) - f32::from(from.y)).abs();
            away < near && along < near && since(cx) < theme.dialog_settles
        })
    }

    /// Makes the item at `place` current and closes what is open below its level.
    fn stand(&mut self, depth: usize, place: usize, cx: &mut Context<Self>) {
        self.levels.truncate(depth.saturating_add(1));
        if let Some(level) = self.levels.last_mut() {
            level.current = Some(place);
            level.scroll.scroll_to_item(place);
        }
        cx.notify();
    }

    fn point_at(&mut self, depth: usize, place: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let open = self
            .levels
            .get(depth.saturating_add(1))
            .map(|below| below.opener);
        let current = self.levels.get(depth).and_then(|level| level.current);
        if open == Some(place) || (open.is_none() && current == Some(place)) {
            return;
        }
        self.stand(depth, place, cx);
        let opens = self.level(depth).is_some_and(|(entries, _)| {
            matches!(entries.get(place), Some(Entry::Item(item))
                if item.usable.is_ready() && !item.entries.is_empty())
        });
        if opens {
            self.enter(depth, place, false, cx);
            let since = from_now(cx);
            if let Some(level) = self.levels.last_mut() {
                level.pointed = Some((at, since));
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Nothing the menu does not know reaches the view under it.
        cx.stop_propagation();
        // The level with the current item: a submenu the pointer opened has none yet.
        let depth = self
            .levels
            .iter()
            .rposition(|level| level.current.is_some())
            .unwrap_or(0);
        let current = self.levels.get(depth).and_then(|level| level.current);
        let Some((entries, _)) = self.level(depth) else {
            return;
        };
        let places: Vec<usize> = items(entries).map(|(place, _)| place).collect();
        let key = event.keystroke.key.as_str();
        match key {
            "escape" | "left" if depth > 0 => {
                let place = self.levels.get(depth).map_or(0, |level| level.opener);
                self.stand(depth.saturating_sub(1), place, cx);
            }
            "escape" | "tab" => self.close(window, cx),
            "enter" | "space" if self.typed.is_empty() || key == "enter" => {
                // A key that is held was pressed for something else.
                if let Some(place) = current.filter(|_| !event.is_held) {
                    self.choose(depth, place, window, cx);
                }
            }
            "right" => {
                let opens = current.filter(|place| {
                    matches!(entries.get(*place), Some(Entry::Item(item))
                        if item.usable.is_ready() && !item.entries.is_empty())
                });
                if let Some(place) = opens {
                    self.enter(depth, place, true, cx);
                }
            }
            "up" | "down" | "home" | "end" => {
                let at = current.and_then(|at| places.iter().position(|place| *place == at));
                let next = match (at, key) {
                    (None, "up" | "end") => places.len().checked_sub(1),
                    (None, _) => Some(0),
                    (Some(at), _) => step(key, at, places.len(), Some(false)),
                };
                if let Some(place) = next.and_then(|next| places.get(next)) {
                    self.stand(depth, *place, cx);
                }
            }
            _ => {
                if let Some(letter) = event.keystroke.key_char.clone().filter(|_| is_plain(event)) {
                    let typed = format!("{}{letter}", self.typed);
                    let names = items(entries).map(|(_, item)| item.label.as_ref());
                    let at = current.and_then(|at| places.iter().position(|place| *place == at));
                    let found = typeahead(names, &typed, at).and_then(|at| places.get(at));
                    self.typed = typed;
                    if let Some(place) = found.copied() {
                        self.stand(depth, place, cx);
                    }
                    self.forget = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(TYPING).await;
                        // The menu may have closed in the meantime.
                        let _ = this.update(cx, |this, _| this.typed.clear());
                    }));
                }
            }
        }
    }

    fn row(
        &self,
        (depth, place): (usize, usize),
        item: &Item,
        count: (usize, usize),
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let current = self.levels.get(depth).and_then(|level| level.current) == Some(place);
        let deepest = self
            .levels
            .iter()
            .rposition(|level| level.current.is_some())
            == Some(depth);
        let opens = !item.entries.is_empty();
        let open = self
            .levels
            .get(depth.saturating_add(1))
            .is_some_and(|below| below.opener == place);
        let ready = item.usable.is_ready();
        let ink = if !ready {
            c.text_muted
        } else if item.danger {
            c.danger
        } else {
            c.text
        };
        let mark = if !ready || item.danger {
            ink
        } else {
            c.text_secondary
        };
        let role = if item.one_of {
            Role::MenuItemRadio
        } else if item.checked.is_some() {
            Role::MenuItemCheckBox
        } else {
            Role::MenuItem
        };
        let reason = item.usable.reason().or_else(|| item.note.clone());
        let measured = cx.entity();
        div()
            .id(item.id.clone())
            .semantics(
                role,
                item.name(),
                States {
                    popup: opens.then_some(gpui::accesskit::HasPopup::Menu),
                    ..item.usable.states()
                },
            )
            .aria_position_in_set(count.0)
            .aria_size_of_set(count.1)
            .when_some(item.checked, |el, on| el.aria_toggled(on.into()))
            .when(opens, |el| el.aria_expanded(open))
            .when_some(item.shortcut.clone(), |el, keys| el.with_shortcut(keys))
            .when_some(reason.clone(), |el, reason| el.described(reason))
            .when(current && deepest, |el| el.aria_active_descendant())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space.s)
            .min_h(theme.row)
            .px(theme.space.s)
            .py(theme.space.xs)
            .rounded(theme.radius_row)
            .typeset(Type::Small, theme)
            .text_color(ink)
            .when(ready, |el| el.cursor_pointer())
            .when(current || open, |el| el.bg(c.hover))
            .when(current && deepest, |el| {
                el.children(entry_ring(theme, theme.radius_row, window))
            })
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                this.point_at(depth, place, event.position, cx);
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let is_early =
                    !event.is_keyboard() && this.was_for_the_opener(depth, event.position(), cx);
                if !is_early {
                    this.choose(depth, place, window, cx);
                }
            }))
            .child(
                div()
                    .flex_none()
                    .size(theme.icon_s)
                    .children(match (item.checked, item.icon) {
                        (Some(true), _) => Some(Icon::Check.draw(theme.icon_s, c.accent)),
                        (_, Some(icon)) => Some(icon.draw(theme.icon_s, mark)),
                        _ => None,
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(inert(&item.label)))
                    .children(reason.map(|reason| {
                        div()
                            .typeset(Type::Caption, theme)
                            .text_color(c.text_muted)
                            .child(inert(&reason))
                    })),
            )
            .children(item.shortcut.clone().map(|keys| {
                div()
                    .flex_none()
                    .typeset(Type::MonoSmall, theme)
                    .text_color(c.text_muted)
                    .child(keys)
            }))
            .when(opens, |el| {
                el.child(Icon::ChevronRight.draw(theme.icon_s, mark)).child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), _, cx| {
                            measured.update(cx, |menu, cx| menu.measure(depth, place, bounds, cx));
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .into_any_element()
    }

    fn measure(
        &mut self,
        depth: usize,
        place: usize,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let below = self.levels.get(depth.saturating_add(1));
        let opened = below.is_some_and(|below| below.opener == place);
        if let Some(level) = self.levels.get_mut(depth) {
            if level.places.len() <= place {
                level.places.resize(place.saturating_add(1), None);
            }
            if let Some(kept) = level.places.get_mut(place) {
                let before = kept.replace(bounds);
                if opened && before != Some(bounds) {
                    popup::follows(cx.weak_entity(), cx);
                }
            }
        }
    }

    fn panel(
        &self,
        depth: usize,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (entries, _) = self.level(depth)?;
        let level = self.levels.get(depth)?;
        let count = items(entries).count();
        let mut number = 0_usize;
        let rows: Vec<AnyElement> = entries
            .iter()
            .enumerate()
            .map(|(place, entry)| match entry {
                Entry::Item(item) => {
                    number = number.saturating_add(1);
                    self.row((depth, place), item, (number, count), theme, window, cx)
                }
                Entry::Separator => div()
                    .flex_none()
                    .h(theme.hairline)
                    .my(theme.space.xs)
                    .mx(theme.space.s)
                    .bg(theme.colors.border)
                    .into_any_element(),
            })
            .collect();
        // A narrow window has less room than a long note asks for.
        let widest = f32::from(window.viewport_size().width) - 2.0 * f32::from(theme.space.s);
        Some(
            popup::panel(theme)
                .occlude()
                .min_w(px(theme.widths.menu.min(widest)))
                .max_w(px(theme.widths.switcher.min(widest)))
                .child(
                    div()
                        .id(("level", depth))
                        .flex()
                        .flex_col()
                        .p(theme.space.xs)
                        .max_h(room(theme, window))
                        .overflow_y_scroll()
                        .track_scroll(&level.scroll)
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    /// The submenu at `depth` beside the item that opened it, or before it when there is no room
    /// after it, or below it when there is none on either side.
    fn submenu(
        &self,
        depth: usize,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, opener) = self.level(depth)?;
        let opener = opener?;
        let above = self.levels.get(depth.checked_sub(1)?)?;
        let from = (*above.places.get(self.levels.get(depth)?.opener)?)?;
        let gap = f32::from(theme.space.xs) + f32::from(theme.hairline);
        let margin = f32::from(theme.space.s);
        let after = f32::from(from.right()) + gap;
        let before = f32::from(from.left()) - gap;
        let room = f32::from(window.viewport_size().width) - margin - after;
        // Its own width follows from its items, so it is held by the edge that touches its item: it
        // would lie over that item otherwise, and take the press that was meant for it.
        let (corner, x) = if room >= theme.widths.switcher || room >= before {
            (Anchor::TopLeft, after)
        } else {
            (Anchor::TopRight, before)
        };
        let y = if room.max(before - margin) < theme.widths.menu {
            f32::from(from.bottom()) + gap
        } else {
            f32::from(from.top()) - gap
        };
        let panel = self.panel(depth, theme, window, cx)?;
        Some(
            anchored()
                .anchor(corner)
                .position(point(px(x), px(y)))
                .snap_to_window_with_margin(theme.space.s)
                .child(
                    div()
                        .id(("submenu", depth))
                        .semantics(Role::Menu, opener.name(), States::default())
                        .child(panel),
                )
                .into_any_element(),
        )
    }
}

impl Focusable for Menu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Menu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let first = self.panel(0, &theme, window, cx);
        let deeper: Vec<AnyElement> = (1..self.levels.len())
            .filter_map(|depth| self.submenu(depth, &theme, window, cx))
            .collect();
        div()
            .id("menu")
            .semantics(Role::Menu, spoken(&self.name), States::default())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            // Tab and Shift+Tab are bound to moving the focus; in a menu they close it.
            .on_action(cx.listener(|this, _: &crate::keys::FocusNext, window, cx| {
                this.close(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::keys::FocusPrevious, window, cx| {
                this.close(window, cx);
            }))
            .children(first)
            .children(deeper)
    }
}

/// Where a menu opens, in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// With its corner at this point, such as the pointer.
    At(Point<Pixels>),
    /// Below this control, or above it when there is no room below. It goes with its button.
    Beside(Bounds<Pixels>),
}

/// Draws an open menu over the view, at `place`. A press outside closes it and is not passed on.
pub fn overlay(menu: &Entity<Menu>, place: Place, cx: &App) -> AnyElement {
    let theme = Theme::of(cx);
    let (outside, drawn) = (menu.clone(), menu.clone());
    let shown = anchored()
        .snap_to_window_with_margin(theme.space.s)
        .map(|el| match place {
            Place::At(point) => el.position(point),
            Place::Beside(control) => el
                .attach(menu.read(cx).button.unwrap_or(control), Anchor::BottomLeft)
                .offset(point(px(0.0), theme.space.xs)),
        })
        .child(menu.clone());
    deferred(
        div()
            .child(
                // Under the menu and over all else.
                anchored().position(Point::default()).child(
                    div()
                        .id("outside")
                        .size(OUTSIDE)
                        .occlude()
                        .on_any_mouse_down(move |_, window, cx| {
                            cx.stop_propagation();
                            outside.update(cx, |menu, cx| menu.close(window, cx));
                        }),
                ),
            )
            .child(canvas(
                |_, _, _| (),
                move |_, (), window, cx| {
                    drawn.update(cx, |menu, cx| menu.leaves_with_its_button(window, cx));
                },
            ))
            .child(shown),
    )
    .with_priority(popup::MENU)
    .into_any_element()
}

/// A button that opens a menu below itself.
pub struct MenuButton {
    name: SharedString,
    make: Box<dyn Fn(Button) -> Button>,
    entries: Vec<Entry>,
    icon: Option<Icon>,
    open: Option<(Entity<Menu>, Subscription)>,
    bounds: Bounds<Pixels>,
}

impl EventEmitter<SharedString> for MenuButton {}

impl MenuButton {
    /// A button named `name` that shows its name, or `icon` alone. It emits the id of the item
    /// that is chosen.
    pub fn new(name: impl Into<SharedString>, icon: Option<Icon>, entries: Vec<Entry>) -> Self {
        Self {
            name: name.into(),
            make: Box::new(|button| button),
            entries,
            icon,
            open: None,
            bounds: Bounds::default(),
        }
    }

    /// Changes how the button is drawn.
    #[must_use]
    pub fn style(mut self, make: impl Fn(Button) -> Button + 'static) -> Self {
        self.make = Box::new(make);
        self
    }

    pub fn set_entries(&mut self, entries: Vec<Entry>) {
        self.entries = entries;
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, entries) = (self.name.clone(), self.entries.clone());
        let menu = cx.new(|cx| Menu::open(name, entries, window, cx));
        let events = cx.subscribe(&menu, |this, _, event: &Event, cx| {
            this.open = None;
            if let Event::Chosen(id) = event {
                cx.emit(id.clone());
            }
            cx.notify();
        });
        self.open = Some((menu, events));
        cx.notify();
    }
}

impl Render for MenuButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let button = match self.icon {
            Some(icon) => Button::icon_only("open", icon, self.name.clone()),
            None => Button::new("open", self.name.clone()).trailing(Icon::ChevronDown),
        };
        let measured = cx.entity();
        let button = (self.make)(button)
            .expanded(self.open.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.open(window, cx)));
        div()
            .relative()
            .flex_none()
            .child(button)
            .children(
                self.open
                    .as_ref()
                    .map(|(menu, _)| overlay(menu, Place::Beside(self.bounds), cx)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), _, cx| {
                        measured.update(cx, |button, cx| {
                            button.bounds = bounds;
                            if let Some((menu, _)) = &button.open {
                                menu.update(cx, |menu, cx| menu.stands_beside(bounds, cx));
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}
