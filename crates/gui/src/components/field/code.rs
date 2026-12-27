//! A field of several lines for text with a syntax, such as JSON: as high as its text, so that
//! the area it lies in scrolls, with the caret kept in view. Enter begins a line that is indented
//! like the one before it. A field for prose is the same without the syntax. Tab leaves
//! the field as it leaves every other (UX-121).
//!
//! Long lines go on in the next row when that is asked for (UX-216), and behind a line stands
//! what its values say, where they need it (FS-220). Neither is a part of the text.
//!
//! The toolkit shapes a row as a whole, so that a line of a megabyte in one row, as JSON without
//! line breaks is, would take it a second for each frame. With a line longer than
//! [`LONGEST_ROW`] long lines therefore go on in the next row in any case, and what is worked
//! out for the whole of a long line is kept until the text is another.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use firecraft_ui_core::data_views::json::{Hint, Markers, Piece, Token, lex_line};
use gpui::prelude::*;
use gpui::{
    App, AvailableSpace, Bounds, Context, Element, ElementId, ElementInputHandler, Entity,
    GlobalElementId, Hsla, InspectorElementId, KeyBinding, LayoutId, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Style, TextRun, UnderlineStyle, Window, actions, fill, point, px,
    relative, size,
};
use unicode_segmentation::UnicodeSegmentation as _;

use super::places::{Places, Told, hints_of, is_below, said};
use super::rows::{Face, Part, parts};
use super::{Edit, TextField, ends_line, field_is_dragged, follow_pointer};
use crate::components::reveal;
use crate::components::value::Value as Color;
use crate::text::inert;
use crate::theme::{Colors, Theme};

actions!(
    code_field,
    [
        Up,
        Down,
        SelectUp,
        SelectDown,
        First,
        Last,
        SelectFirst,
        SelectLast
    ]
);

/// The fewest lines it is high.
const LEAST: usize = 6;
const LEAST_OF_PROSE: usize = 3;
/// What a line in braces is indented by further.
const STEP: &str = "  ";
/// The longest line that is drawn in one row, in bytes.
pub(crate) const LONGEST_ROW: usize = 16_384;
/// Of a line that is longer than this, how it is drawn is kept from frame to frame.
const KEPT_LINE: usize = 1_024;
/// How many such lines are kept: more than a window shows, and few enough to look through.
const KEPT_LINES: usize = 64;

pub(super) fn install(cx: &mut App) {
    const ANY: Option<&str> = Some("CodeField");
    const MAC: Option<&str> = Some("CodeField && os == macos");
    const OTHER: Option<&str> = Some("CodeField && os != macos");
    cx.bind_keys([
        KeyBinding::new("up", Up, ANY),
        KeyBinding::new("down", Down, ANY),
        KeyBinding::new("shift-up", SelectUp, ANY),
        KeyBinding::new("shift-down", SelectDown, ANY),
        KeyBinding::new("ctrl-home", First, OTHER),
        KeyBinding::new("ctrl-end", Last, OTHER),
        KeyBinding::new("ctrl-shift-home", SelectFirst, OTHER),
        KeyBinding::new("ctrl-shift-end", SelectLast, OTHER),
        KeyBinding::new("cmd-up", First, MAC),
        KeyBinding::new("cmd-down", Last, MAC),
        KeyBinding::new("cmd-shift-up", SelectFirst, MAC),
        KeyBinding::new("cmd-shift-down", SelectLast, MAC),
    ]);
}

/// What a field of several lines keeps.
#[derive(Default)]
pub(super) struct Code {
    /// The text is prose: nothing in it is colored, indented or written another way.
    prose: bool,
    markers: Option<Markers>,
    /// The place in the text that is wrong.
    wrong: Option<usize>,
    /// The column that Up and Down keep to while they pass shorter lines.
    column: Option<usize>,
    /// Long lines go on in the next row.
    wrap: bool,
    /// How many columns a row has then, once it was drawn.
    columns: Option<usize>,
    /// What stands behind lines, in their order.
    hints: Vec<Hint>,
    places: Places,
    /// The long lines that were drawn, with their numbers.
    laid: RefCell<Vec<(usize, Rc<Laid>)>>,
    told: Told,
    /// The rows that were drawn last, with the number of the first.
    drawn: (usize, Vec<ShapedLine>),
    line_height: f32,
}

/// A row of the field: a part of a line, by its place in the text.
#[derive(Clone, Copy, Debug)]
struct Row {
    number: usize,
    from: usize,
    to: usize,
    /// It is the last of its line.
    last: bool,
    /// The hint of its line has a row of its own below it.
    hinted: bool,
}

/// A line of the text, and how it is drawn.
struct Drawn<'a> {
    /// Its first row.
    row: usize,
    /// Its place in the text.
    place: Range<usize>,
    text: &'a str,
    /// What stands behind it.
    hint: Option<String>,
}

/// How a line is drawn in rows of so many columns.
struct Laid {
    columns: Option<usize>,
    /// What is drawn of it.
    text: String,
    parts: Vec<Part>,
    /// The pieces of `text`, in their order.
    tokens: Vec<Token>,
}

impl Laid {
    fn last(&self) -> usize {
        self.parts.len().saturating_sub(1)
    }

    /// Where the row `at` ends in what is drawn.
    fn end(&self, at: usize) -> usize {
        let next = self.parts.get(at.saturating_add(1));
        next.map_or(self.text.len(), |next| next.drawn)
    }

