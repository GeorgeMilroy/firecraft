//! Drawing the workspace: its panes with the crate's own layout and Splitter (UX-022), each
//! pane's tab bar (UX-021), the focused tab's toolbar (UX-023, UX-311), its content or its "Not
//! loaded" state (UX-024), and the tabs' context menus (UX-028).
//!
//! What the user asks for is queued as an [`Action`] and performed once everything is drawn, as
//! every other control of the shell does (ARC-034).

use egui::accesskit::Role;
use egui::{
    Align, DragAndDrop, Id, Layout, Popup, Pos2, Rect, RichText, ScrollArea, Stroke, Ui, UiBuilder,
    Vec2,
};
use firecraft_i18n::tr;

use super::model::{Area, Direction, PaneId, Splitter, Tab, TabId};
use super::{FOCUSED_PANE, NOT_LOADED_TEXT, NOT_LOADED_TITLE};
use crate::app::action::Action;
use crate::app::connections;
use crate::app::layout::LayoutClass;
use crate::app::screens::Screens;
use crate::app::shell::Via;
use crate::appearance::{Look, LookOf as _};
use crate::components::layout::{Split, splitter};
use crate::components::menu::{MenuItem, context_menu};
use crate::components::tabs::{TabMarks, marked_workspace_tab};
use crate::components::{Button, IconButton};
use crate::fonts::Type;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::Palette;
use crate::tokens::{self, space, stroke};

/// A tab being dragged to another place (UX-021, UX-022).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dragged(TabId);

/// One tab as a bar draws it.
struct Shown {
    id: TabId,
    title: String,
    environment: Option<crate::components::chip::Environment>,
    connection: String,
    marks: TabMarks,
}

fn shown(screens: &Screens, tab: &Tab) -> Shown {
    let view = screens.connections.get(&tab.visit().place.connection);
    Shown {
        id: tab.id(),
        title: super::title(screens, tab),
        environment: view.map(connections::environment),
        connection: view.map_or_else(
            || tab.visit().place.connection.clone(),
            connections::short_name,
        ),
        marks: TabMarks {
            kind: Some(super::type_icon(screens, tab)),
            pinned: tab.pinned(),
            unsaved: tab.unsaved(),
            description: Some(super::description(screens, tab)),
            draggable: true,
        },
    }
}

/// Every open tab in one bar, none selected: above Home and Settings, which are places of the
/// shell and not tabs (UX-306). Choosing one shows the workspace with it.
pub(crate) fn strip(ui: &mut Ui, screens: &mut Screens, queued: &mut Vec<(Action, Via)>) {
    let tabs: Vec<Shown> = screens
        .workspace
        .model
        .tabs()
        .into_iter()
        .map(|tab| shown(screens, tab))
        .collect();
    if tabs.is_empty() {
        return;
    }
    bar(
        ui,
        None,
        &tr!("Open tabs"),
        &tabs,
        None,
        false,
        screens,
        queued,
    );
}

/// The panes of the workspace in `rect` (UX-022): split as the layout says, or one at a time in
/// one tab bar in the Compact class and while the window is smaller than the panes together.
pub(crate) fn panes(
    ui: &mut Ui,
    rect: Rect,
    screens: &mut Screens,
    queued: &mut Vec<(Action, Via)>,
    class: LayoutClass,
) {
    let area = Area::new(rect.left(), rect.top(), rect.width(), rect.height());
    screens.workspace.area = Some(area);
    screens.workspace.class = class;
    let together =
        class != LayoutClass::Compact && screens.workspace.model.fits(rect.width(), rect.height());
    if !together || screens.workspace.model.pane_count() == 1 {
        one_at_a_time(ui, rect, screens, queued);
        return;
    }
    let arrangement = screens.workspace.model.arrange(area);
    let numbers: Vec<PaneId> = arrangement.panes.iter().map(|(pane, _)| *pane).collect();
    let focused = screens.workspace.model.focused_pane();
    for (index, (pane, area)) in arrangement.panes.iter().enumerate() {
        let rect = rect_of(*area);
        let number = index.saturating_add(1);
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt((ident!("pane"), *pane))
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min))
                .accessibility_role(Role::Group)
                .accessibility_label(tr!("Pane {number}", number = number)),
        );
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        one_pane(&mut child, rect, *pane, number, screens, queued);
        if *pane == focused {
            // The focused pane is marked along its top edge, as well as by its focused tab.
            let palette = *Palette::of(ui.visuals().dark_mode);
            ui.painter().hline(
                rect.x_range(),
                rect.top() + stroke::MARK * tokens::shape::HALF,
                Stroke::new(stroke::MARK, FOCUSED_PANE.color(&palette)),
            );
        }
    }
    for found in &arrangement.splitters {
        divider(ui, found, &numbers, screens);
    }
}

