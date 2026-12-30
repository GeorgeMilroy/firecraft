//! The table: any number of rows and columns, of which only those in view are built and drawn
//! (UX-100).
//!
//! It is one tab stop. The arrow keys, Home, End, Page Up and Page Down move the active cell,
//! which assistive technology is told of; Up from the first row reaches the column headers. A
//! row is selected by a click or Space, a range with Shift, and one more or one less with Ctrl
//! (Cmd on macOS). Dragging over the numbers of the rows selects those rows, and in a table of
//! [blocks](Table::blocks) dragging over the cells, or Shift with Left or Right, takes a
//! [block](Block) of cells. The view gives the rows through [`Rows`] and does what the [`Event`]s
//! ask.
//!
//! The same view shows a tree ([`Table::tree`]), whose rows hold others: Right and Left in its
//! first column open and close them. And it shows the lines of a text ([`Table::lines`]), which
//! have no header.

use std::collections::BTreeSet;
use std::ops::{Range, RangeInclusive};
use std::rc::Rc;
use std::sync::Arc;

use gpui::accesskit::SortDirection;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, Div, Entity, EventEmitter, FocusHandle,
    Focusable, HighlightStyle, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollEvent, SharedString, Size, Stateful,
    StyledText, Window, canvas, container_query, div, point, px, relative,
};

use super::button;
use super::choice::asks_for_menu;
use super::scroll::{Axis, Extent, ScrollBar};
use super::spinner::spinner;
use super::tooltip::{Tip, attach};
use super::value::Value;
use super::{Look, Use, inner_ring, is_ringed};
use firecraft_i18n::tr;
use firecraft_ui_core::data_views::search::Found;
use firecraft_ui_core::dates::number;
use firecraft_ui_core::tokens::data::FIND_FRAMES;
use firecraft_ui_core::tokens::shape::HALF;

use crate::icons::{DataIcon, Draw as _, Icon, draw_glyph as glyph};
use crate::keys;
use crate::semantics::{Describe as _, States, in_one_line};
use crate::text::{Led, Type, Typeset as _, capitals, cleaned, inert, led, spoken};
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
    /// Words that stand in for a value, or for none.
    Quiet,
}

/// The ink of a part of a cell's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Data(Value),
    Quiet,
}

/// What is in one cell.
#[derive(Clone, Debug, Default)]
pub struct Cell {
    text: SharedString,
    /// What stands before the text, in ink of its own.
    lead: Option<SharedString>,
    spoken: Option<SharedString>,
    icon: Option<char>,
    manner: Manner,
    /// A number that is drawn in another manner keeps to the end of its cell.
    is_number: bool,
    inks: Vec<(Range<usize>, Ink)>,
    mark: Option<char>,
    is_label: bool,
    tip: Option<SharedString>,
    /// The tip as it is told, where that is not how it is drawn.
    told: Option<SharedString>,
}

/// `text` with the edge of a label that stands for an empty value. The edge is drawn over it and
/// takes no height, so that a line with one is as high as the others.
pub(crate) fn label_edge(text: impl IntoElement, theme: &Theme) -> Div {
    let edge = div()
        .absolute()
        .inset_0()
        .border(theme.hairline)
        .border_color(theme.colors.text_muted)
        .rounded(theme.radius_row);
    let edged = div()
        .relative()
        .min_w_0()
        .truncate()
        .px(theme.space.xs)
        .child(text)
        .child(edge);
    div().flex().child(edged)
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
        self.is_number |= manner == Manner::Data(Value::Number);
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

    /// The text is a label that stands for an empty value. It has an edge around it, so that a
    /// value whose text is the same is told apart from it without its color (UX-102, UX-123).
    #[must_use]
    pub const fn label(mut self) -> Self {
        self.is_label = true;
        self
    }

    /// `text`, which is this cell's as it is drawn, with the edge of a [label](Self::label).
    pub(crate) fn edged(&self, text: AnyElement, theme: &Theme) -> AnyElement {
        if self.is_label {
            label_edge(text, theme).into_any_element()
        } else {
            text
        }
    }

    /// It with `name` before its text, in one line: the text keeps its ink and its edge, and both
    /// are read. A name that is long leaves half of the line to the text.
    #[must_use]
    pub fn led_by(self, name: &str) -> Self {
        let spoken = tr!("{name}: {value}", name = name, value = self.said().as_ref());
        Self {
            lead: Some(inert(name)),
            spoken: Some(spoken.into()),
            is_number: false,
            ..self
        }
    }

    /// The text as it is drawn.
    #[must_use]
    pub fn shown(self) -> SharedString {
        self.text
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What assistive technology reads.
    #[must_use]
    pub fn said(&self) -> SharedString {
        self.spoken.clone().unwrap_or_else(|| self.text.clone())
    }

    /// Whether nothing is drawn in it.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.text.is_empty()
    }

    pub(crate) const fn glyph(&self) -> Option<char> {
        self.icon
    }

    /// The [mark](Self::mark) at its end.
    pub(crate) const fn marking(&self) -> Option<char> {
        self.mark
    }

    /// What its [tip](Self::tip) says.
    pub(crate) fn about(&self) -> Option<SharedString> {
        self.tip.clone()
    }

    pub(crate) fn ink(&self, theme: &Theme) -> gpui::Rgba {
        let c = theme.colors;
        match self.manner {
            Manner::Plain | Manner::Strong => c.text,
            Manner::Data(value) => value.ink(&c),
            Manner::Quiet => c.text_muted,
        }
    }

    #[must_use]
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon.glyph());
        self
    }

    /// The icon of the value's type.
    #[must_use]
    pub fn type_icon(mut self, icon: DataIcon) -> Self {
        self.icon = Some(icon.glyph());
        self
    }

    /// A mark at the end of the cell, whose reason the [tip](Self::tip) gives.
    #[must_use]
    pub fn mark(mut self, icon: DataIcon) -> Self {
        self.mark = Some(icon.glyph());
        self
    }

    /// What is shown while the pointer rests on the cell and while it is the active one, and
    /// what assistive technology reads after it.
    #[must_use]
    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    /// As [`Self::tip`], for a text of several lines that holds nothing of the user's.
    #[must_use]
    pub fn tip_lines(mut self, tip: impl Into<SharedString>) -> Self {
        let tip = tip.into();
        self.told = Some(in_one_line(&tip).into());
        self.tip(tip)
    }

    /// Draws parts of the text, given as ranges of its bytes, in inks of their own.
    #[must_use]
    pub fn inks(mut self, inks: Vec<(Range<usize>, Ink)>) -> Self {
        self.inks = inks;
        self
    }
}

/// The rows of a table. A cell is asked for each time it is drawn, and no other cell is.
pub trait Rows {
    fn count(&self) -> usize;
    /// The cell of `row` in the column with the id `column`.
    fn cell(&self, row: usize, column: &str) -> Cell;
    /// The number drawn before `row` in a [numbered](Table::numbered) table.
    fn number(&self, row: usize) -> usize {
        row.saturating_add(1)
    }
    /// What `row` is called; none where the text of its first cell says it.
    fn name(&self, _row: usize) -> Option<SharedString> {
        None
    }
    /// What the column with the id `column` is called where it is shown without its header.
    fn label(&self, column: &str) -> SharedString {
        column.to_owned().into()
    }
    /// How many rows hold `row`, one inside the other.
    fn level(&self, _row: usize) -> usize {
        0
    }
    /// Which `row` of a [tree](Table::tree) is, from 1, of those that the same one holds, and how
    /// many they are. Each frame asks it of what it draws, so it goes through no rows to find it.
    fn among(&self, _row: usize) -> Option<(usize, usize)> {
        None
    }
    /// Whether what `row` holds is shown; none when it holds nothing.
    fn open(&self, _row: usize) -> Option<bool> {
        None
    }
    /// Whether the cell of `row` in the column with the id `column` names another document.
    fn refers(&self, _row: usize, _column: &str) -> bool {
        false
    }
    /// `rows` are about to be drawn, and most likely in the next frame too.
    fn drawing(&self, _rows: Range<usize>) {}
    /// What the row at `row` is selected by, which stays with it when others come between.
    fn key_of(&self, row: usize) -> usize {
        row
    }
    /// Whether a range that begins at `with`, or everything that is selected from there, takes in
    /// `row`.
    fn beside(&self, _with: usize, _row: usize) -> bool {
        true
    }
    /// Whether `row` can be added to a selection that holds `with`.
    fn joins(&self, with: usize, row: usize) -> bool {
        self.beside(with, row)
    }
    /// Whether the menu of a row that is not selected leaves what is, so that the row can be added.
    fn gathers(&self) -> bool {
        false
    }
    /// Where the row with `key` is; none when it is not shown.
    fn place_of(&self, key: usize) -> Option<usize> {
        (key < self.count()).then_some(key)
    }
}

/// The rows that a table keeps, by their places: when others come, the view that knows what they
/// show says where they are now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// The row of the active cell.
    pub active: Option<usize>,
    /// Where a range selected with Shift begins.
    pub anchor: usize,
    /// The user put the active cell on this row, or acted on it there: see [`Table::pointed`].
    pub pointed: bool,
    /// The selected rows, where their place is all they are known by.
    pub selected: Option<BTreeSet<usize>>,
    /// The rows that are [taken](Table::taken) are all where they were.
    pub steady: bool,
    /// While rows are dragged over: what Escape goes back to.
    pub before: Option<Before>,
}

