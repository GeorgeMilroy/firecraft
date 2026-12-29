//! One of several: radio buttons, the segmented control, and tabs.
//!
//! Each is one tab stop: the item that is chosen. The arrow keys, Home and End move to another
//! and choose it. An item that cannot be chosen can still be moved to, because it says why.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Context, Div, ElementId, FocusHandle, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Role, ScrollHandle, SharedString, Stateful, Window, div, px,
};

use super::button;
use super::tag::Tone;
use super::toggle::Paint;
use super::tooltip::{self, Tip, attach};
use super::{Look, Use, inner_ring, is_plain, is_ringed, kept_focus, ring, step};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert, spoken};
use crate::theme::Theme;

type Chosen = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type Asked = Rc<dyn Fn(usize, Option<Point<Pixels>>, &mut Window, &mut App)>;

type Dropped = Rc<dyn Fn(&SharedString, usize, &mut Window, &mut App)>;

/// A tab that is being dragged, to another place on its strip or to another strip.
#[derive(Clone, Debug)]
pub struct Dragged {
    /// The item's own, by which the view knows it.
    pub id: SharedString,
    label: SharedString,
}

/// What follows the pointer.
impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        div()
            .max_w(px(theme.widths.tab[1]))
            .px(theme.space.m)
            .py(theme.space.xs)
            .rounded(theme.radius_control)
            .border(theme.hairline)
            .border_color(theme.colors.border_strong)
            .bg(theme.colors.raised)
            .shadow(theme.popover_shadow())
            .typeset(Type::Small, &theme)
            .text_color(theme.colors.text)
            .truncate()
            .child(inert(&self.label))
    }
}

/// One of the items to choose from.
#[derive(Clone, Debug)]
pub struct Item {
    id: SharedString,
    label: SharedString,
    icon: Option<Icon>,
    tone: Tone,
    detail: Option<SharedString>,
    colour: Option<Tone>,
    pinned: bool,
    marked: bool,
    usable: Use,
    look: Look,
}

impl Item {
    /// `id` is unique in the group and stays with the item when others come and go.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            tone: Tone::default(),
            detail: None,
            colour: None,
            pinned: false,
            marked: false,
            usable: Use::default(),
            look: Look::default(),
        }
    }

    #[must_use]
    pub fn icon(self, icon: Icon) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }

    /// Gives a tab's icon the color of `tone`, chosen or not.
    #[must_use]
    pub fn tone(self, tone: Tone) -> Self {
        Self { tone, ..self }
    }

    /// More about the item: its description, and its tooltip.
    #[must_use]
    pub fn detail(self, detail: impl Into<SharedString>) -> Self {
        Self {
            detail: Some(detail.into()),
            ..self
        }
    }

    /// A dot in the colour of `tone` beside a tab's icon, or none. The detail has to say it.
    #[must_use]
    pub fn colour(self, tone: Option<Tone>) -> Self {
        Self {
            colour: tone,
            ..self
        }
    }

    /// A tab that carries the pin mark and cannot be closed on the strip. The detail has to say
    /// that it is pinned.
    #[must_use]
    pub fn pinned(self, pinned: bool) -> Self {
        Self { pinned, ..self }
    }

    /// A tab with a dot beside its label. The detail has to say what the dot means.
    #[must_use]
    pub fn marked(self, marked: bool) -> Self {
        Self { marked, ..self }
    }

    /// What the tooltip says: why the item cannot be chosen, or else its detail.
    fn said(&self) -> Option<SharedString> {
        self.usable.reason().or_else(|| self.detail.clone())
    }

    /// Cannot be chosen; `reason` says why, on hover and on focus.
    #[must_use]
    pub fn disabled(self, reason: impl Into<SharedString>) -> Self {
        Self {
            usable: Use::Disabled(reason.into()),
            ..self
        }
    }

    /// Draws a state for the gallery.
    #[must_use]
    pub fn look(self, look: Look) -> Self {
        Self { look, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Radios,
    Segments,
    Tabs,
}

/// A group of items of which one is chosen.
#[derive(IntoElement)]
pub struct Choice {
    id: ElementId,
    name: SharedString,
    shape: Shape,
    items: Vec<Item>,
    chosen: Option<usize>,
    invalid: Option<SharedString>,
    compact: bool,
    on_choose: Option<Chosen>,
    on_close: Option<Chosen>,
    on_menu: Option<Asked>,
    on_drop: Option<Dropped>,
    scroll: Option<ScrollHandle>,
    focus: Vec<FocusHandle>,
}

impl Choice {
    fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        shape: Shape,
        items: Vec<Item>,
        chosen: Option<usize>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            shape,
            items,
            chosen,
            invalid: None,
            compact: false,
            on_choose: None,
            on_close: None,
            on_menu: None,
            on_drop: None,
            scroll: None,
            focus: Vec::new(),
        }
    }

    /// Radio buttons, one below the other. `name` says what is chosen.
    #[must_use]
    pub fn radios(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        items: Vec<Item>,
        chosen: Option<usize>,
    ) -> Self {
        Self::new(id, name, Shape::Radios, items, chosen)
    }

    /// A segmented control, for two to five short alternatives. None is chosen while something is
    /// shown that is not among them.
    #[must_use]
    pub fn segments(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        items: Vec<Item>,
        chosen: impl Into<Option<usize>>,
    ) -> Self {
        Self::new(id, name, Shape::Segments, items, chosen.into())
    }

    /// Draws segments as high as a compact field, for the rows of a dense form.
    #[must_use]
    pub fn compact(self) -> Self {
        Self {
            compact: true,
            ..self
        }
    }

    /// Tabs. When they do not fit they scroll sideways, and the chosen one is brought into view.
    #[must_use]
    pub fn tabs(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        items: Vec<Item>,
        chosen: usize,
    ) -> Self {
        Self::new(id, name, Shape::Tabs, items, Some(chosen))
    }

    /// Marks the choice as one that cannot be accepted; `error` is shown below.
    #[must_use]
    pub fn invalid(self, error: impl Into<SharedString>) -> Self {
        Self {
            invalid: Some(error.into()),
            ..self
        }
    }

    #[must_use]
    pub fn on_choose(self, chosen: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self {
            on_choose: Some(Rc::new(chosen)),
            ..self
        }
    }

    /// Lets tabs be closed: with the cross, the middle button and Delete.
    #[must_use]
    pub fn on_close(self, closed: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self {
            on_close: Some(Rc::new(closed)),
            ..self
        }
    }

    /// Offers a menu on each tab: with the right button, which gives the place of the pointer,
    /// and with Shift+F10 or the menu key.
    #[must_use]
    pub fn on_menu(
        self,
        asked: impl Fn(usize, Option<Point<Pixels>>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            on_menu: Some(Rc::new(asked)),
            ..self
        }
    }
}

