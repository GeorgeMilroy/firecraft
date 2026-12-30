//! The lines of two versions, side by side or one below the other, with the lines around what
//! differs. Which ones those are is `firecraft_ui_core::data_views::by_line`'s.

use firecraft_i18n::tr;
use firecraft_ui_core::data_views::by_line::{ByLine, Piece, Shown};
use firecraft_ui_core::data_views::diff::{ChangeKind, LineKind};
use firecraft_ui_core::data_views::diff_state::{Row, line_change};
use firecraft_ui_core::dates::number;
use gpui::prelude::*;
use gpui::{AnyElement, Div, Role, SharedString, div, px};

use super::super::{inner_ring, reveal};
use super::ink_of;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, cleaned_pieces, led};
use crate::theme::Theme;

/// How many of the characters of a line are read out.
const READ: usize = 200;

/// The first `most` pieces of `compared`; the one that is current is brought into view when that
/// was asked for.
pub(super) fn draw(compared: &ByLine, most: usize, theme: &Theme) -> Vec<AnyElement> {
    let current = compared.current().filter(|_| compared.state().count() > 1);
    let reveals = compared.state().reveal;
    let pieces = compared.pieces().iter().take(most).enumerate();
    pieces
        .map(|(at, piece)| {
            let is_current = current.is_some_and(|(from, to)| (from..=to).contains(&at));
            let begins = current.is_some_and(|(from, _)| from == at) && reveals;
            let row = match piece {
                Piece::Same(count) => same(at, *count, theme).into_any_element(),
                Piece::Row(Row::Pair(left, right)) => div()
                    .w_full()
                    .flex()
                    .items_stretch()
                    .child(half(compared, at, 0, *left, theme).border_r(theme.hairline))
                    .child(half(compared, at, 1, *right, theme))
                    .border_color(theme.colors.border)
                    .into_any_element(),
                Piece::Row(Row::Single(line)) => {
                    let line = side(compared, ("line", at), *line, [true, true], theme);
                    div().children(line).into_any_element()
                }
                Piece::Row(_) => div().into_any_element(),
            };
            div()
                .relative()
                .w_full()
                .when(is_current, |el| el.bg(theme.colors.hover))
                .child(row)
                .when(begins, |el| {
                    el.child(inner_ring(theme, theme.radius_control))
                        .child(reveal::mark())
                })
                .into_any_element()
        })
        .collect()
}

fn same(at: usize, count: usize, theme: &Theme) -> impl IntoElement {
    let said = tr!(
        one: "{count} line that is the same",
        other: "{count} lines that are the same",
        count = count
    );
    div()
        .id(("same", at))
        .semantics(Role::Label, said.clone(), States::default())
        .w_full()
        .px(theme.space.s)
        .py(theme.space.xxs)
        .bg(theme.colors.raised)
        .typeset(Type::Caption, theme)
        .text_color(theme.colors.text_secondary)
        .child(said)
}

fn half(compared: &ByLine, at: usize, which: usize, line: Option<usize>, theme: &Theme) -> Div {
    let id = if which == 0 { "left" } else { "right" };
    let shown = [which == 0, which == 1];
    div()
        .flex_1()
        .min_w_0()
        .border_color(theme.colors.border)
        .children(line.and_then(|line| side(compared, (id, at), line, shown, theme)))
}

/// A line with its number in the versions that are `numbered`, and its mark.
fn side(
    compared: &ByLine,
    id: (&'static str, usize),
    at: usize,
    numbered: [bool; 2],
    theme: &Theme,
) -> Option<impl IntoElement + use<>> {
    let c = theme.colors;
    let line = compared.lines().get(at)?;
    let shown = compared.shown(at)?;
    let ink = line_change(line.kind).map(|kind| ink_of(kind, theme));
    let mark = match line.kind {
        LineKind::Same => ' ',
        LineKind::Added => ChangeKind::Added.mark(),
        LineKind::Removed => ChangeKind::Removed.mark(),
    };
    let numbers = [line.before, line.after].into_iter().zip(numbered);
    let numbers = numbers.filter(|(_, is)| *is).map(|(place, _)| {
        div()
            .flex_none()
            .w(px(theme.shell.indent * GUTTER))
            .text_color(c.text_muted)
            .child(SharedString::from(place.map(number).unwrap_or_default()))
    });
    let read: String = shown.text.trim_start().chars().take(READ).collect();
    let row = div()
        .id(id)
        .semantics(
            Role::ListItem,
            compared.said(at).unwrap_or_default(),
            States::default(),
        )
        .described(read)
        .w_full()
        .flex()
        .items_start()
        .gap(theme.space.xs)
        .px(theme.space.s)
        .typeset(Type::Data, theme)
        .text_color(ink.unwrap_or(c.text))
        .children(numbers)
        .child(
            div()
                .flex_none()
                .w(theme.space.m)
                .child(SharedString::from(mark.to_string())),
        )
        .child(text(&shown, theme));
    Some(row)
}

/// The width of the number of a line, in steps of the indent.
const GUTTER: f32 = 2.0;

fn text(shown: &Shown, theme: &Theme) -> Div {
    let left = |count: usize, before: bool| {
        (count > 0).then(|| {
            let said = if before {
                tr!(
                    one: "{count} character before this is not shown",
                    other: "{count} characters before this are not shown",
                    count = count
                )
            } else {
                tr!(
                    one: "{count} character after this is not shown",
                    other: "{count} characters after this are not shown",
                    count = count
                )
            };
            div()
                .w_full()
                .typeset(Type::Caption, theme)
                .text_color(theme.colors.text_secondary)
                .child(said)
        })
    };
    div()
        .flex_1()
        .min_w_0()
        .children(left(shown.left[0], true))
        .children(cleaned_pieces(&shown.text).into_iter().map(|piece| {
            // The indent of a line is a part of it, and is not taken away where it is wrapped.
            div().w_full().child(led(&indented(&piece)))
        }))
        .children(left(shown.left[1], false))
}

/// `text` with the spaces that it begins with as ones that are drawn.
fn indented(text: &str) -> SharedString {
    let rest = text.trim_start_matches(' ');
    let indent = text.len().saturating_sub(rest.len());
    SharedString::from(format!("{}{rest}", "\u{a0}".repeat(indent)))
}
