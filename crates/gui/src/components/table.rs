//! The table: any number of rows and columns, of which only those in view are built and drawn
//! (UX-100).
//!
//! It is one tab stop. The arrow keys, Home, End, Page Up and Page Down move the active cell,
//! which assistive technology is told of; Up from the first row reaches the column headers. A
//! row is selected by a click or Space, a range with Shift, and one more or one less with Ctrl
//! (Cmd on macOS). The view gives the rows through [`Rows`] and does what the [`Event`]s ask.

use std::collections::BTreeSet;
use std::ops::{Range, RangeInclusive};
use std::rc::Rc;

use gpui::accesskit::SortDirection;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, Div, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Role, ScrollEvent, SharedString, Size, Stateful, Window, canvas,
    container_query, div, point, px,
};

use super::scroll::{Axis, Extent, ScrollBar};
use super::spinner::spinner;
use super::value::Value;
use super::{Look, Use, inner_ring, is_ringed};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, capitals, inert, spoken};
use crate::theme::Theme;

/// How a cell is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Manner {
    #[default]
    Plain,
    /// A value in the color of its type. Numbers are drawn to the right, with digits that line
    /// up.
    Data(Value),
    /// The name of the row.
    Strong,
}

/// What is in one cell.
#[derive(Clone, Debug, Default)]
pub struct Cell {
    text: SharedString,
    spoken: Option<SharedString>,
    icon: Option<Icon>,
    manner: Manner,
}

impl Cell {
    #[must_use]
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn manner(mut self, manner: Manner) -> Self {
        self.manner = manner;
        self
    }

    /// What assistive technology reads in place of the text: "absent", or the full length of a
    /// long value (UX-102, UX-107).
    #[must_use]
    pub fn spoken(mut self, spoken: impl Into<SharedString>) -> Self {
        self.spoken = Some(spoken.into());
        self
    }

    /// The text as it is drawn.
    #[must_use]
    pub fn shown(self) -> SharedString {
        self.text
    }

    /// The icon of the value's type.
    #[must_use]
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// The rows of a table. A cell is asked for each time it is drawn, and no other cell is.
pub trait Rows {
    fn count(&self) -> usize;
    /// The cell of `row` in the column with the id `column`.
    fn cell(&self, row: usize, column: &str) -> Cell;
}

/// The order the rows have by a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Rising,
    Falling,
}

/// A column.
#[derive(Clone, Debug)]
pub struct Column {
    id: SharedString,
    label: SharedString,
    width: f32,
    pinned: bool,
    order: Option<Order>,
    icon: Option<Icon>,
    kind: SharedString,
}

impl Column {
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, width: f32) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            width,
            pinned: false,
            order: None,
            icon: None,
            kind: SharedString::default(),
        }
    }

    /// Stays at the left edge when the others scroll. Pinned columns come first.
    #[must_use]
    pub fn pinned(mut self) -> Self {
        self.pinned = true;
        self
    }

    #[must_use]
    pub fn order(mut self, order: Option<Order>) -> Self {
        self.order = order;
        self
    }

    /// Whether this is the column with the id `id`.
    #[must_use]
    pub fn is(&self, id: &str) -> bool {
        self.id == id
    }

    /// The type of the values, said beside the name.
    #[must_use]
    pub fn kind(mut self, kind: impl Into<SharedString>) -> Self {
        self.kind = kind.into();
        self
    }

    #[must_use]
    pub fn current_order(&self) -> Option<Order> {
        self.order
    }

    #[must_use]
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// What a table asks of the view.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A column header was used: sort by the column with this id, or offer how.
    Sort(SharedString),
    /// The column with this id has this width now.
    Resized(SharedString, f32),
    /// The selected rows changed.
    Selected,
    /// Enter, F2 or a double click on this cell: open or edit it.
    Opened { row: usize, column: SharedString },
    /// Copy the selected rows, or the active cell.
    Copy,
    /// Open the menu of this cell, or of the column header when there is no row, here.
    Menu {
        row: Option<usize>,
        column: SharedString,
        at: Point<Pixels>,
    },
}

/// A cell, or a column header when `row` is `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub row: Option<usize>,
    pub column: usize,
}

/// The sizes everything in the table is placed by, for one size of the element.
#[derive(Clone, Debug, Default, PartialEq)]
struct Frame {
    /// The left edge of each column in the content, and the right edge of the last. The numbers
    /// of the rows are before the first.
    edges: Vec<f64>,
    /// How many columns stay at the left.
    pinned: usize,
    header: f64,
    row: f64,
    /// The part of the element that cells are drawn in, without the bars and the header.
    width: f64,
    height: f64,
    down: Extent,
    across: Extent,
}