/// The rows that were chosen before the pointer went down, by their places (UX-207).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Before {
    pub active: Option<usize>,
    pub anchor: usize,
    pub pointed: bool,
    /// The selected rows, where their place is all they are known by.
    pub selected: Option<BTreeSet<usize>>,
    /// The rows of the block of cells there was. A block is given back only while all of them are
    /// where they were.
    pub block: Option<RangeInclusive<usize>>,
}

/// Cells beside and below each other, from one corner to the other (UX-105). They are cells, and no
/// rows: while there is a block, no row is selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    /// The row and the column where it begins.
    from: (usize, usize),
    /// Those that it was taken to.
    to: (usize, usize),
}

impl Block {
    #[must_use]
    pub fn rows(&self) -> RangeInclusive<usize> {
        self.from.0.min(self.to.0)..=self.from.0.max(self.to.0)
    }

    /// By their places among the columns that are shown.
    #[must_use]
    pub fn columns(&self) -> RangeInclusive<usize> {
        self.from.1.min(self.to.1)..=self.from.1.max(self.to.1)
    }

    /// The row where it was begun.
    #[must_use]
    pub const fn begins(&self) -> usize {
        self.from.0
    }

    /// How many rows and columns it has.
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        let ((top, left), (bottom, right)) = (self.from, self.to);
        let along = |a: usize, b: usize| a.abs_diff(b).saturating_add(1);
        (along(top, bottom), along(left, right))
    }

    #[must_use]
    pub fn has(&self, row: usize, column: usize) -> bool {
        self.rows().contains(&row) && self.columns().contains(&column)
    }
}

/// What Find found in the rows (UX-108).
pub trait Finds {
    /// Whether the cell of `row` in the column with the id `column` holds a match.
    fn cell(&self, row: usize, column: &str) -> Found;
    /// The column of `row` that holds the current match, wherever that is.
    fn current(&self, _row: usize) -> Option<SharedString> {
        None
    }
    /// Where the matches are in the text of `row`, and which is the current one. Only of the
    /// [lines](Table::lines) of a text.
    fn ranges(&self, _row: usize) -> Vec<(Range<usize>, Found)> {
        Vec::new()
    }
}

/// Where the `inks` of a text are in `part`, the part `of` it as it is drawn.
fn inks_within(
    part: &Led,
    inks: &[(Range<usize>, Ink)],
    of: &Range<usize>,
) -> impl Iterator<Item = (Range<usize>, Ink)> {
    inks.iter().filter_map(|(range, ink)| {
        let (from, to) = (range.start.max(of.start), range.end.min(of.end));
        let from_here = from.checked_sub(of.start)?..to.checked_sub(of.start)?;
        (from < to).then(|| (part.range(&from_here), *ink))
    })
}

/// The frame of a match, over the ground of what holds it. The current one's is stronger.
pub(super) fn frame(found: Found, theme: &Theme) -> Option<Div> {
    let c = theme.colors;
    let (width, ink) = match found {
        Found::No => return None,
        Found::Match => (theme.hairline, c.warning),
        Found::Current => (theme.mark, c.accent),
    };
    let frame = div().absolute().inset_0().rounded(theme.radius_row);
    Some(frame.bg(c.selected).border(width).border_color(ink))
}

/// The [`frame`] around a text that has no room of its own: a little wider than it.
pub(super) fn frame_around(found: Found, theme: &Theme) -> Option<Div> {
    let out = px(-f32::from(theme.space.xs));
    frame(found, theme).map(|frame| frame.left(out).right(out))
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
    /// Its place in the order and how many columns are in it; 0 of 0 where it is the only one.
    place: (usize, usize),
    icon: Option<char>,
    kind: SharedString,
    fills: bool,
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
            place: (0, 0),
            icon: None,
            kind: SharedString::default(),
            fills: false,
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

    /// The place of the column in the order that several columns give the rows, which its header
    /// shows: the one of number 1 counts most.
    #[must_use]
    pub fn place_in_order(mut self, place: usize, of: usize) -> Self {
        self.place = if of > 1 { (place, of) } else { (0, 0) };
        self
    }

    /// It with the width that the column of its id has among `columns`.
    #[must_use]
    pub fn as_wide_as(mut self, columns: &[Self]) -> Self {
        if let Some(same) = columns.iter().find(|column| column.id == self.id) {
            self.width = same.width;
        }
        self
    }

    /// Its id.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.id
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
        self.icon = Some(icon.glyph());
        self
    }

    /// The icon of the type its values share.
    #[must_use]
    pub fn type_icon(mut self, icon: DataIcon) -> Self {
        self.icon = Some(icon.glyph());
        self
    }

    /// As the last column, takes the width that is left.
    #[must_use]
    pub fn fills(mut self) -> Self {
        self.fills = true;
        self
    }
}

/// What a table asks of the view.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A column header was used: sort by the column with this id, or offer how.
    Sort(SharedString),
    /// The same with Shift: sort by this column too, after the others.
    SortToo(SharedString),
    /// The user gave the column with this id this width.
    Resized(SharedString, f32),
    /// The edge of the column with this id was pressed twice: it is to fit what it shows.
    Fits(SharedString),
    /// The header of `column` was dropped at the one of `beside`, on its far side when `after`.
    Moved {
        column: SharedString,
        beside: SharedString,
        after: bool,
    },
    /// The selected rows changed.
    Selected,
    /// Another block of cells was taken, or none any more.
    Block,
    /// Enter, F2 or a double click on this cell: open or edit it.
    Opened { row: usize, column: SharedString },
    /// A press on this row of a [list](Table::list).
    Chosen(usize),
    /// Space on this row of a list, or a press with Ctrl or Command: choose it, or not any more.
    Turned(usize),
    /// F2 or a double click on this row of a list: edit it where it can be, or open it.
    Edit(usize),
    /// The mark at the end of a value that does not fit was pressed: show it whole.
    Expand { row: usize, column: SharedString },
    /// Shift+Space on this cell, or a press on it with Alt (Option on macOS): show the row, or
    /// what the cell refers to, over the view.
    Peek { row: usize, column: SharedString },
    /// A press with Ctrl (Command on macOS) on a cell that [refers](Rows::refers) to a document:
    /// open that in a tab of its own.
    Beside { row: usize, column: SharedString },
    /// Open or close what this row holds.
    Fold(usize),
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
        numbered: Option<usize>,
        (headed, row): (bool, f32),
        offset: (f64, f64),
        size: Size<Pixels>,
        theme: &Theme,
    ) -> Self {
        let bar = f64::from(theme.widths.scroll_bar[0]);
        let row = f64::from(row);
        let header = if headed {
            f64::from(f32::from(theme.control) + f32::from(theme.space.xs))
        } else {
            0.0
        };
        let (full_width, full_height) = (
            f64::from(f32::from(size.width)),
            f64::from(f32::from(size.height)),
        );
        let mut edge = numbered.map_or(0.0, |most| gutter(most, theme));
        let mut edges = vec![edge];
        for column in columns {
            edge += f64::from(column.width);
            edges.push(edge);
        }
        let body = (full_height - header).max(0.0);
        if columns.last().is_some_and(|column| column.fills) {
            let bar = if to_f64(rows) * row > body { bar } else { 0.0 };
            edge = edge.max(full_width - bar);
            if let Some(last) = edges.last_mut() {
                *last = edge;
            }
        }
        let content = (edge, to_f64(rows) * row);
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

    /// The row and the column that are nearest to a place in the element or beside it. The row may
    /// be after the last.
    fn nearest(&self, x: f64, y: f64) -> (usize, usize) {
        let below = y - self.header + self.down.offset;
        let row = if self.row > 0.0 {
            whole((below / self.row).max(0.0))
        } else {
            0
        };
        let along = if x < self.held() {
            x
        } else {
            x + self.across.offset
        };
        let last = self.edges.len().saturating_sub(2);
        let after = self.edges.partition_point(|edge| *edge <= along);
        (row, after.saturating_sub(1).min(last))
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

/// The height of a line of text in `step`.
fn line_height(step: Type, theme: &Theme) -> f32 {
    (f32::from(step.size(theme)) * theme.line_height).round() + f32::from(theme.space.xxs)
}

/// The width that the numbers of `rows` rows take.
fn gutter(most: usize, theme: &Theme) -> f64 {
    // The signs between groups of digits are no wider than a digit.
    let digits = number(most.max(1)).chars().map(|_| DIGIT).sum::<f32>();
    let size = f32::from(Type::MonoSmall.size(theme));
    f64::from(digits * size + 2.0 * f32::from(theme.space.s))
}

/// How far the arrow keys change the width of a column.
const WIDTH_STEP: f32 = 1.25;

#[allow(clippy::cast_precision_loss, reason = "exact up to 2^53 rows")]
pub(crate) fn to_f64(count: usize) -> f64 {
    count as f64
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "saturates, and the numbers are not negative"
)]
pub(crate) fn whole(number: f64) -> usize {
    number as usize
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "a place in the element, which the toolkit counts in f32"
)]
pub(crate) fn near(number: f64) -> Pixels {
    px(number as f32)
}

/// The nearest offset to `offset` that has what is between `from` and `to` in view.
fn toward(offset: f64, from: f64, to: f64, view: f64) -> f64 {
    if from < offset || to - from > view {
        from
    } else if to > offset + view {
        to - view
    } else {
        offset
    }
}