fn rect_of(area: Area) -> Rect {
    Rect::from_min_size(
        Pos2::new(area.x, area.y),
        Vec2::new(area.width, area.height),
    )
}

/// The tab bar and focused tab of one pane, `number` in reading order.
fn one_pane(
    ui: &mut Ui,
    rect: Rect,
    pane: PaneId,
    number: usize,
    screens: &mut Screens,
    queued: &mut Vec<(Action, Via)>,
) {
    // A press anywhere in a pane focuses it, as the keyboard's focus moving into it does.
    let pressed = ui.input(|input| {
        input.pointer.any_pressed()
            && input
                .pointer
                .interact_pos()
                .is_some_and(|at| rect.contains(at))
    });
    if pressed {
        screens.workspace.model.focus_pane(pane);
    }
    let Some(kept) = screens.workspace.model.pane(pane).cloned() else {
        return;
    };
    let tabs: Vec<Shown> = kept.tabs().iter().map(|tab| shown(screens, tab)).collect();
    let name = tr!("Open tabs of pane {number}", number = number);
    bar(
        ui,
        Some(pane),
        &name,
        &tabs,
        kept.focused(),
        true,
        screens,
        queued,
    );
    if let Some(tab) = kept.focused() {
        let focused = screens.workspace.model.focused_pane() == pane;
        body(ui, tab, focused, screens, queued);
    }
}

/// The panes one at a time (UX-022): one bar with every tab, those of the focused pane first,
/// and the focused tab below it.
fn one_at_a_time(ui: &mut Ui, _rect: Rect, screens: &mut Screens, queued: &mut Vec<(Action, Via)>) {
    let model = &screens.workspace.model;
    let focused_pane = model.focused_pane();
    let mut order = vec![focused_pane];
    order.extend(
        model
            .pane_order()
            .into_iter()
            .filter(|pane| *pane != focused_pane),
    );
    let tabs: Vec<Shown> = order
        .iter()
        .filter_map(|pane| model.pane(*pane))
        .flat_map(|pane| pane.tabs().iter())
        .map(|tab| shown(screens, tab))
        .collect();
    let focused = model.focused_tab().map(Tab::id);
    bar(
        ui,
        Some(focused_pane),
        &tr!("Open tabs"),
        &tabs,
        focused,
        true,
        screens,
        queued,
    );
    if let Some(tab) = focused {
        body(ui, tab, true, screens, queued);
    }
}