impl Frame {
    fn new(
        columns: &[Column],
        rows: usize,
        numbered: bool,
        offset: (f64, f64),
        size: Size<Pixels>,
        theme: &Theme,
    ) -> Self {
        let bar = f64::from(theme.widths.scroll_bar[0]);
        let header = f64::from(f32::from(theme.control) + f32::from(theme.space.xs));
        let row = f64::from(f32::from(theme.row));
        let (full_width, full_height) = (
            f64::from(f32::from(size.width)),
            f64::from(f32::from(size.height)),
        );
        let mut edge = if numbered { gutter(rows, theme) } else { 0.0 };
        let mut edges = vec![edge];
        for column in columns {
            edge += f64::from(column.width);
            edges.push(edge);
        }
        let content = (edge, to_f64(rows) * row);
        let body = (full_height - header).max(0.0);
        // A bar takes room, which can make the other one needed.
        let mut across = content.0 > full_width;
        let down = content.1 > body - if across { bar } else { 0.0 };
        across = across || content.0 > full_width - if down { bar } else { 0.0 };
        let width = full_width - if down { bar } else { 0.0 };
        let height = (body - if across { bar } else { 0.0 }).max(0.0);
        // Pinned columns that would leave no room for the others scroll with them.
        let pinned = columns.iter().take_while(|column| column.pinned).count();
        let held = edges.get(pinned).copied().unwrap_or(0.0);
        let pinned = if held > width * MOST_PINNED {
            0
        } else {
            pinned
        };
        let held = if pinned == 0 {
            edges.first().copied().unwrap_or(0.0)
        } else {
            held
        };
        let mut frame = Self {
            edges,
            pinned,
            header,
            row,
            width,
            height,
            down: Extent {
                offset: 0.0,
                view: height,
                content: content.1,
            },
            across: Extent {
                offset: 0.0,
                view: (width - held).max(0.0),
                content: content.0 - held,
            },
        };
        frame.across.offset = frame.across.clamp(offset.0);
        frame.down.offset = frame.down.clamp(offset.1);
        frame
    }

    fn edge(&self, column: usize) -> f64 {
        self.edges.get(column).copied().unwrap_or(0.0)
    }

    fn held(&self) -> f64 {
        self.edge(self.pinned)
    }

    fn column_width(&self, column: usize) -> f64 {
        self.edge(column.saturating_add(1)) - self.edge(column)
    }

    /// The width of the numbers of the rows.
    fn gutter(&self) -> f64 {
        self.edge(0)
    }

    /// The columns that scroll and are in view.
    fn columns(&self) -> Range<usize> {
        let count = self.edges.len().saturating_sub(1);
        let (from, to) = (
            self.held() + self.across.offset,
            self.held() + self.across.offset + self.across.view,
        );
        let first = self
            .edges
            .partition_point(|edge| *edge <= from)
            .saturating_sub(1);
        let last = self.edges.partition_point(|edge| *edge < to).min(count);
        first.max(self.pinned)..last.max(self.pinned)
    }

    fn rows(&self, count: usize) -> Range<usize> {
        if self.row <= 0.0 {
            return 0..0;
        }
        let first = whole(self.down.offset / self.row);
        let last = whole(((self.down.offset + self.height) / self.row).ceil());
        first.min(count)..last.min(count)
    }

    /// The left edge of a column in the element.
    fn left(&self, column: usize) -> f64 {
        if column < self.pinned {
            self.edge(column)
        } else {
            self.edge(column) - self.across.offset
        }
    }

    fn column_at(&self, x: f64) -> Option<usize> {
        if x < 0.0 || x >= self.width {
            return None;
        }
        let along = if x < self.held() {
            x
        } else {
            x + self.across.offset
        };
        let after = self.edges.partition_point(|edge| *edge <= along);
        after
            .checked_sub(1)
            .filter(|column| column.saturating_add(1) < self.edges.len())
    }

    fn row_at(&self, y: f64, count: usize) -> Option<usize> {
        let below = y - self.header;
        if below < 0.0 || below >= self.height || self.row <= 0.0 {
            return None;
        }
        Some(whole((below + self.down.offset) / self.row)).filter(|row| *row < count)
    }
}

/// The most of the width that pinned columns take.
const MOST_PINNED: f64 = 0.6;
/// The width of a digit in the monospace face, as a share of its size.
const DIGIT: f32 = 0.62;

/// The width that the numbers of `rows` rows take.
fn gutter(rows: usize, theme: &Theme) -> f64 {
    let digits = rows.max(1).to_string().chars().map(|_| DIGIT).sum::<f32>();
    let size = f32::from(Type::MonoSmall.size(theme));
    f64::from(digits * size + 2.0 * f32::from(theme.space.s))
}

/// How far the arrow keys change the width of a column.
const WIDTH_STEP: f32 = 1.25;