impl Choice {
    /// Lets tabs be dragged, and takes one that is dropped on the item at a place, from here or
    /// from another strip. The menu has to offer the same, for the keyboard.
    #[must_use]
    pub fn on_drop(
        self,
        dropped: impl Fn(&SharedString, usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            on_drop: Some(Rc::new(dropped)),
            ..self
        }
    }

    /// Scrolls tabs by `handle`, from which the view sees whether they fit.
    #[must_use]
    pub fn scrolled_by(self, handle: ScrollHandle) -> Self {
        Self {
            scroll: Some(handle),
            ..self
        }
    }

    /// Gives the items the focus handles of the view, one for each in order, so that an item keeps
    /// the focus when it is drawn in another group.
    #[must_use]
    pub fn focused_by(self, handles: Vec<FocusHandle>) -> Self {
        Self {
            focus: handles,
            ..self
        }
    }
}

/// Whether a key asks for the menu of what has the focus, as the systems have it.
pub(crate) fn asks_for_menu(event: &KeyDownEvent) -> bool {
    let key = event.keystroke.key.as_str();
    is_plain(event) && (key == "menu" || (key == "f10" && event.keystroke.modifiers.shift))
}

/// What the items of one group share while they are drawn.
struct Group {
    theme: Theme,
    shape: Shape,
    handles: Rc<Vec<FocusHandle>>,
    ready: Rc<Vec<bool>>,
    on_choose: Option<Chosen>,
    on_close: Option<Chosen>,
    on_menu: Option<Asked>,
    on_drop: Option<Dropped>,
    invalid: bool,
    /// Whether the item with the focus shows its tooltip.
    tips: bool,
    group_id: ElementId,
}