/// A tab bar (UX-021): the tabs in a row that scrolls sideways when they do not fit, with
/// **All tabs** then. `pane` is the pane its tabs are dropped into; `selected` the tab it shows.
#[expect(
    clippy::too_many_arguments,
    reason = "what one bar shows and where what it asks for goes; grouping them would only \
              rename them"
)]
fn bar(
    ui: &mut Ui,
    pane: Option<PaneId>,
    name: &str,
    tabs: &[Shown],
    selected: Option<TabId>,
    in_workspace: bool,
    screens: &mut Screens,
    queued: &mut Vec<(Action, Via)>,
) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let look = Look::of(ui.ctx());
    let scroll_id = ui.scope_id().with((ident!("tab-bar"), pane));
    let overflow_id = scroll_id.with(ident!("overflows"));
    let overflows = ui
        .data(|data| data.get_temp::<bool>(overflow_id))
        .unwrap_or(false);
    let mut rects: Vec<(TabId, Rect)> = Vec::new();
    let inner = ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::TabList)
            .accessibility_label(name),
        |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(
                    tokens::margin(space::S),
                    tokens::margin(space::XS),
                ))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let button = look.control_height().max(look.min_target());
                        let room = if overflows {
                            (ui.available_width() - button - ui.spacing().item_spacing.x).max(0.0)
                        } else {
                            ui.available_width()
                        };
                        let output = ui
                            .allocate_ui(Vec2::new(room, look.control_height()), |ui| {
                                ScrollArea::horizontal()
                                    .id_salt(scroll_id)
                                    .auto_shrink([false, true])
                                    .scroll_bar_visibility(
                                        egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                                    )
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            for shown in tabs {
                                                let rect = one_tab(
                                                    ui, shown, selected, scroll_id, screens, queued,
                                                );
                                                rects.push((shown.id, rect));
                                            }
                                        });
                                    })
                            })
                            .inner;
                        let content = output.content_size.x;
                        let fits = content <= output.inner_rect.width() + tokens::shape::HALF;
                        if fits == overflows {
                            ui.data_mut(|data| data.insert_temp(overflow_id, !fits));
                            ui.ctx().request_repaint();
                        }
                        if overflows {
                            all_tabs(ui, tabs, selected, queued);
                        }
                    });
                });
        },
    );
    let rect = inner.response.rect;
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(stroke::HAIRLINE, palette.border),
    );
    if in_workspace && let Some(pane) = pane {
        drop_target(ui, rect, pane, &rects, screens, queued);
    }
}

/// One tab of a bar, with its context menu and its drag. Returns where it was drawn.
fn one_tab(
    ui: &mut Ui,
    shown: &Shown,
    selected: Option<TabId>,
    bar_id: Id,
    screens: &mut Screens,
    queued: &mut Vec<(Action, Via)>,
) -> Rect {
    let is_selected = selected == Some(shown.id);
    let drawn = ui
        .push_id(shown.id, |ui| {
            marked_workspace_tab(
                ui,
                &shown.title,
                shown.environment,
                is_selected,
                &shown.marks,
            )
        })
        .inner;
    if screens.workspace.focus_tab == Some(shown.id) {
        drawn.tab.request_focus();
        screens.workspace.focus_tab = None;
    }
    // The selected tab is scrolled into view when it becomes the selected one or the bar
    // changes width, and a tab when it takes the focus.
    let shown_id = bar_id.with(ident!("shown"));
    let seen = (shown.id, ui.clip_rect().width().to_bits());
    let newly_selected =
        is_selected && ui.data(|data| data.get_temp::<(TabId, u32)>(shown_id)) != Some(seen);
    if newly_selected {
        ui.data_mut(|data| data.insert_temp(shown_id, seen));
    }
    if newly_selected || drawn.tab.gained_focus() {
        drawn.tab.scroll_to_me(None);
    }
    if drawn.tab.drag_started() {
        DragAndDrop::set_payload(ui.ctx(), Dragged(shown.id));
    }
    let via = Via::opened_by(&drawn.tab);
    if drawn.closed {
        queued.push((Action::CloseTab(shown.id), Via::default()));
    } else if drawn.activated {
        queued.push((Action::ShowTab(shown.id), via));
    }
    let _ = context_menu(ui, &drawn.tab, |ui| {
        if let Some(action) = tab_menu(ui, shown.id, screens) {
            // Focusing the next or previous pane from a tab's menu goes from that tab's pane,
            // as a secondary click on it, which focuses its pane, does (UX-028).
            if matches!(action, Action::FocusNextPane | Action::FocusPreviousPane)
                && let Some((pane, _)) = screens.workspace.model.locate(shown.id)
            {
                screens.workspace.model.focus_pane(pane);
            }
            let keyboard = !ui.input(|input| input.pointer.any_released());
            queued.push((
                action,
                Via {
                    opener: Some(drawn.tab.id),
                    keyboard,
                },
            ));
            ui.close();
        }
    });
    drawn.rect
}