#[allow(clippy::cast_precision_loss, reason = "exact up to 2^53 rows")]
fn to_f64(count: usize) -> f64 {
    count as f64
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "saturates, and the numbers are not negative"
)]
fn whole(number: f64) -> usize {
    number as usize
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "a place in the element, which the toolkit counts in f32"
)]
fn near(number: f64) -> Pixels {
    px(number as f32)
}

/// A column whose edge is dragged: where the pointer took it, and its width then.
#[derive(Clone, Debug)]
struct Resizing {
    /// Its id: the columns may change while it is dragged.
    column: SharedString,
    from: f32,
    width: f32,
}

/// See the module documentation.
pub struct Table {
    name: SharedString,
    description: SharedString,
    empty: SharedString,
    bar_names: [SharedString; 2],
    focus: FocusHandle,
    columns: Vec<Column>,
    rows: Rc<dyn Rows>,
    usable: Use,
    look: Look,
    numbered: bool,
    /// Across and down.
    offset: (f64, f64),
    active: Place,
    /// The active cell is a header only because there were no rows.
    rowless: bool,
    selected: BTreeSet<usize>,
    /// Where a range selected with Shift begins.
    anchor: usize,
    resizing: Option<Resizing>,
    /// What was laid out last, and where.
    frame: Frame,
    bounds: Bounds<Pixels>,
}

impl EventEmitter<Event> for Table {}

impl Table {
    /// A table named `name`. `bar_names` are those of the scroll bar down the side and of the
    /// one along the bottom.
    pub fn new(
        name: impl Into<SharedString>,
        bar_names: [SharedString; 2],
        columns: Vec<Column>,
        rows: Rc<dyn Rows>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut table = Self {
            name: name.into(),
            description: SharedString::default(),
            empty: SharedString::default(),
            bar_names,
            focus: cx.focus_handle().tab_stop(true),
            columns,
            rows,
            usable: Use::default(),
            look: Look::default(),
            numbered: false,
            offset: (0.0, 0.0),
            active: Place {
                row: Some(0),
                column: 0,
            },
            rowless: false,
            selected: BTreeSet::new(),
            anchor: 0,
            resizing: None,
            frame: Frame::default(),
            bounds: Bounds::default(),
        };
        table.keep_active();
        table
    }