impl Group {
    /// The element of item `at` with everything but its looks.
    fn item(&self, at: usize, item: &Item, chosen: bool, focus: &FocusHandle) -> Stateful<Div> {
        let count = self.handles.len();
        let sideways = match self.shape {
            Shape::Radios => None,
            Shape::Segments | Shape::Tabs => Some(true),
        };
        let (handles, ready) = (self.handles.clone(), self.ready.clone());
        let choose = self.on_choose.clone();
        let close = self.on_close.clone().filter(|_| !item.pinned);
        let menu = self.on_menu.clone();
        let element = div()
            .id(ElementId::from((self.group_id.clone(), item.id.clone())))
            .semantics(
                match self.shape {
                    Shape::Tabs => Role::Tab,
                    Shape::Radios | Shape::Segments => Role::RadioButton,
                },
                spoken(&item.label),
                item.usable.states(),
            )
            .aria_position_in_set(at.saturating_add(1))
            .aria_size_of_set(count)
            .map(|el| match self.shape {
                Shape::Tabs => el.aria_selected(chosen),
                Shape::Radios | Shape::Segments => el.aria_toggled(chosen.into()),
            })
            .when_some(item.said(), |el, said| el.described(said))
            .track_focus(focus)
            .relative()
            .flex()
            .items_center()
            .when_some(self.on_menu.clone(), |el, menu| {
                el.on_mouse_down(
                    MouseButton::Right,
                    move |event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        menu(at, Some(event.position), window, cx);
                    },
                )
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if let Some(menu) = menu.as_ref().filter(|_| asks_for_menu(event)) {
                    cx.stop_propagation();
                    menu(at, None, window, cx);
                    return;
                }
                if !is_plain(event) {
                    return;
                }
                let key = event.keystroke.key.as_str();
                if key == "delete" {
                    if let Some(close) = &close {
                        cx.stop_propagation();
                        // One press closes one, and not those that take its place.
                        if !event.is_held {
                            close(at, window, cx);
                        }
                    }
                } else if let Some(next) = step(key, at, count, sideways) {
                    cx.stop_propagation();
                    if let Some(handle) = handles.get(next) {
                        window.focus(handle, cx);
                    }
                    if let Some(choose) = &choose
                        && next != at
                        && ready.get(next) == Some(&true)
                    {
                        choose(next, window, cx);
                    }
                }
            });
        if !item.usable.is_ready() {
            return element;
        }
        element
            .cursor_pointer()
            .when_some(self.on_choose.clone(), |el, choose| {
                el.on_click(move |_, window, cx| choose(at, window, cx))
            })
    }

    fn radio(
        &self,
        at: usize,
        item: &Item,
        chosen: bool,
        window: &Window,
    ) -> Option<Stateful<Div>> {
        let theme = &self.theme;
        let focus = self.handles.get(at)?;
        let ringed = is_ringed(focus, item.look, window);
        let paint = Paint::new(chosen, &item.usable, self.invalid, theme);
        let group = SharedString::from(format!("radio-{}", item.id));
        let (hover, press) = (paint.hover, paint.press);
        let size = px(theme.widths.mark);
        let live = item.usable.is_ready() && item.look == Look::Live;
        let mark = div()
            .id("mark")
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(size)
            .rounded_full()
            .border(theme.hairline)
            .border_color(paint.edge)
            .bg(paint.ground(item.look))
            .when(live, |el| {
                el.group_hover(group.clone(), move |style| style.bg(hover))
                    .group_active(group.clone(), move |style| style.bg(press))
            })
            .when(chosen, |el| {
                el.child(
                    div()
                        .size(px(theme.widths.dot[0]))
                        .rounded_full()
                        .bg(paint.mark),
                )
            })
            .when(ringed, |el| el.child(ring(theme, size)));
        let element = self
            .item(at, item, chosen, focus)
            .group(group)
            .gap(theme.space.s)
            .min_h(theme.target)
            .min_w(theme.target)
            .max_w_full()
            .typeset(Type::Small, theme)
            .text_color(self.ink(item, true))
            .child(mark)
            .children(
                item.icon
                    .map(|icon| icon.draw(theme.icon_s, self.ink(item, false))),
            )
            .child(div().min_w_0().child(inert(&item.label)));
        Some(self.finish(element, item, ringed))
    }

    fn ink(&self, item: &Item, strong: bool) -> gpui::Rgba {
        let c = &self.theme.colors;
        if !item.usable.is_ready() {
            c.text_muted
        } else if strong {
            c.text
        } else {
            c.text_secondary
        }
    }

    fn finish(&self, element: Stateful<Div>, item: &Item, ringed: bool) -> Stateful<Div> {
        let tip = item.said().map(Tip::new);
        let tipped = ringed && item.look == Look::Live && self.tips;
        attach(element, tip, tipped, &self.theme)
    }

    fn segment(
        &self,
        at: usize,
        item: &Item,
        chosen: bool,
        window: &Window,
    ) -> Option<Stateful<Div>> {
        let theme = &self.theme;
        let c = theme.colors;
        let focus = self.handles.get(at)?;
        let ringed = is_ringed(focus, item.look, window);
        let ink = self.ink(item, chosen);
        let inner = px(f32::from(theme.radius_control) - f32::from(theme.space.xxs));
        let element = self
            .item(at, item, chosen, focus)
            .justify_center()
            .flex_auto()
            .min_w(theme.target)
            .gap(theme.space.xs)
            .px(theme.space.m)
            .h_full()
            .rounded(inner)
            .border(theme.hairline)
            .border_color(if chosen {
                c.border_strong.into()
            } else {
                c.clear
            })
            .typeset(Type::Button, theme)
            .text_color(ink)
            .map(|el| match item.look {
                // The group has the ground that other controls get under the pointer.
                Look::Hovered => el.bg(c.raised),
                Look::Pressed => el.bg(c.pressed),
                _ if chosen => el.bg(c.raised),
                _ => el,
            })
            .when(
                item.usable.is_ready() && !chosen && item.look == Look::Live,
                |el| {
                    el.hover(move |style| style.bg(c.raised))
                        .active(move |style| style.bg(c.pressed))
                },
            )
            .children(item.icon.map(|icon| icon.draw(theme.icon_s, ink)))
            .child(div().min_w_0().truncate().child(inert(&item.label)))
            .when(ringed, |el| el.child(ring(theme, inner)));
        Some(self.finish(element, item, ringed))
    }

    fn tab(&self, at: usize, item: &Item, chosen: bool, window: &Window) -> Option<Stateful<Div>> {
        let theme = &self.theme;
        let c = theme.colors;
        let focus = self.handles.get(at)?;
        let ringed = is_ringed(focus, item.look, window);
        let ink = self.ink(item, chosen);
        let [narrow, wide] = theme.widths.tab;
        let close = self.on_close.clone().filter(|_| !item.pinned);
        let cross = close.clone().map(|close| {
            // For the pointer alone: with the keyboard, Delete on the tab closes it. It has no
            // role of its own, because a control inside a tab is not reachable to assistive
            // technology.
            div()
                .id("close")
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(theme.target)
                .rounded(theme.radius_row)
                .hover(move |style| style.bg(c.pressed))
                .child(Icon::X.draw(theme.icon_xs, c.text_muted))
                // The next tab comes in the place of the one that is closed.
                .capture_any_mouse_down(button::takes_no_double)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    close(at, window, cx);
                })
        });
        let closable = cross.is_some();
        let element = self
            .item(at, item, chosen, focus)
            .group("tab")
            .flex_none()
            .when(closable, |el| el.min_w(px(narrow)))
            .max_w(px(wide))
            .h_full()
            .gap(theme.space.s)
            .pl(theme.space.m)
            .pr(if closable {
                theme.space.xs
            } else {
                theme.space.m
            })
            .rounded(theme.radius_control)
            .typeset(Type::Small, theme)
            .text_color(ink)
            .map(|el| match item.look {
                Look::Hovered => el.bg(c.hover),
                Look::Pressed => el.bg(c.pressed),
                Look::Live | Look::Focused if chosen => el.bg(c.selected),
                Look::Live | Look::Focused => el,
            })
            .when(item.usable.is_ready() && item.look == Look::Live, |el| {
                el.when(!chosen, |el| el.hover(move |style| style.bg(c.hover)))
                    .active(move |style| style.bg(c.pressed))
            })
            .when_some(close, |el, close| {
                el.with_shortcut("Delete").on_mouse_down(
                    MouseButton::Middle,
                    move |event, window, cx| {
                        // As its cross does.
                        if event.click_count != 2 {
                            close(at, window, cx);
                        }
                    },
                )
            })
            .children(item.icon.map(|icon| {
                icon.draw(
                    theme.icon_s,
                    match item.tone {
                        Tone::Neutral if chosen => c.accent,
                        Tone::Neutral => self.ink(item, false),
                        tone => tone.colors(&c).0,
                    },
                )
            }))
            .children(item.colour.map(|tone| {
                div()
                    .flex_none()
                    .size(px(theme.widths.dot[0]))
                    .rounded_full()
                    .bg(tone.colors(&c).0)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(inert(&item.label)),
            )
            .children(
                item.pinned
                    .then(|| Icon::Pin.draw(theme.icon_xs, c.text_muted)),
            )
            .children(item.marked.then(|| {
                div()
                    .flex_none()
                    .size(px(theme.widths.dot[0]))
                    .rounded_full()
                    .bg(c.warning)
            }))
            .children(cross)
            .when_some(self.on_drop.clone(), |el, dropped| {
                let accent = c.accent;
                let dragged = Dragged {
                    id: item.id.clone(),
                    label: item.label.clone(),
                };
                el.on_drag(dragged, |dragged, _, _, cx| {
                    let dragged = dragged.clone();
                    cx.new(|_| dragged)
                })
                .drag_over::<Dragged>(move |style, _, _, _| style.bg(c.pressed).text_color(accent))
                .on_drop(move |dragged: &Dragged, window, cx| {
                    dropped(&dragged.id, at, window, cx);
                })
            })
            .when(ringed, |el| {
                el.child(inner_ring(theme, theme.radius_control))
            });
        Some(self.finish(element, item, ringed))
    }
}

