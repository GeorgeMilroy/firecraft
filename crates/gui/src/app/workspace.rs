//! The workspace with its tabs and its panes (UX-020 to UX-024, UX-305 to UX-310). Which tab is
//! where, and which pane has the focus, is in the state; here is how they are drawn, moved with
//! the pointer and reached with the keyboard.
//!
//! While the panes do not fit, one of them is shown under one strip that lists the tabs of all.
//! Only what a pane in view shows is drawn and brought up to date.

use std::cell::Cell;
use std::collections::HashMap;

use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections::{self, Mixed};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::editing::{colour_place, with_colour};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::tabs::Opens;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::settings::Section;
use firecraft_ui_core::app::shell::Destination;
use firecraft_ui_core::app::workspace::model::{
    Area, Direction, KindId, PaneId, SplitId, Splitter, Tab, TabId,
};
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::tokens::shape::{HALF, SPLITTER_STEP, SPLITTER_STEP_LARGE};
use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, Div, DragMoveEvent, Empty, FocusHandle, KeyDownEvent, Orientation,
    Pixels, Role, ScrollHandle, SharedString, Stateful, Subscription, Window, canvas, div, point,
    px, relative,
};

use super::firestore::navigator;
use super::offers::{Deed, Offer};
use super::parts::{banner, empty, plus, tone};
use super::{AppView, areas, switcher};
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Dragged, Item};
use crate::components::menu::Place;
use crate::components::scroll::ScrollArea;
use crate::components::tag::Tone;
use crate::components::{Elapsed, Look, focus_of, from_now, inner_ring, is_ringed};
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::theme::Theme;

/// What is dragged when the edge between two panes is.
struct Edge(SplitId);

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// What the view keeps for a strip of tabs.
#[derive(Default)]
struct Strip {
    /// Where it was drawn, for a menu asked for with the keyboard.
    bounds: Bounds<Pixels>,
    scroll: ScrollHandle,
    /// Its tabs did not fit when it was drawn last.
    overflows: bool,
}

/// What the view keeps for a pane.
struct Kept {
    /// The pane as a whole, which has the focus while nothing in it has.
    focus: FocusHandle,
    /// What had the focus when the user left it for another pane.
    last: Option<FocusHandle>,
    strip: Strip,
    _entered: Subscription,
}

/// See the module documentation.
#[derive(Default)]
pub(super) struct Panes {
    kept: HashMap<PaneId, Kept>,
    /// The strip that lists the tabs of all panes.
    strip: Strip,
    /// The focus of each tab, which is the same in whichever strip it is drawn: the strip changes
    /// with the pane in use and with the width of the window.
    tabs: HashMap<TabId, FocusHandle>,
    /// Where the panes were drawn.
    place: Bounds<Pixels>,
    /// The pane that had the focus when the view was last brought in line.
    front: Option<PaneId>,
    /// The layout class of the tab that is being drawn.
    drawn: Cell<Option<LayoutClass>>,
    /// The tab that got the focus because another one was closed, since when, or since the last
    /// Delete that did nothing there, and what [`keys::others`] said then (UX-369).
    came_to: Option<(TabId, Elapsed, u64)>,
    /// Whether to drop what is not saved was asked when the view was brought in line last.
    asked: bool,
    /// A tab was closed by the answer to that.
    answered: bool,
}

impl Panes {
    fn strip(&self, pane: Option<PaneId>) -> Option<&Strip> {
        match pane {
            Some(pane) => self.kept.get(&pane).map(|kept| &kept.strip),
            None => Some(&self.strip),
        }
    }

    fn strip_mut(&mut self, pane: Option<PaneId>) -> Option<&mut Strip> {
        match pane {
            Some(pane) => self.kept.get_mut(&pane).map(|kept| &mut kept.strip),
            None => Some(&mut self.strip),
        }
    }
}

fn item_id(tab: TabId) -> SharedString {
    tab.raw().to_string().into()
}

/// The panes by their numbers, as the name of a splitter says them.
fn numbered(panes: &[PaneId], order: &[PaneId]) -> String {
    let numbers: Vec<String> = panes
        .iter()
        .filter_map(|pane| order.iter().position(|kept| kept == pane))
        .map(|at| at.saturating_add(1).to_string())
        .collect();
    match numbers.as_slice() {
        [one] => tr!("pane {number}", number = one.as_str()),
        more => tr!("panes {numbers}", numbers = more.join(", ")),
    }
}

impl AppView {
    // ----- what is kept -------------------------------------------------------------------------

    /// Whether the panes stand beside each other now.
    pub(super) fn is_split(&self) -> bool {
        self.front.destination == Destination::Overview
            && self.front.workspace.pane_count() > 1
            && !self.front.shows_one_pane(self.class)
    }

