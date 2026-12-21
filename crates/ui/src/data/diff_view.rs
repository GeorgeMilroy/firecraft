//! The difference view (UX-114): two versions of a record compared field by field, or two
//! texts line by line, side by side or inline at the user's choice. Each difference is marked
//! `+`, `−` or `~` as well as by color (UX-123), is told to assistive technology with its kind
//! and path, and **Next difference** and **Previous difference** step through them.
//!
//! It is what a rename's or a removal's confirmation (FS-084), a conflict (SEC-057, FS-088) and
//! an undo preview show: the caller makes a [`DiffState`] from two optional versions once, and
//! draws it each frame with the labels of the two versions. It sends nothing and returns
//! nothing; the confirmation around it is the caller's.

use std::hash::Hash;

use egui::accesskit::{Live, Role};
use egui::{FontId, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2};
use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Map, Value};

use super::diff::{
    Change, ChangeKind, Hunk, Line, LineKind, RecordDiff, diff_fields, diff_lines, hunks,
};
use super::settings::DisplaySettings;
use super::value::{self, ShowContext, inert};
use crate::a11y;
use crate::appearance::Look;
use crate::components::{Button, choice};
use crate::dates::SystemTime;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::data::{DIFF_PATH_SHARE, DIFF_SIDE_BY_SIDE_MIN, LINE_NUMBER_WIDTH};
use crate::tokens::{shape, space, stroke};

/// The rows a difference is drawn on: the surface, and the tints of an addition, a removal and
/// a change.
const DIFF_GROUNDS: &[Token] = &[
    Token::Surface,
    Token::SuccessTint,
    Token::DangerTint,
    Token::WarningTint,
];
/// A difference's mark, path and values.
pub(super) const DIFF_TEXT: Ink = Ink::text(Token::Text, DIFF_GROUNDS);
/// A line's number.
pub(super) const DIFF_NUMBER: Ink = Ink::text(Token::TextSecondary, DIFF_GROUNDS);
/// The frame of the current difference.
pub(super) const DIFF_CURRENT: Ink = Ink::graphic(Token::Accent, DIFF_GROUNDS);

/// How the two versions are set out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DiffLayout {
    /// The first version on the left, the second on the right.
    #[default]
    SideBySide,
    /// One column: a removed line above the line added in its place.
    Inline,
}

#[derive(Clone, Debug, PartialEq)]
enum Content {
    Record(RecordDiff),
    Text { lines: Vec<Line>, hunks: Vec<Hunk> },
}

/// A comparison and how it is viewed: what the caller keeps while the view is open.
#[derive(Clone, Debug, PartialEq)]
pub struct DiffState {
    /// Side by side or inline; the user's choice.
    pub layout: DiffLayout,
    content: Content,
    current: usize,
    /// Scroll to the current difference in the next frame.
    reveal: bool,
}

impl DiffState {
    /// Two versions of a record's fields; `None` is a version that does not exist.
    #[must_use]
    pub fn records(before: Option<&Map>, after: Option<&Map>) -> Self {
        Self::of(Content::Record(diff_fields(before, after)))
    }

    /// Two texts, compared line by line.
    #[must_use]
    pub fn texts(before: &str, after: &str) -> Self {
        let lines = diff_lines(before, after);
        let hunks = hunks(&lines);
        Self::of(Content::Text { lines, hunks })
    }

    fn of(content: Content) -> Self {
        Self {
            layout: DiffLayout::default(),
            content,
            current: 0,
            reveal: false,
        }
    }

    /// The comparison of two records, when this compares records.
    #[must_use]
    pub fn record(&self) -> Option<&RecordDiff> {
        match &self.content {
            Content::Record(diff) => Some(diff),
            Content::Text { .. } => None,
        }
    }

    /// The comparison of two texts, when this compares texts.
    #[must_use]
    pub fn lines(&self) -> Option<&[Line]> {
        match &self.content {
            Content::Text { lines, .. } => Some(lines),
            Content::Record(_) => None,
        }
    }