/// Where a tab dragged over the bar at `rect` goes: before the first tab whose middle is right
/// of the pointer, in that tab's pane, or after the last tab, in its pane; `pane` when the bar
/// has no tab. A bar that shows the panes one at a time holds the tabs of several panes, so the
/// place is always counted in the pane of the tab it is next to, never across panes (UX-021,
/// UX-022). Drawn as a mark, and done when the pointer is released.
fn drop_target(
    ui: &Ui,
    rect: Rect,
    pane: PaneId,
    rects: &[(TabId, Rect)],
    screens: &Screens,
    queued: &mut Vec<(Action, Via)>,
) {
    let Some(Dragged(tab)) = DragAndDrop::payload::<Dragged>(ui.ctx()).map(|payload| *payload)
    else {
        return;
    };
    let Some(pointer) = ui.input(|input| input.pointer.hover_pos()) else {
        return;
    };
    if !rect.contains(pointer) {
        return;
    }
    let index = rects
        .iter()
        .take_while(|(_, drawn)| drawn.center().x < pointer.x)
        .count();
    let x = rects
        .get(index)
        .map(|(_, drawn)| drawn.left())
        .or_else(|| rects.last().map(|(_, drawn)| drawn.right()))
        .unwrap_or(rect.left() + space::S);
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.painter().vline(
        x,
        rect.y_range(),
        Stroke::new(stroke::MARK, FOCUSED_PANE.color(&palette)),
    );
    if ui.input(|input| input.pointer.any_released()) {
        let _ = DragAndDrop::take_payload::<Dragged>(ui.ctx());
        let model = &screens.workspace.model;
        let place = match rects.get(index) {
            Some((before, _)) => model.locate(*before),
            None => rects
                .last()
                .and_then(|(last, _)| model.locate(*last))
                .map(|(pane, at)| (pane, at.saturating_add(1))),
        };
        let (pane, index) = place.unwrap_or((pane, index));
        queued.push((Action::MoveTabTo(tab, pane, index), Via::default()));
    }
}

/// **All tabs** (UX-021): every tab of the bar in order with its connection and environment
/// tag; choosing one focuses it.
fn all_tabs(ui: &mut Ui, tabs: &[Shown], selected: Option<TabId>, queued: &mut Vec<(Action, Via)>) {
    let button = IconButton::new(Icon::ChevronDown, tr!("All tabs")).show(ui);
    let mut chosen = None;
    let _ = Popup::menu(&button).show(|ui| {
        ui.set_min_width(tokens::shape::MENU_WIDTH);
        for shown in tabs {
            let tag = shown
                .environment
                .map(crate::components::chip::Environment::name)
                .unwrap_or_default();
            let mut item = MenuItem::new(tr!(
                "{title} · {connection} · {tag}",
                title = shown.title.as_str(),
                connection = shown.connection.as_str(),
                tag = tag
            ));
            if let Some(environment) = shown.environment {
                item = item.icon(environment.icon());
            }
            if selected == Some(shown.id) {
                item = item.icon(Icon::Check);
            }
            if item.show(ui).clicked() {
                chosen = Some(shown.id);
                ui.close();
            }
        }
    });
    crate::components::menu::return_focus_on_close(
        ui,
        &button,
        Popup::default_response_id(&button),
    );
    if let Some(tab) = chosen {
        queued.push((
            Action::ShowTab(tab),
            Via {
                opener: Some(button.id),
                keyboard: true,
            },
        ));
    }
}

