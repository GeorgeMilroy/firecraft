//! A tree of places in sections, such as what a connection holds.
//!
//! It is one tab stop: the item that has the focus, or else the one that is open. Up, Down, Home
//! and End move among the items shown, Right opens an item that holds others or goes into it,
//! Left closes it or goes to the one that holds it, and Enter goes to its place. An item that both
//! holds others and leads somewhere is opened by its chevron and followed by a press elsewhere;
//! with Ctrl (Cmd on macOS) or the middle button, it is followed in a new place.
//!
//! Where it is told what scrolls it, only the items in view are built, and the one with the focus
//! wherever it is. When that one goes, as "Load more" does, the focus goes to what took its place,
//! and never past what the same item holds.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClickEvent, Div, ElementId, Entity, FocusHandle, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Point, Role, ScrollHandle, SharedString, Stateful, Window,
    canvas, div, point, px,
};

use super::choice::asks_for_menu;
use super::inview::{self, Column, Piece};
use super::spinner::spinner;
use super::tag::Tone;
use super::{Elapsed, Look, from_now, inner_ring, is_plain, is_ringed, step};
use crate::icons::{Draw as _, Icon};
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, capitals, inert, inert_lines, spoken};
use crate::theme::Theme;
use firecraft_ui_core::shortcuts;

type Pressed = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type Asked = Rc<dyn Fn(&SharedString, Point<Pixels>, &mut Window, &mut App)>;

/// Something in the tree.
#[derive(Clone, Debug)]
pub struct Node {
    id: SharedString,
    label: SharedString,
    icon: Icon,
    tone: Tone,
    detail: Option<SharedString>,
    level: usize,
    open: Option<bool>,
    here: bool,
    leads: bool,
    data: bool,
    said: Option<Said>,
    /// The item that this line says something of.
    about: Option<SharedString>,
    hint: Option<SharedString>,
}

/// An item that stands for no place, but says something of the one that holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    /// What is there, or what a press does.
    Note,
    Busy,
}

impl Node {
    /// `id` is unique in the tree.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, icon: Icon) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon,
            tone: Tone::default(),
            detail: None,
            level: 0,
            open: None,
            here: false,
            leads: false,
            data: false,
            said: None,
            about: None,
            hint: None,
        }
    }

    /// A line under an item that says something of it, or offers more of it when it
    /// [leads](Self::leads).
    #[must_use]
    pub fn note(id: impl Into<SharedString>, text: impl Into<SharedString>, icon: Icon) -> Self {
        Self {
            said: Some(Said::Note),
            ..Self::new(id, text, icon)
        }
    }

    /// A line that says that what an item holds is on its way.
    #[must_use]
    pub fn busy(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self {
            said: Some(Said::Busy),
            ..Self::new(id, text, Icon::Ellipsis)
        }
    }

    /// The item `holder` is the one that this line says something of: when the line goes with the
    /// focus, the focus stays with that item and what it holds.
    #[must_use]
    pub fn about(self, holder: impl Into<SharedString>) -> Self {
        Self {
            about: Some(holder.into()),
            ..self
        }
    }

    pub(crate) const fn id(&self) -> &SharedString {
        &self.id
    }

    /// See [`Node::here`].
    pub(crate) const fn set_here(&mut self) {
        self.here = true;
    }

    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Gives the icon the color of `tone`, which the detail has to say in words.
    #[must_use]
    pub fn tone(self, tone: Tone) -> Self {
        Self { tone, ..self }
    }

    /// A count, a size or a state, at the end of the row.
    #[must_use]
    pub fn detail(self, detail: impl Into<SharedString>) -> Self {
        Self {
            detail: Some(detail.into()),
            ..self
        }
    }

    /// What assistive technology is told of the item in place of the detail, which it says in
    /// more words.
    #[must_use]
    pub fn hint(self, hint: impl Into<SharedString>) -> Self {
        Self {
            hint: Some(hint.into()),
            ..self
        }
    }

    /// How many items hold this one, one inside the other.
    #[must_use]
    pub fn level(self, level: usize) -> Self {
        Self { level, ..self }
    }

    /// Makes the item one that holds others, which are shown when it is `open`.
    #[must_use]
    pub fn open(self, open: bool) -> Self {
        Self {
            open: Some(open),
            ..self
        }
    }

    /// The place the workspace shows.
    #[must_use]
    pub fn here(self, here: bool) -> Self {
        Self { here, ..self }
    }

    /// Goes to a place when it is pressed.
    #[must_use]
    pub fn leads(self) -> Self {
        Self {
            leads: true,
            ..self
        }
    }

    /// Named by the user's data, such as a collection, and set as data is.
    #[must_use]
    pub fn data(self) -> Self {
        Self { data: true, ..self }
    }
}