    /// The tab that the user works in, when its place is shown.
    pub(super) fn tab_in_front(&self) -> Option<TabId> {
        (self.front.destination == Destination::Overview)
            .then(|| self.front.workspace.focused_tab().map(Tab::id))
            .flatten()
    }

    /// The layout class for what `tab` shows: a narrow pane is laid out as a narrow window is.
    /// Whether what the bar of `tab` offers is in its menu alone, because the window is low and the
    /// tab narrow.
    pub(super) fn is_tight(&self, tab: TabId) -> bool {
        self.is_low && self.class_in(tab) == LayoutClass::Compact
    }

    pub(super) fn class_in(&self, tab: TabId) -> LayoutClass {
        if !self.is_split() {
            return self.class;
        }
        let pane = self.front.workspace.locate(tab).map(|(pane, _)| pane);
        let arranged = self.front.workspace.arrange(self.front.workspace_area());
        let area = arranged.panes.iter().find(|(id, _)| Some(*id) == pane);
        match area {
            Some((_, area)) => LayoutClass::of_window(area.width, 1.0),
            None => self.class,
        }
    }

    /// As [`Self::class_in`], of the tab that is being drawn.
    pub(super) fn drawn_class(&self) -> LayoutClass {
        self.workspace.drawn.get().unwrap_or(self.class)
    }