/// The items of a tab's context menu (UX-021, UX-022, UX-307 to UX-310, UX-028), each with its
/// shortcut. Returns the action chosen.
fn tab_menu(ui: &mut Ui, tab: TabId, screens: &Screens) -> Option<Action> {
    let model = &screens.workspace.model;
    let kept = model.tab(tab)?;
    let mac = ui.ctx().os() == egui::os::OperatingSystem::Mac;
    let platform = screens.platform;
    let mut chosen = None;
    let mut item = |ui: &mut Ui, label: String, action: Action, disabled: Option<String>| {
        let mut entry = MenuItem::new(label);
        if let Some(shortcut) = action.shortcut(platform, mac) {
            entry = entry.shortcut(shortcut);
        }
        if let Some(reason) = disabled {
            entry = entry.disabled(reason);
        }
        if entry.show(ui).clicked() {
            chosen = Some(action);
        }
    };
    item(ui, tr!("Close"), Action::CloseTab(tab), None);
    let others = model.others(tab);
    item(
        ui,
        tr!("Close others"),
        Action::CloseOtherTabs(tab),
        others
            .is_empty()
            .then(|| tr!("No other unpinned tab is open in this pane")),
    );
    let right = model.to_the_right(tab);
    item(
        ui,
        tr!("Close to the right"),
        Action::CloseTabsToTheRight(tab),
        right
            .is_empty()
            .then(|| tr!("No unpinned tab is open to the right of this one")),
    );
    ui.separator();
    item(
        ui,
        tr!("Move left"),
        Action::MoveTabLeft(tab),
        (!model.can_move(tab, true)).then(|| tr!("This tab is first among its kind")),
    );
    item(
        ui,
        tr!("Move right"),
        Action::MoveTabRight(tab),
        (!model.can_move(tab, false)).then(|| tr!("This tab is last among its kind")),
    );
    item(
        ui,
        tr!("Move to the next pane"),
        Action::MoveTabToNextPane(tab),
        (model.pane_count() <= 1).then(|| tr!("There is no other pane")),
    );
    if kept.pinned() {
        item(ui, tr!("Unpin"), Action::UnpinTab(tab), None);
    } else {
        item(ui, tr!("Pin"), Action::PinTab(tab), None);
    }
    item(ui, tr!("Duplicate"), Action::DuplicateTab(tab), None);
    item(ui, tr!("Rename…"), Action::RenameTab(tab), None);
    if kept.custom_title().is_some() {
        item(
            ui,
            tr!("Use the automatic title"),
            Action::ResetTabTitle(tab),
            None,
        );
    }
    item(
        ui,
        tr!("Change connection…"),
        Action::ChangeConnection(tab),
        (screens.connections.listed().len() <= 1)
            .then(|| tr!("There is no other saved connection")),
    );
    ui.separator();
    // The pane actions act on this tab's pane, whichever tab is shown or focused (UX-028).
    item(
        ui,
        tr!("Split right"),
        Action::SplitRight(tab),
        screens.workspace.split_refusal(tab, Direction::Right),
    );
    item(
        ui,
        tr!("Split below"),
        Action::SplitBelow(tab),
        screens.workspace.split_refusal(tab, Direction::Below),
    );
    let single = (model.pane_count() <= 1).then(|| tr!("There is no other pane"));
    item(
        ui,
        tr!("Focus next pane"),
        Action::FocusNextPane,
        single.clone(),
    );
    item(
        ui,
        tr!("Focus previous pane"),
        Action::FocusPreviousPane,
        single,
    );
    ui.separator();
    item(
        ui,
        tr!("Reopen closed tab"),
        Action::ReopenClosedTab,
        model
            .closed()
            .is_empty()
            .then(|| tr!("No tab was closed in this session")),
    );
    if let Some(action) = recently_closed_menu(ui, screens) {
        chosen = Some(action);
    }
    let own = screens.workspace.type_actions(tab);
    if !own.is_empty() {
        ui.separator();
        for action in own {
            let mut entry = MenuItem::new(action.title);
            if let Some(reason) = action.disabled {
                entry = entry.disabled(reason);
            }
            if entry.show(ui).clicked() {
                chosen = Some(Action::TabTypeAction(tab, action.key));
            }
        }
    }
    chosen
}