/// Items under a label of their own.
#[derive(Clone, Debug)]
pub struct Section {
    pub label: SharedString,
    pub nodes: Vec<Node>,
}

/// The item of a tree that had the focus when it was drawn last.
pub type Focused = Rc<std::cell::RefCell<Option<SharedString>>>;

/// See the module documentation.
#[derive(IntoElement)]
pub struct Tree {
    id: ElementId,
    name: SharedString,
    description: Option<SharedString>,
    sections: Rc<[Section]>,
    scroll: Option<ScrollHandle>,
    /// Where the item with the focus is told.
    tells: Option<Focused>,
    kept: Option<Entity<Kept>>,
    on_go: Option<Pressed>,
    on_go_beside: Option<Pressed>,
    on_peek: Option<Pressed>,
    on_fold: Option<Pressed>,
    on_menu: Option<Asked>,
}

impl Tree {
    #[must_use]
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        sections: impl Into<Rc<[Section]>>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: None,
            sections: sections.into(),
            scroll: None,
            tells: None,
            kept: None,
            on_go: None,
            on_go_beside: None,
            on_peek: None,
            on_fold: None,
            on_menu: None,
        }
    }

    /// Tells `focused` the item that has the focus, whenever it is drawn.
    #[must_use]
    pub fn tells(self, focused: Focused) -> Self {
        Self {
            tells: Some(focused),
            ..self
        }
    }

    /// Keeps the focus of its items in `kept` while the tree is not drawn: what gives the focus
    /// back to an item finds it when the tree is drawn again.
    #[must_use]
    pub fn kept_in(self, kept: Entity<Kept>) -> Self {
        Self {
            kept: Some(kept),
            ..self
        }
    }

    /// Whether more may exist than the tree shows (UX-128).
    #[must_use]
    pub fn described(self, description: impl Into<SharedString>) -> Self {
        Self {
            description: Some(description.into()),
            ..self
        }
    }

    /// Builds only what is in view while `scroll` scrolls the tree.
    #[must_use]
    pub fn scrolled_by(self, scroll: ScrollHandle) -> Self {
        Self {
            scroll: Some(scroll),
            ..self
        }
    }

    /// An item that [leads](Node::leads) somewhere was pressed.
    #[must_use]
    pub fn on_go(self, go: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        Self {
            on_go: Some(Rc::new(go)),
            ..self
        }
    }

    /// An item that leads somewhere was pressed to be opened in a new place.
    #[must_use]
    pub fn on_go_beside(self, go: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        Self {
            on_go_beside: Some(Rc::new(go)),
            ..self
        }
    }

    /// An item was pressed with Alt (Option on macOS), or Shift+Space on it: it is to be shown
    /// without going there.
    #[must_use]
    pub fn on_peek(self, peek: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        Self {
            on_peek: Some(Rc::new(peek)),
            ..self
        }
    }

    /// The menu of an item is asked for, with the right button or with Shift+F10, to open at the
    /// place given.
    #[must_use]
    pub fn on_menu(
        self,
        asked: impl Fn(&SharedString, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            on_menu: Some(Rc::new(asked)),
            ..self
        }
    }

    /// An item that holds others is to be opened or closed.
    #[must_use]
    pub fn on_fold(self, fold: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        Self {
            on_fold: Some(Rc::new(fold)),
            ..self
        }
    }
}

/// The item at `at`, counted through the sections.
fn item(sections: &[Section], mut at: usize) -> Option<&Node> {
    for section in sections {
        if let Some(node) = section.nodes.get(at) {
            return Some(node);
        }
        at = at.saturating_sub(section.nodes.len());
    }
    None
}

/// What the tree keeps from frame to frame.
#[derive(Default)]
pub struct Kept {
    /// The focus of each item built last, and of the one it is to go to.
    handles: HashMap<SharedString, FocusHandle>,
    held: Option<Held>,
    taken: Option<Taken>,
    /// The column of each section, by its place.
    columns: Vec<Entity<Column<SharedString>>>,
}

/// The last press.
struct Taken {
    at: usize,
    /// The items that were there and did not go since.
    there: HashSet<SharedString>,
    ago: Elapsed,
}