    /// Whether more rows may exist, and how many there are (UX-128).
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = description.into();
        self
    }

    /// What is said in place of the rows when there are none.
    #[must_use]
    pub fn empty(mut self, empty: impl Into<SharedString>) -> Self {
        self.empty = empty.into();
        self
    }

    /// Draws a state for the gallery.
    #[must_use]
    pub fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }

    /// Draws the number of each row before it.
    #[must_use]
    pub fn numbered(mut self) -> Self {
        self.numbered = true;
        self
    }

    /// Selects those of `rows` that exist from the start.
    #[must_use]
    pub fn selected_rows(mut self, rows: impl IntoIterator<Item = usize>) -> Self {
        let count = self.rows.count();
        self.selected = rows.into_iter().filter(|row| *row < count).collect();
        self
    }

    /// Other rows, such as more of them. The selection and the place stay where they still fit;
    /// [`Event::Selected`] tells that selected rows are gone.
    pub fn set_rows(&mut self, rows: Rc<dyn Rows>, cx: &mut Context<Self>) {
        self.rows = rows;
        let count = self.rows.count();
        self.keep_active();
        if !self.selected.split_off(&count).is_empty() {
            cx.emit(Event::Selected);
        }
        cx.notify();
    }

    pub fn set_columns(&mut self, columns: Vec<Column>, cx: &mut Context<Self>) {
        self.columns = columns;
        self.keep_active();
        cx.notify();
    }

    pub fn set_description(
        &mut self,
        description: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.description = description.into();
        cx.notify();
    }

    /// Whether rows are being loaded.
    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.usable = if busy { Use::Busy } else { Use::Ready };
        cx.notify();
    }

    #[must_use]
    pub fn selected(&self) -> &BTreeSet<usize> {
        &self.selected
    }

    #[must_use]
    pub fn active(&self) -> Place {
        self.active
    }

    #[must_use]
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Makes `place` active and brings it into view.
    pub fn go_to(&mut self, place: Place, cx: &mut Context<Self>) {
        self.active = place;
        self.keep_active();
        self.reveal();
        cx.notify();
    }

    /// Keeps the active cell and the start of a range among the rows and columns there are.
    fn keep_active(&mut self) {
        let last = self.rows.count().checked_sub(1);
        self.anchor = self.anchor.min(last.unwrap_or(0));
        self.active.row = match (self.active.row, last) {
            (Some(row), Some(last)) => Some(row.min(last)),
            // The first rows to come take the place back from the header it had to go to.
            (None, Some(_)) if self.rowless => Some(0),
            (row, _) => {
                self.rowless |= row.is_some();
                None
            }
        };
        self.rowless &= last.is_none();
        self.active.column = self.active.column.min(self.columns.len().saturating_sub(1));
    }

    /// Scrolls so that the active cell is in view.
    fn reveal(&mut self) {
        let frame = &self.frame;
        let toward = |offset: f64, from: f64, to: f64, view: f64| {
            if from < offset || to - from > view {
                from
            } else if to > offset + view {
                to - view
            } else {
                offset
            }
        };
        if let Some(row) = self.active.row {
            let top = to_f64(row) * frame.row;
            self.offset.1 = toward(self.offset.1, top, top + frame.row, frame.height);
        }
        let column = self.active.column;
        if column >= frame.pinned {
            let left = frame.edge(column) - frame.held();
            let right = left + frame.column_width(column);
            self.offset.0 = toward(self.offset.0, left, right, frame.across.view);
        }
    }

    fn scroll_to(&mut self, offset: (f64, f64), cx: &mut Context<Self>) {
        let offset = (
            self.frame.across.clamp(offset.0),
            self.frame.down.clamp(offset.1),
        );
        if offset != self.offset {
            self.offset = offset;
            cx.notify();
        }
    }

    fn column_id(&self, column: usize) -> SharedString {
        self.columns
            .get(column)
            .map(|column| column.id.clone())
            .unwrap_or_default()
    }

    fn select_only(&mut self, row: usize, cx: &mut Context<Self>) {
        self.anchor = row;
        self.set_selected(BTreeSet::from([row]), cx);
    }

    fn select_range(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(last) = self.rows.count().checked_sub(1) else {
            return;
        };
        let (from, to) = (self.anchor.min(last), row.min(last));
        let range: RangeInclusive<usize> = from.min(to)..=from.max(to);
        self.set_selected(range.collect(), cx);
    }

    fn toggle(&mut self, row: usize, cx: &mut Context<Self>) {
        if row >= self.rows.count() {
            return;
        }
        self.anchor = row;
        let mut selected = self.selected.clone();
        if !selected.remove(&row) {
            selected.insert(row);
        }
        self.set_selected(selected, cx);
    }

    fn set_selected(&mut self, selected: BTreeSet<usize>, cx: &mut Context<Self>) {
        if selected != self.selected {
            self.selected = selected;
            cx.emit(Event::Selected);
            cx.notify();
        }
    }

    fn resize(&mut self, column: &str, width: f32, cx: &mut Context<Self>) {
        let [narrow, wide] = Theme::of(cx).widths.column;
        if let Some(column) = self.columns.iter_mut().find(|found| found.is(column)) {
            let width = width.clamp(narrow, wide);
            if (column.width - width).abs() > f32::EPSILON {
                column.width = width;
                cx.emit(Event::Resized(column.id.clone(), width));
                cx.notify();
            }
        }
    }

    /// Where the menu of the active cell opens: below it.
    fn below_active(&self) -> Point<Pixels> {
        let frame = &self.frame;
        let left = frame.left(self.active.column).max(0.0);
        let y = self.active.row.map_or(frame.header, |row| {
            frame.header + to_f64(row.saturating_add(1)) * frame.row - frame.down.offset
        });
        point(
            near(f64::from(f32::from(self.bounds.left())) + left),
            near(f64::from(f32::from(self.bounds.top())) + y),
        )
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        self.keep_active();
        let held = event.keystroke.modifiers;
        let secondary = held.secondary(cx);
        let count = self.rows.count();
        let last_row = count.saturating_sub(1);
        let last_column = self.columns.len().saturating_sub(1);
        let Place { row, column } = self.active;
        let page = whole((self.frame.height / self.frame.row.max(1.0)).floor()).max(1);
        let key = event.keystroke.key.as_str();
        if row.is_none() && held.shift && matches!(key, "left" | "right") {
            cx.stop_propagation();
            let width = self.columns.get(column).map_or(0.0, |column| column.width);
            let to = if key == "left" {
                width / WIDTH_STEP
            } else {
                width * WIDTH_STEP
            };
            self.resize(&self.column_id(column), to, cx);
            self.reveal();
            return;
        }
        let below = |row: Option<usize>, by: usize| match row {
            None if count == 0 => None,
            None => Some(by.saturating_sub(1).min(last_row)),
            Some(row) => Some(row.saturating_add(by).min(last_row)),
        };
        let to = match key {
            "left" => Place {
                row,
                column: column.saturating_sub(1),
            },
            "right" => Place {
                row,
                column: column.saturating_add(1).min(last_column),
            },
            "up" if held.shift => Place {
                row: row.map(|row| row.saturating_sub(1)),
                column,
            },
            "up" => Place {
                row: row.and_then(|row| row.checked_sub(1)),
                column,
            },
            "down" => Place {
                row: below(row, 1),
                column,
            },
            "pageup" => Place {
                row: row.map(|row| row.saturating_sub(page)),
                column,
            },
            "pagedown" => Place {
                row: below(row, page),
                column,
            },
            "home" if secondary => Place {
                row: (count > 0).then_some(0),
                column: 0,
            },
            "end" if secondary => Place {
                row: count.checked_sub(1),
                column: last_column,
            },
            "home" => Place { row, column: 0 },
            "end" => Place {
                row,
                column: last_column,
            },
            _ => {
                self.other_key(event, secondary, cx);
                return;
            }
        };
        cx.stop_propagation();
        self.active = to;
        self.rowless = false;
        if held.shift
            && let Some(row) = to.row
        {
            self.select_range(row, cx);
        } else if let Some(row) = to.row {
            // A range begins where the active row was last moved to without Shift.
            self.anchor = row;
        }
        self.reveal();
        cx.notify();
    }

    fn other_key(&mut self, event: &KeyDownEvent, secondary: bool, cx: &mut Context<Self>) {
        let Place { row, column } = self.active;
        let shift = event.keystroke.modifiers.shift;
        let id = self.column_id(column);
        match (event.keystroke.key.as_str(), row) {
            ("a", _) if secondary => {
                self.set_selected((0..self.rows.count()).collect(), cx);
            }
            ("c", _) if secondary => cx.emit(Event::Copy),
            ("space" | "enter", None) => cx.emit(Event::Sort(id)),
            ("space", Some(row)) if shift => self.select_range(row, cx),
            ("space", Some(row)) => self.toggle(row, cx),
            ("enter" | "f2", Some(row)) => cx.emit(Event::Opened { row, column: id }),
            ("f10", _) if shift => {
                let at = self.below_active();
                cx.emit(Event::Menu {
                    row,
                    column: id,
                    at,
                });
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn hit(&self, at: Point<Pixels>) -> Option<(usize, usize)> {
        let x = f64::from(f32::from(at.x) - f32::from(self.bounds.left()));
        let y = f64::from(f32::from(at.y) - f32::from(self.bounds.top()));
        let row = self.frame.row_at(y, self.rows.count())?;
        // The number of a row stands for the row: the active column stays.
        let column = if (0.0..self.frame.gutter()).contains(&x) {
            self.active.column
        } else {
            self.frame.column_at(x)?
        };
        Some((row, column))
    }

    fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some((row, column)) = self.hit(event.position) else {
            return;
        };
        self.active = Place {
            row: Some(row),
            column,
        };
        cx.notify();
        let held = event.modifiers;
        if event.button == MouseButton::Right {
            if !self.selected.contains(&row) {
                self.select_only(row, cx);
            }
            cx.emit(Event::Menu {
                row: Some(row),
                column: self.column_id(column),
                at: event.position,
            });
        } else if held.shift {
            self.select_range(row, cx);
        } else if held.secondary(cx) {
            self.toggle(row, cx);
        } else {
            self.select_only(row, cx);
            if event.click_count == 2 {
                cx.emit(Event::Opened {
                    row,
                    column: self.column_id(column),
                });
            }
        }
    }

    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let (mut x, mut y) = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
        // A wheel that only turns one way scrolls across with Shift.
        if event.modifiers.shift && x == 0.0 {
            (x, y) = (y, 0.0);
        }
        let before = self.offset;
        self.scroll_to((self.offset.0 - x, self.offset.1 - y), cx);
        if self.offset != before {
            cx.stop_propagation();
        }
    }
}