    /// How many differences there are.
    #[must_use]
    pub fn count(&self) -> usize {
        match &self.content {
            Content::Record(diff) => diff.changes.len(),
            Content::Text { hunks, .. } => hunks.len(),
        }
    }

    /// The current difference, from 0.
    #[must_use]
    pub const fn current(&self) -> usize {
        self.current
    }

    /// Steps to the next difference, after the last back to the first.
    pub fn next(&mut self) {
        let next = self.current.saturating_add(1);
        self.current = if next >= self.count() { 0 } else { next };
        self.reveal = true;
    }

    /// Steps to the previous difference, before the first to the last.
    pub fn previous(&mut self) {
        self.current = match self.current {
            0 => self.count().saturating_sub(1),
            current => current.saturating_sub(1),
        };
        self.reveal = true;
    }

    /// The kind and path of difference `index`, as assistive technology is told it.
    fn said(&self, index: usize) -> Option<String> {
        match &self.content {
            Content::Record(diff) => diff
                .changes
                .get(index)
                .map(|change| change_label(change.kind, &inert(&change.path.text()).0)),
            Content::Text { lines, hunks } => hunks.get(index).map(|hunk| {
                let line = lines
                    .get(hunk.start)
                    .and_then(|line| line.after.or(line.before))
                    .unwrap_or(0);
                change_label(hunk.kind, &tr!("line {number}", number = line.to_string()))
            }),
        }
    }
}

/// "Added: path", "Removed: path" or "Changed: path".
fn change_label(kind: ChangeKind, path: &str) -> String {
    match kind {
        ChangeKind::Added => tr!("Added: {path}", path = path),
        ChangeKind::Removed => tr!("Removed: {path}", path = path),
        ChangeKind::Changed => tr!("Changed: {path}", path = path),
    }
}

/// What the view is told each frame.
#[derive(Clone, Copy, Debug)]
pub struct DiffInput<'a> {
    /// What is compared, the name of the view (for example, "Changes to users/ada").
    pub label: &'a str,
    /// The first version's name (for example, "As read").
    pub before_label: &'a str,
    /// The second version's name (for example, "Your changes").
    pub after_label: &'a str,
    pub settings: &'a DisplaySettings,
    pub this: &'a DatabaseName,
    pub system: Option<&'a SystemTime>,
}

/// One row the body draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// A record's change on one row: path, the first value and the second.
    Change(usize),
    /// The heading row of an inline change: its mark and path.
    ChangeHead(usize),
    /// The first value of an inline change.
    ChangeBefore(usize),
    /// The second value of an inline change.
    ChangeAfter(usize),
    /// A text's lines side by side: the first text's line and the second's.
    Pair(Option<usize>, Option<usize>),
    /// A text's line, inline.
    Single(usize),
}

/// Draws the comparison.
pub fn diff_view(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    state: &mut DiffState,
    input: &DiffInput<'_>,
) {
    let id = ui.make_persistent_id(id_salt);
    let cx = ShowContext {
        settings: input.settings,
        this: input.this,
        system: input.system,
    };
    let side_by_side_fits = ui.available_width() >= DIFF_SIDE_BY_SIDE_MIN;
    toolbar(ui, state, side_by_side_fits);
    notes(ui, state, input);
    let layout = if side_by_side_fits {
        state.layout
    } else {
        DiffLayout::Inline
    };
    let rows = rows(state, layout);
    let current_rows = current_rows(state, &rows);
    let look = Look::of(ui.ctx());
    let row_height = look.row_height();
    let mut scroll = ScrollArea::vertical()
        .id_salt(id.with(ident!("scroll")))
        .auto_shrink([false, true]);
    if state.reveal {
        if let Some((first, _)) = current_rows {
            scroll = scroll.vertical_scroll_offset(row_height * first as f32);
        }
        state.reveal = false;
    }
    let palette = *Palette::of(ui.visuals().dark_mode);
    let font = input.settings.data_font_id();
    let label = input.label.to_owned();
    ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::List)
            .accessibility_label(label.as_str()),
        |ui| {
            scroll.show_rows(ui, row_height, rows.len(), |ui, range| {
                for index in range {
                    let Some(row) = rows.get(index).copied() else {
                        continue;
                    };
                    let (rect, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), row_height),
                        Sense::hover(),
                    );
                    draw_row(ui, id, state, input, &cx, row, rect, &font, &palette);
                    let is_current =
                        current_rows.is_some_and(|(first, last)| (first..=last).contains(&index));
                    if is_current {
                        ui.painter().rect_stroke(
                            rect.shrink(stroke::HAIRLINE),
                            0.0,
                            Stroke::new(stroke::MARK, DIFF_CURRENT.color(&palette)),
                            StrokeKind::Inside,
                        );
                    }
                }
            });
        },
    );
}