impl Taken {
    fn is_recent(&self, cx: &App) -> bool {
        (self.ago)(cx) < Theme::of(cx).dialog_settles
    }
}

/// The item that had the focus last.
struct Held {
    id: SharedString,
    at: usize,
    about: Option<SharedString>,
}

impl Held {
    /// Which of `nodes` takes the focus when the item went: what stands in its place now. After a
    /// line about another item it is what says that this one is loading, and otherwise nothing
    /// past what this one holds.
    fn heir(&self, nodes: &[&Node]) -> Option<usize> {
        let there = self.at.min(nodes.len().checked_sub(1)?);
        let Some(about) = &self.about else {
            return Some(there);
        };
        let Some(holder) = nodes.iter().position(|node| node.id == *about) else {
            return Some(there);
        };
        let level = nodes.get(holder)?.level;
        let inner = nodes.iter().enumerate().skip(holder.saturating_add(1));
        let inner = inner.take_while(|(_, node)| node.level > level);
        let mut last = holder;
        for (at, node) in inner {
            if node.said == Some(Said::Busy) && node.about == self.about {
                return Some(at);
            }
            last = at;
        }
        Some(there.clamp(holder, last))
    }
}

impl Kept {
    /// Whether the press of `id` is the second of two, and the first was of what stood in this place
    /// before: "Load more" gives way to the first of what it loaded.
    fn is_second(&self, id: &SharedString, at: usize, event: &ClickEvent, cx: &App) -> bool {
        let Some(taken) = &self.taken else {
            return false;
        };
        let follows = match event {
            ClickEvent::Mouse(event) => event.down.click_count > 1,
            _ => taken.at == at && taken.is_recent(cx),
        };
        follows && !taken.there.contains(id)
    }

    fn handle(&mut self, id: &SharedString, cx: &mut App) -> FocusHandle {
        let handle = self.handles.entry(id.clone());
        handle.or_insert_with(|| cx.focus_handle()).clone()
    }

    /// The place of the item with the focus. When that item went, its [heir](Held::heir) takes
    /// the focus.
    fn hold(&mut self, sections: &[Section], window: &mut Window, cx: &mut App) -> Option<usize> {
        let held = self
            .handles
            .iter()
            .find(|(_, handle)| handle.is_focused(window));
        let id = held.map(|(id, _)| id.clone())?;
        let mut nodes = sections.iter().flat_map(|section| &section.nodes);
        let at = nodes.position(|node| node.id == id).or_else(|| {
            let nodes: Vec<&Node> = sections.iter().flat_map(|it| &it.nodes).collect();
            let at = self
                .held
                .as_ref()
                .filter(|held| held.id == id)?
                .heir(&nodes)?;
            let next = self.handle(&nodes.get(at)?.id, cx);
            window.focus(&next, cx);
            Some(at)
        })?;
        self.held = item(sections, at).map(|node| Held {
            id: node.id.clone(),
            at,
            about: node.about.clone(),
        });
        Some(at)
    }
}

/// What the rows share while they are drawn.
struct Rows {
    theme: Theme,
    kept: Entity<Kept>,
    sections: Rc<[Section]>,
    count: usize,
    /// The item that is the tab stop.
    current: usize,
    /// Where the item with the focus is drawn.
    at: Rc<std::cell::Cell<Bounds<Pixels>>>,
    on_go: Option<Pressed>,
    on_go_beside: Option<Pressed>,
    on_peek: Option<Pressed>,
    on_fold: Option<Pressed>,
    on_menu: Option<Asked>,
}

