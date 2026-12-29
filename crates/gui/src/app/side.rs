//! The sidebar (the navigator of spec 006): a filter, and the tree of the connection the
//! workspace shows. From the Expanded class up it stands beside the workspace. In Medium it is a
//! drawer over it, and in Compact a page of its own.

use std::collections::HashMap;
use std::rc::Rc;

use firecraft_engine::connections::view::{ConnectionView, MethodName, ServiceName};
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::emulators::{running_word, service_name as emulator_name};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::shell::{Region, Which, overlays};
use firecraft_ui_core::tokens::shape::{HALF, SPLITTER_STEP, SPLITTER_STEP_LARGE};
use firecraft_ui_core::tokens::shell::SIDE_MAX_SHARE;
use gpui::prelude::*;
use gpui::{
    Context, Div, DragMoveEvent, Empty, FocusHandle, KeyDownEvent, MouseButton, Orientation, Role,
    ScrollHandle, Stateful, Window, div, px,
};

use super::AppView;
use super::firestore::navigator::Meaning;
use super::offers::Offer;
use super::overview::{outcome_word, service_icon, service_name};
use super::parts::{region, say, tone};
use crate::components::button::{Button, Kind};
use crate::components::popup::{Opener, walk_past};
use crate::components::scroll::ScrollArea;
use crate::components::tree::{Focused, Node, Section, Tree};
use crate::components::{inner_ring, is_ringed};
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// What is dragged when the sidebar's edge is.
struct Edge;

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The services of a connection besides Firestore, with how each answered last: not while the
/// connection is not ready, when that may be the opposite of what is so now (UX-361).
fn services(view: &ConnectionView) -> Vec<Node> {
    if view.method == MethodName::Emulator {
        return view
            .emulators
            .iter()
            .enumerate()
            .filter(|(_, emulator)| emulator.service != ServiceName::Firestore)
            .map(|(at, emulator)| {
                let (status, word) = running_word(emulator.running);
                Node::new(
                    format!("emulator-{at}"),
                    emulator_name(emulator.service),
                    Icon::Laptop,
                )
                .tone(tone(status))
                .detail(word)
            })
            .collect();
    }
    let Some(last) = &view.last_test else {
        return Vec::new();
    };
    let is_ready = connections::said(view).is_none();
    last.test
        .services
        .iter()
        .enumerate()
        .filter(|(_, service)| service.service != ServiceName::Firestore)
        .map(|(at, service)| {
            let (status, word) = outcome_word(service.outcome);
            let node = Node::new(
                format!("service-{at}"),
                service_name(service.service),
                service_icon(service.service),
            );
            if is_ready {
                node.tone(tone(status)).detail(word)
            } else {
                node
            }
        })
        .collect()
}

/// What the tree of the sidebar shows. It is gathered when the state or the filter changes, and
/// kept while the view is drawn.
#[derive(Default)]
pub(super) struct Side {
    sections: Rc<[Section]>,
    meaning: Meaning,
    /// Something is typed in the filter.
    filtered: bool,
    /// See [`Fitting::more_elsewhere`](super::firestore::navigator::Fitting::more_elsewhere).
    more_elsewhere: bool,
    /// More could be loaded somewhere in the tree.
    more: bool,
    scroll: ScrollHandle,
    /// The item that has the focus.
    focused: Focused,
}

/// Where the focus goes once the sidebar that has it is not drawn as it was (UX-121).
#[derive(Default)]
pub(super) struct Leaving {
    /// What had the focus when the drawer or the page was opened.
    opener: Opener,
    /// The layout the window had when it was drawn last.
    class: Option<LayoutClass>,
    /// The layout the sidebar was drawn in last, when it was.
    drawn: Option<LayoutClass>,
    /// It has the focus, or had it when something was opened over it that gives the focus back.
    held: bool,
    /// Something lay over the view when it was drawn last.
    covered: bool,
    /// It had the focus, and is now drawn in another way or not at all.
    leaves: bool,
}

impl AppView {
    /// Gathers what the sidebar shows of the connection the workspace shows.
    pub(super) fn sync_side(&mut self, cx: &mut Context<Self>) {
        let typed = self.filter.read(cx).value().trim().to_lowercase();
        let kept = (self.side.scroll.clone(), self.side.focused.clone());
        self.side = match self.front.shown() {
            Some(view) => self.side_of(view, &typed),
            None => Side::default(),
        };
        (self.side.scroll, self.side.focused) = kept;
    }

    /// The item of the sidebar that has the focus.
    pub(super) fn focused_item(&self) -> Option<gpui::SharedString> {
        self.side.focused.borrow().clone()
    }