/// The menu named **Recently closed** (UX-308), inside another menu: the last tabs closed in
/// this session, the most recent first, each with its title, connection and environment tag.
/// Returns the action of the one chosen.
pub(crate) fn recently_closed_menu(ui: &mut Ui, screens: &Screens) -> Option<Action> {
    let mut chosen = None;
    let _ = ui.menu_button(tr!("Recently closed"), |ui| {
        ui.set_min_width(tokens::shape::MENU_WIDTH);
        let closed = screens.workspace.model.closed();
        if closed.is_empty() {
            let _ = MenuItem::new(tr!("No tab was closed in this session"))
                .disabled(tr!("Tabs you close in this session are listed here"))
                .show(ui);
        }
        for (index, entry) in closed.iter().enumerate() {
            let view = screens.connections.get(&entry.visit.place.connection);
            let connection = view.map_or_else(
                || entry.visit.place.connection.clone(),
                connections::short_name,
            );
            let tag = view
                .map(|view| connections::environment(view).name())
                .unwrap_or_default();
            let mut item = MenuItem::new(tr!(
                "{title} · {connection} · {tag}",
                title = entry.shown_title.as_str(),
                connection = connection,
                tag = tag
            ));
            if let Some(view) = view {
                item = item.icon(connections::environment(view).icon());
            }
            if index == 0
                && let Some(shortcut) = Action::ReopenClosedTab.shortcut(
                    screens.platform,
                    ui.ctx().os() == egui::os::OperatingSystem::Mac,
                )
            {
                item = item.shortcut(shortcut);
            }
            if item.show(ui).clicked() {
                chosen = Some(Action::ReopenClosed(index));
                ui.close();
            }
        }
    });
    chosen
}

/// The focused tab of a pane: its toolbar, then its content or its "Not loaded" state.
fn body(
    ui: &mut Ui,
    tab: TabId,
    focused_pane: bool,
    screens: &mut Screens,
    queued: &mut Vec<(Action, Via)>,
) {
    let Some(kept) = screens.workspace.model.tab(tab).cloned() else {
        return;
    };
    let visit = kept.visit().clone();
    let navigates = screens.workspace.navigates(&kept);
    let request = screens.workspace.load_request(&kept);
    if navigates {
        toolbar(ui, &kept, screens, queued, focused_pane);
    }
    let shows = kept.loaded() || request.is_none();
    ui.push_id((ident!("tab-body"), tab), |ui| {
        if shows {
            super::with_content(screens, tab, visit, |content, cx| {
                cx.focused_pane = focused_pane;
                content.show(ui, cx);
            });
        } else {
            let request = request.unwrap_or_default();
            not_loaded(ui, tab, &request, focused_pane, screens, queued);
        }
    });
}

/// The toolbar of a tab that moves from resource to resource: **Back**, **Forward** and
/// **Clear results** (UX-023, UX-311), then its type's own controls.
fn toolbar(
    ui: &mut Ui,
    tab: &Tab,
    screens: &mut Screens,
    queued: &mut Vec<(Action, Via)>,
    focused_pane: bool,
) {
    let id = tab.id();
    let has_results = screens.workspace.has_results(id);
    let visit = tab.visit().clone();
    let inner = ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::Toolbar)
            .accessibility_label(tr!("Tab toolbar")),
        |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(
                    tokens::margin(space::S),
                    tokens::margin(space::XS),
                ))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let mut back = IconButton::new(Icon::ChevronLeft, tr!("Back"));
                        if !tab.can_go_back() {
                            back = back.disabled(tr!("Nothing visited in this tab before this"));
                        }
                        let back = back.show(ui);
                        if back.clicked() {
                            queued.push((Action::Back(id), Via::opened_by(&back)));
                        }
                        let mut forward = IconButton::new(Icon::ChevronRight, tr!("Forward"));
                        if !tab.can_go_forward() {
                            forward =
                                forward.disabled(tr!("Nothing visited in this tab after this"));
                        }
                        let forward = forward.show(ui);
                        if forward.clicked() {
                            queued.push((Action::Forward(id), Via::opened_by(&forward)));
                        }
                        let clear = Button::quiet(tr!("Clear results"))
                            .icon(Icon::Eraser)
                            .disabled_if(
                                (!has_results).then(|| tr!("No results are loaded in this tab")),
                            )
                            .show(ui);
                        if clear.clicked() {
                            queued.push((Action::ClearResults(id), Via::opened_by(&clear)));
                        }
                        super::with_content(screens, id, visit, |content, cx| {
                            cx.focused_pane = focused_pane;
                            content.toolbar(ui, cx);
                        });
                    });
                });
        },
    );
    let palette = *Palette::of(ui.visuals().dark_mode);
    let rect = inner.response.rect;
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(stroke::HAIRLINE, palette.border),
    );
}