impl Rows {
    /// The row of `node`. With `folds`, room is kept for a chevron.
    fn row(
        &self,
        at: usize,
        node: &Node,
        folds: bool,
        window: &Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let theme = &self.theme;
        let c = theme.colors;
        let focus = self.kept.update(cx, |kept, cx| kept.handle(&node.id, cx));
        let focus = &focus.tab_stop(at == self.current);
        let ringed = is_ringed(focus, Look::Live, window);
        let ink = if node.said.is_some() {
            c.text_secondary
        } else if node.here || node.leads || node.data {
            c.text
        } else {
            c.text_secondary
        };
        let mark = match node.tone {
            Tone::Neutral if node.here => c.accent,
            Tone::Neutral => c.text_muted,
            tone => tone.colors(&c).0,
        };
        let pressed = if node.leads {
            self.on_go.clone()
        } else {
            self.on_fold.clone().filter(|_| node.open.is_some())
        };
        let beside = self.on_go_beside.clone().filter(|_| node.leads);
        let peek = self.on_peek.clone().filter(|_| node.said.is_none());
        let step_type = if node.said.is_some() {
            Type::Caption
        } else if node.data {
            Type::MonoSmall
        } else {
            Type::Small
        };
        let chevron = (folds || node.level > 0).then(|| self.chevron(node));
        let mark = if node.said == Some(Said::Busy) {
            spinner("busy", theme.icon_xs, c.accent.into(), theme)
        } else {
            let size = if node.said.is_some() {
                theme.icon_xs
            } else {
                theme.icon_s
            };
            node.icon.draw(size, mark)
        };
        // A line for each item that holds this one, under the middle of its chevron.
        let lines = (0..node.level).map(|_| {
            div()
                .flex_none()
                .w(px(theme.shell.indent))
                .self_stretch()
                .flex()
                .justify_center()
                .child(div().w(theme.hairline).bg(c.border))
        });
        div()
                .id(node.id.clone())
                .semantics(Role::TreeItem, spoken(&node.label), States::default())
                .when_some(node.hint.clone().or_else(|| node.detail.clone()), |el, detail| {
                    el.described(detail)
                })
                .aria_level(node.level.saturating_add(1))
                .aria_position_in_set(at.saturating_add(1))
                .aria_size_of_set(self.count)
                .aria_selected(node.here)
                .when_some(node.open, gpui::StatefulInteractiveElement::aria_expanded)
                .track_focus(focus)
                .relative()
                .w_full()
                // What is said of an item is read whole, on as many lines as it needs.
                .map(|el| {
                    if node.said.is_some() {
                        el.min_h(theme.row_side)
                    } else {
                        el.h(theme.row_side)
                    }
                })
                .flex()
                .items_center()
                .px(theme.space.xs)
                .rounded(theme.radius_row)
                .when(node.here, |el| el.bg(c.selected))
                .children(lines)
                .children(chevron)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(theme.space.s)
                        // Beside several lines, the icon stands in the middle of the first.
                        .map(|el| {
                            if node.said == Some(Said::Note) {
                                let line = f32::from(Type::Caption.size(theme)) * theme.line_height;
                                let mark = div().h(px(line)).flex().items_center().child(mark);
                                el.items_start().child(mark)
                            } else {
                                el.child(mark)
                            }
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .typeset(step_type, theme)
                                .text_color(ink)
                                .map(|el| {
                                    if node.said.is_some() {
                                        el.pb(theme.space.xxs).child(inert_lines(&node.label))
                                    } else {
                                        el.truncate().child(inert(&node.label))
                                    }
                                }),
                        )
                        .children(node.detail.as_ref().map(|detail| {
                            div()
                                .flex_none()
                                .typeset(Type::Caption, theme)
                                .text_color(c.text_muted)
                                .child(inert(detail))
                        })),
                )
                .when_some(
                    self.on_peek.clone().filter(|_| node.said.is_none()),
                    |el, peek| {
                        let id = node.id.clone();
                        // Before the item itself takes the key as a press.
                        el.capture_key_down(move |event: &KeyDownEvent, window, cx| {
                            if keys::is(shortcuts::PEEK, event) {
                                cx.stop_propagation();
                                window.prevent_default();
                                peek(&id, window, cx);
                            }
                        })
                    },
                )
                .on_key_down(self.keys(at, node))
                .when_some(pressed, |el, pressed| {
                    let id = node.id.clone();
                    let (kept, sections) = (self.kept.clone(), self.sections.clone());
                    el.cursor_pointer()
                        .when(!node.here, |el| el.hover(move |style| style.bg(c.hover)))
                        .active(move |style| style.bg(c.pressed))
                        .on_click(move |event: &ClickEvent, window, cx| {
                            if kept.read(cx).is_second(&id, at, event, cx) {
                                return;
                            }
                            let ago = from_now(cx);
                            let nodes = sections.iter().flat_map(|section| &section.nodes);
                            let there = nodes.map(|node| node.id.clone()).collect();
                            kept.update(cx, |kept, _| kept.taken = Some(Taken { at, there, ago }));
                            match &beside {
                                _ if event.modifiers().alt && peek.is_some() => {
                                    if let Some(peek) = &peek {
                                        peek(&id, window, cx);
                                    }
                                }
                                Some(beside) if keys::command(event.modifiers()) => {
                                    beside(&id, window, cx);
                                }
                                _ => pressed(&id, window, cx),
                            }
                        })
                })
                .when_some(
                    self.on_go_beside.clone().filter(|_| node.leads),
                    |el, beside| {
                        let id = node.id.clone();
                        el.on_aux_click(move |event: &ClickEvent, window, cx| {
                            if event.is_middle_click() {
                                beside(&id, window, cx);
                            }
                        })
                    },
                )
                .when_some(
                    self.on_menu.clone().filter(|_| node.said.is_none()),
                    |el, asked| {
                        let (id, focus) = (node.id.clone(), focus.clone());
                        el.on_mouse_down(
                            MouseButton::Right,
                            move |event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                window.focus(&focus, cx);
                                asked(&id, event.position, window, cx);
                            },
                        )
                    },
                )
                .when(focus.is_focused(window), |el| {
                    let held = self.at.clone();
                    el.child(
                        canvas(|_, _, _| (), move |bounds, (), _, _| held.set(bounds))
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                })
                .when(ringed, |el| el.child(inner_ring(theme, theme.radius_row)))
    }

