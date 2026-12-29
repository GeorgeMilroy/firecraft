//! The inspector: the details of the current document beside the table (FS-027 to FS-029), with
//! its fields, its JSON and what is known of it; how wide it is, and opening it with the keyboard
//! (UX-002). It shows what the rows hold and reads nothing. Beside panels it is of the current
//! document of the panel in use, whose path it names.

use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::DataView;
use firecraft_ui_core::app::front::firestore::document::{Section, size_of};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::{Action, Front};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::shell::{Region, Which};
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::json_state::{JsonForm, JsonSource, JsonViewState, Prepared};
use firecraft_ui_core::data_views::rows::DataRow;
use firecraft_ui_core::data_views::settings::DisplaySettings;
use firecraft_ui_core::tokens::shape::{HALF, SPLITTER_STEP, SPLITTER_STEP_LARGE};
use firecraft_ui_core::tokens::shell::{INSPECTOR_MAX_SHARE, SIDE_MIN};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, DragMoveEvent, ElementId, Empty, Entity, FocusHandle, KeyDownEvent,
    MouseButton, Orientation, Role, Stateful, Subscription, Window, div, px,
};

use super::super::AppView;
use super::super::areas::held;
use super::super::parts::{facts, region};
use super::document::{facts_of, near_said, section_icon, section_id};
use super::panes::{Pane, Shows, Way, input, wide};
use super::show::{LINE, Lines, Showing};
use super::tab::read;
use crate::clipboard;
use crate::components::choice::Item;
use crate::components::details::{Body, Details};
use crate::components::scroll::ScrollArea;
use crate::components::table::{Column, Event, Table};
use crate::components::{Look, inner_ring, is_ringed};
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// What is dragged when the inspector's edge is: the tab whose inspector it is.
struct Edge(TabId);

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The ring of the edge that `.0` is the focus of, while the keyboard is there.
#[derive(IntoElement)]
struct Ring(FocusHandle);

impl RenderOnce for Ring {
    fn render(self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let ringed = is_ringed(&self.0, Look::Live, window);
        let place = div().absolute().inset_0();
        place.when(ringed, |el| el.child(inner_ring(&theme, theme.radius_row)))
    }
}

/// The edge of something that is `now` so wide, within `range`, which is dragged or moved with the
/// keys (UX-022).
pub(super) fn edge(
    id: impl Into<ElementId>,
    label: String,
    (now, [least, most]): (f32, [f32; 2]),
    focus: FocusHandle,
    theme: &Theme,
) -> Stateful<Div> {
    let c = theme.colors;
    let half = theme.shell.splitter * HALF;
    div()
        .id(id)
        .semantics(Role::Splitter, label, States::default())
        .aria_orientation(Orientation::Vertical)
        .aria_numeric_value(f64::from(now))
        .aria_min_numeric_value(f64::from(least))
        .aria_max_numeric_value(f64::from(most))
        .track_focus(&focus.clone().tab_stop(true))
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(theme.shell.splitter))
        // What lies under it is not pressed with it.
        .occlude()
        .cursor_col_resize()
        .group("edge")
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(half))
                .w(theme.hairline)
                .bg(c.border)
                .group_hover("edge", move |style| style.bg(c.accent)),
        )
        .child(Ring(focus))
}

/// How wide the key of `event` makes what is `now` so wide, with its edge on the right side or on
/// the left; none for a key that does not move an edge.
pub(super) fn width_with(
    event: &KeyDownEvent,
    now: f32,
    [least, most]: [f32; 2],
    on_the_right: bool,
) -> Option<f32> {
    let step = if event.keystroke.modifiers.shift {
        SPLITTER_STEP_LARGE
    } else {
        SPLITTER_STEP
    };
    let by = if on_the_right { step } else { -step };
    Some(match event.keystroke.key.as_str() {
        "left" => now - by,
        "right" => now + by,
        "home" => least,
        "end" => most,
        _ => return None,
    })
}

