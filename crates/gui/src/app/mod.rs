//! The application on GPUI: one view that keeps the engine's [`Front`], takes in what the engine
//! did when it is woken, draws what it finds there and passes on what the user asks.
//!
//! State and decisions are in `firecraft_ui_core::app::front`. The view asks nothing of the
//! engine while it draws: every command starts in [`AppView::perform`] or in [`AppView::follow`]
//! (ARC-040).

mod activity;
mod adding;
mod areas;
mod bar;
mod dialogs;
mod firestore;
mod first;
mod home;
mod ids;
mod links;
mod locked;
mod offers;
mod overview;
mod palette;
mod parts;
mod rows;
mod saving;
mod settings;
mod shell;
mod side;
mod switcher;
mod tabs;
mod usage;
mod wake;
mod workspace;

use std::collections::HashMap;

use firecraft_engine::StoreState;
use firecraft_engine::settings::display::DigitGrouping;
use firecraft_i18n::tr;
use firecraft_ui_core::app::System;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::listed::Listed;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::{Action, Front, Host};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::settings::Section;
use firecraft_ui_core::app::shell::Destination;
use firecraft_ui_core::app::workspace::model::{Direction, TabId};
use firecraft_ui_core::appearance::Motion;
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::tokens::workspace::NUMBERED_TABS;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, IntoElement, KeyDownEvent, Pixels, Render,
    Subscription, Task, Window, WindowAppearance,
};

#[cfg(feature = "probe")]
pub use self::firestore::copying::blocks_collected;
use self::firestore::writing::cell;
use self::rows::Rows;
pub use self::wake::Wake;
use crate::components::field::{Breaks, TextField};
use crate::components::menu::{self, Menu};
use crate::components::{Elapsed, button, from_now, popup, tree};
use crate::keys;
use crate::theme::{Mode, Theme};

/// See the module documentation.
pub struct AppView {
    front: Front,
    system: System,
    /// What draws the window, as the host names it (ARC-082).
    renderer: Option<String>,
    mode: Mode,
    /// The layout class of the window as it was last drawn.
    class: LayoutClass,
    /// Whether that window was a low one, whose bars give way to the documents.
    is_low: bool,
    /// The edge of a side panel is being dragged.
    edge_dragged: bool,
    /// Whether the saved data has been opening for long enough to say so.
    opening_shown: bool,
    opening: Option<Task<()>>,
    menu: Option<OpenMenu>,
    dialog: Option<dialogs::Shown>,
    /// Whether a file of the last drop is opened, until the host asked.
    drop_opened: bool,
    /// The dialog that the question before the window closes took the place of.
    under: Option<dialogs::Shown>,
    switcher: Option<switcher::Open>,
    settings: Option<settings::Page>,
    /// What the Activity view keeps while it is shown.
    activity: Option<activity::Pane>,
    /// What the usage history keeps while it is shown.
    usage: Option<usage::Pane>,
    /// The unlock screen, in place of all else.
    lock: Option<locked::Lock>,
    /// Whether the first start shows the whole privacy statement.
    whole_statement: bool,
    /// The command palette.
    palette: Option<palette::Open>,
    /// The panel where a database is chosen.
    picker: Option<firestore::picker::Open>,
    /// Go to path, or to a document.
    going: Option<firestore::going::Open>,
    /// The column chooser.
    chooser: Option<firestore::columns::Open>,
    /// The columns that are to be copied.
    copying: Option<firestore::columns_copied::Open>,
    /// The choice of what a closed document shows.
    previewing: Option<firestore::previewing::Open>,
    /// The saved views of a collection.
    saved_views: Option<firestore::views::Open>,
    /// A value that is shown whole.
    expanded: Option<firestore::expanded::Open>,
    /// The dialog that generates an ID.
    ids: Option<ids::Open>,
    /// A document or a saved query over the tab, to be read only.
    peek: Option<firestore::peek::Open>,
    /// The tab whose query the shortcut ran last, and how long ago.
    ran: Option<(TabId, Elapsed)>,
    /// What was read last as a whole by **Load** or **Refresh**, and how long ago.
    refreshed: Option<(TabId, Option<Spot>, Elapsed)>,
    /// The find bar.
    finding: Option<firestore::finding::Open>,
    /// What the sidebar's tree shows.
    side: side::Side,
    /// Where the focus goes from the sidebar.
    leaving: side::Leaving,
    /// The tables and trees of the Firestore tabs.
    panes: HashMap<TabId, firestore::panes::Pane>,
    /// The tables of the queries that run on several targets.
    results: HashMap<TabId, firestore::several::Pane>,
    selected_gone: firestore::copying::SelectedGone,
    /// What the view keeps for the runs and the saved queries.
    held: firestore::library::Held,
    /// The editors of the documents that are edited.
    editors: firestore::writing::Editors,
    search: Entity<TextField>,
    /// The sidebar's filter.
    filter: Entity<TextField>,
    rows: Rows,
    /// The panes with their strips of tabs.
    workspace: workspace::Panes,
    /// The path that is typed in a tab.
    path_edit: Option<firestore::path::PathEdit>,
    /// Where the buttons that open the switcher were drawn: the path's, and the tab strip's.
    switcher_at: [Bounds<Pixels>; 2],
    /// Where the part of the path that names the database was drawn.
    picker_at: Bounds<Pixels>,
    handles: Handles,
    areas: areas::Areas,
    _woken: Task<()>,
    _watched: [Subscription; 5],
}