    /// The chevron of `node`, or its room when it holds nothing.
    fn chevron(&self, node: &Node) -> Stateful<Div> {
        let theme = &self.theme;
        let c = theme.colors;
        let part = div()
            .id("chevron")
            .flex_none()
            .w(px(theme.shell.indent))
            .self_stretch()
            .flex()
            .items_center()
            .justify_center();
        let Some(open) = node.open else {
            return part;
        };
        let icon = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let part = part.child(icon.draw(theme.icon_xs, c.text_muted));
        // Where a press on the rest of the row leads somewhere, the chevron has its own.
        match self.on_fold.clone().filter(|_| node.leads) {
            Some(fold) => {
                let id = node.id.clone();
                part.rounded(theme.radius_row)
                    .hover(move |style| style.bg(c.pressed))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        fold(&id, window, cx);
                    })
            }
            None => part,
        }
    }

    fn keys(
        &self,
        at: usize,
        node: &Node,
    ) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
        let (kept, sections, count) = (self.kept.clone(), self.sections.clone(), self.count);
        let (id, level, open) = (node.id.clone(), node.level, node.open);
        let fold = self.on_fold.clone();
        let (asked, place) = (self.on_menu.clone(), self.at.clone());
        let asked = asked.filter(|_| node.said.is_none());
        move |event, window, cx| {
            if asks_for_menu(event)
                && let Some(asked) = &asked
            {
                cx.stop_propagation();
                let at = place.get();
                asked(&id, point(at.left(), at.bottom()), window, cx);
                return;
            }
            if !is_plain(event) {
                return;
            }
            let key = event.keystroke.key.as_str();
            let next = match (key, open) {
                ("right", Some(false)) | ("left", Some(true)) => {
                    cx.stop_propagation();
                    if let Some(fold) = &fold {
                        fold(&id, window, cx);
                    }
                    return;
                }
                ("right", Some(true)) => {
                    let inner = at.saturating_add(1);
                    item(&sections, inner)
                        .filter(|inner| inner.level > level)
                        .map(|_| inner)
                }
                ("left", _) => (0..at)
                    .rev()
                    .find(|before| item(&sections, *before).is_some_and(|of| of.level < level)),
                // Up and Down stop at the ends, as in a list.
                ("up", _) if at == 0 => None,
                ("down", _) if at.saturating_add(1) == count => None,
                _ => step(key, at, count, Some(false)),
            };
            if let Some(next) = next.and_then(|next| item(&sections, next)) {
                cx.stop_propagation();
                // It is built in the next frame, wherever it is, because it has the focus.
                let handle = kept.update(cx, |kept, cx| kept.handle(&next.id, cx));
                window.focus(&handle, cx);
            }
        }
    }
}