/// The "Not loaded" state (UX-024): what **Load** will request, and **Load**.
fn not_loaded(
    ui: &mut Ui,
    tab: TabId,
    request: &str,
    focused_pane: bool,
    screens: &mut Screens,
    queued: &mut Vec<(Action, Via)>,
) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ScrollArea::vertical()
        .id_salt((ident!("not-loaded"), tab))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            crate::app::shell::column(ui, |ui| {
                if focused_pane && screens.notices(ui, false) {
                    screens.data_asked = true;
                }
                ui.label(
                    RichText::new(tr!("Not loaded"))
                        .text_style(Type::Heading.style())
                        .color(NOT_LOADED_TITLE.color(&palette)),
                );
                ui.add_space(space::XS);
                ui.label(
                    Type::Body
                        .wrapped(tr!("Load will request {what}.", what = request))
                        .color(NOT_LOADED_TEXT.color(&palette)),
                );
                ui.add_space(space::M);
                let load = Button::primary(tr!("Load")).icon(Icon::RefreshCw).show(ui);
                if load.clicked() {
                    queued.push((Action::LoadTab(tab), Via::opened_by(&load)));
                }
            });
        });
}

/// The splitter between the two parts of a split (UX-022): named after the panes it divides,
/// moved by dragging or by the keys of the Splitter component.
fn divider(ui: &mut Ui, found: &Splitter, numbers: &[PaneId], screens: &mut Screens) {
    let names = |panes: &[PaneId]| -> String {
        let listed: Vec<String> = panes
            .iter()
            .filter_map(|pane| numbers.iter().position(|kept| kept == pane))
            .map(|at| at.saturating_add(1).to_string())
            .collect();
        match listed.as_slice() {
            [one] => tr!("pane {number}", number = one.as_str()),
            many => tr!("panes {numbers}", numbers = many.join(", ")),
        }
    };
    let name = tr!(
        "Between {first} and {second}",
        first = names(&found.first),
        second = names(&found.second)
    );
    let look = Look::of(ui.ctx());
    let grab = tokens::shape::SPLITTER_GRAB.max(look.min_target());
    let line = rect_of(found.line);
    let (strip, split, length) = match found.direction {
        Direction::Right => (
            Rect::from_center_size(line.center(), Vec2::new(grab, line.height())),
            Split::Horizontal,
            line.height(),
        ),
        Direction::Below => (
            Rect::from_center_size(line.center(), Vec2::new(line.width(), grab)),
            Split::Vertical,
            line.width(),
        ),
    };
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt((ident!("pane-splitter"), found.split))
            .max_rect(strip)
            .layout(Layout::left_to_right(Align::Min)),
    );
    let mut position = found.position;
    let response = splitter(
        &mut child,
        &name,
        split,
        &mut position,
        found.min..=found.max,
        length,
    );
    if response.changed() && found.total > 0.0 {
        screens
            .workspace
            .model
            .set_ratio(found.split, position / found.total);
    }
}