    /// What the menu of the item `id` offers, and its name, for the palette.
    pub(super) fn side_offers(&self, id: &gpui::SharedString) -> Option<(String, Vec<Offer>)> {
        self.item_offers(&self.side.meaning, id)
    }

    fn side_of(&self, view: &ConnectionView, typed: &str) -> Side {
        let fits = |label: &str| typed.is_empty() || label.to_lowercase().contains(typed);
        let overview = tr!("Overview");
        // The result of several targets is of no single place in the tree.
        let result = self.tab_in_front().is_some_and(|tab| self.is_result(tab));
        let mut sections = Vec::new();
        if fits(&overview) {
            sections.push(Section {
                label: view.project_id.clone().into(),
                nodes: vec![
                    Node::new("overview", overview, Icon::Info)
                        .here(self.front.firestore_tab().is_none() && !result)
                        .leads(),
                ],
            });
        }
        let fitting = self.firestore_nodes(view, typed);
        let mut nodes = fitting.nodes;
        nodes.extend(services(view).into_iter().filter(|node| fits(node.label())));
        if !nodes.is_empty() {
            sections.push(Section {
                label: tr!("Services").into(),
                nodes,
            });
        }
        let saved = self.saved_nodes(view, typed);
        if !saved.nodes.is_empty() {
            sections.push(Section {
                label: tr!("Saved queries").into(),
                nodes: saved.nodes,
            });
        }
        let mut meaning = HashMap::clone(&fitting.meaning);
        meaning.extend(HashMap::clone(&saved.meaning));
        Side {
            sections: sections.into(),
            meaning: Rc::new(meaning),
            filtered: !typed.is_empty(),
            more_elsewhere: fitting.more_elsewhere,
            more: fitting.more,
            ..Side::default()
        }
    }