impl RenderOnce for Tree {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let key = |part: &'static str| (self.id.clone(), part);
        let kept = self
            .kept
            .clone()
            .unwrap_or_else(|| window.use_keyed_state(key("focus"), cx, |_, _| Kept::default()));
        let count = self
            .sections
            .iter()
            .map(|section| section.nodes.len())
            .sum();
        let held = kept.update(cx, |kept, cx| kept.hold(&self.sections, window, cx));
        kept.update(cx, |kept, cx| {
            if let Some(taken) = kept.taken.as_mut().filter(|taken| taken.is_recent(cx)) {
                let nodes = self.sections.iter().flat_map(|section| &section.nodes);
                let now: HashSet<&SharedString> = nodes.map(|node| &node.id).collect();
                taken.there.retain(|id| now.contains(id));
            }
        });
        if let Some(tells) = &self.tells {
            let node = held.and_then(|at| item(&self.sections, at));
            tells.replace(node.map(|node| node.id.clone()));
        }
        let current = held
            .or_else(|| {
                let mut nodes = self.sections.iter().flat_map(|section| &section.nodes);
                nodes.position(|node| node.here)
            })
            .unwrap_or(0);
        let rows = Rows {
            theme,
            kept: kept.clone(),
            sections: self.sections.clone(),
            count,
            current,
            at: Rc::default(),
            on_go: self.on_go.clone(),
            on_go_beside: self.on_go_beside.clone(),
            on_peek: self.on_peek.clone(),
            on_fold: self.on_fold.clone(),
            on_menu: self.on_menu.clone(),
        };
        let side = f32::from(theme.row_side);
        let high = |column: &Column<SharedString>, node: &Node| match node.said {
            Some(_) => column.height(&node.id).unwrap_or(side),
            None => side,
        };
        // Those of the last frame, with the ones of sections that are gone.
        let mut columns = kept.read(cx).columns.clone();
        let laid: Vec<[f32; 2]> = columns.iter().map(|it| it.read(cx).laid()).collect();
        columns.resize_with(self.sections.len(), || cx.new(|_| Column::default()));
        kept.update(cx, |kept, _| kept.columns.clone_from(&columns));
        let highs: Vec<f32> = self
            .sections
            .iter()
            .zip(&columns)
            .map(|(section, column)| {
                let column = column.read(cx);
                let nodes = section.nodes.iter();
                nodes.map(|node| high(column, node)).sum()
            })
            .collect();
        let (starts, less) = inview::stacked(&laid, &highs);
        let mut first = 0_usize;
        let mut sections = Vec::new();
        let mut built = HashMap::new();
        let each = self.sections.iter().zip(columns).zip(starts);
        for (place, ((section, column), top)) in each.enumerate() {
            let folds = section.nodes.iter().any(|node| node.open.is_some());
            let high = |node: &Node| high(column.read(cx), node);
            let view = self.scroll.as_ref().map_or([f32::MIN, f32::MAX], |scroll| {
                inview::view(scroll, window, top, less)
            });
            let always = current.checked_sub(first);
            let pieces = inview::pieces(
                section.nodes.len(),
                |at| section.nodes.get(at).map_or(0.0, high),
                view,
                always.as_slice(),
            );
            let gauges: Vec<Option<f32>> = pieces
                .iter()
                .map(|piece| match piece {
                    Piece::Item(at) => section.nodes.get(*at).map(high),
                    Piece::Room(_) => None,
                })
                .collect();
            let drawn: Vec<_> = pieces
                .into_iter()
                .zip(gauges)
                .filter_map(|(piece, assumed)| {
                    let at = match piece {
                        Piece::Room(high) => return Some(inview::room(high).into_any_element()),
                        Piece::Item(at) => at,
                    };
                    let node = section.nodes.get(at)?;
                    let row = rows.row(first.saturating_add(at), node, folds, window, cx);
                    let focus = kept.read(cx).handles.get(&node.id)?.clone();
                    built.insert(node.id.clone(), focus);
                    let gauge = self
                        .scroll
                        .as_ref()
                        .filter(|_| node.said.is_some())
                        .zip(assumed)
                        .map(|(scroll, assumed)| {
                            inview::gauge(&column, scroll, node.id.clone(), assumed)
                        });
                    Some(row.children(gauge).into_any_element())
                })
                .collect();
            first = first.saturating_add(section.nodes.len());
            sections.push(
                div()
                    .id(("section", place))
                    .semantics(Role::Group, spoken(&section.label), States::default())
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(theme.space.s)
                            .pb(theme.space.xs)
                            .typeset(Type::Label, &theme)
                            .text_color(theme.colors.text_muted)
                            .truncate()
                            .child(inert(&capitals(&section.label))),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .flex()
                            .flex_col()
                            .children(self.scroll.as_ref().map(|it| inview::start(&column, it)))
                            .children(drawn),
                    ),
            );
        }
        kept.update(cx, |kept, _| kept.handles = built);
        div()
            .id(self.id)
            .semantics(Role::Tree, spoken(&self.name), States::default())
            .when_some(self.description, |el, text| el.described(text))
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.l)
            .children(sections)
    }
}