/// Layout choice, the two steps and where the current difference is.
fn toolbar(ui: &mut Ui, state: &mut DiffState, side_by_side_fits: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::S;
        let mut selected = usize::from(state.layout == DiffLayout::Inline);
        let narrow = tr!("Side by side needs a wider view.");
        choice::segmented(
            ui,
            &tr!("Layout"),
            &mut selected,
            &[tr!("Side by side"), tr!("Inline")],
            (!side_by_side_fits).then_some(narrow.as_str()),
        );
        state.layout = if selected == 0 {
            DiffLayout::SideBySide
        } else {
            DiffLayout::Inline
        };
        let none = (state.count() == 0).then(|| tr!("There are no differences."));
        if Button::quiet(tr!("Previous difference"))
            .icon(Icon::ChevronUp)
            .disabled_if(none.clone())
            .show(ui)
            .clicked()
        {
            state.previous();
        }
        if Button::quiet(tr!("Next difference"))
            .icon(Icon::ChevronDown)
            .disabled_if(none)
            .show(ui)
            .clicked()
        {
            state.next();
        }
        let position = if state.count() == 0 {
            tr!("No differences")
        } else {
            let said = state.said(state.current).unwrap_or_default();
            tr!(
                "Difference {current} of {total}: {said}",
                current = state.current.saturating_add(1).to_string(),
                total = state.count().to_string(),
                said = said,
            )
        };
        let status = ui.label(position);
        a11y::node(&status, |node| {
            node.set_role(Role::Status);
            node.set_live(Live::Polite);
        });
    });
}

/// What the view says about versions that do not exist.
fn notes(ui: &mut Ui, state: &DiffState, input: &DiffInput<'_>) {
    let Some(diff) = state.record() else {
        return;
    };
    let mut said = Vec::new();
    if !diff.before_exists {
        said.push(tr!(
            "{version} does not exist.",
            version = input.before_label
        ));
    }
    if !diff.after_exists {
        said.push(tr!(
            "{version} does not exist.",
            version = input.after_label
        ));
    }
    if diff.is_same() {
        said.push(tr!("The two versions are the same."));
    }
    for text in said {
        ui.label(text);
    }
}

/// The rows of the body, in order.
fn rows(state: &DiffState, layout: DiffLayout) -> Vec<Row> {
    match (&state.content, layout) {
        (Content::Record(diff), DiffLayout::SideBySide) => {
            (0..diff.changes.len()).map(Row::Change).collect()
        }
        (Content::Record(diff), DiffLayout::Inline) => {
            let mut rows = Vec::new();
            for (index, change) in diff.changes.iter().enumerate() {
                rows.push(Row::ChangeHead(index));
                if change.before.is_some() {
                    rows.push(Row::ChangeBefore(index));
                }
                if change.after.is_some() {
                    rows.push(Row::ChangeAfter(index));
                }
            }
            rows
        }
        (Content::Text { lines, .. }, DiffLayout::Inline) => {
            (0..lines.len()).map(Row::Single).collect()
        }
        (Content::Text { lines, .. }, DiffLayout::SideBySide) => pairs(lines),
    }
}

