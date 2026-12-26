//! A field of several lines for text with a syntax, such as JSON: as high as its text, so that
//! the area it lies in scrolls, with the caret kept in view. Enter begins a line that is indented
//! like the one before it. A field for prose is the same without the syntax. Tab leaves
//! the field as it leaves every other (UX-121).
//!
//! Long lines go on in the next row when that is asked for (UX-216), and behind a line stands
//! what its values say, where they need it (FS-220). Neither is a part of the text.

use std::ops::Range;

use firecraft_ui_core::data_views::json::{Markers, Piece, lex_line};
use gpui::prelude::*;
use gpui::{
    App, AvailableSpace, Bounds, Context, Element, ElementId, ElementInputHandler, Entity,
    GlobalElementId, Hsla, InspectorElementId, KeyBinding, LayoutId, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Style, TextRun, UnderlineStyle, Window, actions, fill, point, px,
    relative, size,
};
use unicode_segmentation::UnicodeSegmentation as _;

use super::rows::{columns_of, count, parts};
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
    /// What stands behind lines, in their order, each with the number of its line from 0.
    hints: Vec<(usize, String)>,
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

/// Whether what stands behind a line has a row of its own, below it.
fn is_below(line: &str, hint: Option<&str>, columns: Option<usize>) -> bool {
    /// What is between the two.
    const BETWEEN: usize = 2;
    let Some((hint, columns)) = hint.zip(columns) else {
        return false;
    };
    let last = parts(line, Some(columns), |c| c).last().copied();
    let last = last.and_then(|last| line.get(last.from..last.to));
    let taken = columns_of(last.unwrap_or_default()).saturating_add(BETWEEN);
    taken.saturating_add(columns_of(hint)) > columns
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

    /// Whether long lines go on in the next row.
    pub fn set_wrap(&mut self, wrap: bool, cx: &mut Context<Self>) {
        if let Some(code) = &mut self.code
            && code.wrap != wrap
        {
            code.wrap = wrap;
            code.columns = None;
            code.drawn = (0, Vec::new());
            self.scrolled = 0.0;
            cx.notify();
        }
    }

    /// What stands behind the lines, each with the number of its line from 0, in their order.
    pub fn set_hints(&mut self, hints: Vec<(usize, String)>, cx: &mut Context<Self>) {
        if let Some(code) = &mut self.code
            && code.hints != hints
        {
            code.hints = hints;
            cx.notify();
        }
    }

    /// Whether anything stands behind a line.
    #[must_use]
    pub fn has_hints(&self) -> bool {
        !self.hints().is_empty()
    }

    /// What stands behind the line of the caret, wherever the line ends.
    #[must_use]
    pub fn hint_here(&self) -> Option<SharedString> {
        let hints = &self.code.as_ref()?.hints;
        if hints.is_empty() {
            return None;
        }
        let line = self.text.get(..self.head())?.matches('\n').count();
        let here = hints.iter().filter(|(at, _)| *at == line);
        let said: Vec<&str> = here.map(|(_, said)| said.as_str()).collect();
        (!said.is_empty()).then(|| inert(&said.join(", ")))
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

    /// Every line with the number of its first row and how many rows it takes, its place in the
    /// text and what stands behind it, until `stop` says so of its rows and its place.
    fn seek(
        &self,
        stop: impl Fn(&Range<usize>, &Range<usize>) -> bool,
    ) -> (usize, Range<usize>, &str, Option<String>) {
        let columns = self.columns();
        let mut hints = self.hints().iter().peekable();
        let (mut number, mut start) = (0_usize, 0_usize);
        let mut found = (0, 0..0, "", None);
        for (at, line) in self.text.split('\n').enumerate() {
            let hint = hint_of(&mut hints, at);
            let mut rows = count(line, columns);
            if is_below(line, hint.as_deref(), columns) {
                rows = rows.saturating_add(1);
            }
            let end = number.saturating_add(rows);
            let place = start..start.saturating_add(line.len());
            let stops = stop(&(number..end), &place);
            start = place.end.saturating_add(1);
            found = (number, place, line, hint);
            if stops {
                break;
            }
            number = end;
        }
        found
    }

    fn columns(&self) -> Option<usize> {
        let code = self.code.as_ref()?;
        code.columns.filter(|_| code.wrap)
    }

    fn hints(&self) -> &[(usize, String)] {
        self.code
            .as_ref()
            .map(|code| code.hints.as_slice())
            .unwrap_or_default()
    }

    /// The rows of the line that begins at `place.start`, the first of which is `number`.
    fn rows_of(&self, found: &(usize, Range<usize>, &str, Option<String>)) -> Vec<Row> {
        let (number, place, line, hint) = found;
        let columns = self.columns();
        let hinted = is_below(line, hint.as_deref(), columns);
        let parts = parts(line, columns, |c| c);
        let last = parts.len().saturating_sub(1);
        let rows = parts.iter().enumerate().map(|(at, part)| Row {
            number: number.saturating_add(at),
            from: place.start.saturating_add(part.from),
            to: place.start.saturating_add(part.to),
            last: at == last,
            hinted: hinted && at == last,
        });
        rows.collect()
    }

    /// The row that the place `at` in the text is in.
    fn row_with(&self, at: usize) -> Option<Row> {
        let rows = self.rows_of(&self.seek(|_, place| at <= place.end));
        rows.into_iter().find(|row| at < row.to || row.last)
    }

    /// The row `number`, or the one above it when a hint is there, or the last.
    fn row(&self, number: usize) -> Option<Row> {
        let rows = self.rows_of(&self.seek(|rows, _| number < rows.end));
        rows.into_iter()
            .find(|row| number <= row.number || row.last)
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
        let Some(row) = self.row_with(head) else {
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
        match to {
            None => 0,
            Some(to) if to.number == row.number => self.text.len(),
            Some(to) => {
                let line = self.text.get(to.from..to.to).unwrap_or_default();
                let mut into = line.grapheme_indices(true).skip(column);
                let into = into.next().map(|(at, _)| at);
                to.from.saturating_add(into.unwrap_or(self.end_of(&to)))
            }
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
        let row = self.row_with(at)?;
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
fn whole(number: f32) -> usize {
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

/// The next of `hints` when it is of the line `at`; those of one line are read together.
fn hint_of<'a>(
    hints: &mut std::iter::Peekable<impl Iterator<Item = &'a (usize, String)>>,
    at: usize,
) -> Option<String> {
    let mut said: Option<String> = None;
    while let Some((_, hint)) = hints.next_if(|(line, _)| *line <= at) {
        match &mut said {
            Some(said) => {
                said.push_str(", ");
                said.push_str(hint);
            }
            None => said = Some(hint.clone()),
        }
    }
    said
}

/// How many rows the whole of `text` takes.
fn rows_in(text: &str, hints: &[(usize, String)], columns: Option<usize>) -> usize {
    let mut hints = hints.iter().peekable();
    let lines = text.split('\n').enumerate();
    lines
        .map(|(at, line)| {
            let hint = hint_of(&mut hints, at);
            let below = is_below(line, hint.as_deref(), columns);
            count(line, columns).saturating_add(usize::from(below))
        })
        .fold(0_usize, usize::saturating_add)
}

/// How many columns fit into `width`, with room for the caret at the end.
fn columns_in(width: f32, digit: f32, theme: &Theme) -> usize {
    whole(((width - f32::from(theme.mark)) / digit.max(1.0)).max(1.0))
}

/// The width of a digit in the text of the element, in which every character that is not wide is
/// as wide.
fn digit(window: &Window) -> f32 {
    let style = window.text_style();
    let run = TextRun {
        len: 1,
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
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
    scrolled: f32,
    columns: Option<usize>,
    /// What stands behind the lines, and where.
    hints: Vec<(Point<Pixels>, ShapedLine)>,
}

/// The runs of a line of `len` bytes: in the inks of its tokens, with what is composed and what
/// is wrong underlined.
fn runs(
    len: usize,
    inks: &[(Range<usize>, Hsla)],
    lines: [(&Range<usize>, UnderlineStyle); 2],
    plain: &TextRun,
) -> Vec<TextRun> {
    let mut cuts = vec![0, len];
    let of_lines = lines.iter().map(|(range, _)| *range);
    for range in inks.iter().map(|(range, _)| range).chain(of_lines) {
        cuts.extend([range.start.min(len), range.end.min(len)]);
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|pair| {
            let &[from, to] = pair else { return None };
            let ink = inks.iter().find(|(range, _)| range.contains(&from));
            let under = lines.iter().find(|(range, _)| range.contains(&from));
            Some(TextRun {
                len: to.saturating_sub(from),
                color: ink.map_or(plain.color, |(_, ink)| *ink),
                underline: under.map(|(_, style)| *style),
                ..plain.clone()
            })
        })
        .collect()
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
        let field = self.0.read(cx);
        let prose = field.code.as_ref().is_some_and(|code| code.prose);
        let least = if prose { LEAST_OF_PROSE } else { LEAST };
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        if field.code.as_ref().is_some_and(|code| code.wrap) {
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
                let rows = rows_in(&field.text, field.hints(), Some(columns)).max(least);
                size(width, px(high * float(rows)))
            });
            return (id, ());
        }
        let count = field.text.split('\n').count().max(least);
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
        let columns = code.wrap.then(|| columns_in(width, digit(window), &theme));
        let (head, selected) = (field.head(), field.selected.clone());
        // The row of the caret, and where that is in what is drawn of it.
        let mut head_at: Option<(usize, usize)> = empty.then_some((0, 0));
        let mut behind: Vec<(usize, usize, SharedString)> = Vec::new();
        let mut hints = code.hints.iter().peekable();
        let mut next_row = 0_usize;
        let mut lines = Vec::new();
        // Of every line in view, what is selected of it as it is drawn.
        let mut chosen: Vec<(usize, Range<usize>, bool)> = Vec::new();
        let mut start = 0_usize;
        let mut first_drawn: Option<usize> = None;
        for (index, line) in field.text.split('\n').enumerate() {
            let from = start;
            let to = from.saturating_add(line.len());
            start = to.saturating_add(1);
            let hint = hint_of(&mut hints, index);
            let below = is_below(line, hint.as_deref(), columns);
            let row = next_row;
            let taken = count(line, columns);
            next_row = row.saturating_add(taken).saturating_add(usize::from(below));
            if next_row <= first {
                continue;
            }
            if row > last {
                break;
            }
            // The part of a range of the text that is in this line, as it is drawn.
            let here = |range: &Range<usize>| {
                let at = |at: usize| field.shown_in(line, at.clamp(from, to).saturating_sub(from));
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
            let mut text: String = line.chars().map(|c| field.shown_char(c)).collect();
            let marked = field.marked.as_ref().map_or(0..0, here);
            let mut wrong = 0..0;
            if let Some(at) = code.wrong.filter(|at| (from..=to).contains(at)) {
                let end = field.after(at).min(to);
                wrong = here(&(at..end));
                if wrong.is_empty() {
                    // Nothing stands there: the end of the line is where something is missing.
                    wrong = text.len()..text.len().saturating_add(1);
                    text.push(' ');
                }
            }
            let tokens = code
                .markers
                .as_ref()
                .map(|markers| lex_line(&text, markers));
            let inks: Vec<_> = tokens
                .into_iter()
                .flatten()
                .map(|token| (token.range, ink_of(token.piece, &c)))
                .collect();
            let of_line = parts(line, columns, |c| field.shown_char(c));
            let caret = (from..=to)
                .contains(&head)
                .then(|| here(&(head..head)).start);
            for (at, part) in of_line.iter().enumerate() {
                let row = row.saturating_add(at);
                let end = of_line.get(at.saturating_add(1));
                let is_last = end.is_none();
                let end = end.map_or(text.len(), |next| next.drawn);
                let within = |range: &Range<usize>| {
                    let at = |at: usize| at.clamp(part.drawn, end).saturating_sub(part.drawn);
                    at(range.start)..at(range.end)
                };
                if let Some(caret) = caret.filter(|at| (part.drawn..end).contains(at) || is_last) {
                    head_at.get_or_insert((row, caret.saturating_sub(part.drawn)));
                }
                if row < first || row > last {
                    continue;
                }
                first_drawn.get_or_insert(row);
                if let Some(picked) = &picked {
                    let breaks = is_last && selected.end > to;
                    let picked = within(picked);
                    if breaks || !picked.is_empty() {
                        chosen.push((row, picked, breaks));
                    }
                }
                let inks: Vec<_> = inks
                    .iter()
                    .map(|(range, ink)| (within(range), *ink))
                    .filter(|(range, _)| !range.is_empty())
                    .collect();
                let (marked, wrong) = (within(&marked), within(&wrong));
                let marks = [
                    (&marked, under(style.color, theme.hairline)),
                    (&wrong, under(c.danger.into(), theme.mark)),
                ];
                let drawn = text.get(part.drawn..end).unwrap_or_default().to_owned();
                let runs = runs(drawn.len(), &inks, marks, &plain);
                lines.push(shape(SharedString::from(drawn), &runs));
            }
            if let Some(hint) = hint {
                let last_row = row.saturating_add(taken).saturating_sub(1);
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
            head_at.and_then(|(row, at)| Some(f32::from(line(row)?.x_for_index(at))))
        };
        let caret_width = f32::from(theme.mark);
        let head_row = head_at.map_or(0, |(row, _)| row);
        let widest = lines
            .iter()
            .map(|line| f32::from(line.width))
            .fold(0.0, f32::max);
        let scrolled = match along {
            Some(_) if empty || columns.is_some() => 0.0,
            Some(along) => field
                .scrolled
                .min(along)
                .max(along + caret_width - width)
                .clamp(0.0, (widest + caret_width - width).max(0.0)),
            None => field.scrolled,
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
            head_row,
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
        if field.focus.is_focused(window) {
            reveal::at(caret_at, cx);
        }
        Some(Prepared {
            first,
            lines,
            selection,
            caret,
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
        });
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::taken;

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