/// A column whose edge is dragged: where the pointer took it, and its width then.
#[derive(Clone, Debug)]
struct Resizing {
    /// Its id: the columns may change while it is dragged.
    column: SharedString,
    from: f32,
    width: f32,
}

/// A column header that the pointer took hold of.
#[derive(Clone, Debug)]
struct Moving {
    column: SharedString,
    from: Point<Pixels>,
    /// Where it would be dropped: beside which column, and whether on its far side. None until
    /// the pointer has moved far enough to tell it from a click.
    to: Option<(SharedString, bool)>,
    moved: bool,
}

/// The pointer went down on a row or a cell, and takes in what it is dragged over (UX-207).
#[derive(Clone, Debug)]
struct Dragging {
    /// The row and the column where it begins.
    from: (usize, usize),
    /// Whole rows, not a block of cells.
    rows: bool,
    /// The rows come to those that are selected already.
    adds: bool,
    /// It left where it went down: until then it is a click.
    moved: bool,
    /// What Escape brings back.
    before: Chosen,
}

/// What is chosen in the table.
#[derive(Clone, Debug)]
struct Chosen {
    active: Place,
    pointed: bool,
    anchor: usize,
    selected: Arc<BTreeSet<usize>>,
    all: bool,
    block: Option<Block>,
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
    tree: bool,
    lines: bool,
    /// One row is chosen from them, by the view.
    list: bool,
    /// The row that was pressed last, and which press of the pointer that was.
    pressed_once: Option<(usize, u64)>,
    /// Its cells are values of data.
    data: bool,
    /// Lines are drawn between its rows and its columns.
    ruled: bool,
    /// Another table is in use beside it.
    muted: bool,
    /// The row that leads to what is shown beside the table, with what says so.
    leads: Option<(usize, SharedString)>,
    /// Across and down.
    offset: (f64, f64),
    active: Place,
    /// The active cell is where the user put it, and not where a table begins or what was there
    /// before went.
    pointed: bool,
    /// The active cell is a header only because there were no rows.
    rowless: bool,
    /// Whether it had the focus when it was drawn last, with its ring or without.
    had_focus: bool,
    /// By [`Rows::key_of`].
    selected: Arc<BTreeSet<usize>>,
    /// They were selected all at once, not picked; one that is taken out leaves the others so.
    all: bool,
    /// Where a range selected with Shift begins.
    anchor: usize,
    /// Blocks of cells can be taken.
    blocks: bool,
    block: Option<Block>,
    dragging: Option<Dragging>,
    resizing: Option<Resizing>,
    /// The headers can be dragged to other places.
    movable: bool,
    /// A press on the mark of a cut value asks for the whole of it.
    expands: bool,
    /// Its rows can be shown over the view.
    peeks: bool,
    found: Option<Rc<dyn Finds>>,
    moving: Option<Moving>,
    /// A header was dragged: letting go of it is no click.
    dropped: bool,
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
            tree: false,
            lines: false,
            list: false,
            pressed_once: None,
            data: false,
            ruled: true,
            muted: false,
            leads: None,
            offset: (0.0, 0.0),
            active: Place {
                row: Some(0),
                column: 0,
            },
            pointed: false,
            rowless: false,
            had_focus: false,
            selected: Arc::default(),
            all: false,
            anchor: 0,
            blocks: false,
            block: None,
            dragging: None,
            resizing: None,
            movable: false,
            expands: false,
            peeks: false,
            found: None,
            moving: None,
            dropped: false,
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

    /// The user can drag the headers to other places, of which [`Event::Moved`] tells.
    #[must_use]
    pub fn movable(mut self) -> Self {
        self.movable = true;
        self
    }

    /// The mark at the end of a cut value can be pressed, of which [`Event::Expand`] tells.
    #[must_use]
    pub fn expands(mut self) -> Self {
        self.expands = true;
        self
    }

    /// Lets the user take a [`Block`] of cells, of which [`Event::Block`] tells.
    #[must_use]
    pub fn blocks(mut self) -> Self {
        self.blocks = true;
        self
    }

    /// Asks for a row to be shown over the view, with [`Event::Peek`].
    #[must_use]
    pub fn peeks(mut self) -> Self {
        self.peeks = true;
        self
    }

    /// Shows a tree, whose first column opens and closes the rows that hold others.
    #[must_use]
    pub fn tree(mut self) -> Self {
        self.tree = true;
        self
    }

    /// Shows the lines of a text, without a header.
    #[must_use]
    pub fn lines(mut self) -> Self {
        self.lines = true;
        self.tree = true;
        self
    }

    /// Shows a list to choose one row from, without a header. A press and Space tell the view of the
    /// row with [`Event::Chosen`] and [`Event::Turned`], and the view says which one is chosen, with
    /// [`Self::set_selection`]. Left and Right are the view's.
    #[must_use]
    pub fn list(mut self) -> Self {
        self.list = true;
        self
    }

    /// Whether the columns have headers.
    const fn is_headed(&self) -> bool {
        !self.lines && !self.list
    }

    /// Shows values of data, in the face and the size that Settings gives them.
    #[must_use]
    pub fn data(mut self) -> Self {
        self.data = true;
        self
    }

    /// Whether what is selected is drawn as that of a table that nothing is done with now.
    pub fn set_muted(&mut self, muted: bool, cx: &mut Context<Self>) {
        if self.muted != muted {
            self.muted = muted;
            cx.notify();
        }
    }

    /// Which row leads to what is shown beside the table, with what says so of it.
    pub fn set_leads(&mut self, leads: Option<(usize, SharedString)>, cx: &mut Context<Self>) {
        if self.leads != leads {
            self.leads = leads;
            cx.notify();
        }
    }

    /// Whether lines are drawn between the rows and the columns (UX-212).
    pub fn set_ruled(&mut self, ruled: bool, cx: &mut Context<Self>) {
        if self.ruled != ruled {
            self.ruled = ruled;
            cx.notify();
        }
    }

    /// The step of the type scale that its cells have.
    const fn step(&self) -> Type {
        if self.data {
            Type::Data
        } else {
            Type::MonoSmall
        }
    }

    /// How high a row is: as high as every row, and higher where the text needs it.
    fn row_height(&self, theme: &Theme) -> f32 {
        let line = line_height(self.step(), theme);
        if self.lines {
            line
        } else {
            f32::from(theme.row).max(line)
        }
    }

    /// Selects those of `rows` that exist from the start.
    #[must_use]
    pub fn selected_rows(mut self, rows: impl IntoIterator<Item = usize>) -> Self {
        let count = self.rows.count();
        let rows = rows.into_iter().filter(|row| *row < count);
        self.selected = Arc::new(rows.map(|row| self.rows.key_of(row)).collect());
        self
    }

    /// Other rows, such as more of them. The selection and the place stay where they still fit;
    /// [`Event::Selected`] tells that selected rows are gone.
    pub fn set_rows(&mut self, rows: Rc<dyn Rows>, cx: &mut Context<Self>) {
        let count = rows.count();
        if count < self.rows.count() {
            let stays = |key: &usize| self.rows.place_of(*key).is_some_and(|at| at < count);
            if !self.selected.iter().all(stays) {
                let selected = self.selected.iter().copied().filter(stays);
                self.selected = Arc::new(selected.collect());
                cx.emit(Event::Selected);
            }
        }
        self.rows = rows;
        self.keep_active();
        cx.notify();
    }

    /// The rows it keeps now. Those that are selected are among them when `by_place`.
    #[must_use]
    pub fn places(&self, by_place: bool) -> Places {
        Places {
            active: self.active.row,
            anchor: self.anchor,
            pointed: self.pointed,
            selected: by_place.then(|| self.selected_places()),
            steady: false,
            before: self.dragging.as_ref().map(|dragging| {
                let before = &dragging.before;
                Before {
                    active: before.active.row,
                    anchor: before.anchor,
                    pointed: before.pointed,
                    selected: by_place.then(|| self.places_of(&before.selected)),
                    block: before.block.map(|block| block.rows()),
                }
            }),
        }
    }

    /// The rows of the block of cells, or those that are being dragged over: it means them only while
    /// they stay where they are.
    #[must_use]
    pub fn taken(&self) -> Option<RangeInclusive<usize>> {
        let dragged = || {
            let (from, to) = (self.dragging.as_ref()?.from.0, self.active.row?);
            Some(from.min(to)..=from.max(to))
        };
        self.block.map(|block| block.rows()).or_else(dragged)
    }

    /// Other rows, among which what was active and selected is at `places` now.
    pub fn set_rows_at(&mut self, rows: Rc<dyn Rows>, places: Places, cx: &mut Context<Self>) {
        self.active.row = places.active;
        self.anchor = places.anchor;
        self.pointed = places.pointed;
        if let Some(selected) = places.selected {
            self.selected = Arc::new(selected);
        }
        if !places.steady {
            // A block of other cells than the user took is none of theirs.
            self.dragging = None;
            self.drop_block(cx);
        }
        if let Some(dragging) = &mut self.dragging {
            let before = &mut dragging.before;
            match places.before {
                Some(now) => {
                    if let Some(selected) = now.selected {
                        before.selected = Arc::new(selected);
                    }
                    before.active.row = now.active;
                    before.anchor = now.anchor;
                    before.pointed = now.pointed;
                    before.block = before.block.filter(|_| now.block.is_some());
                }
                // Nobody says where they are.
                None => {
                    before.selected = Arc::default();
                    before.all = false;
                    before.block = None;
                }
            }
        }
        self.set_rows(rows, cx);
    }