/// A text's lines side by side: a same line on both sides, and in a run of changed lines the
/// removed ones on the left beside the added ones on the right.
fn pairs(lines: &[Line]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut removed = Vec::new();
    let mut added = Vec::new();
    let flush = |rows: &mut Vec<Row>, removed: &mut Vec<usize>, added: &mut Vec<usize>| {
        let count = removed.len().max(added.len());
        for at in 0..count {
            rows.push(Row::Pair(removed.get(at).copied(), added.get(at).copied()));
        }
        removed.clear();
        added.clear();
    };
    for (index, line) in lines.iter().enumerate() {
        match line.kind {
            LineKind::Same => {
                flush(&mut rows, &mut removed, &mut added);
                rows.push(Row::Pair(Some(index), Some(index)));
            }
            LineKind::Removed => removed.push(index),
            LineKind::Added => added.push(index),
        }
    }
    flush(&mut rows, &mut removed, &mut added);
    rows
}

/// The first and last row of the current difference.
fn current_rows(state: &DiffState, rows: &[Row]) -> Option<(usize, usize)> {
    let current = state.current;
    let hunk = match &state.content {
        Content::Text { hunks, .. } => hunks.get(current).copied(),
        Content::Record(_) => None,
    };
    let belongs = |row: &Row| match *row {
        Row::Change(index)
        | Row::ChangeHead(index)
        | Row::ChangeBefore(index)
        | Row::ChangeAfter(index) => index == current,
        Row::Single(line) => hunk.is_some_and(|hunk| (hunk.start..hunk.end).contains(&line)),
        Row::Pair(left, right) => hunk.is_some_and(|hunk| {
            [left, right]
                .into_iter()
                .flatten()
                .any(|line| (hunk.start..hunk.end).contains(&line))
        }),
    };
    let first = rows.iter().position(belongs)?;
    let last = rows.iter().rposition(belongs)?;
    Some((first, last))
}

/// The tint of a difference's rows.
fn tint(kind: Option<ChangeKind>, palette: &Palette) -> egui::Color32 {
    match kind {
        None => palette.surface,
        Some(ChangeKind::Added) => palette.get(Token::SuccessTint),
        Some(ChangeKind::Removed) => palette.get(Token::DangerTint),
        Some(ChangeKind::Changed) => palette.get(Token::WarningTint),
    }
}

const fn line_change(kind: LineKind) -> Option<ChangeKind> {
    match kind {
        LineKind::Same => None,
        LineKind::Added => Some(ChangeKind::Added),
        LineKind::Removed => Some(ChangeKind::Removed),
    }
}

/// A value's text as a difference shows it: inert, cut, with marks for missing glyphs.
fn value_text(ui: &Ui, value: Option<&Value>, cx: &ShowContext<'_>, font: &FontId) -> String {
    match value {
        None => String::new(),
        Some(value) => {
            let mut shown = value::show(Some(value), cx);
            value::mark_missing_glyphs(ui.ctx(), font, &mut shown);
            shown.text
        }
    }
}

/// A value as assistive technology is told it.
fn value_said(value: Option<&Value>, cx: &ShowContext<'_>) -> String {
    value::show(value, cx).accessible
}

/// Draws `text` in `rect`, clipped to it, vertically centered.
fn paint_text(ui: &Ui, rect: Rect, text: &str, font: &FontId, color: egui::Color32) {
    let (text, _) = value::drawable(ui.ctx(), font, text);
    let galley = ui.painter().layout_no_wrap(text, font.clone(), color);
    let at = Pos2::new(
        rect.min.x + space::XS,
        rect.center().y - galley.size().y * shape::HALF,
    );
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(at, galley, color);
}