/// The controls the view moves the focus to itself.
struct Handles {
    toggle: FocusHandle,
    side: FocusHandle,
    close_side: FocusHandle,
    switcher: FocusHandle,
    home: FocusHandle,
    /// The button of Home that adds a project.
    add: FocusHandle,
    splitter: FocusHandle,
    /// The items of the sidebar, also while it is not drawn.
    items: Entity<tree::Kept>,
    /// The workspace as a whole, which has the focus while no control has it: a key pressed then
    /// must reach the view (UX-121).
    workspace: FocusHandle,
}

struct OpenMenu {
    menu: Entity<Menu>,
    place: menu::Place,
    _events: Subscription,
}

fn mode_of(appearance: WindowAppearance) -> Mode {
    match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Mode::Dark,
        WindowAppearance::Light | WindowAppearance::VibrantLight => Mode::Light,
    }
}

impl AppView {
    /// The application over `host`, whose engine notifies `wake`. The theme follows the window
    /// unless the user chose one.
    pub fn new(
        host: Host,
        wake: Wake,
        system: System,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(files) = &host.files {
            crate::files::set_picker(files.clone(), cx);
        }
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            this.mode = mode_of(window.appearance());
            this.dress(cx);
        });
        let search = cx.new(|cx| {
            TextField::new(tr!("Search projects"), Breaks::AtEnd, window, cx)
                .label_hidden()
                .placeholder(tr!("Search projects"))
                .search()
        });
        let searched = cx.observe(&search, |_, _, cx| cx.notify());
        let filter = cx.new(|cx| {
            TextField::new(tr!("Filter the navigator"), Breaks::AtEnd, window, cx)
                .label_hidden()
                .placeholder(tr!("Filter"))
                .search()
        });
        let filtered = cx.observe(&filter, |this, _, cx| {
            this.sync_side(cx);
            cx.notify();
        });
        let unfocused = cx.on_focus_lost(window, |this, window, cx| {
            // It went with the sidebar, or with the lines of a panel.
            if !this.leave_side(window, cx) && !this.focus_panel(window, cx) {
                this.focus_workspace(window, cx);
            }
        });
        // A window of another width class shows the same documents in another view.
        let resized = cx.observe_window_bounds(window, |this, window, cx| {
            let class = Theme::of(cx).layout(window.viewport_size().width);
            if class != this.class {
                this.class = class;
                this.settle(window, cx);
            }
        });
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let may = view.update(cx, |this, cx| this.may_close(window, cx));
            may.unwrap_or(true)
        });
        let held = firestore::library::Held::new(window, cx);
        let editors = firestore::writing::Editors::new(&held.toasts, window, cx);
        let notify = wake.notify();
        let woken = cx.spawn_in(window, async move |this, cx| {
            loop {
                wake.rung().await;
                let there = this.update_in(cx, |this, window, cx| this.follow(window, cx));
                if there.is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            front: Front::new(host, notify),
            system,
            renderer: None,
            mode: mode_of(window.appearance()),
            class: Theme::of(cx).layout(window.viewport_size().width),
            is_low: Theme::of(cx).is_low(window.viewport_size().height),
            edge_dragged: false,
            opening_shown: false,
            opening: None,
            menu: None,
            dialog: None,
            drop_opened: false,
            under: None,
            switcher: None,
            settings: None,
            activity: None,
            usage: None,
            lock: None,
            whole_statement: false,
            palette: None,
            picker: None,
            going: None,
            chooser: None,
            copying: None,
            previewing: None,
            saved_views: None,
            expanded: None,
            ids: None,
            peek: None,
            ran: None,
            refreshed: None,
            finding: None,
            side: side::Side::default(),
            leaving: side::Leaving::default(),
            panes: HashMap::new(),
            results: HashMap::new(),
            selected_gone: firestore::copying::SelectedGone::default(),
            held,
            editors,
            search,
            filter,
            rows: Rows::default(),
            workspace: workspace::Panes::default(),
            path_edit: None,
            switcher_at: [Bounds::default(); 2],
            picker_at: Bounds::default(),
            handles: Handles {
                toggle: cx.focus_handle(),
                side: cx.focus_handle(),
                close_side: cx.focus_handle(),
                switcher: cx.focus_handle(),
                home: cx.focus_handle(),
                add: cx.focus_handle(),
                splitter: cx.focus_handle(),
                items: cx.new(|_| tree::Kept::default()),
                workspace: cx.focus_handle(),
            },
            areas: areas::Areas::new(cx),
            _woken: woken,
            _watched: [appearance, searched, filtered, unfocused, resized],
        };
        let engine = this.front.engine.engine().clone();
        button::counts(move || engine.reached_out(), cx);
        window.focus(&this.handles.workspace, cx);
        this.follow(window, cx);
        this
    }

    /// The state the view draws.
    #[must_use]
    pub const fn front(&self) -> &Front {
        &self.front
    }

    /// From now on the saved connections cannot be read, all of them (`whole`) or each. For tests
    /// alone.
    #[cfg(feature = "probe")]
    pub fn lose_connections(&mut self, whole: bool, cx: &mut Context<Self>) {
        self.front.lose_connections(whole);
        cx.notify();
    }

    /// The saved data is not open, until the list is read again. For tests alone.
    #[cfg(feature = "probe")]
    pub fn close_connections(&mut self, cx: &mut Context<Self>) {
        self.front.close_connections();
        cx.notify();
    }

    /// From now on the connection named `name` alone cannot be read. For tests alone.
    #[cfg(feature = "probe")]
    pub fn lose_connection(&mut self, name: &str, cx: &mut Context<Self>) {
        let listed = self.front.connections.listed().iter();
        let id = listed
            .filter(|view| view.name == name)
            .map(|view| view.id.clone());
        for id in id.collect::<Vec<_>>() {
            self.front.lose_connection(&id);
        }
        cx.notify();
    }

    /// Shows the tab in front in panels, whatever lies over it. For tests alone: no press reaches
    /// the views while a menu is open.
    #[cfg(feature = "probe")]
    pub fn show_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_in_front() {
            let view = firecraft_ui_core::app::front::firestore::collection::DataView::Panels;
            self.view_as(tab, view, window, cx);
        }
    }

    /// Shows what the panel at `level` holds as `view`, whatever lies over it. For tests alone.
    #[cfg(feature = "probe")]
    pub fn view_panel(
        &mut self,
        level: usize,
        view: firecraft_ui_core::app::front::firestore::collection::PanelView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tab_in_front() {
            self.view_panel_as(tab, level, view, window, cx);
        }
    }

    /// Chooses the line at `row` of the panel at `level` in the same way. For tests alone.
    #[cfg(feature = "probe")]
    pub fn choose_in_panel(
        &mut self,
        level: usize,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tab_in_front() {
            self.choose_line(tab, (level, row), false, window, cx);
        }
    }

    /// Uses the panel at `level` in the same way. For tests alone.
    #[cfg(feature = "probe")]
    pub fn use_in_panels(&mut self, level: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_in_front() {
            self.use_panel(tab, level, window, cx);
        }
    }

    /// Reads what the tab in front shows anew, or else what its panel at `level` holds, in the same
    /// way. For tests alone.
    #[cfg(feature = "probe")]
    pub fn read_again(&mut self, level: usize, window: &mut Window, cx: &mut Context<Self>) {
        use firecraft_ui_core::app::front::{Action, firestore::Reading};
        if let Some(tab) = self.tab_in_front() {
            let reading = match level {
                0 => Reading::Refresh(tab),
                _ => Reading::Panel(tab, level),
            };
            self.perform(Action::Firestore(reading), window, cx);
        }
    }

    /// Hands `text` over as a browser does when the user pastes: to what the window draws, if that
    /// takes it. For tests alone.
    #[cfg(feature = "probe")]
    pub fn hand_over(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        crate::components::paste::probe::hand_over(text.to_owned(), window, cx);
    }

    /// Tells the view what the system asks for now.
    pub fn set_system(&mut self, system: System, cx: &mut Context<Self>) {
        self.system = system;
        self.dress(cx);
    }

    /// Tells the view what draws its window, for the diagnostics bundle (ARC-082): only the host
    /// knows.
    pub fn set_renderer(&mut self, renderer: String) {
        self.renderer = Some(renderer);
    }

    /// Shows what FireCraft is, as the application menu of a Mac asks (UX-007).
    pub fn show_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.perform(Action::OpenSettings(Some(Section::About)), window, cx);
    }

    /// Draws as though the system's own theme were `mode`.
    pub fn set_system_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.dress(cx);
    }

    /// Puts the theme the settings and the system ask for in force.
    fn dress(&self, cx: &mut Context<Self>) {
        let preferences = self.front.preferences();
        let appearance = preferences.appearance(self.system);
        let data = &preferences.display;
        firecraft_i18n::group_digits(data.digit_grouping == DigitGrouping::Locale);
        let theme = Theme::new(Mode::of(preferences.theme, self.mode), &appearance)
            .with_data(data.data_font, data.data_text_size);
        cx.set_reduce_motion(appearance.motion == Motion::Reduced);
        if cx.try_global::<Theme>() != Some(&theme) {
            cx.set_global(theme);
            cx.refresh_windows();
        }
    }

    /// Takes in what the engine did.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.front.follow();
        self.await_opening(cx);
        self.settle(window, cx);
        // Else each look at the tabs would lead to the next.
        self.front.views_followed();
    }

    /// Does what the user asked.
    fn perform(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_second_refresh(&action, cx) {
            return;
        }
        let before = self.front.destination;
        let had_tabs = !self.front.workspace.is_empty();
        let was_first = self.front.is_first_start();
        self.front.perform(action, self.class);
        if was_first && !self.front.is_first_start() && before == Destination::Start {
            // Home stands where the first start was. A dialog that opens now gives the focus back
            // to it as well.
            window.focus(&self.handles.add, cx);
        }
        if had_tabs && self.front.workspace.is_empty() && before == Destination::Overview {
            // What had the focus went with the last tab.
            window.focus(&self.handles.home, cx);
        }
        self.settle(window, cx);
    }

    /// Whether `action` reads again what a tab has just read, because a button or a shortcut was
    /// pressed twice. Where it is something else that the tab shows by now, it is not, nor where the
    /// first read brought nothing.
    fn is_second_refresh(&mut self, action: &Action, cx: &App) -> bool {
        let Action::Firestore(Reading::Load(tab) | Reading::Refresh(tab)) = action else {
            return false;
        };
        let shown = self.front.workspace.tab(*tab);
        let spot = shown.and_then(|shown| Spot::of(&shown.visit().place));
        let settles = Theme::of(cx).dialog_settles;
        let mut last = self.refreshed.iter();
        if matches!(action, Action::Firestore(Reading::Refresh(_)))
            && !self.brought_nothing(*tab, spot.as_ref())
            && last.any(|(of, at, ago)| of == tab && *at == spot && ago(cx) < settles)
        {
            return true;
        }
        self.refreshed = Some((*tab, spot, from_now(cx)));
        false
    }

    /// Whether the last read of what `tab` shows was refused or stopped before anything arrived.
    fn brought_nothing(&self, tab: TabId, spot: Option<&Spot>) -> bool {
        let firestore = &self.front.firestore;
        if let Some(shown) = firestore.collection(tab) {
            return shown.brought_nothing();
        }
        if let Some(shown) = firestore.document(tab) {
            return shown.brought_nothing();
        }
        let listed = spot.and_then(|spot| firestore.listed(spot));
        listed.is_some_and(Listed::brought_nothing)
    }

    /// Brings what the view keeps itself, the theme, the tables of the tab in front and the open
    /// dialog, in line with the state.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dress(cx);
        self.sync_workspace(window, cx);
        self.sync_picker(window, cx);
        self.sync_path(window, cx);
        self.sync_going(window, cx);
        self.sync_chooser(window, cx);
        self.sync_copying(window, cx);
        self.sync_views(window, cx);
        self.sync_expanded(window, cx);
        self.sync_peek(window, cx);
        self.sync_side(cx);
        self.sync_panes(window, cx);
        // It is open while the tree that it is for is shown.
        self.sync_preview(window, cx);
        self.sync_finding(window, cx);
        self.sync_editors(window, cx);
        self.sync_settings_page(window, cx);
        self.sync_activity(window, cx);
        self.sync_usage(window, cx);
        self.sync_lock(window, cx);
        self.sync_palette(cx);
        self.sync_dialog(window, cx);
        self.leave_answered(window, cx);
        self.sync_library(window, cx);
        self.sync_results(window, cx);
        self.sync_toasts(cx);
        self.say_marking(window, cx);
        self.say_link(window, cx);
        self.open_asked(window, cx);
        cx.notify();
    }

    /// Says that the saved data is being opened only when that takes long enough to notice.
    fn await_opening(&mut self, cx: &mut Context<Self>) {
        let opening = matches!(
            self.front.store_state(),
            StoreState::Closed | StoreState::Opening
        );
        if !opening {
            self.opening = None;
            self.opening_shown = false;
        } else if self.opening.is_none() {
            let delay = Theme::of(cx).motion_panel;
            self.opening = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |this, cx| {
                    this.opening_shown = true;
                    cx.notify();
                });
            }));
        }
    }

    /// A click that asks for `action`.
    fn on<E: 'static>(
        &self,
        action: Action,
        cx: &Context<Self>,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &E, window, cx| this.perform(action.clone(), window, cx))
    }

    /// Whether something lies over the shell that takes the keys.
    const fn is_covered(&self) -> bool {
        self.dialog.is_some()
            || self.lock.is_some()
            || self.menu.is_some()
            || self.palette.is_some()
            || self.switcher.is_some()
            || self.picker.is_some()
            || self.going.is_some()
            || self.chooser.is_some()
            || self.copying.is_some()
            || self.previewing.is_some()
            || self.saved_views.is_some()
            || self.expanded.is_some()
            || self.ids.is_some()
            || self.peek.is_some()
    }

    fn keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if keys::types(event, window) {
            return;
        }
        let palette = keys::is(shortcuts::PALETTE, event);
        if palette && self.palette.is_some() {
            cx.stop_propagation();
            // The press that opened it goes on while the keys are held.
            if !event.is_held {
                self.close_palette(window, cx);
            }
            return;
        }
        if keys::is(shortcuts::GO_TO_PATH, event) && self.going.is_some() {
            cx.stop_propagation();
            if !event.is_held {
                self.close_going(window, cx);
            }
            return;
        }
        if self.is_covered() {
            return;
        }
        if palette {
            cx.stop_propagation();
            if !event.is_held {
                self.open_palette(window, cx);
            }
            return;
        }
        if keys::is(shortcuts::GO_TO_PATH, event) {
            cx.stop_propagation();
            if !event.is_held {
                self.open_going(window, cx);
            }
            return;
        }
        // The panel of the databases is the view's own, so no action opens it.
        if keys::is(shortcuts::DATABASE_PICKER, event) && !self.is_web() && self.has_databases() {
            cx.stop_propagation();
            if !event.is_held {
                self.open_picker(window, cx);
            }
            return;
        }
        if keys::is(self.copy_json_shortcut(), event)
            && let Some(tab) = self.tab_with_focused_data(window, cx)
        {
            cx.stop_propagation();
            if !event.is_held {
                self.copy_shown(tab, true, window, cx);
            }
            return;
        }
        if self.finds_with(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if keys::is(shortcuts::SAVE, event) && self.is_editing() {
            cx.stop_propagation();
            if !event.is_held {
                self.save_shown(window, cx);
            }
            return;
        }
        if self.does_with_keys(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        let Some(action) = self.asked_with(event) else {
            return;
        };
        cx.stop_propagation();
        // The scale goes on changing while its keys are held, as in a browser.
        let repeats = matches!(action, Action::ZoomIn | Action::ZoomOut | Action::ZoomReset);
        if event.is_held && !repeats {
            return;
        }
        match action {
            Action::ToggleInspector => self.toggle_inspector(window, cx),
            Action::ToggleNavigator => self.toggle_navigator(window, cx),
            // What has the focus lies over the window.
            Action::NextArea | Action::PreviousArea
                if popup::is_open(window, cx) || cell::is_focused(window) => {}
            Action::NextArea => self.go_to_area(true, window, cx),
            Action::PreviousArea => self.go_to_area(false, window, cx),
            action => self.perform(action, window, cx),
        }
    }

    /// The command whose shortcut `event` is.
    fn asked_with(&self, event: &KeyDownEvent) -> Option<Action> {
        let web = self.front.platform == firecraft_ports::PlatformKind::Web;
        let pressed = |shortcut| keys::is(shortcut, event);
        let first = self.front.destination == Destination::Start && self.front.is_first_start();
        if first && event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
            return Some(Action::LeaveFirstStart);
        }
        if pressed(shortcuts::TOGGLE_NAVIGATOR) {
            return Some(Action::ToggleNavigator);
        }
        if pressed(shortcuts::TOGGLE_INSPECTOR) && self.has_inspector() {
            return Some(Action::ToggleInspector);
        }
        let [next, previous] = shortcuts::areas(web);
        if pressed(next) {
            return Some(Action::NextArea);
        }
        if pressed(previous) {
            return Some(Action::PreviousArea);
        }
        if pressed(shortcuts::SETTINGS) {
            return Some(Action::OpenSettings(None));
        }
        if pressed(shortcuts::HELP) {
            return Some(Action::OpenSettings(Some(Section::Behavior)));
        }
        // A browser zooms the page with these keys itself.
        if !web {
            if pressed(shortcuts::ZOOM_IN) || pressed(shortcuts::ZOOM_IN_SECONDARY) {
                return Some(Action::ZoomIn);
            }
            if pressed(shortcuts::ZOOM_OUT) {
                return Some(Action::ZoomOut);
            }
            if pressed(shortcuts::ZOOM_RESET) {
                return Some(Action::ZoomReset);
            }
        }
        // A browser keeps these keys for its own tabs.
        if !web
            && pressed(shortcuts::REOPEN_CLOSED_TAB)
            && !self.front.workspace.closed().is_empty()
        {
            return Some(Action::ReopenTab(0));
        }
        if pressed(if web {
            shortcuts::NEW_TAB_WEB
        } else {
            shortcuts::NEW_TAB
        }) {
            return Some(Action::NewTab);
        }
        let shown = self.front.workspace.focused_tab()?.id();
        if self.front.destination == Destination::Overview {
            for (shortcut, action) in [
                (shortcuts::FOCUS_NEXT_PANE, Action::NextPane),
                (shortcuts::FOCUS_PREVIOUS_PANE, Action::PreviousPane),
                (
                    shortcuts::MOVE_TAB_TO_NEXT_PANE,
                    Action::MoveTabToNextPane(shown),
                ),
                (shortcuts::SPLIT, Action::Split(shown, Direction::Right)),
            ] {
                if pressed(shortcut) {
                    return Some(action);
                }
            }
        }
        let [close, next, previous] = if web {
            [
                shortcuts::CLOSE_TAB_WEB,
                shortcuts::NEXT_TAB_WEB,
                shortcuts::PREVIOUS_TAB_WEB,
            ]
        } else {
            [
                shortcuts::CLOSE_TAB,
                shortcuts::NEXT_TAB,
                shortcuts::PREVIOUS_TAB,
            ]
        };
        if pressed(next) {
            return Some(Action::NextTab);
        }
        if pressed(previous) {
            return Some(Action::PreviousTab);
        }
        if pressed(shortcuts::last_tab(web)) {
            return Some(Action::GoToLastTab);
        }
        if self.front.destination == Destination::Overview
            && let Some(reading) = self.read_with(event, shown)
        {
            return Some(Action::Firestore(reading));
        }
        if let Some(number) = (1..=NUMBERED_TABS)
            .find(|number| shortcuts::numbered_tab(*number, web).is_some_and(pressed))
        {
            return Some(Action::GoToTab(number));
        }
        (self.front.destination == Destination::Overview && pressed(close))
            .then_some(Action::CloseTab(shown))
    }

    /// What `event` asks of the Firestore tab `tab`: to read it again, or to go back or forward.
    fn read_with(&self, event: &KeyDownEvent, tab: TabId) -> Option<Reading> {
        if self.front.firestore_tab().is_none() && !self.is_result(tab) {
            return None;
        }
        let web = self.is_web();
        let state = self.front.workspace.tab(tab)?;
        let refresh = if web {
            shortcuts::REFRESH_WEB
        } else {
            shortcuts::REFRESH
        };
        if keys::is(refresh, event) {
            return Some(if state.loaded() {
                Reading::Refresh(tab)
            } else {
                Reading::Load(tab)
            });
        }
        let [back, forward] = if keys::is_mac() {
            [shortcuts::BACK_MAC, shortcuts::FORWARD_MAC]
        } else {
            [shortcuts::BACK, shortcuts::FORWARD]
        };
        if web {
            return None;
        }
        if keys::is(back, event) && state.can_go_back() {
            return Some(Reading::Back(tab));
        }
        (keys::is(forward, event) && state.can_go_forward()).then_some(Reading::Forward(tab))
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.front.note_views();
        self.note_focus(window, cx);
        let theme = Theme::of(cx);
        self.class = theme.layout(window.viewport_size().width);
        self.is_low = theme.is_low(window.viewport_size().height);
        self.note_side(window, cx);
        self.make_room(window, cx);
        self.rows.clear();
        self.held.clear_rows();
        keys::root(
            self.shell(&theme, window, cx)
                .children(self.ids_layer(&theme, cx))
                .capture_key_down(cx.listener(Self::keys)),
        )
    }
}