/// One frame's drawing of a table.
struct Draw<'a> {
    table: &'a Table,
    entity: Entity<Table>,
    frame: Frame,
    theme: Theme,
    focused: bool,
    ringed: bool,
}

impl Draw<'_> {
    fn is_active(&self, row: Option<usize>, column: usize) -> bool {
        self.table.active == Place { row, column }
    }

    /// The columns in view as `make` draws them: those that stay, and those that scroll in the
    /// part of the row that is theirs.
    fn columns(&self, make: impl Fn(usize) -> Option<AnyElement>) -> [Div; 2] {
        let held = self.frame.held();
        let part = |from: f64, to: f64| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(near(from))
                .w(near(to - from))
                .overflow_hidden()
        };
        let make = &make;
        [
            part(held, self.frame.width).children(self.frame.columns().filter_map(make)),
            part(0.0, held).children((0..self.frame.pinned).filter_map(make)),
        ]
    }

    /// The box of a column, in the part of the row it is drawn in.
    fn slot(&self, column: usize) -> Div {
        let from = if column < self.frame.pinned {
            0.0
        } else {
            self.frame.held()
        };
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(near(self.frame.left(column) - from))
            .w(near(self.frame.column_width(column)))
            .flex()
            .items_center()
            .gap(self.theme.space.s)
            .px(self.theme.space.s)
            .border_r(self.theme.hairline)
            .border_color(self.theme.colors.border)
    }

    /// Marks the cell the keys act on.
    fn mark(&self, el: Stateful<Div>, active: bool) -> Stateful<Div> {
        if !active {
            return el;
        }
        let theme = &self.theme;
        el.aria_active_descendant().when(self.focused, |el| {
            if self.ringed {
                el.child(inner_ring(theme, theme.radius_row))
            } else {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(theme.radius_row)
                        .border(theme.hairline)
                        .border_color(theme.colors.accent),
                )
            }
        })
    }

    fn header_cell(&self, at: usize) -> Option<AnyElement> {
        let theme = &self.theme;
        let c = theme.colors;
        let column = self.table.columns.get(at)?;
        let entity = self.entity.clone();
        let menu = self.entity.clone();
        let id = column.id.clone();
        let sorted = column.order.map(|order| match order {
            Order::Rising => (Icon::ArrowUp, SortDirection::Ascending),
            Order::Falling => (Icon::ArrowDown, SortDirection::Descending),
        });
        let cell = self
            .slot(at)
            .id(SharedString::from(format!("header-{}", column.id)))
            .semantics(
                Role::ColumnHeader,
                spoken(&column.label),
                States {
                    sort: sorted.map(|(_, direction)| direction),
                    ..States::default()
                },
            )
            .when(!column.kind.is_empty(), |el| {
                el.described(column.kind.clone())
            })
            .aria_column_index(at)
            .cursor_pointer()
            .hover(move |style| style.bg(c.hover))
            .active(move |style| style.bg(c.pressed))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                menu.update(cx, |table, cx| {
                    window.focus(&table.focus, cx);
                    table.active = Place {
                        row: None,
                        column: at,
                    };
                    table.rowless = false;
                    cx.emit(Event::Menu {
                        row: None,
                        column: table.column_id(at),
                        at: event.position,
                    });
                    cx.notify();
                });
            })
            .on_click(move |_, window, cx| {
                entity.update(cx, |table, cx| {
                    window.focus(&table.focus, cx);
                    table.active = Place {
                        row: None,
                        column: at,
                    };
                    table.rowless = false;
                    cx.emit(Event::Sort(id.clone()));
                    cx.notify();
                });
            })
            .children(
                column
                    .icon
                    .map(|icon| icon.draw(theme.icon_xs, c.text_muted)),
            )
            .child(div().min_w_0().truncate().child(inert(&column.label)))
            .when(!column.kind.is_empty(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .typeset(Type::Label, theme)
                        .text_color(c.text_muted)
                        .child(inert(&capitals(&column.kind))),
                )
            })
            .children(sorted.map(|(icon, _)| icon.draw(theme.icon_xs, c.accent)))
            .child(self.grip(column));
        Some(self.mark(cell, self.is_active(None, at)).into_any_element())
    }

    /// The edge of a column, which the pointer drags. With the keyboard, Shift with Left and
    /// Right on the header does the same.
    fn grip(&self, column: &Column) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let c = theme.colors;
        let entity = self.entity.clone();
        let dragged = self
            .table
            .resizing
            .as_ref()
            .is_some_and(|resizing| column.is(&resizing.column));
        let (id, width) = (column.id.clone(), column.width);
        div()
            .id("grip")
            .group("grip")
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(theme.widths.grip))
            .flex()
            .justify_end()
            .items_center()
            .cursor(CursorStyle::ResizeColumn)
            .occlude()
            .child(
                div()
                    .w(if dragged { theme.mark } else { theme.hairline })
                    .h_full()
                    .when(dragged, |el| el.bg(c.accent))
                    .group_hover("grip", move |style| style.bg(c.accent)),
            )
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                cx.stop_propagation();
                entity.update(cx, |table, cx| {
                    table.resizing = Some(Resizing {
                        column: id.clone(),
                        from: f32::from(event.position.x),
                        width,
                    });
                    cx.notify();
                });
            })
    }

    fn header(&self) -> impl IntoElement {
        let theme = &self.theme;
        let c = theme.colors;
        div()
            .id("header")
            .semantics(Role::Row, self.table.name.clone(), States::default())
            .aria_row_index(0)
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(near(self.frame.header))
            .bg(c.surface)
            .border_b(theme.hairline)
            .border_color(c.border)
            .typeset(Type::Button, theme)
            .text_color(c.text_secondary)
            .children(self.columns(|at| self.header_cell(at)))
            .when(self.table.usable == Use::Busy, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(theme.space.l)
                        .flex()
                        .items_center()
                        .child(spinner("busy", theme.icon_s, c.accent.into(), theme)),
                )
            })
    }

    fn cell(&self, row: usize, at: usize) -> Option<AnyElement> {
        let theme = &self.theme;
        let c = theme.colors;
        let column = self.table.columns.get(at)?;
        let cell = self.table.rows.cell(row, &column.id);
        let (step, ink) = match cell.manner {
            Manner::Plain => (Type::MonoSmall, c.text),
            Manner::Data(value) => (Type::MonoSmall, value.ink(&c)),
            Manner::Strong => (Type::Button, c.text),
        };
        let name = cell.spoken.clone().unwrap_or_else(|| spoken(&cell.text));
        let drawn = self
            .slot(at)
            .id(column.id.clone())
            .semantics(Role::GridCell, name, States::default())
            .aria_row_index(row.saturating_add(1))
            .aria_column_index(at)
            .typeset(step, theme)
            .text_color(ink)
            .when(
                cell.manner == Manner::Data(Value::Number),
                Styled::justify_end,
            )
            .when(cell.manner == Manner::Data(Value::Null), Styled::italic)
            .children(cell.icon.map(|icon| icon.draw(theme.icon_xs, c.text_muted)))
            .child(div().min_w_0().truncate().child(inert(&cell.text)));
        Some(
            self.mark(drawn, self.is_active(Some(row), at))
                .into_any_element(),
        )
    }

    fn row(&self, row: usize) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let c = theme.colors;
        let selected = self.table.selected.contains(&row);
        let top = to_f64(row) * self.frame.row - self.frame.down.offset;
        let first = self
            .table
            .columns
            .first()
            .map(|column| self.table.rows.cell(row, &column.id))
            .map(|cell| cell.spoken.clone().unwrap_or_else(|| spoken(&cell.text)))
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| SharedString::from(row.saturating_add(1).to_string()));
        div()
            .id(("row", row))
            .semantics(Role::Row, first, States::default())
            .aria_row_index(row.saturating_add(1))
            .aria_selected(selected)
            .absolute()
            .left_0()
            .top(near(top))
            .w(near(self.frame.width))
            .h(near(self.frame.row))
            .border_b(theme.hairline)
            .border_color(c.border)
            .map(|el| {
                if selected {
                    el.bg(c.selected)
                } else {
                    el.hover(move |style| style.bg(c.hover))
                }
            })
            .when(self.table.numbered, |el| {
                el.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(near(self.frame.gutter()))
                        .flex()
                        .items_center()
                        .justify_end()
                        .px(theme.space.s)
                        .border_r(theme.hairline)
                        .border_color(c.border)
                        .typeset(Type::MonoSmall, theme)
                        .text_color(c.text_muted)
                        .child(row.saturating_add(1).to_string()),
                )
            })
            .children(self.columns(|at| self.cell(row, at)))
            // A selected row is told by its stripe as well as by its color (UX-080).
            .when(selected, |el| {
                el.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(theme.stripe)
                        .bg(c.accent),
                )
            })
    }

    fn bar(&self, axis: Axis) -> Option<AnyElement> {
        let extent = match axis {
            Axis::Down => self.frame.down,
            Axis::Across => self.frame.across,
        };
        if !extent.overflows() {
            return None;
        }
        let entity = self.entity.clone();
        let [down, across] = self.table.bar_names.clone();
        let bar = ScrollBar::new(
            match axis {
                Axis::Down => "down",
                Axis::Across => "across",
            },
            match axis {
                Axis::Down => down,
                Axis::Across => across,
            },
            axis,
            extent,
        )
        .on_scroll(move |to, _, cx| {
            entity.update(cx, |table, cx| {
                let offset = match axis {
                    Axis::Down => (table.offset.0, to),
                    Axis::Across => (to, table.offset.1),
                };
                table.scroll_to(offset, cx);
            });
        });
        let place = div().absolute();
        Some(
            match axis {
                Axis::Down => place
                    .right_0()
                    .top(near(self.frame.header))
                    .h(near(self.frame.height)),
                Axis::Across => place
                    .bottom_0()
                    .left(near(self.frame.held()))
                    .w(near(self.frame.across.view)),
            }
            .child(bar)
            .into_any_element(),
        )
    }

    fn all(&self) -> Div {
        let theme = &self.theme;
        let c = theme.colors;
        let count = self.table.rows.count();
        let rows: Vec<_> = self.frame.rows(count).map(|row| self.row(row)).collect();
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(near(self.frame.header))
                    .w(near(self.frame.width))
                    .h(near(self.frame.height))
                    .overflow_hidden()
                    .children(rows)
                    .when(count == 0, |el| {
                        el.flex()
                            .items_center()
                            .justify_center()
                            .p(theme.space.l)
                            .typeset(Type::Small, theme)
                            .text_color(c.text_muted)
                            .child(inert(&self.table.empty))
                    }),
            )
            .child(self.header())
            // Where the columns that stay end, once the others go under them.
            .when(self.frame.pinned > 0 && self.frame.across.offset > 0.0, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(near(self.frame.held()))
                        .h(near(self.frame.header + self.frame.height))
                        .w(theme.hairline)
                        .bg(c.border_strong),
                )
            })
            .children(self.bar(Axis::Down))
            .children(self.bar(Axis::Across))
    }
}