#[allow(
    clippy::too_many_arguments,
    reason = "one row of the body: where, what and how it is drawn"
)]
fn draw_row(
    ui: &mut Ui,
    id: egui::Id,
    state: &DiffState,
    input: &DiffInput<'_>,
    cx: &ShowContext<'_>,
    row: Row,
    rect: Rect,
    font: &FontId,
    palette: &Palette,
) {
    let text_color = DIFF_TEXT.color(palette);
    let number_color = DIFF_NUMBER.color(palette);
    match (row, &state.content) {
        (Row::Change(index), Content::Record(diff)) => {
            let Some(change) = diff.changes.get(index) else {
                return;
            };
            let width = rect.width();
            let path_width = width * DIFF_PATH_SHARE;
            let side = (width - path_width) * shape::HALF;
            let path_rect = Rect::from_min_size(rect.min, Vec2::new(path_width, rect.height()));
            let before_rect = Rect::from_min_size(
                Pos2::new(rect.min.x + path_width, rect.min.y),
                Vec2::new(side, rect.height()),
            );
            let after_rect = Rect::from_min_size(
                Pos2::new(rect.min.x + path_width + side, rect.min.y),
                Vec2::new(side, rect.height()),
            );
            ui.painter()
                .rect_filled(rect, 0.0, tint(Some(change.kind), palette));
            let head = format!("{} {}", change.kind.mark(), inert(&change.path.text()).0);
            paint_text(ui, path_rect, &head, font, text_color);
            let before = value_text(ui, change.before.as_ref(), cx, font);
            let after = value_text(ui, change.after.as_ref(), cx, font);
            paint_text(ui, before_rect, &before, font, text_color);
            paint_text(ui, after_rect, &after, font, text_color);
            change_node(ui, id, index, rect, change, input, cx);
        }
        (Row::ChangeHead(index), Content::Record(diff)) => {
            let Some(change) = diff.changes.get(index) else {
                return;
            };
            ui.painter()
                .rect_filled(rect, 0.0, tint(Some(change.kind), palette));
            let head = format!("{} {}", change.kind.mark(), inert(&change.path.text()).0);
            paint_text(ui, rect, &head, font, text_color);
            change_node(ui, id, index, rect, change, input, cx);
        }
        (Row::ChangeBefore(index) | Row::ChangeAfter(index), Content::Record(diff)) => {
            let Some(change) = diff.changes.get(index) else {
                return;
            };
            let (mark, value, kind) = if matches!(row, Row::ChangeBefore(_)) {
                (
                    ChangeKind::Removed.mark(),
                    change.before.as_ref(),
                    ChangeKind::Removed,
                )
            } else {
                (
                    ChangeKind::Added.mark(),
                    change.after.as_ref(),
                    ChangeKind::Added,
                )
            };
            ui.painter()
                .rect_filled(rect, 0.0, tint(Some(kind), palette));
            let text = format!("    {mark} {}", value_text(ui, value, cx, font));
            paint_text(ui, rect, &text, font, text_color);
        }
        (Row::Single(index), Content::Text { lines, .. }) => {
            let Some(line) = lines.get(index) else {
                return;
            };
            ui.painter()
                .rect_filled(rect, 0.0, tint(line_change(line.kind), palette));
            let number = line.after.or(line.before).unwrap_or(0);
            let number_rect =
                Rect::from_min_size(rect.min, Vec2::new(LINE_NUMBER_WIDTH, rect.height()));
            paint_number(ui, number_rect, number, font, number_color);
            let mark = line_change(line.kind).map_or(' ', ChangeKind::mark);
            let text_rect = Rect::from_min_max(
                Pos2::new(rect.min.x + LINE_NUMBER_WIDTH, rect.min.y),
                rect.max,
            );
            paint_text(
                ui,
                text_rect,
                &format!("{mark} {}", inert(&line.text).0),
                font,
                text_color,
            );
            line_node(ui, id, index, rect, line);
        }
        (Row::Pair(left, right), Content::Text { lines, .. }) => {
            let half = rect.width() * shape::HALF;
            for (slot, side) in [(left, 0.0_f32), (right, 1.0_f32)] {
                let side_rect = Rect::from_min_size(
                    Pos2::new(rect.min.x + half * side, rect.min.y),
                    Vec2::new(half, rect.height()),
                );
                let Some(line) = slot.and_then(|index| lines.get(index)) else {
                    continue;
                };
                ui.painter()
                    .rect_filled(side_rect, 0.0, tint(line_change(line.kind), palette));
                let number = if side > 0.0 { line.after } else { line.before };
                let number_rect =
                    Rect::from_min_size(side_rect.min, Vec2::new(LINE_NUMBER_WIDTH, rect.height()));
                paint_number(ui, number_rect, number.unwrap_or(0), font, number_color);
                let mark = line_change(line.kind).map_or(' ', ChangeKind::mark);
                let text_rect = Rect::from_min_max(
                    Pos2::new(side_rect.min.x + LINE_NUMBER_WIDTH, side_rect.min.y),
                    side_rect.max,
                );
                paint_text(
                    ui,
                    text_rect,
                    &format!("{mark} {}", inert(&line.text).0),
                    font,
                    text_color,
                );
                if let Some(index) = slot {
                    line_node(ui, id, index, side_rect, line);
                }
            }
        }
        _ => {}
    }
}