    /// The row that `place` is in, which counts as `of` says.
    fn row_at(&self, place: usize, of: impl Fn(&Part) -> usize) -> usize {
        let after = self.parts.partition_point(|part| of(part) <= place);
        after.saturating_sub(1)
    }

    /// The inks of what is drawn from `from` to `to`, by their places from there on.
    fn inks(&self, from: usize, to: usize, colors: &Colors) -> Vec<(Range<usize>, Hsla)> {
        let first = self.tokens.partition_point(|token| token.range.end <= from);
        let tokens = self.tokens.iter().skip(first);
        let tokens = tokens.take_while(|token| token.range.start < to);
        let within = |at: usize| at.clamp(from, to).saturating_sub(from);
        tokens
            .map(|token| {
                let range = within(token.range.start)..within(token.range.end);
                (range, ink_of(token.piece, colors))
            })
            .collect()
    }
}

/// Whether a place in JSON is in a string, read from what stands before it.
#[derive(Clone, Copy, Default)]
struct Place {
    in_string: bool,
    /// Behind a backslash.
    escaped: bool,
}

impl Place {
    fn pass(&mut self, c: char) {
        if self.in_string && !self.escaped {
            self.escaped = c == '\\';
            self.in_string = c != '"';
        } else {
            self.in_string |= c == '"';
            self.escaped = false;
        }
    }
}

/// `text` as such a field takes it behind `before`: outside of strings a tab is an indent and
/// whatever ends a line a line break. In a string they are part of a value, which stays what it
/// was: a tab and a separator that JSON allows there are written as their escapes. A line break
/// in a string stays one, which is no JSON and is refused as such.
pub(super) fn taken(before: &str, text: &str) -> String {
    // No string goes on in the next line. Where one does, the text is no JSON yet, and what may be
    // in a string counts as in one: an escape too many is seen, and a value changed is not.
    let (mut whole, mut line) = (Place::default(), Place::default());
    let mut pass = |c: char| {
        whole.pass(c);
        line.pass(c);
        if c == '\n' {
            line = Place::default();
        }
        [whole, line]
    };
    let mut places = [Place::default(); 2];
    for c in before.chars() {
        places = pass(c);
    }
    let mut taken = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(c) = letters.next() {
        let in_string = places.iter().any(|place| place.in_string);
        let escaped = places.iter().any(|place| place.escaped);
        let c = match c {
            '\r' => {
                letters.next_if_eq(&'\n');
                '\n'
            }
            _ if !in_string && ends_line(c) => '\n',
            _ => c,
        };
        match c {
            // Behind a backslash an escape would be another text.
            _ if escaped => taken.push(c),
            '\t' if in_string => taken.push_str("\\t"),
            '\u{2028}' => taken.push_str("\\u2028"),
            '\u{2029}' => taken.push_str("\\u2029"),
            '\t' => taken.push_str(STEP),
            _ => taken.push(c),
        }
        places = pass(c);
    }
    taken
}

impl TextField {
    /// Makes it a field of several lines whose text is colored as JSON, in which `markers` stand
    /// out. It takes `most` bytes: as much as whatever reads the text.
    #[must_use]
    pub fn code(mut self, markers: Option<Markers>, most: usize) -> Self {
        self.code = Some(Code {
            markers,
            ..Code::default()
        });
        self.limit = most;
        self.mono().compact()
    }

    /// Whether its text has a syntax.
    pub(super) fn is_code(&self) -> bool {
        self.code.as_ref().is_some_and(|code| !code.prose)
    }

    /// Makes it a field of several lines of prose.
    #[must_use]
    pub fn prose(mut self) -> Self {
        self.code = Some(Code {
            prose: true,
            ..Code::default()
        });
        self
    }

    /// `text` as a field of several lines takes it at the place `at`.
    pub(super) fn taken_in_lines(&self, at: usize, text: &str) -> String {
        if self.is_code() {
            taken(self.text.get(..at).unwrap_or_default(), text)
        } else {
            text.replace("\r\n", "\n").replace('\r', "\n")
        }
    }

    /// Whether long lines go on in the next row. A caret that is in view stays in view, also when
    /// a button that was pressed for it has the focus.
    pub fn set_wrap(&mut self, wrap: bool, cx: &mut Context<Self>) {
        if let Some(code) = &mut self.code
            && code.wrap != wrap
        {
            code.wrap = wrap;
            code.columns = None;
            code.drawn = (0, Vec::new());
            self.scrolled = 0.0;
            self.shows_caret |= self.caret_seen;
            cx.notify();
        }
    }

    /// Whether a line is so long that long lines go on in the next row in any case.
    #[must_use]
    pub fn must_wrap(&self) -> bool {
        let code = self.code.as_ref();
        code.is_some_and(|code| code.places.longest(&self.text) > LONGEST_ROW)
    }

    /// Measures its characters in the font of the element that is laid out.
    fn measure(&mut self, window: &Window) {
        let Some(code) = &mut self.code else {
            return;
        };
        let style = window.text_style();
        let face = Face {
            system: Rc::clone(window.text_system()),
            plain: plain_run(window),
            size: style.font_size.to_pixels(window.rem_size()),
            digit: digit(window),
        };
        if code.places.widths.set(face) {
            code.places.forget_rows();
            code.laid.get_mut().clear();
        }
    }