/// Draws the table at `size`, once the layout has settled it.
fn content(entity: &Entity<Table>, size: Size<Pixels>, window: &Window, cx: &mut App) -> Div {
    let theme = Theme::of(cx);
    let frame = {
        let table = entity.read(cx);
        Frame::new(
            &table.columns,
            table.rows.count(),
            table.numbered,
            table.offset,
            size,
            &theme,
        )
    };
    entity.update(cx, |table, _| {
        table.offset = (frame.across.offset, frame.down.offset);
        table.frame = frame.clone();
    });
    let table = entity.read(cx);
    let ringed = is_ringed(&table.focus, table.look, window);
    Draw {
        table,
        entity: entity.clone(),
        frame,
        theme,
        focused: ringed || table.focus.is_focused(window),
        ringed,
    }
    .all()
}

/// Follows the pointer while the edge of a column is dragged.
fn follow_edge(entity: &Entity<Table>, window: &mut Window) {
    let moved = entity.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase.bubble() {
            moved.update(cx, |table, cx| {
                if let Some(resizing) = table.resizing.clone() {
                    let by = f32::from(event.position.x) - resizing.from;
                    table.resize(&resizing.column, resizing.width + by, cx);
                }
            });
        }
    });
    let released = entity.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() {
            released.update(cx, |table, cx| {
                table.resizing = None;
                cx.notify();
            });
        }
    });
}