fn paint_number(ui: &Ui, rect: Rect, number: usize, font: &FontId, color: egui::Color32) {
    if number == 0 {
        return;
    }
    let galley = ui
        .painter()
        .layout_no_wrap(number.to_string(), font.clone(), color);
    let at = Pos2::new(
        rect.max.x - galley.size().x - space::XS,
        rect.center().y - galley.size().y * shape::HALF,
    );
    ui.painter().with_clip_rect(rect).galley(at, galley, color);
}

/// A record's change as assistive technology is told it: its kind and path, then both values.
fn change_node(
    ui: &mut Ui,
    id: egui::Id,
    index: usize,
    rect: Rect,
    change: &Change,
    input: &DiffInput<'_>,
    cx: &ShowContext<'_>,
) {
    let response = ui.interact(rect, id.with((ident!("change"), index)), Sense::hover());
    let label = change_label(change.kind, &inert(&change.path.text()).0);
    let mut said = Vec::new();
    if let Some(before) = &change.before {
        said.push(tr!(
            "{version}: {value}",
            version = input.before_label,
            value = value_said(Some(before), cx),
        ));
    }
    if let Some(after) = &change.after {
        said.push(tr!(
            "{version}: {value}",
            version = input.after_label,
            value = value_said(Some(after), cx),
        ));
    }
    let description = said.join("; ");
    let bounds = a11y::bounds(rect);
    a11y::node(&response, |node| {
        node.set_role(Role::ListItem);
        node.set_label(label.as_str());
        node.set_description(description.as_str());
        node.set_bounds(bounds);
    });
}

/// A text's changed line as assistive technology is told it; a line that is the same in both
/// is no difference and gets no node of its own.
fn line_node(ui: &mut Ui, id: egui::Id, index: usize, rect: Rect, line: &Line) {
    let Some(kind) = line_change(line.kind) else {
        return;
    };
    let response = ui.interact(
        rect,
        id.with((ident!("line"), index, rect.min.x.to_bits())),
        Sense::hover(),
    );
    let number = line.after.or(line.before).unwrap_or(0);
    let label = change_label(kind, &tr!("line {number}", number = number.to_string()));
    let text = inert(&line.text).0;
    let bounds = a11y::bounds(rect);
    a11y::node(&response, |node| {
        node.set_role(Role::ListItem);
        node.set_label(label.as_str());
        node.set_value(text.as_str());
        node.set_bounds(bounds);
    });
}