/// What the inspector shows was made of: the row, the state of the rows it is from, the section,
/// which JSON, and how values are shown.
type Of = (Shows, u64, Section, JsonForm, DisplaySettings);

/// What the inspector shows besides the fields.
#[derive(Default)]
pub(super) struct Rest {
    of: Option<Of>,
    text: Option<Text>,
    facts: Option<Entity<Facts>>,
}

/// The JSON of the document.
struct Text {
    json: JsonViewState,
    prepared: Rc<Prepared>,
    lines: Entity<Table>,
    _events: Subscription,
}

/// What is known of the document.
struct Facts {
    rows: Vec<(String, String, Type)>,
}

impl Render for Facts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        ScrollArea::new(
            "details-facts",
            [tr!("Metadata").into(), tr!("Metadata, across").into()],
            div()
                .w_full()
                .p(theme.space.m)
                .child(facts(&self.rows, true, &theme)),
        )
        .down_only()
    }
}

impl AppView {
    /// Brings what the panel shows besides the fields in line with the current `row` at `spot`,
    /// which `partial` says holds not all of its fields.
    #[allow(clippy::too_many_arguments, reason = "the parts of one panel")]
    pub(super) fn sync_rest(
        &self,
        tab: TabId,
        rest: &mut Rest,
        panel: &Entity<Details>,
        (shows, row, revision, partial): (&Shows, &DataRow, u64, bool),
        spot: &Spot,
        show: &Showing,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return;
        };
        let (section, form) = (collection.looks.section, collection.looks.beside);
        let of = (
            shows.clone(),
            revision,
            section,
            form,
            show.settings.clone(),
        );
        if rest.of.as_ref() == Some(&of) {
            return;
        }
        let moved = rest.of.as_ref().map(|it| &it.0) != Some(shows);
        rest.of = Some(of);
        // The size of a document that was not read whole is not known.
        let edition = self.front.firestore.edition(spot);
        let size = size_of(spot, row, edition).filter(|_| !partial);
        let warning = size.as_ref().and_then(near_said);
        let body = match section {
            Section::Fields => {
                rest.text = None;
                rest.facts = None;
                Body::Fields
            }
            Section::Json => {
                rest.facts = None;
                self.sync_text(
                    tab,
                    &mut rest.text,
                    row,
                    (revision, form, moved),
                    show,
                    window,
                    cx,
                )
            }
            Section::Metadata => {
                rest.text = None;
                let rows = facts_of(spot, row, size.as_ref(), partial, show);
                let shown = rest
                    .facts
                    .get_or_insert_with(|| cx.new(|_| Facts { rows: Vec::new() }));
                shown.update(cx, |facts, cx| {
                    facts.rows = rows;
                    cx.notify();
                });
                Body::Facts(shown.clone().into())
            }
        };
        let item = |section: &Section| {
            Item::new(section_id(*section), section.name()).icon(section_icon(*section))
        };
        let items = Section::ALL.iter().map(item).collect();
        let chosen = Section::ALL.iter().position(|it| *it == section);
        panel.update(cx, |panel, cx| {
            panel.set_warning(warning, cx);
            panel.set_sections(items, chosen.unwrap_or(0), body, cx);
        });
    }

    #[allow(clippy::too_many_arguments, reason = "the parts of one text")]
    fn sync_text(
        &self,
        tab: TabId,
        text: &mut Option<Text>,
        row: &DataRow,
        (revision, form, moved): (u64, JsonForm, bool),
        show: &Showing,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Body {
        let theme = Theme::of(cx);
        let mut json = JsonViewState {
            form,
            ..JsonViewState::default()
        };
        json.prepare(&input(JsonSource::Fields(&row.fields), revision, show));
        if let Some(before) = text.as_ref().filter(|_| !moved)
            && before.json.text() == json.text()
        {
            json.folded.clone_from(&before.json.folded);
            json.refresh_visible();
        }
        let prepared = Rc::new(json.prepared.clone());
        let width = wide(prepared.widest.saturating_add(4), &theme) + theme.shell.indent;
        let columns = vec![Column::new(LINE, tr!("JSON"), width).fills()];
        let rows = Rc::new(Lines::new(&json, prepared.clone()));
        let (typed, large) = (form == JsonForm::Typed, json.is_large());
        if let Some(before) = text {
            before.lines.update(cx, |lines, cx| {
                lines.set_columns(columns, cx);
                lines.set_rows(rows, cx);
            });
            before.json = json;
            before.prepared = prepared;
            let lines = before.lines.clone();
            return Body::Json {
                text: lines.into(),
                typed,
                large,
            };
        }
        let bars = [tr!("Lines").into(), tr!("Lines, across").into()];
        let name = tr!("JSON of the document");
        let lines = cx.new(|cx| {
            Table::new(name, bars, columns, rows, cx)
                .lines()
                .numbered()
                .data()
        });
        let events = cx.subscribe_in(&lines, window, move |this, _, event, _, cx| match event {
            Event::Fold(row) => this.fold_beside(tab, *row, cx),
            Event::Copy => this.copy_beside(tab, cx),
            _ => {}
        });
        *text = Some(Text {
            json,
            prepared,
            lines: lines.clone(),
            _events: events,
        });
        Body::Json {
            text: lines.into(),
            typed,
            large,
        }
    }

    fn fold_beside(&mut self, tab: TabId, row: usize, cx: &mut Context<Self>) {
        let pane = self.pane_mut(tab).and_then(Pane::rest_mut);
        let Some(text) = pane.and_then(|rest| rest.text.as_mut()) else {
            return;
        };
        if let Some(line) = text.json.visible.get(row).copied() {
            text.json.toggle_fold(line);
        }
        let rows = Rc::new(Lines::new(&text.json, text.prepared.clone()));
        text.lines.update(cx, |lines, cx| lines.set_rows(rows, cx));
    }

    /// Copies the JSON that the inspector of `tab` shows, whole.
    pub(super) fn copy_beside(&self, tab: TabId, cx: &mut Context<Self>) {
        let rest = self.pane(tab).and_then(Pane::rest);
        if let Some(text) = rest.and_then(|rest| rest.text.as_ref()) {
            clipboard::write(text.json.text().to_owned(), cx).detach();
        }
    }

    /// Shows another section of the inspector of `tab`.
    pub(super) fn show_section(
        &mut self,
        tab: TabId,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let section = Section::ALL.get(at).copied();
        if let Some((section, collection)) = section.zip(self.front.firestore.collection_mut(tab)) {
            collection.looks.section = section;
        }
        self.settle(window, cx);
    }

    pub(super) fn show_form(
        &mut self,
        tab: TabId,
        typed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.looks.beside = if typed {
                JsonForm::Typed
            } else {
                JsonForm::Plain
            };
        }
        self.settle(window, cx);
    }

    /// Opens or closes the inspector of the table in front. Where one region is shown at a time
    /// it is a page: the current document in a tab of its own (UX-041).
    pub(in crate::app) fn toggle_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_in_front() else {
            return;
        };
        let Some(collection) = self.front.firestore.collection(tab) else {
            return;
        };
        let of_panels = collection.looks.view == DataView::Panels;
        if self.class_in(tab) == LayoutClass::Compact {
            let one = if of_panels {
                collection.detailed().there().cloned()
            } else {
                self.meant(tab, None, cx).and_then(|meant| meant.one)
            };
            if let Some(spot) = one {
                self.perform(read(Reading::Open(spot)), window, cx);
            }
            return;
        }
        let has_place = matches!(self.current_way(tab), Some(Way::Table | Way::Panel(_)));
        let open = collection.looks.details == Some(true) && has_place;
        if !has_place && let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.looks.view = Default::default();
        }
        self.show_details(tab, !open, window, cx);
        self.perform(Action::ToggleInspector, window, cx);
    }

    /// Whether the tab in front is one that has an inspector.
    pub(in crate::app) fn has_inspector(&self) -> bool {
        let tab = self.tab_in_front();
        tab.is_some_and(|tab| self.front.firestore.collection(tab).is_some())
    }

    /// The least and the most that the inspector of `tab` can be wide, in points at the usual
    /// scale: the table keeps room beside it.
    fn inspector_range(&self, tab: TabId) -> [f32; 2] {
        let area = self.front.workspace_area();
        let pane = self.front.workspace.locate(tab).map(|(pane, _)| pane);
        let panes = self.front.workspace.arrange(area).panes;
        let of = panes.iter().find(|(id, _)| Some(*id) == pane);
        let width = of.map_or(area.width, |(_, area)| area.width);
        [SIDE_MIN, (width * INSPECTOR_MAX_SHARE).max(SIDE_MIN)]
    }

    /// How wide the inspector of `tab` is drawn: as the user left it, within what there is.
    pub(super) fn inspector_width(&self, tab: TabId) -> f32 {
        let [least, most] = self.inspector_range(tab);
        let wanted = self.front.sides.get(self.class).inspector.width;
        wanted.max(least).min(most)
    }

    fn set_inspector_width(&mut self, tab: TabId, width: f32, cx: &mut Context<Self>) {
        let [least, most] = self.inspector_range(tab);
        let width = width.max(least).min(most);
        self.front
            .set_side_width(self.class, Which::Inspector, width);
        cx.notify();
    }

    /// `data` with the inspector `shown` beside it, and the edge between them.
    pub(super) fn with_inspector(
        &self,
        tab: TabId,
        data: Div,
        shown: AnyElement,
        edge: &FocusHandle,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let width = px(self.inspector_width(tab) * theme.scale);
        let scale = theme.scale;
        data.on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<Edge>, _, cx| {
                if event.drag(cx).0 == tab {
                    let right = f32::from(event.bounds.right());
                    let width = (right - f32::from(event.event.position.x)) / scale;
                    this.edge_dragged = true;
                    this.set_inspector_width(tab, width, cx);
                }
            }),
        )
        .child(
            held(
                (self.tab_in_front() == Some(tab)).then_some(&self.areas.details),
                // The edge is drawn over the details, half of it over the table.
                region("inspector", Region::Inspector, Role::Group)
                    .relative()
                    .flex_none()
                    .w(width)
                    .h_full()
                    .child(shown)
                    .child(self.inspector_edge(tab, edge.clone(), theme, cx)),
            )
            .h_full(),
        )
    }

    /// The edge of the inspector, moved by dragging and with the keys; pressed twice it goes back
    /// to where it usually is.
    fn inspector_edge(
        &self,
        tab: TabId,
        focus: FocusHandle,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let now = self.inspector_width(tab);
        let range = self.inspector_range(tab);
        let label = tr!("Width of the details");
        edge("inspector-width", label, (now, range), focus, theme)
            .left(px(-theme.shell.splitter * HALF))
            .on_drag(Edge(tab), |edge, _, _, cx| {
                let edge = Edge(edge.0);
                cx.new(|_| edge)
            })
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                    if event.click_count == 2 {
                        let usual = Front::usual_width(this.class, Which::Inspector);
                        this.front
                            .set_side_width(this.class, Which::Inspector, usual);
                        this.edge_dragged = true;
                    }
                    this.let_edge_go(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_edge_go(cx)),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if let Some(width) = width_with(event, now, range, false) {
                    cx.stop_propagation();
                    this.set_inspector_width(tab, width, cx);
                    this.keep_panels(cx);
                }
            }))
    }

    /// The mouse was released, on the edge of a panel or anywhere else: how the panels stand is
    /// kept when that ended a drag of an edge.
    pub(in crate::app) fn let_edge_go(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.edge_dragged) {
            self.keep_panels(cx);
        }
    }

    /// Keeps how the side panels stand for the next start.
    pub(in crate::app) fn keep_panels(&mut self, cx: &mut Context<Self>) {
        self.front.keep_panels();
        cx.notify();
    }
}