    /// Brings what is kept for the tabs and the panes in line with the state. When a tab that had
    /// the focus was closed, the tab that is shown now has it (UX-121).
    pub(super) fn sync_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut tabs = self.workspace.tabs.iter();
        let had = tabs.find(|(_, focus)| focus.is_focused(window));
        let had = had.map(|(tab, _)| *tab);
        let before: Vec<TabId> = self.workspace.tabs.keys().copied().collect();
        self.follow_panes(window, cx);
        let is_closed = |tab: &TabId| !self.workspace.tabs.contains_key(tab);
        let closed = before.iter().any(is_closed);
        let asks = self.front.leaving().is_some();
        let asked = std::mem::replace(&mut self.workspace.asked, asks);
        self.workspace.answered |= closed && asked && !asks;
        if had.as_ref().is_some_and(is_closed) {
            self.focus_shown_tab(window, cx);
        }
    }

    /// After a tab was closed by an answer, the focus is on the one that is shown now, and not
    /// where it was before the question, which went with the tab.
    pub(super) fn leave_answered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What is asked next keeps the focus until it is answered, too.
        if self.is_covered() || !std::mem::take(&mut self.workspace.answered) {
            return;
        }
        if self.front.destination == Destination::Overview {
            self.forget_editor();
            self.focus_shown_tab(window, cx);
        }
    }

    fn focus_shown_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.front.workspace.focused_tab().map(Tab::id);
        let Some((tab, focus)) = shown.and_then(|tab| Some((tab, self.workspace.tabs.get(&tab)?)))
        else {
            return;
        };
        window.focus(focus, cx);
        self.workspace.came_to = Some((tab, from_now(cx), keys::others(cx)));
    }

    /// Closes `tab` by its cross, the middle button or Delete. A quick second Delete was meant for
    /// the tab that is gone, not for the one that has the focus now, unless something else was
    /// pressed in between (UX-369).
    fn close_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let settles = Theme::of(cx).dialog_settles;
        let came = (self.workspace.came_to.as_ref()).is_some_and(|(to, ago, others)| {
            *to == tab && *others == keys::others(cx) && ago(cx) < settles
        });
        if came && window.last_input_was_keyboard() {
            self.workspace.came_to = Some((tab, from_now(cx), keys::others(cx)));
            return;
        }
        self.perform(Action::CloseTab(tab), window, cx);
    }

    /// Moves the keyboard's focus into the pane that the user went to, too.
    fn follow_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<TabId> = self
            .front
            .workspace
            .tabs()
            .iter()
            .map(|it| it.id())
            .collect();
        self.workspace.tabs.retain(|tab, _| open.contains(tab));
        for tab in open {
            let focus = self.workspace.tabs.entry(tab);
            focus.or_insert_with(|| cx.focus_handle());
        }
        let order = self.front.workspace.pane_order();
        self.workspace.kept.retain(|pane, _| order.contains(pane));
        for pane in order {
            if self.workspace.kept.contains_key(&pane) {
                continue;
            }
            let focus = cx.focus_handle();
            // Whatever way the focus comes into a pane, that pane is the one in use.
            let entered = cx.on_focus_in(&focus, window, move |this, window, cx| {
                this.enter_pane(pane, window, cx);
            });
            let kept = Kept {
                focus,
                last: None,
                strip: Strip::default(),
                _entered: entered,
            };
            self.workspace.kept.insert(pane, kept);
        }
        let now = self.front.workspace.focused_pane();
        // A pane alone is not named apart from the workspace, and what has no name keeps no focus
        // (UX-120): each has it in place of the other when the window becomes too narrow for two, or
        // wide enough again.
        let of_pane = self.workspace.kept.get(&now).map(|kept| &kept.focus);
        let of_all = &self.handles.workspace;
        if let Some(of_pane) = of_pane {
            let (from, to) = if self.is_split() {
                (of_all, of_pane)
            } else {
                (of_pane, of_all)
            };
            if from.is_focused(window) {
                window.focus(&to.clone(), cx);
            }
        }
        let before = self.workspace.front.replace(now);
        if before == Some(now) || !self.is_split() {
            return;
        }
        if let Some(left) = before.and_then(|before| self.workspace.kept.get_mut(&before)) {
            left.last = window
                .focused(cx)
                .filter(|_| left.focus.contains_focused(window, cx));
        }
        if let Some(kept) = self.workspace.kept.get(&now)
            && !kept.focus.contains_focused(window, cx)
            && !self.is_covered()
        {
            let focus = kept.last.as_ref().unwrap_or(&kept.focus);
            window.focus(focus, cx);
        }
    }

    fn enter_pane(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_split() && self.front.workspace.focused_pane() != pane {
            self.perform(Action::ShowPane(pane), window, cx);
        }
    }

    /// Where the focus goes when what had it is gone.
    pub(super) fn focus_workspace(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(self.workspace_focus(), cx);
    }

    /// What has the focus while nothing in the pane in use has it.
    pub(super) fn workspace_focus(&self) -> &FocusHandle {
        let pane = self.front.workspace.focused_pane();
        let kept = self.workspace.kept.get(&pane).filter(|_| self.is_split());
        kept.map_or(&self.handles.workspace, |kept| &kept.focus)
    }

    /// Opens what the state asks the view to open.
    pub(super) fn open_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.front.take_opens() {
            Some(Opens::Connections) => self.open_connections(window, cx),
            Some(Opens::Databases) => self.open_picker_for_tab(window, cx),
            Some(Opens::Path) => self.open_going(window, cx),
            None => {}
        }
    }

    fn measure_panes(&mut self, place: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let resized = self.workspace.place.size != place.size;
        self.workspace.place = place;
        if !resized {
            return;
        }
        let scale = Theme::of(cx).scale;
        let size = place.size;
        self.front.set_workspace_area(Area::new(
            0.0,
            0.0,
            f32::from(size.width) / scale,
            f32::from(size.height) / scale,
        ));
        // It is told while the window is drawn: what follows from it comes after that.
        cx.defer_in(window, |this, window, cx| this.settle(window, cx));
    }

    // ----- drawing ------------------------------------------------------------------------------

    /// The tabs of the place that is shown, in one pane or in several.
    pub(super) fn panes(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let measured = cx.entity();
        let place = div().relative().flex_1().min_h_0().w_full().child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    measured.update(cx, |this, cx| this.measure_panes(bounds, window, cx));
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
        if !self.is_split() {
            let shown = self.tab_in_front();
            let content = shown.map(|tab| self.tab_content(tab, theme, window, cx));
            let pane = self.front.workspace.focused_pane();
            // It is the pane that it is beside others too, so that what is in it keeps the focus
            // when the window becomes too narrow for them, or wide enough again (UX-040).
            return place
                .child(
                    div()
                        .id(("pane", pane.raw()))
                        .when_some(self.workspace.kept.get(&pane), |el, kept| {
                            el.track_focus(&kept.focus)
                        })
                        .size_full()
                        .flex()
                        .flex_col()
                        .children(self.tab_strip(None, theme, cx))
                        .children(content),
                )
                .into_any_element();
        }
        let area = self.front.workspace_area();
        let arranged = self.front.workspace.arrange(area);
        let count = arranged.panes.len();
        let mut place = place;
        for (at, (pane, area_of)) in arranged.panes.iter().enumerate() {
            let drawn = self.pane_frame(*pane, (at, count), theme, window, cx);
            place = place.child(
                drawn
                    .absolute()
                    .left(relative(area_of.x / area.width))
                    .top(relative(area_of.y / area.height))
                    .w(relative(area_of.width / area.width))
                    .h(relative(area_of.height / area.height)),
            );
        }
        let order = self.front.workspace.pane_order();
        for splitter in &arranged.splitters {
            place = place.child(self.pane_splitter(splitter, &order, theme, window, cx));
        }
        place.into_any_element()
    }

    fn pane_frame(
        &self,
        pane: PaneId,
        (at, count): (usize, usize),
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let front = self.front.workspace.focused_pane() == pane;
        let shown = self.front.workspace.pane(pane).and_then(|it| it.focused());
        let content = shown.map(|tab| self.tab_content(tab, theme, window, cx));
        let name = tr!(
            "Pane {number} of {all}",
            number = at.saturating_add(1),
            all = count
        );
        div()
            .id(("pane", pane.raw()))
            .semantics(Role::Group, name, States::default())
            .when(front, |el| {
                el.described(tr!("The pane in use: the bars and the shortcuts are about it."))
            })
            .when_some(self.workspace.kept.get(&pane), |el, kept| {
                el.track_focus(&kept.focus)
            })
            // Before what is pressed in it acts, so that this is on the pane it is in.
            .capture_any_mouse_down(cx.listener(move |this, _, window, cx| {
                this.enter_pane(pane, window, cx);
            }))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(c.canvas)
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .h(theme.ring)
                    .bg(if front { c.accent } else { c.surface }),
            )
            .children(self.tab_strip(Some(pane), theme, cx))
            .children(content)
    }

    /// The edge between two parts, moved by dragging and with the keys (UX-022).
    fn pane_splitter(
        &self,
        splitter: &Splitter,
        order: &[PaneId],
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let area = self.front.workspace_area();
        let split = splitter.split;
        let across = splitter.direction == Direction::Right;
        let (now, least, most) = (splitter.position, splitter.min, splitter.max);
        let total = splitter.total;
        let id = gpui::ElementId::from(("between-panes", split.raw()));
        let focus = focus_of(&id, window, cx);
        let ringed = is_ringed(&focus, Look::Live, window);
        let name = tr!(
            "Between {first} and {second}",
            first = numbered(&splitter.first, order),
            second = numbered(&splitter.second, order)
        );
        let line = splitter.line;
        let start = if across { line.x } else { line.y } - now;
        let scale = theme.scale;
        let wide = theme.shell.splitter;
        let element = div()
            .id(id)
            .semantics(Role::Splitter, name, States::default())
            .aria_orientation(if across {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            })
            .aria_numeric_value(f64::from(now.round()))
            .aria_min_numeric_value(f64::from(least.round()))
            .aria_max_numeric_value(f64::from(most.round()))
            .track_focus(&focus)
            .absolute()
            .left(relative(line.x / area.width))
            .top(relative(line.y / area.height))
            .group("edge");
        let line_of = div()
            .absolute()
            .bg(c.border)
            .group_hover("edge", move |style| style.bg(c.accent));
        let element = if across {
            element
                .h(relative(line.height / area.height))
                .w(px(wide))
                .ml(px(-wide * HALF))
                .cursor_col_resize()
                .child(
                    line_of
                        .top_0()
                        .bottom_0()
                        .left(px(wide * HALF))
                        .w(theme.hairline),
                )
        } else {
            element
                .w(relative(line.width / area.width))
                .h(px(wide))
                .mt(px(-wide * HALF))
                .cursor_row_resize()
                .child(
                    line_of
                        .left_0()
                        .right_0()
                        // Over the upper pane, so that the accent of the lower one stays whole.
                        .top(px(wide * HALF - f32::from(theme.hairline)))
                        .h(theme.hairline),
                )
        };
        element
            .on_drag(Edge(split), |edge, _, _, cx| {
                let split = edge.0;
                cx.new(|_| Edge(split))
            })
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Edge>, _, cx| {
                    if event.drag(cx).0 != split {
                        return;
                    }
                    let (at, place) = (event.event.position, this.workspace.place.origin);
                    let along = if across {
                        f32::from(at.x) - f32::from(place.x)
                    } else {
                        f32::from(at.y) - f32::from(place.y)
                    };
                    let to = (along / scale - start).clamp(least, most);
                    this.front.set_split(split, to / total);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let by = if event.keystroke.modifiers.shift {
                    SPLITTER_STEP_LARGE
                } else {
                    SPLITTER_STEP
                };
                let to = match (event.keystroke.key.as_str(), across) {
                    ("left", true) | ("up", false) => now - by,
                    ("right", true) | ("down", false) => now + by,
                    ("home", _) => least,
                    ("end", _) => most,
                    _ => return,
                };
                cx.stop_propagation();
                this.front.set_split(split, to.clamp(least, most) / total);
                this.settle(window, cx);
            }))
            .when(ringed, |el| el.child(inner_ring(theme, theme.radius_row)))
    }

    /// What `tab` shows, below its strip.
    fn tab_content(
        &self,
        tab: TabId,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.workspace.drawn.set(Some(self.class_in(tab)));
        // Two panes may show the same place: what is in them is told apart by the tab.
        let content = div()
            .id(("tab", tab.raw()))
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col();
        // What is there stays in view under it, so that what was typed can be copied.
        let unread = self.front.unread(tab).map(|why| {
            let said = if self.is_result(tab) {
                let names = self.front.unread_names(tab).into_iter();
                let names = names.map(|name| name.unwrap_or_else(super::firestore::several::unread_connection));
                tr!(
                    "{names}: {why} What was loaded of these targets stays in view, and nothing is \
                     asked of them until they can be read again.",
                    names = connections::some_of(&names.collect::<Vec<_>>()),
                    why = why
                )
            } else {
                tr!(
                    "{why} What was loaded stays in view, and what you typed can be copied. Nothing \
                     can be read or saved with the connection until it can be read again.",
                    why = why
                )
            };
            let said = banner(
                "connection-unread",
                Status::Warning,
                &said,
                Vec::new(),
                theme,
            );
            div().flex_none().w_full().p(theme.space.s).child(said)
        });
        let place = self.front.workspace.tab(tab).map(|tab| &tab.visit().place);
        if place.is_some_and(|place| self.front.session.withholds(&place.connection)) {
            let said = empty(
                Icon::Info,
                &tr!("The connection of this tab cannot be read"),
                &tr!(
                    "What was saved for the connection is damaged, or of a later version. The tab \
                     is kept as it is, and works again once its connection can be read."
                ),
                None,
                theme,
            );
            return content.child(said).into_any_element();
        }
        let content = content.children(unread);
        if let Some(spot) = self.front.spot_of(tab) {
            return content
                .child(self.firestore_view(tab, &spot, theme, window, cx))
                .into_any_element();
        }
        if let Some(result) = self.result_view(tab, theme, cx) {
            return content.child(result).into_any_element();
        }
        let shown = match place {
            Some(place) if place.kind.is_overview() => {
                let id = place.connection.clone();
                self.overview(&id, theme, window, cx)
            }
            _ => empty(
                Icon::Info,
                &tr!("This version cannot show the tab"),
                &tr!(
                    "A later version of FireCraft saved it. It is kept as it is, and that version \
                     shows it again."
                ),
                None,
                theme,
            )
            .into_any_element(),
        };
        let side = if self.class_in(tab) == LayoutClass::Compact {
            theme.space.m
        } else {
            theme.space.xl
        };
        content
            .child(
                ScrollArea::new(
                    "tab-scroll",
                    [tr!("Workspace").into(), tr!("Workspace, across").into()],
                    div().w_full().flex().justify_center().child(
                        div()
                            .w_full()
                            .max_w(px(theme.widths.list))
                            .flex()
                            .flex_col()
                            .gap(theme.space.l)
                            .px(side)
                            .py(side)
                            .children(self.revoke_notice(theme, cx))
                            .child(shown),
                    ),
                )
                .beside_bar(side)
                .down_only(),
            )
            .into_any_element()
    }

    /// Why the tabs of the last time are not here.
    pub(super) fn session_notice(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let said = self.front.session.problem()?;
        if self.front.session.can_be_read_again() {
            let again = Button::new("read-tabs-again", tr!("Try again"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(Action::ReadTabsAgain, cx))
                .into_any_element();
            return Some(banner(
                "session",
                Status::Warning,
                &said,
                vec![again],
                theme,
            ));
        }
        let here = (self.settings.as_ref()).is_some_and(|page| page.section == Section::Data);
        let data = (!here).then(|| {
            Button::new("open-session-data", tr!("Open Settings, Data"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(Action::OpenSettings(Some(Section::Data)), cx))
                .into_any_element()
        });
        let data = data.into_iter().collect();
        Some(banner("session", Status::Warning, &said, data, theme))
    }

    // ----- the strip ----------------------------------------------------------------------------

    /// The tabs that the strip of `pane` lists, in order; with none, those of every pane, and
    /// first those of the pane in use (UX-022).
    fn tabs_on(&self, pane: Option<PaneId>) -> Vec<&Tab> {
        let workspace = &self.front.workspace;
        let of = |pane| workspace.pane(pane).map_or(&[][..], |pane| pane.tabs());
        let Some(pane) = pane else {
            let focused = workspace.focused_pane();
            let mut order = workspace.pane_order();
            order.sort_by_key(|pane| *pane != focused);
            return order.into_iter().flat_map(of).collect();
        };
        of(pane).iter().collect()
    }

    fn tab_item(&self, tab: &Tab) -> Item {
        let item = Item::new(item_id(tab.id()), self.front.tab_title(tab.id()));
        let id = &tab.visit().place.connection;
        let unread = self.front.connections.unread(id).is_some();
        let (item, mut detail) = if let Some(view) = self.front.connections.known(id) {
            let mixed = self.front.mixed(tab.id());
            let environment = mixed
                .as_ref()
                .map_or_else(|| connections::environment(view), Mixed::environment);
            let mut detail = self.tab_detail(tab, view, mixed.as_ref());
            // That of a result of several says itself how many of them.
            if unread && mixed.is_none() {
                detail = tr!("{name} · its connection cannot be read", name = detail);
            }
            // A result of several connections has the colour of none (CON-112).
            let colour = view.colour.filter(|_| mixed.is_none());
            detail = with_colour(detail, colour);
            let item = item
                .icon(self.tab_icon(tab, view))
                .tone(tone(environment.status()))
                .colour(colour.and_then(colour_place).map(Tone::Connection));
            (item, detail)
        } else {
            let detail = tr!("Its connection cannot be read, and its environment is not known");
            let item = item.icon(Icon::TriangleAlert).tone(tone(Status::Warning));
            (item, detail)
        };
        if tab.pinned() {
            detail = tr!("{name} · pinned", name = detail);
        }
        if tab.unsaved() {
            detail = tr!("{name} · unsaved changes", name = detail);
        }
        item.pinned(tab.pinned())
            .detail(detail)
            .marked(tab.unsaved())
    }

    /// The connection with its tag, or how many there are, and then the type (UX-306).
    fn tab_detail(&self, tab: &Tab, view: &ConnectionView, mixed: Option<&Mixed<'_>>) -> String {
        let place = &tab.visit().place;
        let kind = match Spot::of(place) {
            Some(spot) => self.front.firestore.kind_of(tab.id(), &spot),
            None if place.kind.is_overview() => tr!("Overview"),
            None if place.kind == KindId::QUERY_RESULT => tr!("Query result"),
            None => tr!("Unknown type"),
        };
        tr!(
            "{name} · {kind}",
            name = mixed.map_or_else(|| connections::short_name(view), Mixed::name),
            kind = kind
        )
    }

    /// The icon of its type; the overview has that of its environment.
    fn tab_icon(&self, tab: &Tab, view: &ConnectionView) -> Icon {
        navigator::icon_of_place(&tab.visit().place)
            .unwrap_or_else(|| connections::environment(view).icon())
    }

    /// The strip of `pane`, or of all of them; none where there is no tab.
    pub(super) fn tab_strip(
        &self,
        pane: Option<PaneId>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let listed = self.tabs_on(pane);
        if listed.is_empty() {
            return None;
        }
        let items: Vec<Item> = listed.iter().map(|tab| self.tab_item(tab)).collect();
        let tabs: Vec<TabId> = listed.iter().map(|tab| tab.id()).collect();
        let shown = match pane {
            Some(pane) => self.front.workspace.pane(pane).and_then(|it| it.focused()),
            None => self.tab_in_front(),
        };
        let chosen = shown.and_then(|shown| tabs.iter().position(|tab| *tab == shown));
        let kept = self.workspace.strip(pane)?;
        let overflows = kept.overflows;
        let (choose, close, menu, drop) = (tabs.clone(), tabs.clone(), tabs.clone(), tabs);
        let view = cx.entity().downgrade();
        let focus = choose.iter().map_while(|tab| self.workspace.tabs.get(tab));
        let focus: Vec<FocusHandle> = focus.cloned().collect();
        let strip = Choice::tabs("tabs", tr!("Tabs"), items, chosen.unwrap_or(usize::MAX))
            .scrolled_by(kept.scroll.clone())
            .focused_by(focus)
            .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                if let Some(tab) = choose.get(at) {
                    this.perform(Action::ShowTab(*tab), window, cx);
                }
            }))
            .on_close(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                if let Some(tab) = close.get(at) {
                    this.close_tab(*tab, window, cx);
                }
            }))
            .on_menu({
                let view = view.clone();
                move |at, place, window, cx| {
                    let Some(tab) = menu.get(at).copied() else {
                        return;
                    };
                    let _ = view.update(cx, |this, cx| {
                        this.open_tab_menu(tab, pane, place, window, cx);
                    });
                }
            })
            .on_drop(move |dragged, at, window, cx| {
                let Some(onto) = drop.get(at).copied() else {
                    return;
                };
                let _ = view.update(cx, |this, cx| {
                    this.drop_tab(dragged, Some(onto), pane, window, cx);
                });
            });
        let all = overflows.then(|| {
            Button::icon_only("all-tabs", Icon::ChevronDown, tr!("All tabs"))
                .height(Height::Compact)
                .on_menu(self.opens_menu(
                    tr!("All tabs").into(),
                    move |this| this.all_tabs(pane),
                    cx,
                ))
        });
        let measured = cx.entity();
        let is_in_use = pane.is_none_or(|pane| self.front.workspace.focused_pane() == pane);
        let bar = div()
                .id("strip")
                .semantics(Role::Group, tr!("Tab bar"), States::default())
                .relative()
                .flex_none()
                .w_full()
                .flex()
                .items_center()
                .gap(theme.space.xs)
                .px(theme.space.xs)
                .bg(theme.colors.surface)
                .border_b(theme.hairline)
                .border_color(theme.colors.border)
                // Behind the last tab there is room to drop one at the end.
                .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                    this.drop_tab(&dragged.id, None, pane, window, cx);
                }))
                .child(strip)
                .children(all)
                .child(switcher::plus_button(self, pane, cx))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), _, cx| {
                            measured.update(cx, |this, cx| {
                                let Some(strip) = this.workspace.strip_mut(pane) else {
                                    return;
                                };
                                strip.bounds = bounds;
                                let overflows = strip.scroll.max_offset().x > px(0.0);
                                if std::mem::replace(&mut strip.overflows, overflows) != overflows {
                                    cx.notify();
                                }
                            });
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                );
        let focus = is_in_use.then_some(&self.areas.tabs);
        Some(areas::held(focus, bar).w_full().into_any_element())
    }

    fn open_tab_menu(
        &mut self,
        tab: TabId,
        pane: Option<PaneId>,
        place: Option<gpui::Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = place.unwrap_or_else(|| {
            let strip = self.workspace.strip(pane).map(|strip| strip.bounds);
            let strip = strip.unwrap_or_default();
            point(plus(strip.left(), Theme::of(cx).space.m), strip.bottom())
        });
        let title = self.front.tab_title(tab);
        let offers = self.tab_offers(tab);
        self.open_menu(
            tr!("Actions for the tab {title}", title = title),
            offers,
            Place::At(place),
            window,
            cx,
        );
    }

    /// The corner under the strip that `tab` is on, for a menu whose own place is not known.
    pub(super) fn under_strip(&self, tab: TabId) -> gpui::Point<Pixels> {
        let pane = self.front.workspace.locate(tab).map(|(pane, _)| pane);
        let strip = self.workspace.strip(pane.filter(|_| self.is_split()));
        strip.map_or_else(Default::default, |strip| strip.bounds.bottom_left())
    }

    /// Puts the tab that was dragged in the place of `onto`, or behind the last one of `pane`.
    fn drop_tab(
        &mut self,
        dragged: &str,
        onto: Option<TabId>,
        pane: Option<PaneId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = &self.front.workspace;
        let tab = dragged.parse().ok().map(TabId::from_raw);
        let Some((tab, from)) = tab.and_then(|tab| Some((tab, workspace.locate(tab)?))) else {
            return;
        };
        let to = match onto {
            // Dropped on a tab further on, it goes behind that one.
            Some(onto) => workspace.locate(onto).map(|(pane, at)| {
                let behind = from.0 == pane && at > from.1;
                (pane, at.saturating_add(usize::from(behind)))
            }),
            None => {
                let pane = pane.unwrap_or_else(|| workspace.focused_pane());
                workspace.pane(pane).map(|it| (pane, it.tabs().len()))
            }
        };
        if let Some((pane, at)) = to.filter(|_| onto != Some(tab)) {
            self.perform(Action::MoveTab(tab, pane, at), window, cx);
        }
    }

    /// `title` of a tab in a list, with its connection and the tag of that, or how many connections
    /// its result is of. `tab` finds the result also after it was closed.
    fn listed_title(&self, tab: TabId, connection: &str, title: String) -> String {
        let mixed = self.front.mixed(tab).map(|mixed| mixed.name());
        let place = mixed.or_else(|| {
            let view = self.front.connections.known(connection);
            view.map(connections::short_name)
        });
        match place {
            Some(place) => tr!("{title} · {place}", title = title, place = place),
            None => title,
        }
    }

    /// Every tab of the strip with where it is (UX-021).
    fn all_tabs(&self, pane: Option<PaneId>) -> Vec<Offer> {
        self.tabs_on(pane)
            .into_iter()
            .map(|tab| {
                let view = self.front.connections.known(&tab.visit().place.connection);
                let title = self.front.tab_title(tab.id());
                let label = self.listed_title(tab.id(), &tab.visit().place.connection, title);
                let icon = view.map(|view| self.tab_icon(tab, view));
                Deed::new(label, icon, vec![Action::ShowTab(tab.id())]).into()
            })
            .collect()
    }

    // ----- what is offered ----------------------------------------------------------------------

    /// What can be done with `tab`, for its menu and the palette.
    pub(super) fn tab_offers(&self, tab: TabId) -> Vec<Offer> {
        let mut offers = self.own_offers(tab);
        offers.push(Offer::Line);
        offers.extend(self.moving_offers(tab));
        offers.push(Offer::Line);
        offers.extend(self.closing_offers(tab));
        offers
    }

    fn own_offers(&self, tab: TabId) -> Vec<Offer> {
        let state = self.front.workspace.tab(tab);
        let pin = if state.is_some_and(Tab::pinned) {
            Deed::new(
                tr!("Unpin tab"),
                Some(Icon::Pin),
                vec![Action::UnpinTab(tab)],
            )
        } else {
            Deed::new(tr!("Pin tab"), Some(Icon::Pin), vec![Action::PinTab(tab)])
        };
        let alone = (self.front.connections_for(tab).is_empty())
            .then(|| tr!("There is no other connection."));
        let mut offers = vec![
            Deed::new(
                tr!("Duplicate tab"),
                Some(Icon::Copy),
                vec![Action::DuplicateTab(tab)],
            )
            .into(),
            pin.into(),
            Deed::new(
                tr!("Rename tab…"),
                Some(Icon::Pencil),
                vec![Action::RenameTab(tab)],
            )
            .into(),
        ];
        if state.is_some_and(|tab| tab.custom_title().is_some()) {
            offers.push(
                Deed::new(
                    tr!("Use the automatic title"),
                    None,
                    vec![Action::UseAutomaticTitle(tab)],
                )
                .into(),
            );
        }
        offers.push(
            Deed::new(
                tr!("Change connection…"),
                Some(Icon::Database),
                vec![Action::ChangeConnection(tab)],
            )
            .unless(self.front.why_not_change_connection(tab))
            .unless(alone)
            .into(),
        );
        offers
    }

    fn moving_offers(&self, tab: TabId) -> Vec<Offer> {
        let workspace = &self.front.workspace;
        let nowhere = |left: bool| {
            (!workspace.can_move(tab, left)).then(|| tr!("There is no place to move it to."))
        };
        let one = || (workspace.pane_count() < 2).then(|| tr!("There is only one pane."));
        let split = |label, icon, direction| {
            Deed::new(label, Some(icon), vec![Action::Split(tab, direction)])
                .unless(self.front.why_not_split(tab, direction, self.class))
        };
        vec![
            Deed::new(
                tr!("Move tab left"),
                Some(Icon::ChevronLeft),
                vec![Action::MoveTabLeft(tab)],
            )
            .unless(nowhere(true))
            .into(),
            Deed::new(
                tr!("Move tab right"),
                Some(Icon::ChevronRight),
                vec![Action::MoveTabRight(tab)],
            )
            .unless(nowhere(false))
            .into(),
            Deed::new(
                tr!("Move tab to the next pane"),
                None,
                vec![Action::MoveTabToNextPane(tab)],
            )
            .shortcut(Some(keys::shown(shortcuts::MOVE_TAB_TO_NEXT_PANE)))
            .unless(one())
            .into(),
            Offer::Line,
            split(tr!("Split right"), Icon::Columns2, Direction::Right)
                .shortcut(Some(keys::shown(shortcuts::SPLIT)))
                .into(),
            split(tr!("Split below"), Icon::Rows2, Direction::Below).into(),
            Deed::new(tr!("Go to the next pane"), None, vec![Action::NextPane])
                .shortcut(Some(keys::shown(shortcuts::FOCUS_NEXT_PANE)))
                .unless(one())
                .into(),
            Deed::new(
                tr!("Go to the previous pane"),
                None,
                vec![Action::PreviousPane],
            )
            .shortcut(Some(keys::shown(shortcuts::FOCUS_PREVIOUS_PANE)))
            .unless(one())
            .into(),
        ]
    }

    fn closing_offers(&self, tab: TabId) -> Vec<Offer> {
        let workspace = &self.front.workspace;
        let alone = |tabs: Vec<TabId>| {
            tabs.is_empty()
                .then(|| tr!("There is no unpinned tab to close."))
        };
        vec![
            Deed::new(tr!("Close tab"), Some(Icon::X), vec![Action::CloseTab(tab)])
                .shortcut(Some(keys::shown(if self.is_web() {
                    shortcuts::CLOSE_TAB_WEB
                } else {
                    shortcuts::CLOSE_TAB
                })))
                .into(),
            Deed::new(
                tr!("Close other tabs"),
                None,
                vec![Action::CloseOtherTabs(tab)],
            )
            .unless(alone(workspace.others(tab)))
            .into(),
            Deed::new(
                tr!("Close tabs to the right"),
                None,
                vec![Action::CloseTabsToTheRight(tab)],
            )
            .unless(alone(workspace.to_the_right(tab)))
            .into(),
        ]
    }

    /// The tabs that were closed, the last one first (UX-308).
    pub(super) fn closed_offers(&self) -> Vec<Offer> {
        let closed = self.front.workspace.closed().iter().enumerate();
        closed
            .map(|(place, closed)| {
                let at = &closed.visit.place;
                let view = self.front.connections.known(&at.connection);
                let title = closed.shown_title.clone();
                let label = self.listed_title(closed.tab, &at.connection, title);
                let icon = navigator::icon_of_place(at)
                    .or_else(|| view.map(|view| connections::environment(view).icon()));
                let keys = (place == 0 && !self.is_web())
                    .then(|| keys::shown(shortcuts::REOPEN_CLOSED_TAB));
                Deed::new(label, icon, vec![Action::ReopenTab(place)])
                    .shortcut(keys)
                    .into()
            })
            .collect()
    }
}