impl RenderOnce for Choice {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let handles: Vec<FocusHandle> = self
            .items
            .iter()
            .enumerate()
            .map(|(at, item)| {
                if let Some(handle) = self.focus.get(at) {
                    return handle.clone();
                }
                let id = ElementId::from((self.id.clone(), item.id.clone()));
                kept_focus(&id, false, window, cx)
            })
            .collect();
        let current = handles
            .iter()
            .position(|handle| handle.is_focused(window))
            .or(self.chosen)
            .filter(|at| *at < handles.len())
            .unwrap_or(0);
        let handles: Vec<FocusHandle> = handles
            .into_iter()
            .enumerate()
            .map(|(at, handle)| handle.tab_stop(at == current))
            .collect();
        let scroll = window.use_keyed_state((self.id.clone(), "scroll"), cx, |_, _| {
            (ScrollHandle::new(), None::<usize>)
        });
        let tips = handles
            .iter()
            .zip(&self.items)
            .any(|(handle, item)| handle.is_focused(window) && item.said().is_some())
            && tooltip::on_focus(window, cx);
        let group = Group {
            theme,
            shape: self.shape,
            handles: Rc::new(handles),
            ready: Rc::new(
                self.items
                    .iter()
                    .map(|item| item.usable.is_ready())
                    .collect(),
            ),
            on_choose: self.on_choose.clone(),
            on_close: self.on_close.clone(),
            invalid: self.invalid.is_some(),
            tips,
            group_id: self.id.clone(),
            on_menu: self.on_menu.clone(),
            on_drop: self.on_drop.clone(),
        };
        let draw = |(at, item): (usize, &Item)| {
            let chosen = self.chosen == Some(at);
            match self.shape {
                Shape::Radios => group.radio(at, item, chosen, window),
                Shape::Segments => group.segment(at, item, chosen, window),
                Shape::Tabs => group.tab(at, item, chosen, window),
            }
        };
        let items: Vec<Stateful<Div>> = self.items.iter().enumerate().filter_map(draw).collect();
        let states = States {
            invalid: self.invalid.is_some(),
            ..States::default()
        };
        let role = match self.shape {
            Shape::Tabs => Role::TabList,
            Shape::Radios | Shape::Segments => Role::RadioGroup,
        };
        let element = div()
            .id(self.id.clone())
            .semantics(role, spoken(&self.name), states)
            .when_some(self.invalid.clone(), |el, error| el.described(error))
            .flex()
            .max_w_full();
        match self.shape {
            Shape::Radios => element
                .flex_col()
                .items_start()
                .gap(theme.space.xs)
                .children(items)
                .children(
                    self.invalid
                        .map(|error| super::field::message(&error, true, &theme)),
                ),
            Shape::Segments => element
                .map(|el| {
                    if self.compact {
                        el.h(theme.control_compact)
                    } else {
                        let edge = theme.space.xxs;
                        el.h(px(f32::from(theme.control) + 2.0 * f32::from(edge)))
                            .p(edge)
                    }
                })
                .gap(theme.space.xxs)
                .rounded(theme.radius_control)
                .bg(theme.colors.hover)
                .children(items),
            Shape::Tabs => {
                // Brings the current tab into view when it becomes current, and not on every
                // frame, so that the user can scroll away from it.
                let (own, last) = scroll.read(cx).clone();
                let handle = self.scroll.unwrap_or(own);
                if last != Some(current) {
                    handle.scroll_to_item(current);
                    scroll.update(cx, |state, _| state.1 = Some(current));
                }
                element
                    .min_w_0()
                    .h(px(
                        f32::from(theme.control) + 2.0 * f32::from(theme.space.xxs)
                    ))
                    .py(theme.space.xxs)
                    .gap(theme.space.xxs)
                    .overflow_x_scroll()
                    .track_scroll(&handle)
                    .children(items)
            }
        }
    }
}