    fn wraps(&self) -> bool {
        self.code.as_ref().is_some_and(|code| code.wrap) || self.must_wrap()
    }

    /// What stands behind the lines, in their order.
    pub fn set_hints(&mut self, hints: Vec<Hint>, cx: &mut Context<Self>) {
        if let Some(code) = &mut self.code
            && code.hints != hints
        {
            code.hints = hints;
            code.places.forget_rows();
            cx.notify();
        }
    }

    /// Whether anything stands behind a line.
    #[must_use]
    pub fn has_hints(&self) -> bool {
        !self.hints().is_empty()
    }

    /// What is said of the value at the caret, or of the one next to it in the same line.
    #[must_use]
    pub fn hint_here(&self) -> Option<SharedString> {
        let code = self.code.as_ref()?;
        if code.hints.is_empty() {
            return None;
        }
        let head = self.head();
        let line = code.places.line_at(&self.text, head);
        let within = head.saturating_sub(code.places.line(&self.text, line).start);
        let here = hints_of(&code.hints, line);
        let at = here.partition_point(|hint| hint.end < within);
        let hint = here.get(at).or(here.last())?;
        Some(inert(&hint.said))
    }

    /// The text is another one, of which nothing was said yet.
    pub(super) fn forget_places(&mut self) {
        if let Some(code) = &mut self.code {
            code.hints.clear();
            code.wrong = None;
            code.places.forget();
            code.laid.get_mut().clear();
            code.told.forget();
        }
    }

    /// In the place of `range`, `new` bytes stand in the text now. What was said of the lines that
    /// were changed goes, and the rest moves with the text.
    pub(super) fn keep_places(&mut self, range: &Range<usize>, new: usize) {
        let Some(code) = &mut self.code else {
            return;
        };
        code.told.forget();
        code.laid.get_mut().clear();
        code.places.splice(&self.text, range, new, &mut code.hints);
        code.wrong = code.wrong.and_then(|at| {
            if at < range.start {
                Some(at)
            } else {
                let behind = at.checked_sub(range.end)?;
                Some(range.start.saturating_add(new).saturating_add(behind))
            }
        });
    }

    /// The text of a field of several lines for assistive technology, while there is any.
    pub(super) fn told(&self, window: &Window) -> Option<SharedString> {
        let code = self.code.as_ref().filter(|_| window.is_a11y_active())?;
        Some(code.told.of(&self.text))
    }

    /// Where the caret is, in bytes.
    #[must_use]
    pub fn caret(&self) -> usize {
        self.head()
    }

    /// Moves the caret to the place `at`.
    pub fn go_to(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        let at = self.within(&(at..at)).start;
        self.move_to(at, window, cx);
    }

    /// Puts `text` in the place of what is selected, as one step that can be undone.
    pub fn put(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        self.edit(self.selected.clone(), text, Edit::Whole, window, cx);
    }

    /// Puts `text` in the place of the whole, as one step that can be undone.
    pub fn put_whole(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        if self.text != text {
            self.edit(0..self.text.len(), text, Edit::Whole, window, cx);
        }
    }