    /// Other columns, or the same ones otherwise. The active cell stays in its column, and an
    /// edge that is being dragged stays under the pointer.
    pub fn set_columns(&mut self, mut columns: Vec<Column>, cx: &mut Context<Self>) {
        let width = |id: &str| {
            let mut now = self.columns.iter();
            now.find(|column| column.is(id)).map(|column| column.width)
        };
        if let Some(resizing) = &self.resizing
            && let Some(column) = columns.iter_mut().find(|it| it.is(&resizing.column))
        {
            column.width = width(&resizing.column).unwrap_or(column.width);
        }
        let active = self.column_id(self.active.column);
        if let Some(at) = columns.iter().position(|column| column.is(&active)) {
            self.active.column = at;
        }
        let is_at = |at: usize| {
            let of = |columns: &[Column]| columns.get(at).map(|column| column.id.clone());
            of(&self.columns) == of(&columns)
        };
        if let Some(dragging) = &mut self.dragging {
            let before = &mut dragging.before;
            let was = self.columns.get(before.active.column);
            let is_it = |column: &Column| was.is_some_and(|was| column.is(&was.id));
            if let Some(at) = columns.iter().position(is_it) {
                before.active.column = at;
            }
            before.block = before.block.filter(|block| block.columns().all(is_at));
        }
        // Only of the very columns that the user took.
        if self.block.is_some_and(|block| !block.columns().all(is_at)) {
            self.dragging = None;
            self.drop_block(cx);
        }
        self.columns = columns;
        self.keep_active();
        cx.notify();
    }

    pub fn set_description(
        &mut self,
        description: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let description = description.into();
        if self.description != description {
            self.description = description;
            cx.notify();
        }
    }

    /// Frames what Find found, or nothing any more.
    pub fn set_found(&mut self, found: Option<Rc<dyn Finds>>, cx: &mut Context<Self>) {
        self.found = found;
        cx.notify();
    }