impl Focusable for Table {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Table {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let entity = cx.entity();
        let measured = cx.entity();
        div()
            .id("table")
            .semantics(
                Role::Grid,
                spoken(&self.name),
                States {
                    multiselectable: true,
                    ..self.usable.states()
                },
            )
            .when(!self.description.is_empty(), |el| {
                el.described(self.description.clone())
            })
            .aria_row_count(self.rows.count().saturating_add(1))
            .aria_column_count(self.columns.len())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pressed))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::pressed))
            .on_scroll(cx.listener(Self::wheel))
            .relative()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(c.canvas)
            .text_color(c.text)
            .child(container_query(move |size, window, cx| {
                content(&entity, size, window, cx)
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        measured.update(cx, |table, _| table.bounds = bounds);
                        if measured.read(cx).resizing.is_some() {
                            follow_edge(&measured, window);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Column, Frame};
    use crate::theme::{Density, Mode, Theme};
    use firecraft_testkit::covers;
    use gpui::{px, size};

    fn frame(offset: (f64, f64), width: f32) -> Frame {
        let columns: Vec<Column> = (0..50)
            .map(|at| {
                let column = Column::new(format!("{at}"), "", 100.0);
                if at == 0 { column.pinned() } else { column }
            })
            .collect();
        let theme = Theme::standard(Mode::Dark, Density::Comfortable);
        Frame::new(
            &columns,
            1_000_000_000,
            false,
            offset,
            size(px(width), px(380.0)),
            &theme,
        )
    }

    #[test]
    fn only_what_is_in_view_is_counted() {
        covers!(UI: "UX-101");
        let top = frame((0.0, 0.0), 524.0);
        // 380 less the header of 32 and the bar of 24 is eleven rows of 28 and a part of one.
        assert_eq!(top.rows(1_000_000_000), 0..12);
        assert_eq!(top.columns(), 1..5);
        let half = frame((50.0, 16.0), 524.0);
        assert_eq!(half.rows(1_000_000_000), 0..13);
        assert_eq!(half.columns(), 1..6);
        let end = frame((f64::MAX, f64::MAX), 524.0);
        assert_eq!(end.rows(1_000_000_000), 999_999_988..1_000_000_000);
        assert_eq!(end.columns(), 46..50);
        assert_eq!(end.column_at(50.0), Some(0));
        assert_eq!(end.column_at(499.0), Some(49));
        assert_eq!(end.column_at(505.0), None);
        assert_eq!(end.row_at(32.0, 1_000_000_000), Some(999_999_988));
        assert_eq!(end.row_at(30.0, 1_000_000_000), None);
    }

    #[test]
    fn pinned_columns_leave_room_for_the_others() {
        covers!(UI: "UX-101");
        assert_eq!(frame((0.0, 0.0), 524.0).pinned, 1);
        assert_eq!(frame((0.0, 0.0), 172.0).pinned, 0);
    }
}
