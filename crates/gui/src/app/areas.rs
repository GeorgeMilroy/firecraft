//! The areas of the window that a key leads through (UX-390): the navigator, the tabs, the toolbar
//! of the tab, its query, what it shows, the details beside that and the status bar. Each is one
//! stop, and takes the focus back where it had it last.

use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::layout::LayoutClass;
use gpui::prelude::*;
use gpui::{Context, Div, FocusHandle, WeakFocusHandle, Window, div};

use super::AppView;
use crate::components::popup::MOST_STOPS;
use crate::components::tooltip;
use crate::keys;

/// In the order in which they follow each other, round and round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Area {
    /// The side bar, the drawer or the page, whichever is open.
    Navigator,
    Tabs,
    Toolbar,
    /// The query while its builder is open.
    Query,
    /// What the tab shows, with all that is in no other area; and all of a place without tabs.
    View,
    Details,
    StatusBar,
}

impl Area {
    const ALL: [Self; 7] = [
        Self::Navigator,
        Self::Tabs,
        Self::Toolbar,
        Self::Query,
        Self::View,
        Self::Details,
        Self::StatusBar,
    ];

    /// Whether the drawer of the navigator lies over it.
    const fn is_under_drawer(self) -> bool {
        !matches!(self, Self::Navigator | Self::StatusBar)
    }
}

/// What the view keeps of the areas. The handles are of the elements around them, in the pane in
/// use.
pub(super) struct Areas {
    pub(super) tabs: FocusHandle,
    pub(super) toolbar: FocusHandle,
    pub(super) details: FocusHandle,
    pub(super) status: FocusHandle,
    /// What had the focus last in each area that the focus has left.
    last: Vec<(Area, WeakFocusHandle)>,
    /// What had the focus when the view was drawn last.
    seen: Option<WeakFocusHandle>,
}

impl Areas {
    pub(super) fn new(cx: &Context<AppView>) -> Self {
        Self {
            tabs: cx.focus_handle(),
            toolbar: cx.focus_handle(),
            details: cx.focus_handle(),
            status: cx.focus_handle(),
            last: Vec::new(),
            seen: None,
        }
    }
}

/// `area` with `focus` around it, by which the focus is looked for in it; none in a pane that is not
/// in use. What is around it has no role, so that assistive technology is not told that the area
/// takes the focus itself.
pub(super) fn held(focus: Option<&FocusHandle>, area: impl IntoElement) -> Div {
    div()
        .when_some(focus, |el, focus| el.track_focus(focus))
        .flex_none()
        .child(area)
}

impl AppView {
    /// What is around `area`, when it is drawn.
    fn around(&self, area: Area, window: &Window) -> Option<FocusHandle> {
        let around = match area {
            Area::Navigator => &self.handles.side,
            Area::Tabs => &self.areas.tabs,
            Area::Toolbar => &self.areas.toolbar,
            Area::Query => self.query_builder(self.tab_in_front()?)?,
            Area::View => self.workspace_focus(),
            Area::Details => &self.areas.details,
            Area::StatusBar => &self.areas.status,
        };
        around.is_rendered(window).then(|| around.clone())
    }

    /// The area that `focus` is in; none for the top bar.
    fn area_of(&self, focus: &FocusHandle, window: &Window) -> Option<Area> {
        let is_around = |area: &Area| {
            let around = self.around(*area, window);
            around.is_some_and(|around| around.contains(focus, window))
        };
        // The others in the workspace lie within what is around the view.
        let mut others = Area::ALL.into_iter().filter(|area| *area != Area::View);
        if let Some(area) = others.find(is_around) {
            return Some(area);
        }
        // An edge belongs to what it resizes. The one between two panes is beside both.
        if self.handles.splitter == *focus {
            return Some(Area::Navigator);
        }
        let in_workspace = self.handles.workspace.contains(focus, window);
        in_workspace.then_some(Area::View)
    }