    /// Whether rows are being loaded.
    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.usable = if busy { Use::Busy } else { Use::Ready };
        cx.notify();
    }

    /// Selects the rows with these `keys` as the view asks, which is told of nothing. `all` says
    /// that they were selected all at once.
    pub fn set_selection(&mut self, keys: Arc<BTreeSet<usize>>, all: bool, cx: &mut Context<Self>) {
        self.all = all;
        // Most often it is the very set that this table gave to the view.
        if Arc::ptr_eq(&self.selected, &keys) {
            return;
        }
        if self.selected != keys {
            cx.notify();
        }
        self.selected = keys;
        if !self.selected.is_empty() {
            self.drop_block(cx);
        }
    }

    /// The block of cells that is taken; none while it is one cell alone.
    #[must_use]
    pub fn block(&self) -> Option<Block> {
        self.block.filter(|block| block.size() != (1, 1))
    }

    /// The IDs of the columns that `block` is of.
    #[must_use]
    pub fn columns_in(&self, block: &Block) -> Vec<SharedString> {
        let columns = self.columns.get(block.columns()).unwrap_or_default();
        columns.iter().map(|column| column.id.clone()).collect()
    }

    fn drop_block(&mut self, cx: &mut Context<Self>) {
        if self.block.take().is_some() {
            cx.emit(Event::Block);
            cx.notify();
        }
    }

    /// Takes the cells from the row and column `from` to those at `to`, and no row.
    fn take_block(&mut self, from: (usize, usize), to: (usize, usize), cx: &mut Context<Self>) {
        let block = Some(Block { from, to });
        if self.block != block {
            self.block = block;
            cx.emit(Event::Block);
            cx.notify();
        }
        self.set_selected(BTreeSet::new(), false, cx);
    }

    /// Whether the selected rows were selected all at once, so that they stand for everything
    /// there is, and were not picked one by one or as a range.
    #[must_use]
    pub fn is_all_selected(&self) -> bool {
        self.all && !self.selected.is_empty()
    }

    /// The selected rows by [`Rows::key_of`], which is their place where the rows say no other.
    #[must_use]
    pub fn selected(&self) -> &Arc<BTreeSet<usize>> {
        &self.selected
    }

    /// What was selected before rows were dragged over, by [`Rows::key_of`] too.
    #[must_use]
    pub fn selected_before(&self) -> Option<&Arc<BTreeSet<usize>>> {
        self.dragging.as_ref().map(|it| &it.before.selected)
    }

    /// Where the selected rows are, from the first on.
    #[must_use]
    pub fn selected_places(&self) -> BTreeSet<usize> {
        self.places_of(&self.selected)
    }

    fn places_of(&self, keys: &BTreeSet<usize>) -> BTreeSet<usize> {
        let places = keys.iter();
        places.filter_map(|key| self.rows.place_of(*key)).collect()
    }

    #[must_use]
    pub fn is_selected(&self, row: usize) -> bool {
        self.selected.contains(&self.rows.key_of(row))
    }

    #[must_use]
    pub fn active(&self) -> Place {
        self.active
    }

    /// The row that the user points at: that of the active cell, while it is where the user put
    /// it. None in a table that only begins with one, when what was pointed at went, and when it
    /// was just taken out of the selection.
    #[must_use]
    pub fn pointed(&self) -> Option<usize> {
        self.active.row.filter(|_| self.pointed)
    }

    #[must_use]
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Makes `place` active and brings it into view. A range selected from there begins there. The
    /// user points at another row only by what they do in the table itself.
    pub fn go_to(&mut self, place: Place, cx: &mut Context<Self>) {
        if self.active != place {
            self.drop_block(cx);
        }
        self.pointed &= self.active.row == place.row;
        self.active = place;
        self.anchor = place.row.unwrap_or(self.anchor);
        self.keep_active();
        self.reveal();
        cx.notify();
    }

    /// Keeps the active cell and the start of a range among the rows and columns there are.
    fn keep_active(&mut self) {
        let last = self.rows.count().checked_sub(1);
        self.anchor = self.anchor.min(last.unwrap_or(0));
        let before = self.active.row;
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
        self.pointed &= self.active.row == before;
        self.active.column = self.active.column.min(self.columns.len().saturating_sub(1));
        let (rows, columns) = (self.rows.count(), self.columns.len());
        let is_there = |block: &Block| {
            let there = |(row, column): (usize, usize)| row < rows && column < columns;
            there(block.from) && there(block.to)
        };
        self.block = self.block.filter(is_there);
    }

    /// Brings the part of the active cell between `from` and `to`, in points from its left edge,
    /// into view.
    pub fn go_along(&mut self, from: f32, to: f32, cx: &mut Context<Self>) {
        let frame = &self.frame;
        let left = frame.edge(self.active.column) - frame.held();
        let (from, to) = (left + f64::from(from), left + f64::from(to));
        self.offset.0 = toward(self.offset.0, from, to, frame.across.view);
        cx.notify();
    }

    fn reveal_row(&mut self, row: usize) {
        let frame = &self.frame;
        let top = to_f64(row) * frame.row;
        self.offset.1 = toward(self.offset.1, top, top + frame.row, frame.height);
    }

    /// Whether the whole of `row` is in view.
    fn has_in_view(&self, row: usize) -> bool {
        let frame = &self.frame;
        let from = to_f64(row) * frame.row - self.offset.1;
        frame.row > 0.0 && from >= 0.0 && from + frame.row <= frame.height
    }

    /// Scrolls so that the active cell is in view.
    fn reveal(&mut self) {
        if let Some(row) = self.active.row {
            self.reveal_row(row);
        }
        let frame = &self.frame;
        let column = self.active.column;
        if column >= frame.pinned {
            let left = frame.edge(column) - frame.held();
            let right = left + frame.column_width(column);
            self.offset.0 = toward(self.offset.0, left, right, frame.across.view);
        }
    }

    /// Whether the active cell is in view. Of one that is wider than the view a part is enough.
    fn shows_active(&self) -> bool {
        let (frame, column) = (&self.frame, self.active.column);
        let left = frame.edge(column) - frame.held();
        let right = left + frame.column_width(column);
        let (from, to) = (self.offset.0, self.offset.0 + frame.across.view);
        let is_whole = left >= from && right <= to;
        let fills = right - left > frame.across.view && left < to && right > from;
        (column < frame.pinned || is_whole || fills)
            && self.active.row.is_none_or(|row| self.has_in_view(row))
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

    /// How many rows are above the view, the part of one included, and how far it is scrolled
    /// across, in points.
    #[must_use]
    pub fn scrolled(&self) -> (f64, f64) {
        let row = self.frame.row;
        let down = if row > 0.0 { self.offset.1 / row } else { 0.0 };
        (down, self.offset.0)
    }

    /// Scrolls to where [`Self::scrolled`] was `down` and `across`, or as far as there are rows and
    /// columns once it is drawn.
    pub fn scroll_back(&mut self, (down, across): (f64, f64), cx: &mut Context<Self>) {
        let theme = Theme::of(cx);
        let row = self.row_height(&theme);
        self.offset = (across, down * f64::from(row));
        cx.notify();
    }

    /// The column of the active cell, by its ID.
    #[must_use]
    pub fn active_column_id(&self) -> SharedString {
        self.column_id(self.active.column)
    }

    fn column_id(&self, column: usize) -> SharedString {
        self.columns
            .get(column)
            .map(|column| column.id.clone())
            .unwrap_or_default()
    }

    fn select_only(&mut self, row: usize, cx: &mut Context<Self>) {
        self.anchor = row;
        self.set_selected(BTreeSet::from([self.rows.key_of(row)]), false, cx);
    }

    fn select_range(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(last) = self.rows.count().checked_sub(1) else {
            return;
        };
        let (from, to) = (self.anchor.min(last), row.min(last));
        let keys = self.keys_beside(from, from.min(to)..=from.max(to));
        self.set_selected(keys, false, cx);
    }

    /// The keys of those of `rows` that a selection from `with` takes in.
    fn keys_beside(&self, with: usize, rows: RangeInclusive<usize>) -> BTreeSet<usize> {
        let rows = rows.filter(|row| self.rows.beside(with, *row));
        rows.map(|row| self.rows.key_of(row)).collect()
    }

    /// Selects `row` too, wherever the others are. The user points at it then.
    pub fn add(&mut self, row: usize, cx: &mut Context<Self>) {
        if row < self.rows.count() && !self.is_selected(row) {
            self.toggle(row, cx);
        }
    }

    /// Takes `row` out of the selection.
    pub fn take_out(&mut self, row: usize, cx: &mut Context<Self>) {
        if row < self.rows.count() && self.is_selected(row) {
            self.toggle(row, cx);
        }
    }

    /// Selects nothing any more.
    pub fn select_none(&mut self, cx: &mut Context<Self>) {
        self.set_selected(BTreeSet::new(), false, cx);
    }

    /// Leaves selected what can be selected together with the active row, or nothing when that is
    /// not selected.
    pub fn narrow_selection(&mut self, cx: &mut Context<Self>) {
        let with = self.active.row.filter(|row| self.is_selected(*row));
        let stays = |place: &usize| with.is_some_and(|with| self.rows.joins(with, *place));
        let places = self.selected_places().into_iter().filter(stays);
        let keys: BTreeSet<usize> = places.map(|row| self.rows.key_of(row)).collect();
        if keys != *self.selected {
            self.set_selected(keys, false, cx);
        }
    }

    fn toggle(&mut self, row: usize, cx: &mut Context<Self>) {
        if row >= self.rows.count() {
            return;
        }
        self.anchor = row;
        let key = self.rows.key_of(row);
        let mut selected = BTreeSet::clone(&self.selected);
        let first = selected.first().and_then(|key| self.rows.place_of(*key));
        let all = self.is_all_selected();
        if first.is_some_and(|first| !self.rows.joins(first, row)) {
            // It is not selected together with those: the selection begins anew.
            selected.clear();
        }
        self.pointed = !selected.remove(&key);
        if self.pointed {
            selected.insert(key);
        }
        self.set_selected(selected, all, cx);
    }

    fn set_selected(&mut self, selected: BTreeSet<usize>, all: bool, cx: &mut Context<Self>) {
        let all = all && !selected.is_empty();
        if !selected.is_empty() {
            self.drop_block(cx);
        }
        if selected != *self.selected || all != self.all {
            self.selected = Arc::new(selected);
            self.all = all;
            cx.emit(Event::Selected);
            cx.notify();
        }
    }

    /// Gives the column a width, of which the view is told once the user is done.
    fn resize(&mut self, column: &str, width: f32, done: bool, cx: &mut Context<Self>) {
        let [narrow, wide] = Theme::of(cx).widths.column;
        if let Some(column) = self.columns.iter_mut().find(|found| found.is(column)) {
            let width = width.clamp(narrow, wide);
            if (column.width - width).abs() > f32::EPSILON {
                column.width = width;
                if done {
                    cx.emit(Event::Resized(column.id.clone(), width));
                }
                cx.notify();
            }
        }
    }

    /// Lets go of the edge of a column.
    fn end_resizing(&mut self, cx: &mut Context<Self>) {
        let Some(resizing) = self.resizing.take() else {
            return;
        };
        let mut columns = self.columns.iter();
        if let Some(column) = columns.find(|column| column.is(&resizing.column))
            && (column.width - resizing.width).abs() > f32::EPSILON
        {
            cx.emit(Event::Resized(column.id.clone(), column.width));
        }
        cx.notify();
    }

    fn chosen(&self) -> Chosen {
        Chosen {
            active: self.active,
            pointed: self.pointed,
            anchor: self.anchor,
            selected: self.selected.clone(),
            all: self.all,
            block: self.block,
        }
    }

    /// Takes in what the pointer at `at` was dragged over. Beyond the edge of what is in view, more
    /// comes into it.
    fn drag_over(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(dragging), Some(last)) = (&self.dragging, self.rows.count().checked_sub(1))
        else {
            return;
        };
        let x = f64::from(f32::from(at.x) - f32::from(self.bounds.left()));
        let y = f64::from(f32::from(at.y) - f32::from(self.bounds.top()));
        let (row, column) = self.frame.nearest(x, y);
        let to = (
            row.min(last),
            if dragging.rows {
                dragging.from.1
            } else {
                column
            },
        );
        if to == (self.active.row.unwrap_or(0), self.active.column) {
            return;
        }
        let (from, rows) = (dragging.from, dragging.rows);
        let kept = dragging.adds.then(|| dragging.before.selected.clone());
        if let Some(dragging) = &mut self.dragging {
            dragging.moved = true;
        }
        self.active = Place {
            row: Some(to.0),
            column: to.1,
        };
        if rows {
            let mut keys = self.keys_beside(from.0, from.0.min(to.0)..=from.0.max(to.0));
            let kept = kept.iter().flat_map(|kept| kept.iter().copied());
            let joins = |key: &usize| {
                let place = self.rows.place_of(*key);
                place.is_some_and(|place| self.rows.joins(from.0, place))
            };
            keys.extend(kept.filter(joins));
            self.set_selected(keys, false, cx);
        } else {
            self.take_block(from, to, cx);
        }
        self.reveal();
        cx.notify();
    }

    /// Goes back to what was chosen when the pointer went down (UX-207).
    fn cancel_dragging(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Dragging {
            moved: true,
            before,
            ..
        }) = self.dragging.take()
        else {
            return false;
        };
        self.set_selected(BTreeSet::clone(&before.selected), before.all, cx);
        self.active = before.active;
        self.pointed = before.pointed;
        self.anchor = before.anchor;
        if self.block != before.block {
            self.block = before.block;
            cx.emit(Event::Block);
        }
        self.keep_active();
        cx.notify();
        true
    }

    /// Follows the pointer with the header it holds.
    fn drag_header(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let least = f32::from(Theme::of(cx).space.s);
        let Some(moving) = &self.moving else {
            return;
        };
        let far = (f32::from(at.x) - f32::from(moving.from.x)).abs() > least;
        if !moving.moved && !far {
            return;
        }
        let x = f64::from(f32::from(at.x) - f32::from(self.bounds.left()));
        let to = self.frame.column_at(x).and_then(|column| {
            let middle = self.frame.left(column) + self.frame.column_width(column) / 2.0;
            let id = self.column_id(column);
            (id != moving.column).then_some((id, x > middle))
        });
        if let Some(moving) = &mut self.moving {
            moving.moved = true;
            moving.to = to;
        }
        cx.notify();
    }

    fn drop_header(&mut self, cx: &mut Context<Self>) {
        let Some(moving) = self.moving.take() else {
            return;
        };
        self.dropped = moving.moved;
        if let Some((beside, after)) = moving.to {
            cx.emit(Event::Moved {
                column: moving.column,
                beside,
                after,
            });
        }
        cx.notify();
    }

    /// Where the active cell is in the window, as far as the table shows it.
    #[must_use]
    pub fn active_bounds(&self) -> Bounds<Pixels> {
        let below = self.below_active();
        let height = near(self.frame.row);
        let last = self.active.column.saturating_add(1);
        let left = self.frame.left(self.active.column).max(0.0);
        let right = left.max(self.frame.edge(last) - self.frame.edge(self.active.column) + left);
        Bounds {
            origin: point(
                below.x,
                near(f64::from(f32::from(below.y)) - self.frame.row),
            ),
            size: gpui::size(near(right.min(self.frame.width) - left), height),
        }
    }

    /// Where the table is in the window.
    #[must_use]
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    /// Where the cell in `row` of the column at `column` is in the window, as far as it is in
    /// view; none when nothing of it is.
    #[must_use]
    pub fn cell_bounds(&self, row: usize, column: usize) -> Option<Bounds<Pixels>> {
        let frame = &self.frame;
        if row >= self.rows.count() || column >= self.columns.len() {
            return None;
        }
        // Where it is about to be scrolled to counts already.
        let across = frame.across.clamp(self.offset.0);
        let down = frame.down.clamp(self.offset.1);
        let (from, moved) = if column < frame.pinned {
            (0.0, 0.0)
        } else {
            (frame.held(), across)
        };
        let left = (frame.edge(column) - moved).max(from);
        let right = (frame.edge(column.saturating_add(1)) - moved).min(frame.width);
        let top = to_f64(row) * frame.row - down;
        let bottom = (top + frame.row).min(frame.height);
        let top = top.max(0.0);
        (left < right && top < bottom).then(|| Bounds {
            origin: point(
                near(f64::from(f32::from(self.bounds.left())) + left),
                near(f64::from(f32::from(self.bounds.top())) + frame.header + top),
            ),
            size: gpui::size(near(right - left), near(bottom - top)),
        })
    }

    /// Whether one row at least is seen whole. Before the first frame nobody knows.
    pub(crate) fn has_room_for_a_row(&self) -> bool {
        self.frame.height >= self.frame.row
    }

    /// The place below the active cell or header, where its menu opens.
    #[must_use]
    pub fn below_active(&self) -> Point<Pixels> {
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

    /// What Left or Right does to a row that holds others or is held: whether it did anything.
    fn fold(&mut self, right: bool, cx: &mut Context<Self>) -> bool {
        let Place {
            row: Some(row),
            column: 0,
        } = self.active
        else {
            return false;
        };
        let open = self.rows.open(row);
        if open == Some(!right) {
            self.pointed = true;
            cx.emit(Event::Fold(row));
            return true;
        }
        let level = self.rows.level(row);
        if right || level == 0 {
            return false;
        }
        if let Some(outer) = (0..row).rev().find(|at| self.rows.level(*at) < level) {
            self.active.row = Some(outer);
            self.pointed = true;
            self.anchor = outer;
            self.reveal();
            cx.notify();
        }
        true
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        self.keep_active();
        let mut held = event.keystroke.modifiers;
        // One row is chosen in a list, and no range.
        held.shift &= !self.list;
        let secondary = keys::command(held);
        let count = self.rows.count();
        let last_row = count.saturating_sub(1);
        let last_column = self.columns.len().saturating_sub(1);
        let Place { row, column } = self.active;
        let page = whole((self.frame.height / self.frame.row.max(1.0)).floor()).max(1);
        let key = event.keystroke.key.as_str();
        if key == "escape" && self.moving.take().is_some() {
            cx.stop_propagation();
            self.dropped = true;
            cx.notify();
            return;
        }
        if key == "escape" && self.cancel_dragging(cx) {
            cx.stop_propagation();
            return;
        }
        if key == "escape" && self.block.is_some() {
            cx.stop_propagation();
            self.drop_block(cx);
            return;
        }
        if row.is_none() && held.shift && matches!(key, "left" | "right") {
            cx.stop_propagation();
            let width = self.columns.get(column).map_or(0.0, |column| column.width);
            let to = if key == "left" {
                width / WIDTH_STEP
            } else {
                width * WIDTH_STEP
            };
            self.resize(&self.column_id(column), to, true, cx);
            self.reveal();
            return;
        }
        if self.list && matches!(key, "left" | "right") {
            return;
        }
        if self.tree
            && !held.shift
            && !secondary
            && matches!(key, "left" | "right")
            && self.fold(key == "right", cx)
        {
            cx.stop_propagation();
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
                row: row.and_then(|row| row.checked_sub(1).or((!self.is_headed()).then_some(0))),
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
        self.pointed = true;
        self.rowless = false;
        // The keys go on from where the pointer is.
        self.dragging = None;
        let across = matches!(key, "left" | "right" | "home" | "end") && !secondary;
        let begins = match self.block {
            Some(block) => Some(block.from),
            None => (self.blocks && across).then_some((self.anchor, column)),
        };
        if !held.shift {
            self.drop_block(cx);
        }
        if held.shift
            && let Some(row) = to.row
        {
            if let Some(from) = begins {
                self.take_block(from, (row, to.column), cx);
            } else {
                self.select_range(row, cx);
            }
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
        let key = event.keystroke.key.as_str();
        let menu = asks_for_menu(event);
        // One press opens, sorts or selects once.
        if event.is_held && matches!(key, "space" | "enter" | "f2") {
            cx.stop_propagation();
            return;
        }
        self.pointed |= matches!(key, "space" | "enter" | "f2") || menu;
        match (key, row) {
            ("a", _) if secondary && self.list => {}
            ("a", _) if secondary => {
                if let Some(last) = self.rows.count().checked_sub(1) {
                    let keys = self.keys_beside(row.unwrap_or(0).min(last), 0..=last);
                    self.set_selected(keys, true, cx);
                }
            }
            ("c", _) if secondary && !shift => cx.emit(Event::Copy),
            ("space" | "enter", None) if shift => cx.emit(Event::SortToo(id)),
            ("space" | "enter", None) => cx.emit(Event::Sort(id)),
            ("space", Some(row)) if shift && self.peeks => {
                cx.emit(Event::Peek { row, column: id });
            }
            ("space", Some(row)) if self.list => cx.emit(Event::Turned(row)),
            ("space", Some(row)) if shift => self.select_range(row, cx),
            ("space", Some(row)) => self.toggle(row, cx),
            ("f2", Some(row)) if self.list => cx.emit(Event::Edit(row)),
            ("enter" | "f2", Some(row)) => cx.emit(Event::Opened { row, column: id }),
            _ if menu => {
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

    /// Whether `at` is on the numbers of the rows.
    fn is_on_numbers(&self, at: Point<Pixels>) -> bool {
        let x = f64::from(f32::from(at.x) - f32::from(self.bounds.left()));
        (0.0..self.frame.gutter()).contains(&x)
    }

    /// Whether `x`, in the element, is on the mark that ends a value which is wider than its cell.
    fn is_on_cut(&self, row: usize, column: usize, x: f32, theme: &Theme) -> bool {
        let Some(shown) = self.columns.get(column).filter(|_| self.expands) else {
            return false;
        };
        let cell = self.rows.cell(row, &shown.id);
        let letter = if self.data {
            f32::from(theme.data.size) * theme.data.advance
        } else {
            f32::from(Type::MonoSmall.size(theme)) * DIGIT
        };
        let gap = f32::from(theme.space.s);
        let icon = f32::from(theme.icon_xs) + gap;
        let before = if cell.icon.is_some() { icon } else { 0.0 };
        let after = if cell.mark.is_some() { icon } else { 0.0 };
        let left = f32::from(near(self.frame.left(column))) + gap + before;
        let right = f32::from(near(
            self.frame.left(column) + self.frame.column_width(column),
        )) - gap
            - after;
        // As many characters as are sure not to fit; the others need no count.
        let fits = whole(f64::from((right - left).max(0.0) / letter));
        cell.text.chars().nth(fits).is_some() && (right - 2.0 * letter..=right).contains(&x)
    }

    fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some((row, column)) = self.hit(event.position) else {
            return;
        };
        let held = event.modifiers;
        if self.peeks && held.alt && event.button == MouseButton::Left {
            // What is selected stays, and so does the cell that the keys act on.
            cx.emit(Event::Peek {
                row,
                column: self.column_id(column),
            });
            return;
        }
        if keys::command(held)
            && event.button == MouseButton::Left
            && self.rows.refers(row, &self.column_id(column))
        {
            // As with Alt, nothing that is selected changes.
            cx.emit(Event::Beside {
                row,
                column: self.column_id(column),
            });
            return;
        }
        // What Escape goes back to while the pointer is dragged from here.
        let before = self.chosen();
        self.active = Place {
            row: Some(row),
            column,
        };
        self.pointed = true;
        cx.notify();
        let block = self.block;
        // What a drag from here on takes in: cells where there are blocks, and else rows.
        let mut from = (row, column);
        let on_numbers = self.is_on_numbers(event.position);
        let mut rows = !self.blocks || on_numbers;
        if event.button == MouseButton::Right {
            if block.is_some_and(|block| block.has(row, column)) {
                // The menu is for the block too.
            } else if !self.is_selected(row) && !self.rows.gathers() && !self.list {
                self.select_only(row, cx);
            }
            cx.emit(Event::Menu {
                row: Some(row),
                column: self.column_id(column),
                at: event.position,
            });
            return;
        }
        // The first press can have been of something else, which led to this table or lay over it.
        let press = button::clicks(cx);
        let first = self.pressed_once.replace((row, press));
        let twice = event.click_count > 1 && first == Some((row, press.wrapping_sub(1)));
        if self.list {
            if twice {
                cx.emit(Event::Edit(row));
            } else if event.click_count == 1 {
                cx.emit(if keys::command(held) {
                    Event::Turned(row)
                } else {
                    Event::Chosen(row)
                });
            }
            return;
        }
        let adds = keys::command(held);
        if held.shift {
            if let Some(block) = block.filter(|_| !rows) {
                from = block.from;
                self.take_block(from, (row, column), cx);
            } else {
                from.0 = self.anchor;
                rows = true;
                self.select_range(row, cx);
            }
        } else if adds {
            rows = true;
            self.toggle(row, cx);
        } else {
            self.select_only(row, cx);
            let x = f32::from(event.position.x) - f32::from(self.bounds.left());
            if event.click_count == 1 && self.is_on_cut(row, column, x, &Theme::of(cx)) {
                cx.emit(Event::Expand {
                    row,
                    column: self.column_id(column),
                });
                return;
            }
            if event.click_count == 2 && twice {
                cx.emit(Event::Opened {
                    row,
                    column: self.column_id(column),
                });
                return;
            }
        }
        self.dragging = Some(Dragging {
            from,
            rows,
            adds,
            moved: false,
            before,
        });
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
    /// Whether the active cell has the ring.
    ringed: bool,
    /// Whether the table has it, because no cell fits in it.
    around: bool,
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
            .when(!self.table.lines && self.table.ruled, |el| {
                el.border_r(self.theme.hairline)
                    .border_color(self.theme.colors.border)
            })
    }

    /// The ring of the active cell. It goes around the part in view of one that is wider than that:
    /// around the whole of it no ring could be seen whole.
    fn ring(&self) -> Div {
        let (frame, column) = (&self.frame, self.table.active.column);
        let ring = inner_ring(&self.theme, self.theme.radius_row);
        let width = frame.column_width(column);
        if column < frame.pinned || width <= frame.across.view {
            return ring;
        }
        let before = (frame.held() - frame.left(column)).max(0.0);
        let after = (width - before - frame.across.view).max(0.0);
        let part = div().absolute().top_0().bottom_0();
        part.left(near(before)).right(near(after)).child(ring)
    }

    /// Marks the cell the keys act on.
    fn mark(&self, el: Stateful<Div>, active: bool) -> Stateful<Div> {
        if !active {
            return el;
        }
        let theme = &self.theme;
        // Two tables can be in view, and only the focused one has a cell the keys act on.
        el.when(self.focused, |el| {
            let el = el.aria_active_descendant();
            if self.ringed {
                el.child(self.ring())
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
        let held = self.entity.clone();
        let id = column.id.clone();
        let taken = column.id.clone();
        let moving = self.table.moving.as_ref().filter(|moving| moving.moved);
        let carried = moving.is_some_and(|moving| column.is(&moving.column));
        let landing = moving
            .and_then(|moving| moving.to.as_ref())
            .filter(|(beside, _)| column.is(beside))
            .map(|(_, after)| *after);
        let sorted = column.order.map(|order| match order {
            Order::Rising => (Icon::ArrowUp, SortDirection::Ascending),
            Order::Falling => (Icon::ArrowDown, SortDirection::Descending),
        });
        let (place, of) = column.place;
        let place = (of > 1 && sorted.is_some()).then_some(place);
        let place_said = place.map(|place| {
            tr!(
                "Number {place} of {all} in the order",
                place = place,
                all = of
            )
        });
        let said: Vec<String> = (Some(column.kind.to_string()).filter(|kind| !kind.is_empty()))
            .into_iter()
            .chain(place_said)
            .collect();
        let said = said.join(". ");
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
            .when(!said.is_empty(), |el| el.described(said))
            .aria_column_index(at)
            .cursor_pointer()
            .hover(move |style| style.bg(c.hover))
            .active(move |style| style.bg(c.pressed))
            .when(carried, |el| el.bg(c.pressed))
            .when(self.table.movable, |el| {
                el.on_mouse_down(MouseButton::Left, move |event, _, cx| {
                    held.update(cx, |table, cx| {
                        table.dropped = false;
                        table.moving = Some(Moving {
                            column: taken.clone(),
                            from: event.position,
                            to: None,
                            moved: false,
                        });
                        cx.notify();
                    });
                })
            })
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
            .on_click(move |event, window, cx| {
                let adds = event.modifiers().shift;
                entity.update(cx, |table, cx| {
                    if std::mem::take(&mut table.dropped) {
                        return;
                    }
                    window.focus(&table.focus, cx);
                    table.active = Place {
                        row: None,
                        column: at,
                    };
                    table.rowless = false;
                    cx.emit(if adds {
                        Event::SortToo(id.clone())
                    } else {
                        Event::Sort(id.clone())
                    });
                    cx.notify();
                });
            })
            .children(
                column
                    .icon
                    .map(|icon| glyph(icon, theme.icon_xs, c.text_muted)),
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
            .children(place.map(|place| {
                div()
                    .flex_none()
                    .typeset(Type::Label, theme)
                    .text_color(c.accent)
                    .child(place.to_string())
            }))
            .child(self.grip(column))
            // Where the header that is dragged would go.
            .children(landing.map(|after| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(theme.stripe)
                    .bg(c.accent)
                    .map(|el| if after { el.right_0() } else { el.left_0() })
            }));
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
                    if event.click_count == 2 {
                        table.resizing = None;
                        cx.emit(Event::Fits(id.clone()));
                        return;
                    }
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

    /// The ground and the edge of the block of cells, as far as they are in this one. The edge says
    /// it too, so that color does not say it alone (UX-123).
    fn blocked(&self, row: usize, column: usize) -> Option<Div> {
        let block = self.table.block().filter(|block| block.has(row, column))?;
        let c = self.theme.colors;
        let (rows, columns) = (block.rows(), block.columns());
        let edge = self.theme.hairline;
        Some(
            div()
                .absolute()
                .inset_0()
                .bg(c.selected)
                .border_color(c.accent)
                .when(row == *rows.start(), |el| el.border_t(edge))
                .when(row == *rows.end(), |el| el.border_b(edge))
                .when(column == *columns.start(), |el| el.border_l(edge))
                .when(column == *columns.end(), |el| el.border_r(edge)),
        )
    }

    fn cell(&self, row: usize, at: usize) -> Option<AnyElement> {
        let theme = &self.theme;
        let c = theme.colors;
        let column = self.table.columns.get(at)?;
        let cell = self.table.rows.cell(row, &column.id);
        let ink = cell.ink(theme);
        let step = if cell.manner == Manner::Strong {
            Type::Button
        } else {
            self.table.step()
        };
        let name = cell.spoken.clone().unwrap_or_else(|| cleaned(&cell.text));
        let finds = self.table.found.as_ref();
        let ranges = finds.map(|finds| finds.ranges(row)).unwrap_or_default();
        // A text that is not drawn as it is has its parts elsewhere.
        let apart = ranges.len() <= FIND_FRAMES && cleaned(&cell.text) == cell.text;
        let found = match finds {
            None => Found::No,
            Some(finds) if ranges.is_empty() => finds.cell(row, &column.id),
            Some(_) if apart => Found::No,
            Some(_) if ranges.iter().any(|(_, found)| *found == Found::Current) => Found::Current,
            Some(_) => Found::Match,
        };
        let is_current =
            found == Found::Current || ranges.iter().any(|(_, found)| *found == Found::Current);
        let text = if apart && !ranges.is_empty() {
            self.pieces(&cell, &ranges)
        } else {
            self.text(&cell)
        };
        let text = cell.edged(text, theme);
        let leads = self.table.leads.as_ref();
        let leads = leads.filter(|(of, _)| *of == row && at == 0);
        let leads = leads.map(|(_, said)| said.clone());
        let drawn = self
            .slot(at)
            .id(column.id.clone())
            .semantics(Role::GridCell, name, States::default())
            .aria_row_index(row.saturating_add(1))
            .aria_column_index(at)
            .typeset(step, theme)
            .text_color(ink)
            .when(self.table.block().is_some(), |el| {
                el.aria_selected(self.table.block().is_some_and(|it| it.has(row, at)))
            })
            .children(self.blocked(row, at))
            .children(frame(found, theme))
            .when(cell.is_number && !self.table.tree, Styled::justify_end)
            .when(cell.manner == Manner::Data(Value::Null), Styled::italic)
            .when(self.table.tree && at == 0, |el| {
                el.gap(theme.space.xs).child(self.twist(row))
            })
            .children(
                cell.icon
                    .map(|icon| glyph(icon, theme.icon_xs, c.text_muted)),
            )
            .children(cell.lead.clone().map(|lead| {
                let lead = div().text_color(c.text).not_italic().truncate().child(lead);
                lead.flex_none().max_w(relative(HALF)).pr(theme.space.xs)
            }))
            .child(div().relative().min_w_0().truncate().child(text))
            .children(cell.mark.map(|mark| glyph(mark, theme.icon_xs, c.warning)))
            // At the end of the cell, whatever is in it.
            .children(leads.is_some().then(|| {
                let mark = Icon::ChevronRight.draw(theme.icon_s, c.accent);
                div().flex_none().ml_auto().child(mark)
            }))
            .map(|el| {
                let about = match (leads, cell.told.or_else(|| cell.tip.clone())) {
                    (Some(leads), Some(tip)) => Some(SharedString::from(format!("{leads}. {tip}"))),
                    (leads, tip) => leads.or(tip),
                };
                match (about, is_current) {
                    (Some(about), true) => {
                        el.described(tr!("Current match. {about}", about = about.as_ref()))
                    }
                    (None, true) => el.described(tr!("Current match")),
                    (Some(about), false) => el.described(about),
                    (None, false) => el,
                }
            });
        let active = self.is_active(Some(row), at);
        let ringed = self.ringed || self.around;
        let shown = active && ringed && cell.tip.is_some();
        let drawn = attach(drawn, cell.tip.map(Tip::new), shown, theme);
        Some(self.mark(drawn, active).into_any_element())
    }

    /// The text of `cell` with its parts in their inks.
    fn text(&self, cell: &Cell) -> AnyElement {
        let shown = cleaned(&cell.text);
        // A text that is not drawn as it is has its parts elsewhere.
        if cell.inks.is_empty() || shown != cell.text {
            return led(&shown).into_any_element();
        }
        self.inked(&cell.text, &cell.inks, 0..cell.text.len())
    }

    /// The part `of` a text, in the inks of the whole.
    fn inked(&self, text: &str, inks: &[(Range<usize>, Ink)], of: Range<usize>) -> AnyElement {
        let c = self.theme.colors;
        let part = Led::new(text.get(of.clone()).unwrap_or_default());
        let marks: Vec<_> = inks_within(&part, inks, &of)
            .map(|(range, ink)| {
                let color = match ink {
                    Ink::Data(value) => value.ink(&c),
                    Ink::Quiet => c.text_muted,
                };
                let style = HighlightStyle {
                    color: Some(color.into()),
                    ..HighlightStyle::default()
                };
                (range, style)
            })
            .collect();
        StyledText::new(part.text)
            .with_highlights(marks)
            .into_any_element()
    }

    /// The text of `cell` in one line, with the matches of Find framed.
    fn pieces(&self, cell: &Cell, ranges: &[(Range<usize>, Found)]) -> AnyElement {
        let mut line = div().flex().whitespace_nowrap();
        let mut from = 0;
        let piece = |of: Range<usize>, found: Found| {
            let text = self.inked(&cell.text, &cell.inks, of);
            let piece = div().relative().flex_none();
            piece
                .children(frame(found, &self.theme))
                .child(div().relative().child(text))
        };
        for (range, found) in ranges {
            if from < range.start {
                line = line.child(piece(from..range.start, Found::No));
            }
            line = line.child(piece(range.clone(), *found));
            from = range.end;
        }
        if from < cell.text.len() {
            line = line.child(piece(from..cell.text.len(), Found::No));
        }
        line.into_any_element()
    }

    /// The indent of `row` in a tree, and the chevron that opens and closes it.
    fn twist(&self, row: usize) -> Stateful<Div> {
        let theme = &self.theme;
        let c = theme.colors;
        let step = theme.shell.indent;
        let level = if self.table.lines {
            // The text is indented already.
            0
        } else {
            self.table.rows.level(row)
        };
        let entity = self.entity.clone();
        let chevron = self.table.rows.open(row).map(|open| {
            let icon = if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            icon.draw(theme.icon_xs, c.text_muted)
        });
        let folds = chevron.is_some();
        div()
            .id("twist")
            .flex_none()
            .h_full()
            .flex()
            .children((0..level).map(|_| {
                div()
                    .w(px(step))
                    .h_full()
                    .flex()
                    .justify_center()
                    .child(div().w(theme.hairline).h_full().bg(c.border))
            }))
            .child(
                div()
                    .id("chevron")
                    .w(px(step))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(chevron)
                    .when(folds, |el| {
                        el.rounded(theme.radius_row)
                            .cursor_pointer()
                            .hover(move |style| style.bg(c.pressed))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                entity.update(cx, |table, cx| {
                                    window.focus(&table.focus, cx);
                                    cx.emit(Event::Fold(row));
                                });
                            })
                    }),
            )
    }

    fn row(&self, row: usize) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let c = theme.colors;
        let selected = self.table.is_selected(row);
        let top = to_f64(row) * self.frame.row - self.frame.down.offset;
        let named = || {
            let first = self.table.columns.first()?;
            let cell = self.table.rows.cell(row, &first.id);
            Some(cell.spoken.clone().unwrap_or_else(|| cleaned(&cell.text)))
        };
        let first = self
            .table
            .rows
            .name(row)
            .or_else(named)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| SharedString::from(number(row.saturating_add(1))));
        div()
            .id(("row", row))
            .semantics(Role::Row, first, States::default())
            .aria_row_index(row.saturating_add(1))
            .aria_selected(selected)
            .when(self.table.tree, |el| {
                el.aria_level(self.table.rows.level(row).saturating_add(1))
                    .when_some(self.table.rows.among(row), |el, (at, count)| {
                        el.aria_position_in_set(at).aria_size_of_set(count)
                    })
            })
            .when_some(
                self.table.rows.open(row),
                gpui::StatefulInteractiveElement::aria_expanded,
            )
            .absolute()
            .left_0()
            .top(near(top))
            .w(near(self.frame.width))
            .h(near(self.frame.row))
            .when(!self.table.lines && self.table.ruled, |el| {
                el.border_b(theme.hairline).border_color(c.border)
            })
            .map(|el| {
                if selected && self.table.muted {
                    el.bg(c.hover)
                } else if selected {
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
                        .child(number(self.table.rows.number(row))),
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
                        .bg(if self.table.muted {
                            c.text_muted
                        } else {
                            c.accent
                        }),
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
        self.table.rows.drawing(self.frame.rows(count));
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
            .when(self.table.is_headed(), |el| el.child(self.header()))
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
            .when(self.around, |el| {
                el.child(inner_ring(theme, theme.radius_row))
            })
    }
}

/// Draws the table at `size`, once the layout has settled it.
fn content(entity: &Entity<Table>, size: Size<Pixels>, window: &Window, cx: &mut App) -> Div {
    let theme = Theme::of(cx);
    let framed = |table: &Table| {
        Frame::new(
            &table.columns,
            table.rows.count(),
            table.numbered.then(|| {
                let last = table.rows.count().checked_sub(1);
                last.map_or(1, |last| table.rows.number(last))
            }),
            (table.is_headed(), table.row_height(&theme)),
            table.offset,
            size,
            &theme,
        )
    };
    let table = entity.read(cx);
    let ringed = is_ringed(&table.focus, table.look, window);
    let focused = table.focus.is_focused(window);
    let (focus, had_focus) = (table.focus.clone(), table.had_focus);
    // Not a dialog or the palette that gives the focus back, and not a key after the pointer, which
    // only shows the ring again.
    let comes = focused && !had_focus && keys::was_reached(&focus, cx);
    let frame = entity.update(cx, |table, _| {
        // Other room, such as less of it when a line comes below, does not take the active row
        // out of view.
        let height = table.frame.height;
        let row = table.active.row.filter(|row| table.has_in_view(*row));
        table.frame = framed(table);
        if let Some(row) = row
            && (table.frame.height - height).abs() > f64::EPSILON
            && !table.has_in_view(row)
        {
            table.reveal_row(row);
            table.frame = framed(table);
        }
        // Who comes to it with Tab sees where. Until then it stays as it was left, also where
        // details beside it take the room of the active cell.
        if comes && !table.shows_active() {
            table.reveal();
            table.frame = framed(table);
        }
        table.had_focus = focused;
        let frame = table.frame.clone();
        table.offset = (frame.across.offset, frame.down.offset);
        frame
    });
    let table = entity.read(cx);
    let is_cut = match table.active.row {
        Some(_) => frame.height < frame.row,
        None => f64::from(f32::from(size.height)) < frame.header,
    };
    Draw {
        table,
        entity: entity.clone(),
        frame,
        theme,
        focused: ringed || focused,
        ringed: ringed && !is_cut,
        around: ringed && is_cut,
    }
    .all()
}

/// Follows the pointer while the edge of a column or its header is dragged, or rows and cells are
/// dragged over.
fn follow_edge(entity: &Entity<Table>, window: &mut Window) {
    let moved = entity.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase.bubble() {
            moved.update(cx, |table, cx| {
                if let Some(resizing) = table.resizing.clone() {
                    let by = f32::from(event.position.x) - resizing.from;
                    table.resize(&resizing.column, resizing.width + by, false, cx);
                }
                table.drag_header(event.position, cx);
                if event.pressed_button == Some(MouseButton::Left) {
                    table.drag_over(event.position, cx);
                } else {
                    // It was let go of where the window is not told.
                    table.dragging = None;
                }
            });
        }
    });
    let released = entity.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() {
            released.update(cx, |table, cx| {
                table.end_resizing(cx);
                table.drop_header(cx);
                table.dragging = None;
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
                if self.tree {
                    Role::TreeGrid
                } else {
                    Role::Grid
                },
                spoken(&self.name),
                States {
                    multiselectable: !self.list,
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
                    move |bounds, _, cx| {
                        // What is drawn over the table afterwards needs to know it.
                        measured.update(cx, |table, _| table.bounds = bounds);
                        measured
                    },
                    move |_, measured, window, cx| {
                        let table = measured.read(cx);
                        let dragging = table.dragging.is_some();
                        if dragging || table.resizing.is_some() || table.moving.is_some() {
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
    use super::{Column, Frame, Ink, inks_within};
    use crate::components::value::Value;
    use crate::text::Led;
    use crate::theme::{Density, Mode, Theme};
    use firecraft_testkit::covers;
    use gpui::{px, size};

    /// The inks of a text from the right are where their parts are drawn, in the whole text and in a
    /// piece of it that Find has cut (SEC-128).
    #[test]
    fn the_inks_of_a_text_from_the_right_are_where_its_parts_are() {
        covers!(UI: "UX-108", "SEC-128");
        let text = "\"שם\": \"אבג דה\", 12";
        let at = |part: &str| {
            let from = text.find(part).unwrap();
            from..from.saturating_add(part.len())
        };
        let inks = [
            (at("\"שם\""), Ink::Quiet),
            (at("\"אבג דה\""), Ink::Data(Value::Text)),
            (at("12"), Ink::Data(Value::Number)),
        ];
        let drawn = |of: std::ops::Range<usize>| {
            let part = Led::new(text.get(of.clone()).unwrap());
            let inks = inks_within(&part, &inks, &of);
            let inks = inks.map(|(range, ink)| (part.text.get(range).unwrap().to_owned(), ink));
            inks.collect::<Vec<_>>()
        };
        let said = |parts: &[(&str, Ink)]| {
            let parts = parts.iter().map(|(part, ink)| ((*part).to_owned(), *ink));
            parts.collect::<Vec<_>>()
        };
        let number = ("12", Ink::Data(Value::Number));
        assert_eq!(
            drawn(0..text.len()),
            said(&[
                ("\"שם\"", Ink::Quiet),
                ("\"אבג דה\"", Ink::Data(Value::Text)),
                number,
            ])
        );
        assert_eq!(drawn(at("בג")), said(&[("בג", Ink::Data(Value::Text))]));
        let rest = at(" דה").start..text.len();
        assert_eq!(
            drawn(rest),
            said(&[(" דה\"", Ink::Data(Value::Text)), number])
        );
    }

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
            None,
            (true, f32::from(theme.row)),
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