    /// The line `line`, drawn in rows of so many columns.
    fn drawn_line(&self, line: usize, columns: Option<usize>) -> Option<Drawn<'_>> {
        let code = self.code.as_ref()?;
        let place = code.places.line(&self.text, line);
        Some(Drawn {
            row: code.places.row_of(&self.text, &code.hints, columns, line),
            text: self.text.get(place.clone())?,
            place,
            hint: said(hints_of(&code.hints, line)),
        })
    }

    /// How the line `number` is drawn, which is `line`.
    fn laid(&self, number: usize, line: &str, columns: Option<usize>) -> Rc<Laid> {
        let held = self.code.as_ref().map(|code| &code.laid);
        let is = |laid: &(usize, Rc<Laid>)| laid.0 == number && laid.1.columns == columns;
        if let Some(held) = held
            && let Some((_, laid)) = held.borrow().iter().find(|laid| is(laid))
        {
            return Rc::clone(laid);
        }
        let text: String = line.chars().map(|c| self.shown_char(c)).collect();
        let markers = self.code.as_ref().and_then(|code| code.markers.as_ref());
        let laid = Rc::new(Laid {
            columns,
            parts: parts(
                line,
                columns,
                |c| self.shown_char(c),
                |c| {
                    let code = self.code.as_ref();
                    code.map_or(1, |code| code.places.widths.of(c))
                },
            ),
            tokens: markers.map_or_else(Vec::new, |markers| lex_line(&text, markers)),
            text,
        });
        if let Some(held) = held.filter(|_| line.len() > KEPT_LINE) {
            let mut held = held.borrow_mut();
            if held.len() >= KEPT_LINES {
                held.remove(0);
            }
            held.push((number, Rc::clone(&laid)));
        }
        laid
    }

    /// How many rows the whole takes.
    fn row_count(&self, columns: Option<usize>) -> usize {
        self.code.as_ref().map_or(1, |code| {
            code.places.count(&self.text, &code.hints, columns)
        })
    }

    fn columns(&self) -> Option<usize> {
        let code = self.code.as_ref()?;
        code.columns.filter(|_| self.wraps())
    }

    fn hints(&self) -> &[Hint] {
        self.code
            .as_ref()
            .map(|code| code.hints.as_slice())
            .unwrap_or_default()
    }

    /// The row of the line `line` that `which` names among the rows of it, of which the first has
    /// the given number, or the last of them.
    fn row_of(
        &self,
        number: usize,
        columns: Option<usize>,
        which: impl FnOnce(&Laid, &Drawn<'_>) -> usize,
    ) -> Option<Row> {
        let line = self.drawn_line(number, columns)?;
        let widths = &self.code.as_ref()?.places.widths;
        let laid = self.laid(number, line.text, columns);
        let at = which(&laid, &line).min(laid.last());
        let part = laid.parts.get(at)?;
        let last = at == laid.last();
        let text = line.text.get(part.from..part.to).unwrap_or_default();
        Some(Row {
            number: line.row.saturating_add(at),
            from: line.place.start.saturating_add(part.from),
            to: line.place.start.saturating_add(part.to),
            last,
            hinted: last && is_below(text, line.hint.as_deref(), columns, widths),
        })
    }

    /// The row that the place `at` in the text is in.
    fn row_with(&self, at: usize, columns: Option<usize>) -> Option<Row> {
        let code = self.code.as_ref()?;
        let line = code.places.line_at(&self.text, at);
        self.row_of(line, columns, |laid, line| {
            laid.row_at(at.saturating_sub(line.place.start), |part| part.from)
        })
    }

    /// The row `number`, or the one above it when a hint is there, or the last.
    fn row(&self, number: usize) -> Option<Row> {
        let (code, columns) = (self.code.as_ref()?, self.columns());
        let line = code
            .places
            .line_of_row(&self.text, &code.hints, columns, number);
        self.row_of(line, columns, |_, line| number.saturating_sub(line.row))
    }

    /// Marks the place `at` in the text as wrong.
    pub fn set_wrong(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        if let Some(code) = &mut self.code
            && code.wrong != at
        {
            code.wrong = at;
            cx.notify();
        }
    }

    pub(super) fn line_start(&self, at: usize) -> usize {
        let before = self.text.get(..at).unwrap_or_default();
        before.rfind('\n').map_or(0, |at| at.saturating_add(1))
    }

    pub(super) fn line_end(&self, at: usize) -> usize {
        let after = self.text.get(at..).unwrap_or_default();
        after
            .find('\n')
            .map_or(self.text.len(), |found| at.saturating_add(found))
    }

    /// The place a row up or down from the caret, in the column it came from.
    fn beside_line(&mut self, down: bool) -> usize {
        let head = self.head();
        let Some(row) = self.row_with(head, self.columns()) else {
            return head;
        };
        let here = self.text.get(row.from..head).unwrap_or_default();
        let here = here.graphemes(true).count();
        let to = if down {
            // What stands behind the line is no row to go to.
            let next = row.number.saturating_add(1);
            self.row(next.saturating_add(usize::from(row.hinted)))
        } else {
            row.number.checked_sub(1).and_then(|to| self.row(to))
        };
        let Some(code) = &mut self.code else {
            return head;
        };
        let column = *code.column.get_or_insert(here);
        let to = match to {
            None => 0,
            Some(to) if to.number == row.number => self.text.len(),
            Some(to) => {
                let line = self.text.get(to.from..to.to).unwrap_or_default();
                let mut into = line.grapheme_indices(true).skip(column);
                let into = into.next().map(|(at, _)| at);
                to.from.saturating_add(into.unwrap_or(self.end_of(&to)))
            }
        };
        // A letter of many rows is passed as a whole.
        match self.letter_at(to) {
            at if down && at <= head => self.after(head),
            at => at,
        }
    }

    /// The last place in `row` that is still drawn there: where the next one begins is not.
    fn end_of(&self, row: &Row) -> usize {
        let line = self.text.get(row.from..row.to).unwrap_or_default();
        if row.last {
            return line.len();
        }
        let last = line.grapheme_indices(true).next_back();
        last.map_or(0, |(at, _)| at)
    }

    fn step_line(&mut self, down: bool, select: bool, window: &Window, cx: &mut Context<Self>) {
        let to = self.beside_line(down);
        let column = self.code.as_ref().and_then(|code| code.column);
        if select {
            self.select_to(to, window, cx);
        } else {
            self.move_to(to, window, cx);
        }
        if let Some(code) = &mut self.code {
            code.column = column;
        }
    }

    /// The caret goes to another column now.
    pub(super) fn leave_column(&mut self) {
        if let Some(code) = &mut self.code {
            code.column = None;
        }
    }

    pub(super) fn begin_line(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.code.as_ref().is_some_and(|code| code.prose) {
            self.edit(self.selected.clone(), "\n", Edit::Whole, window, cx);
            return;
        }
        let at = self.selected.start;
        let before = self.text.get(self.line_start(at)..at).unwrap_or_default();
        let indent = before.len().saturating_sub(before.trim_start().len());
        let mut line = String::from('\n');
        line.push_str(before.get(..indent).unwrap_or_default());
        if before.trim_end().ends_with(['{', '[']) {
            line.push_str(STEP);
        }
        self.edit(self.selected.clone(), &line, Edit::Whole, window, cx);
    }

    pub(super) fn with_code_actions(
        el: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        el.on_action(cx.listener(|this, _: &Up, window, cx| {
            this.step_line(false, false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Down, window, cx| {
            this.step_line(true, false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectUp, window, cx| {
            this.step_line(false, true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectDown, window, cx| {
            this.step_line(true, true, window, cx);
        }))
        .on_action(cx.listener(|this, _: &First, window, cx| this.move_to(0, window, cx)))
        .on_action(cx.listener(|this, _: &Last, window, cx| {
            this.move_to(this.text.len(), window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectFirst, window, cx| {
            this.select_to(0, window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectLast, window, cx| {
            this.select_to(this.text.len(), window, cx);
        }))
    }

    /// The place in the text at `position` in the window.
    pub(super) fn place_in_lines(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(code)) = (&self.bounds, &self.code) else {
            return 0;
        };
        let down = f32::from(position.y) - f32::from(bounds.top());
        let Some(row) = self.row(whole((down / code.line_height.max(1.0)).max(0.0))) else {
            return 0;
        };
        let line = self.text.get(row.from..row.to).unwrap_or_default();
        let x = f32::from(position.x) - f32::from(bounds.left()) + self.scrolled;
        let drawn = row
            .number
            .checked_sub(code.drawn.0)
            .and_then(|at| code.drawn.1.get(at));
        let shown = drawn.map_or(0, |drawn| drawn.closest_index_for_x(px(x)));
        let within = self.place_in(line, shown).min(self.end_of(&row));
        row.from.saturating_add(within)
    }

    /// Where the place `at` in `line` is drawn.
    fn shown_in(&self, line: &str, at: usize) -> usize {
        line.char_indices()
            .take_while(|(index, _)| *index < at)
            .map(|(_, c)| self.shown_char(c).len_utf8())
            .sum()
    }

    fn place_in(&self, line: &str, shown: usize) -> usize {
        let mut drawn = 0_usize;
        for (index, c) in line.char_indices() {
            if drawn >= shown {
                return index;
            }
            drawn = drawn.saturating_add(self.shown_char(c).len_utf8());
        }
        line.len()
    }

    /// Where the place `at` in the text is drawn: how far down, and how far along when its line
    /// is in view.
    pub(super) fn point_of(&self, at: usize) -> Option<(f32, f32)> {
        let code = self.code.as_ref()?;
        let row = self.row_with(at, self.columns())?;
        let line = self.text.get(row.from..row.to)?;
        let drawn = code.drawn.1.get(row.number.checked_sub(code.drawn.0)?)?;
        let along = drawn.x_for_index(self.shown_in(line, at.saturating_sub(row.from)));
        Some((float(row.number) * code.line_height, f32::from(along)))
    }

    pub(super) fn code_line_height(&self) -> Option<f32> {
        self.code.as_ref().map(|code| code.line_height)
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "a row of a text, which is counted in points on the screen"
)]
pub(super) fn whole(number: f32) -> usize {
    number as usize
}

#[allow(
    clippy::cast_precision_loss,
    clippy::as_conversions,
    reason = "a row of a text, which is counted in points on the screen"
)]
const fn float(number: usize) -> f32 {
    number as f32
}

fn ink_of(piece: Piece, colors: &Colors) -> Hsla {
    match piece {
        Piece::String => Color::Text.ink(colors).into(),
        Piece::Number => Color::Number.ink(colors).into(),
        Piece::Literal => Color::Truth.ink(colors).into(),
        Piece::Marker => Color::Time.ink(colors).into(),
        Piece::Punctuation => colors.text_muted.into(),
        Piece::Key | Piece::Space | Piece::Other => colors.text.into(),
    }
}

/// How many columns fit into `width`, with room for the caret at the end.
fn columns_in(width: f32, digit: f32, theme: &Theme) -> usize {
    whole(((width - f32::from(theme.mark)) / digit.max(1.0)).max(1.0))
}

/// A run of one byte in the text of the element.
fn plain_run(window: &Window) -> TextRun {
    let style = window.text_style();
    TextRun {
        len: 1,
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// The width of a digit in the text of the element, in which every character that is not wide is
/// as wide.
fn digit(window: &Window) -> f32 {
    let style = window.text_style();
    let run = plain_run(window);
    let size = style.font_size.to_pixels(window.rem_size());
    let line = window
        .text_system()
        .shape_line(SharedString::from("0"), size, &[run], None);
    f32::from(line.width)
}

/// The lines of the field, with the selection and the caret.
pub(super) struct Lines(pub Entity<TextField>);

pub(super) struct Prepared {
    first: usize,
    lines: Vec<ShapedLine>,
    selection: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    /// All of the row of the caret is in view.
    caret_seen: bool,
    scrolled: f32,
    columns: Option<usize>,
    /// What stands behind the lines, and where.
    hints: Vec<(Point<Pixels>, ShapedLine)>,
}

/// The runs of a row of `len` bytes: in the `inks` of its pieces, which are in their order, with
/// what is composed and what is wrong underlined. The pieces are walked through once.
fn runs(
    len: usize,
    inks: &[(Range<usize>, Hsla)],
    lines: [(&Range<usize>, UnderlineStyle); 2],
    plain: &TextRun,
) -> Vec<TextRun> {
    let mut runs = Vec::with_capacity(inks.len().saturating_add(1));
    let mut inks = inks.iter().peekable();
    let mut at = 0_usize;
    while at < len {
        while inks.next_if(|(range, _)| range.end <= at).is_some() {}
        let edges = |range: &Range<usize>| [range.start, range.end];
        let ink = inks.peek();
        let next = ink.map(|(range, _)| edges(range)).into_iter();
        let next = next.chain(lines.iter().map(|(range, _)| edges(range)));
        let next = next.flatten().filter(|edge| *edge > at);
        let to = next.min().unwrap_or(len).min(len);
        let ink = ink.filter(|(range, _)| range.contains(&at));
        let under = lines.iter().find(|(range, _)| range.contains(&at));
        runs.push(TextRun {
            len: to.saturating_sub(at),
            color: ink.map_or(plain.color, |(_, ink)| *ink),
            underline: under.map(|(_, style)| *style),
            ..plain.clone()
        });
        at = to;
    }
    runs
}

impl Element for Lines {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepared>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        if self.0.read(cx).wraps() {
            self.0.update(cx, |field, _| field.measure(window));
        }
        let field = self.0.read(cx);
        let prose = field.code.as_ref().is_some_and(|code| code.prose);
        let least = if prose { LEAST_OF_PROSE } else { LEAST };
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        if field.wraps() {
            let (entity, theme) = (self.0.clone(), Theme::of(cx));
            let (high, digit) = (f32::from(window.line_height()), digit(window));
            // How many rows it has depends on how wide it is.
            let id = window.request_measured_layout(style, move |known, available, _, cx| {
                let width = known.width.unwrap_or(match available.width {
                    AvailableSpace::Definite(width) => width,
                    _ => px(digit),
                });
                let columns = columns_in(f32::from(width), digit, &theme);
                let field = entity.read(cx);
                let rows = field.row_count(Some(columns)).max(least);
                size(width, px(high * float(rows)))
            });
            return (id, ());
        }
        let count = field.row_count(None).max(least);
        style.size.height = px(f32::from(window.line_height()) * float(count)).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Prepared> {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let field = self.0.read(cx);
        let code = field.code.as_ref()?;
        let style = window.text_style();
        let high = f32::from(window.line_height()).max(1.0);
        let size_of = style.font_size.to_pixels(window.rem_size());
        let view = window.content_mask().bounds;
        let top = f32::from(bounds.top());
        let first = whole(((f32::from(view.top()) - top) / high).max(0.0));
        let last = whole(((f32::from(view.bottom()) - top) / high).max(0.0)).saturating_add(1);

        let empty = field.text.is_empty();
        let plain = TextRun {
            len: 0,
            font: style.font(),
            color: if empty {
                c.text_muted.into()
            } else {
                style.color
            },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let under = |color: Hsla, thickness| UnderlineStyle {
            color: Some(color),
            thickness,
            wavy: false,
        };
        let shape = |text: SharedString, runs: &[TextRun]| {
            window.text_system().shape_line(text, size_of, runs, None)
        };
        let width = f32::from(bounds.size.width);
        let columns = field
            .wraps()
            .then(|| columns_in(width, digit(window), &theme));
        let (head, selected) = (field.head(), field.selected.clone());
        let head_row = field.row_with(head, columns)?;
        // Where the caret is in what is drawn of its row, when that is in view.
        let mut head_at = empty.then_some(0);
        let mut behind: Vec<(usize, usize, SharedString)> = Vec::new();
        let mut lines = Vec::new();
        // Of every line in view, what is selected of it as it is drawn.
        let mut chosen: Vec<(usize, Range<usize>, bool)> = Vec::new();
        let mut first_drawn: Option<usize> = None;
        let top_line = code
            .places
            .line_of_row(&field.text, &code.hints, columns, first);
        for index in top_line..code.places.lines(&field.text) {
            let Drawn {
                row,
                place:
                    Range {
                        start: from,
                        end: to,
                    },
                text: line,
                hint,
            } = field.drawn_line(index, columns)?;
            if row > last {
                break;
            }
            let laid = field.laid(index, line, columns);
            // The part of a range of the text that is in this line, as it is drawn.
            let here = |range: &Range<usize>| {
                let at = |at: usize| {
                    let at = at.clamp(from, to).saturating_sub(from);
                    let part = laid.parts.get(laid.row_at(at, |part| part.from));
                    let (start, drawn) = part.map_or((0, 0), |part| (part.from, part.drawn));
                    let row = line.get(start..).unwrap_or_default();
                    drawn.saturating_add(field.shown_in(row, at.saturating_sub(start)))
                };
                at(range.start)..at(range.end)
            };
            let picked = (selected.start <= to && selected.end >= from && !selected.is_empty())
                .then(|| here(&selected));
            if empty {
                let text = inert(&field.placeholder);
                let run = TextRun {
                    len: text.len(),
                    ..plain.clone()
                };
                lines.push(shape(text, &[run]));
                first_drawn = Some(0);
                break;
            }
            let marked = field.marked.as_ref().map_or(0..0, here);
            let whole = laid.text.len();
            let mut wrong = 0..0;
            if let Some(at) = code.wrong.filter(|at| (from..=to).contains(at)) {
                let end = field.after(at).min(to);
                wrong = here(&(at..end));
                if wrong.is_empty() {
                    // Nothing stands there: the end of the line is where something is missing.
                    wrong = whole..whole.saturating_add(1);
                }
            }
            if (from..=to).contains(&head) {
                let caret = here(&(head..head)).start;
                let part = laid.parts.get(laid.row_at(caret, |part| part.drawn));
                let start = part.map_or(0, |part| part.drawn);
                head_at.get_or_insert(caret.saturating_sub(start));
            }
            // Of a long line only the rows in view are looked at.
            let from_row = first.saturating_sub(row);
            let to_row = last.saturating_sub(row).min(laid.last());
            for at in from_row..=to_row {
                let Some(part) = laid.parts.get(at) else {
                    break;
                };
                let row = row.saturating_add(at);
                let is_last = at == laid.last();
                let end = laid.end(at);
                let mut drawn = laid
                    .text
                    .get(part.drawn..end)
                    .unwrap_or_default()
                    .to_owned();
                let mut until = end;
                if is_last && wrong.end > whole {
                    drawn.push(' ');
                    until = wrong.end;
                }
                let within = |range: &Range<usize>| {
                    let at = |at: usize| at.clamp(part.drawn, until).saturating_sub(part.drawn);
                    at(range.start)..at(range.end)
                };
                first_drawn.get_or_insert(row);
                if let Some(picked) = &picked {
                    let breaks = is_last && selected.end > to;
                    let picked = within(picked);
                    if breaks || !picked.is_empty() {
                        chosen.push((row, picked, breaks));
                    }
                }
                let inks = laid.inks(part.drawn, end, &c);
                let (marked, wrong) = (within(&marked), within(&wrong));
                let marks = [
                    (&marked, under(style.color, theme.hairline)),
                    (&wrong, under(c.danger.into(), theme.mark)),
                ];
                let runs = runs(drawn.len(), &inks, marks, &plain);
                lines.push(shape(SharedString::from(drawn), &runs));
            }
            if let Some(hint) = hint {
                let last_row = row.saturating_add(laid.last());
                let end = laid.parts.last();
                let end = end.and_then(|end| line.get(end.from..end.to));
                let below = is_below(
                    end.unwrap_or_default(),
                    Some(&hint),
                    columns,
                    &code.places.widths,
                );
                let at = last_row.saturating_add(usize::from(below));
                behind.push((at, last_row, inert(&hint)));
                // Its row is empty for the pointer and for the selection.
                if below && (first..=last).contains(&at) {
                    first_drawn.get_or_insert(at);
                    lines.push(shape(SharedString::default(), &[]));
                }
            }
        }

        let first = first_drawn.unwrap_or(first);
        let line = |row: usize| lines.get(row.checked_sub(first)?);
        let along = if empty {
            Some(0.0)
        } else {
            head_at.and_then(|at| Some(f32::from(line(head_row.number)?.x_for_index(at))))
        };
        let caret_width = f32::from(theme.mark);
        let widest = lines
            .iter()
            .map(|line| f32::from(line.width))
            .fold(0.0, f32::max);
        let scrolled = match along {
            _ if empty => 0.0,
            Some(along) => field
                .scrolled
                .min(along)
                .max(along + caret_width - width)
                .clamp(0.0, (widest + caret_width - width).max(0.0)),
            // The caret is out of view, and what is in view is not all at its left. Of a text that
            // wraps every row fits, so that it is not scrolled.
            None => field.scrolled.min((widest + caret_width - width).max(0.0)),
        };
        let left = f32::from(bounds.left()) - scrolled;
        let down = |row: usize| px(top + float(row) * high);
        let place = |row: usize, from: f32, to: f32| {
            Bounds::new(
                point(px(left + from), down(row)),
                size(px(to - from), px(high)),
            )
        };
        let caret_at = place(
            head_row.number,
            along.unwrap_or(0.0),
            along.unwrap_or(0.0) + caret_width,
        );
        let caret = along.map(|_| fill(caret_at, c.accent));
        let selection = chosen.into_iter().filter_map(|(row, range, breaks)| {
            let line = line(row)?;
            let x = |at| f32::from(line.x_for_index(at));
            // A line break that is selected shows as a bit more of its line.
            let more = if breaks {
                f32::from(theme.space.xs)
            } else {
                0.0
            };
            Some(fill(
                place(row, x(range.start), x(range.end) + more),
                c.wash,
            ))
        });
        let selection = selection.collect();
        let quiet = TextRun {
            color: c.text_muted.into(),
            ..plain.clone()
        };
        let behind = behind.into_iter().filter_map(|(row, of, hint)| {
            let run = TextRun {
                len: hint.len(),
                ..quiet.clone()
            };
            let end = if row == of {
                f32::from(line(of)?.width) + f32::from(theme.space.m)
            } else {
                f32::from(theme.space.m)
            };
            (first..=last)
                .contains(&row)
                .then(|| (point(px(left + end), down(row)), shape(hint, &[run])))
        });
        let hints = behind.collect();
        let focused = field.focus.is_focused(window);
        // Where it is along its row is seen to here, and not known while the row is out of view.
        let row = Bounds::new(
            point(bounds.left(), down(head_row.number)),
            size(px(caret_width), px(high)),
        );
        let caret_seen = row.top() >= view.top() && row.bottom() <= view.bottom();
        if focused || field.shows_caret {
            if focused {
                let asked = field.asked;
                reveal::at(row, self.0.entity_id(), asked, cx);
            } else {
                reveal::once(row, cx);
            }
        }
        Some(Prepared {
            first,
            lines,
            selection,
            caret,
            caret_seen,
            scrolled,
            columns,
            hints,
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        prepared: &mut Option<Prepared>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(prepared) = prepared.take() else {
            return;
        };
        let field = self.0.read(cx);
        let focus = field.focus.clone();
        let focused = focus.is_focused(window);
        let ready = field.usable.is_ready();
        if ready {
            window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        }
        if field_is_dragged(&self.0, cx) {
            follow_pointer(&self.0, window);
        }
        if focused {
            for quad in prepared.selection {
                window.paint_quad(quad);
            }
        }
        let high = window.line_height();
        let left = px(f32::from(bounds.left()) - prepared.scrolled);
        for (at, line) in prepared.lines.iter().enumerate() {
            let row = float(prepared.first.saturating_add(at));
            let top = px(f32::from(bounds.top()) + row * f32::from(high));
            // A glyph that cannot be drawn is left out; the text itself is not touched.
            let _ = line.paint(
                point(left, top),
                high,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        for (at, hint) in &prepared.hints {
            let _ = hint.paint(*at, high, gpui::TextAlign::Left, None, window, cx);
        }
        if focused
            && ready
            && let Some(caret) = prepared.caret
        {
            window.paint_quad(caret);
        }
        self.0.update(cx, |field, _| {
            if let Some(code) = &mut field.code {
                code.drawn = (prepared.first, prepared.lines);
                code.columns = prepared.columns;
                code.line_height = f32::from(high);
            }
            field.bounds = Some(bounds);
            field.scrolled = prepared.scrolled;
            field.shows_caret = false;
            field.caret_seen = prepared.caret_seen;
        });
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use gpui::{FontWeight, Hsla, TextRun, UnderlineStyle, font, hsla, px};

    use super::{runs, taken};

    /// Each byte has the ink of the piece it is in and the line of what it belongs to.
    #[test]
    fn a_row_is_cut_where_its_inks_and_its_marks_change() {
        covers!(UI: "UX-112");
        let ink = |hue: f32| hsla(hue, 1.0, 0.5, 1.0);
        let line = |hue: f32| UnderlineStyle {
            color: Some(ink(hue)),
            thickness: px(1.0),
            wavy: false,
        };
        let mut face = font("Inter");
        face.weight = FontWeight::NORMAL;
        let plain = TextRun {
            len: 0,
            font: face,
            color: ink(0.0),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let inks: Vec<_> = [(1..3, 0.1), (3..4, 0.2), (6..9, 0.3)]
            .map(|(range, hue)| (range, ink(hue)))
            .into();
        for (marked, wrong) in [(0..0, 0..0), (2..7, 0..0), (0..1, 9..11), (2..8, 3..4)] {
            let found = runs(
                10,
                &inks,
                [(&marked, line(0.6)), (&wrong, line(0.7))],
                &plain,
            );
            assert!(found.iter().all(|run| run.len > 0));
            let found: Vec<_> = found
                .iter()
                .flat_map(|run| std::iter::repeat_n((run.color, run.underline), run.len))
                .collect();
            let of = |at: usize| -> (Hsla, Option<UnderlineStyle>) {
                let ink = inks.iter().find(|(range, _)| range.contains(&at));
                let under = [(&marked, 0.6), (&wrong, 0.7)];
                let under = under.iter().find(|(range, _)| range.contains(&at));
                (
                    ink.map_or(plain.color, |(_, ink)| *ink),
                    under.map(|(_, hue)| line(*hue)),
                )
            };
            let wanted: Vec<_> = (0..10).map(of).collect();
            assert_eq!(found, wanted, "{marked:?} {wrong:?}");
        }
        assert!(runs(0, &[], [(&(0..0), line(0.6)), (&(0..0), line(0.7))], &plain).is_empty());
    }

    #[test]
    fn what_is_pasted_into_json_keeps_its_strings() {
        covers!(UI: "UX-112");
        for (before, text, there) in [
            ("", "{\"name\": \"a\tb\"}", "{\"name\": \"a\\tb\"}"),
            ("", "{\r\n\t\"a\":\t1\r}", "{\n  \"a\":  1\n}"),
            (
                "",
                "[\"a\u{2028}\u{2029}\"\u{2028}]",
                "[\"a\\u2028\\u2029\"\n]",
            ),
            // The others that end a line, which JSON does not know between its values either.
            ("", "[1,\u{b}2,\u{c}3,\u{85}4]", "[1,\n2,\n3,\n4]"),
            // In a string they are no line breaks to it: it is refused, or keeps its value.
            ("[\"", "\u{b}\u{c}\u{85}", "\u{b}\u{c}\u{85}"),
            // The quotes and backslashes that are escaped end no string.
            ("", "[\"\\\"\t\\\\\",\t1]", "[\"\\\"\\t\\\\\",  1]"),
            // A part of a text goes where the caret is.
            ("{\"name\": \"a", "\tb", "\\tb"),
            ("{\"name\": \"a\"", "\t}", "  }"),
            // A second backslash would make another, valid text of what is no JSON.
            ("[\"", "\\\t", "\\\t"),
            ("[\"\\", "\u{2028}", "\u{2028}"),
            // A string that goes on in the next line is no JSON, and hides no tab either.
            ("", "[\"a\n\tb\"]", "[\"a\n\\tb\"]"),
            // Nor does a line in which a quote is missing change the values of the next.
            ("{\"a: 1,\n\"b\": \"", "\t", "\\t"),
        ] {
            assert_eq!(taken(before, text), there, "{before:?} {text:?}");
        }
    }
}