    /// Opens or closes the sidebar. Home has none. Over the workspace or in its place it takes the
    /// focus when it is opened with the keyboard. [`Self::leave_side`] gives it back.
    pub(super) fn toggle_navigator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.front.shown().is_none() {
            return;
        }
        let opener = Opener::remember(window, cx);
        self.perform(Action::ToggleNavigator, window, cx);
        self.keep_panels(cx);
        let open = self.front.sides.get(self.class).navigator.open;
        if open && overlays(self.class) {
            self.leaving.opener = opener;
            // What the drawer covers keeps no focus: its keys would act unseen.
            let covers = self.handles.workspace.contains_focused(window, cx);
            if covers || window.last_input_was_keyboard() {
                window.focus(&self.handles.close_side, cx);
            }
        }
    }

    /// Notes, before the view is drawn, whether the sidebar has the focus and what is drawn of it
    /// changes: by a press, or because the window has another layout. One over the workspace or in
    /// its place closes with the layout it was opened in: it does not come back over what has the
    /// focus by then.
    pub(super) fn note_side(&mut self, window: &Window, cx: &mut Context<Self>) {
        let before = self.leaving.class.replace(self.class);
        if let Some(before) = before.filter(|before| *before != self.class && overlays(*before))
            && self.front.sides.get(before).navigator.open
        {
            self.front.close_sides(before);
            self.keep_panels(cx);
        }
        let shown = self.front.shown().is_some();
        let open = self.front.sides.get(self.class).navigator.open;
        let drawn = (shown && open).then_some(self.class);
        let covered = self.is_covered();
        let handles = &self.handles;
        let is_in = |focus: &FocusHandle| {
            handles.side.contains(focus, window) || *focus == handles.splitter
        };
        let has = window.focused(cx).is_some_and(|focus| is_in(&focus));
        // The last frame does not tell what had the focus when something was opened since.
        let opener = Opener::remembered_last(window, cx).map(|focus| is_in(&focus));
        // What lies over it gives the focus back later, to a control that is not drawn any more.
        let is_lost = |focus: FocusHandle| !focus.is_rendered(window);
        let owed = self.leaving.leaves && (covered || window.focused(cx).is_some_and(is_lost));
        let leaving = &mut self.leaving;
        leaving.held = match opener {
            _ if !covered => has,
            // What opens over something else gives the focus back to that.
            Some(is_in) => is_in || (leaving.covered && leaving.held),
            None => leaving.held,
        };
        leaving.covered = covered;
        leaving.leaves = shown && (owed || (leaving.held && drawn != leaving.drawn));
        leaving.drawn = drawn;
        if !leaving.leaves && !drawn.is_some_and(overlays) {
            leaving.opener = Opener::default();
        }
    }

    /// Moves a focus that went with the sidebar to what opened it, or to its button when that is
    /// not drawn. So does a page that takes the place of what had the focus. Returns whether it was
    /// so.
    pub(super) fn leave_side(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_covered() {
            return false;
        }
        // It is read and not taken: `note_side` ends it once the focus is on something that is drawn.
        let leaves = self.leaving.leaves;
        let is_page = self.leaving.drawn == Some(LayoutClass::Compact);
        if !(leaves || is_page) {
            return false;
        }
        if leaves && self.leaving.opener.is_drawn(window) {
            self.leaving.opener.give_back(window, cx);
        } else {
            window.focus(&self.handles.toggle, cx);
        }
        true
    }

    /// Whether the sidebar lies over a part of the workspace.
    pub(super) fn side_covers(&self) -> bool {
        self.leaving.drawn == Some(LayoutClass::Medium)
    }

    /// Whether the sidebar is drawn over the workspace or in its place, with nothing over it.
    fn side_is_over(&self) -> bool {
        self.leaving.drawn.is_some_and(overlays) && !self.is_covered()
    }

    /// The keys of a sidebar over the workspace, wherever the focus is: Escape closes it, and Tab
    /// goes to nothing that it covers (UX-121).
    pub(super) fn side_keys(&self, app: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let app = app.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            let escape = event.keystroke.key == "escape" && !event.keystroke.modifiers.modified();
            if escape && !event.is_held && this.side_is_over() {
                cx.stop_propagation();
                this.toggle_navigator(window, cx);
            }
        }));
        if !self.side_covers() {
            return app;
        }
        app.on_action(cx.listener(|this, _: &keys::FocusNext, window, cx| {
            this.walk_side(true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &keys::FocusPrevious, window, cx| {
            this.walk_side(false, window, cx);
        }))
    }

    fn walk_side(&self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_is_over() {
            walk_past(&self.handles.workspace, forward, window, cx);
        } else {
            cx.propagate();
        }
    }

    /// How wide the sidebar is drawn: as the user left it, within what the window allows.
    pub(super) fn side_width(&self, theme: &Theme, window: &Window) -> f32 {
        let wanted = self.front.sides.get(self.class).navigator.width * theme.scale;
        let least = theme.shell.side_min;
        wanted.clamp(least, Self::widest_side(theme, window))
    }

    fn widest_side(theme: &Theme, window: &Window) -> f32 {
        (f32::from(window.viewport_size().width) * SIDE_MAX_SHARE).max(theme.shell.side_min)
    }

    fn set_side_width(&mut self, width: f32, window: &Window, cx: &mut Context<Self>) {
        let theme = Theme::of(cx);
        let width = width.clamp(theme.shell.side_min, Self::widest_side(&theme, window));
        self.front
            .set_side_width(self.class, Which::Navigator, width / theme.scale);
        cx.notify();
    }

    /// The edge between the sidebar and the workspace, moved by dragging and with the keys.
    pub(super) fn splitter(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let now = self.side_width(theme, window);
        let [least, most] = [theme.shell.side_min, Self::widest_side(theme, window)];
        let focus = self.handles.splitter.clone().tab_stop(true);
        let ringed = is_ringed(&focus, crate::components::Look::Live, window);
        let step = SPLITTER_STEP * theme.scale;
        let large = SPLITTER_STEP_LARGE * theme.scale;
        div()
            .id("navigator-width")
            .semantics(Role::Splitter, tr!("Navigator width"), States::default())
            .aria_orientation(Orientation::Vertical)
            .aria_numeric_value(f64::from(now))
            .aria_min_numeric_value(f64::from(least))
            .aria_max_numeric_value(f64::from(most))
            .track_focus(&focus)
            .relative()
            .flex_none()
            .h_full()
            .w(px(theme.shell.splitter))
            .ml(px(-theme.shell.splitter * HALF))
            .mr(px(-theme.shell.splitter * HALF))
            .cursor_col_resize()
            .group("edge")
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(theme.shell.splitter * HALF))
                    .w(theme.hairline)
                    .bg(c.border)
                    .group_hover("edge", move |style| style.bg(c.accent)),
            )
            .on_drag(Edge, |_, _, _, cx| cx.new(|_| Edge))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Edge>, window, cx| {
                    this.edge_dragged = true;
                    this.set_side_width(f32::from(event.event.position.x), window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let by = if event.keystroke.modifiers.shift {
                    large
                } else {
                    step
                };
                let width = match event.keystroke.key.as_str() {
                    "left" => now - by,
                    "right" => now + by,
                    "home" => least,
                    "end" => most,
                    _ => return,
                };
                cx.stop_propagation();
                this.set_side_width(width, window, cx);
                this.keep_panels(cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_edge_go(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_edge_go(cx)),
            )
            .when(ringed, |el| el.child(inner_ring(theme, theme.radius_row)))
    }

    pub(super) fn navigator(
        &self,
        view: &ConnectionView,
        theme: &Theme,
        width: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let close = |button: Button| {
            button
                .focus(self.handles.close_side.clone())
                .on_click(cx.listener(|this, _, window, cx| this.toggle_navigator(window, cx)))
        };
        let back = (self.class == LayoutClass::Compact).then(|| {
            close(
                Button::new("back", tr!("Back"))
                    .icon(Icon::ChevronLeft)
                    .kind(Kind::Quiet),
            )
        });
        let shut = (self.class == LayoutClass::Medium)
            .then(|| close(Button::icon_only("close", Icon::X, tr!("Close navigator"))));
        region("navigator", Region::Navigator, Role::Navigation)
            .track_focus(&self.handles.side)
            .flex_none()
            .w(width)
            .h_full()
            .flex()
            .flex_col()
            .bg(c.surface)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme.space.xs)
                    .p(theme.space.s)
                    .children(back)
                    .child(div().flex_1().min_w_0().child(self.filter.clone()))
                    .children(shut),
            )
            .child(
                ScrollArea::new(
                    "navigator-scroll",
                    [tr!("Navigator").into(), tr!("Navigator, across").into()],
                    self.side_tree(view, theme, cx),
                )
                .handle(self.side.scroll.clone())
                .down_only(),
            )
    }

    fn side_tree(&self, view: &ConnectionView, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let side = &self.side;
        let note = |text: &str| say(text, Type::Caption, c.text_muted, theme).px(theme.space.s);
        let part = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.l)
            .px(theme.space.s)
            .pt(theme.space.xs)
            .pb(theme.space.l);
        let elsewhere = side.more_elsewhere.then(|| {
            note(&tr!(
                "Only what is loaded is searched. There is more below items that do not match."
            ))
        });
        if side.sections.is_empty() {
            return part
                .child(note(&tr!("Nothing matches among what is loaded.")))
                .children(elsewhere);
        }
        let id = view.id.clone();
        let (go, beside, peek, fold, menu) = (
            side.meaning.clone(),
            side.meaning.clone(),
            side.meaning.clone(),
            side.meaning.clone(),
            side.meaning.clone(),
        );
        let asked = cx.entity().downgrade();
        part.child(
            Tree::new(
                "side-tree",
                tr!("What the connection holds"),
                side.sections.clone(),
            )
            .scrolled_by(side.scroll.clone())
            .tells(side.focused.clone())
            .kept_in(self.handles.items.clone())
            .described(if side.more {
                tr!("More may exist than is loaded here.")
            } else {
                tr!("What is open is loaded in full.")
            })
            .on_go(
                cx.listener(move |this, item: &gpui::SharedString, window, cx| {
                    if item == "overview" {
                        this.perform(Action::OpenConnection(id.clone()), window, cx);
                    } else {
                        this.press_item(&go, item, window, cx);
                    }
                }),
            )
            .on_go_beside(
                cx.listener(move |this, item: &gpui::SharedString, window, cx| {
                    this.press_item_beside(&beside, item, window, cx);
                }),
            )
            .on_peek(
                cx.listener(move |this, item: &gpui::SharedString, window, cx| {
                    this.peek_item(&peek, item, window, cx);
                }),
            )
            .on_fold(
                cx.listener(move |this, item: &gpui::SharedString, window, cx| {
                    this.fold_item(&fold, item, window, cx);
                }),
            )
            .on_menu(move |item, at, window, cx| {
                let _ = asked.update(cx, |this, cx| {
                    this.item_menu(&menu, item, at, window, cx);
                });
            }),
        )
        .children(elsewhere)
        .when(!side.filtered, |el| {
            el.child(note(&tr!(
                "Browsing users, files and the Realtime Database comes in a later version of \
                 FireCraft."
            )))
        })
    }

    /// The sidebar over the workspace, with what is outside it closing it.
    pub(super) fn drawer(
        &self,
        view: &ConnectionView,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = theme.colors;
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .left_0()
            .flex()
            .occlude()
            .bg(c.backdrop)
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .flex()
                    .shadow(theme.dialog_shadow())
                    .child(self.navigator(view, theme, px(self.side_width(theme, window)), cx))
                    .child(self.splitter(theme, window, cx)),
            )
            .child(
                div()
                    .id("outside-navigator")
                    .flex_1()
                    .h_full()
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_navigator(window, cx))),
            )
    }
}