    /// Remembers what had the focus in an area when it has left it. Called when the view is drawn,
    /// which it is after each move of the focus; what had it is in the frame before.
    pub(super) fn note_focus(&mut self, window: &Window, cx: &Context<Self>) {
        let now = window.focused(cx).map(|now| now.downgrade());
        if self.areas.seen == now {
            return;
        }
        let left = std::mem::replace(&mut self.areas.seen, now);
        let left = left.and_then(|left| left.upgrade());
        let area = left.as_ref().and_then(|left| self.area_of(left, window));
        if let Some((area, left)) = area.zip(left) {
            self.areas.last.retain(|(of, _)| *of != area);
            self.areas.last.push((area, left.downgrade()));
        }
    }

    /// Moves the focus to the next area that is shown, or to the previous one.
    pub(super) fn go_to_area(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = if forward {
            Action::NextArea
        } else {
            Action::PreviousArea
        };
        self.perform(action, window, cx);
        let before = window.focused(cx);
        let from = before.as_ref().and_then(|now| self.area_of(now, window));
        let mut order = Area::ALL.to_vec();
        if !forward {
            order.reverse();
        }
        // From the top bar the first of them is next, or the last.
        if let Some(at) = order.iter().position(|area| Some(*area) == from) {
            order.rotate_left(at);
            let here = order.remove(0);
            // The place as a whole has the focus, without a ring: where it is the only one, the
            // focus goes to what is in it.
            if self.around(here, window) == before {
                order.push(here);
            }
        }
        let found = order
            .into_iter()
            .find_map(|area| Some((area, self.stop_in(area, window, cx)?)));
        let Some((area, to)) = found else {
            // Looking for a stop moved it.
            if let Some(before) = &before {
                window.focus(before, cx);
            }
            return;
        };
        let has_drawer = self.class == LayoutClass::Medium
            && self.front.shown().is_some()
            && self.front.sides.get(self.class).navigator.open;
        if has_drawer && area.is_under_drawer() {
            // As a press beside it does: what it covers is not used under it.
            self.toggle_navigator(window, cx);
        }
        tooltip::focus_moves(cx);
        window.focus(&to, cx);
        keys::reached(before.as_ref(), window, cx);
        cx.notify();
    }

    /// Gives the focus to what the workspace shows, where a ring can be seen.
    pub(super) fn focus_view(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.stop_in(Area::View, window, cx) {
            Some(stop) => window.focus(&stop, cx),
            None => self.focus_workspace(window, cx),
        }
    }

    /// Where the focus goes in `area`: to what had it there last, to what the area is there for, or
    /// to its first control. None where nothing is drawn that takes it.
    fn stop_in(
        &self,
        area: Area,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<FocusHandle> {
        let around = self.around(area, window)?;
        let is_there = |focus: &FocusHandle| {
            *focus != around
                && focus.is_rendered(window)
                && self.area_of(focus, window) == Some(area)
        };
        let last = self.areas.last.iter().find(|(of, _)| *of == area);
        let last = last.and_then(|(_, last)| last.upgrade());
        let last = last.filter(|last| is_there(last) && !self.is_in_another_panel(last, window));
        let data = (area == Area::View).then(|| self.data_focus(window, cx));
        let data = data.flatten().filter(is_there);
        if let Some(found) = last.or_else(|| data.clone()) {
            let back = self.way_to_cell(window, cx);
            return back
                .filter(|_| Some(&found) == data.as_ref())
                .or(Some(found));
        }
        window.focus(&around, cx);
        for _ in 0..MOST_STOPS {
            window.focus_next(cx);
            let now = window.focused(cx)?;
            if now == around || !around.contains(&now, window) {
                return None;
            }
            // The tabs and the toolbar come before the view in what is around it.
            if self.area_of(&now, window) == Some(area) {
                return Some(now);
            }
        }
        None
    }
}
