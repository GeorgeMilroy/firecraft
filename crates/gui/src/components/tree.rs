//! A tree of places in sections, such as what a connection holds.
//!
//! It is one tab stop: the item that has the focus, or else the one that is open. Up, Down, Home
//! and End move among the items shown, Right opens an item that holds others or goes into it,
//! Left closes it or goes to the one that holds it, and Enter goes to its place.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Div, ElementId, FocusHandle, IntoElement, KeyDownEvent, Role, SharedString, Stateful,
    Window, div, px,
};

use super::tag::Tone;
use super::{Look, inner_ring, is_plain, is_ringed, kept_focus, step};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, capitals, inert, spoken};
use crate::theme::Theme;

type Pressed = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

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
        }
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

/// See the module documentation.
#[derive(IntoElement)]
pub struct Tree {
    id: ElementId,
    name: SharedString,
    sections: Vec<Section>,
    on_go: Option<Pressed>,
    on_fold: Option<Pressed>,
}

impl Tree {
    #[must_use]
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        sections: Vec<Section>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            sections,
            on_go: None,
            on_fold: None,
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

    /// An item that holds others is to be opened or closed.
    #[must_use]
    pub fn on_fold(self, fold: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        Self {
            on_fold: Some(Rc::new(fold)),
            ..self
        }
    }
}

/// What the rows share while they are drawn.
struct Rows {
    theme: Theme,
    handles: Rc<Vec<FocusHandle>>,
    /// The level of each row.
    levels: Rc<Vec<usize>>,
    on_go: Option<Pressed>,
    on_fold: Option<Pressed>,
}

impl Rows {
    fn row(&self, at: usize, node: &Node, window: &Window) -> Option<Stateful<Div>> {
        let theme = &self.theme;
        let c = theme.colors;
        let focus = self.handles.get(at)?;
        let ringed = is_ringed(focus, Look::Live, window);
        let ink = if node.here || node.leads || node.data {
            c.text
        } else {
            c.text_secondary
        };
        let mark = match node.tone {
            Tone::Neutral if node.here => c.accent,
            Tone::Neutral => c.text_muted,
            tone => tone.colors(&c).0,
        };
        let pressed = if node.open.is_some() {
            self.on_fold.clone()
        } else {
            self.on_go.clone().filter(|_| node.leads)
        };
        let step_type = if node.data {
            Type::MonoSmall
        } else {
            Type::Small
        };
        // A line for each item that holds this one, under the middle of its icon.
        let lines = (0..node.level).map(|_| {
            div()
                .flex_none()
                .w(px(theme.shell.indent))
                .h_full()
                .flex()
                .justify_center()
                .child(div().w(theme.hairline).h_full().bg(c.border))
        });
        Some(
            div()
                .id(node.id.clone())
                .semantics(Role::TreeItem, spoken(&node.label), States::default())
                .when_some(node.detail.clone(), |el, detail| el.described(detail))
                .aria_level(node.level.saturating_add(1))
                .aria_position_in_set(at.saturating_add(1))
                .aria_size_of_set(self.handles.len())
                .aria_selected(node.here)
                .when_some(node.open, gpui::StatefulInteractiveElement::aria_expanded)
                .track_focus(focus)
                .relative()
                .w_full()
                .h(theme.row_side)
                .flex()
                .items_center()
                .px(theme.space.s)
                .rounded(theme.radius_row)
                .when(node.here, |el| el.bg(c.selected))
                .children(lines)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(theme.space.s)
                        .child(node.icon.draw(theme.icon_s, mark))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .typeset(step_type, theme)
                                .text_color(ink)
                                .child(inert(&node.label)),
                        )
                        .children(node.detail.as_ref().map(|detail| {
                            div()
                                .flex_none()
                                .typeset(Type::Caption, theme)
                                .text_color(c.text_muted)
                                .child(inert(detail))
                        }))
                        .children(node.open.map(|open| {
                            let icon = if open {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            };
                            icon.draw(theme.icon_xs, c.text_muted)
                        })),
                )
                .on_key_down(self.keys(at, node))
                .when_some(pressed, |el, pressed| {
                    let id = node.id.clone();
                    el.cursor_pointer()
                        .when(!node.here, |el| el.hover(move |style| style.bg(c.hover)))
                        .active(move |style| style.bg(c.pressed))
                        .on_click(move |_, window, cx| pressed(&id, window, cx))
                })
                .when(ringed, |el| el.child(inner_ring(theme, theme.radius_row))),
        )
    }

    fn keys(
        &self,
        at: usize,
        node: &Node,
    ) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
        let (handles, levels) = (self.handles.clone(), self.levels.clone());
        let (id, level, open) = (node.id.clone(), node.level, node.open);
        let fold = self.on_fold.clone();
        move |event, window, cx| {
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
                    levels.get(inner).filter(|of| **of > level).map(|_| inner)
                }
                ("left", _) => (0..at)
                    .rev()
                    .find(|before| levels.get(*before).is_some_and(|of| *of < level)),
                // Up and Down stop at the ends, as in a list.
                ("up", _) if at == 0 => None,
                ("down", _) if at.saturating_add(1) == handles.len() => None,
                _ => step(key, at, handles.len(), Some(false)),
            };
            if let Some(handle) = next.and_then(|next| handles.get(next)) {
                cx.stop_propagation();
                window.focus(handle, cx);
            }
        }
    }
}

impl RenderOnce for Tree {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let nodes: Vec<&Node> = self
            .sections
            .iter()
            .flat_map(|section| &section.nodes)
            .collect();
        let handles: Vec<FocusHandle> = nodes
            .iter()
            .map(|node| {
                let id = ElementId::from((self.id.clone(), node.id.clone()));
                kept_focus(&id, false, window, cx)
            })
            .collect();
        let current = handles
            .iter()
            .position(|handle| handle.is_focused(window))
            .or_else(|| nodes.iter().position(|node| node.here))
            .unwrap_or(0);
        let handles = handles
            .into_iter()
            .enumerate()
            .map(|(at, handle)| handle.tab_stop(at == current))
            .collect();
        let rows = Rows {
            theme,
            handles: Rc::new(handles),
            levels: Rc::new(nodes.iter().map(|node| node.level).collect()),
            on_go: self.on_go.clone(),
            on_fold: self.on_fold.clone(),
        };
        let mut at = 0_usize;
        let mut sections = Vec::new();
        for (place, section) in self.sections.iter().enumerate() {
            let mut drawn = Vec::new();
            for node in &section.nodes {
                drawn.extend(rows.row(at, node, window));
                at = at.saturating_add(1);
            }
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
                    .children(drawn),
            );
        }
        div()
            .id(self.id)
            .semantics(Role::Tree, spoken(&self.name), States::default())
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.l)
            .children(sections)
    }
}
