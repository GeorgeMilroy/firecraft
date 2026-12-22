//! The JSON view (UX-111, FS-027): a value or a document's fields as Typed JSON (JOB-040), or as
//! plain JSON under a label that says it does not keep types (JOB-044), read-only, with syntax
//! coloring, folding, Find (UX-108) and copy.
//!
//! Only the lines in view are laid out and drawn, so a value of 1 MiB shows and scrolls as fast
//! as a small one: the text is written and its lines and folds found once, when the value or
//! the form changes ([`JsonViewInput::revision`]), and each frame colors only what it draws.
//! Above 1 MiB the view warns, and draws without coloring and folding; Find and copy stay.
//!
//! The view is read-only and says so in a banner, which offers editing as Typed JSON when the
//! caller allows it ([`JsonViewAction::Edit`]). The keyboard: the arrows, Page Up and Page Down,
//! `Mod+Home` and `Mod+End` move the current line; Left folds it and Right unfolds it; `Mod+C`
//! copies the whole text, `Mod+F` opens Find.

use std::collections::BTreeSet;
use std::hash::Hash;
use std::ops::Range;

use egui::accesskit::Role;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Color32, FontId, Key, Modifiers, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2,
};
use firecraft_i18n::tr;

use super::find::{self};
use super::json::{Markers, Piece, lex_line};
use super::settings::DataFace as _;
use super::value;
use crate::a11y;
use crate::components::chip::{self, Status, Tone};
use crate::components::{Button, choice, feedback};
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{Ink, SURFACES};
use crate::tokens::data::{FOLD_GUTTER, LINE_NUMBER_WIDTH, PAGE_ROWS};
use crate::tokens::{shape, space, stroke};

pub use firecraft_ui_core::data_views::json_state::*;

/// A member's name.
pub(super) const JSON_KEY: Ink = Ink::text(Token::TextSecondary, SURFACES);
/// A Typed JSON marker, a number and `true`, `false` and `null`.
pub(super) const JSON_ACCENT: Ink = Ink::text(Token::Accent, SURFACES);
/// A string, and everything drawn without coloring.
pub(super) const JSON_TEXT: Ink = Ink::text(Token::Text, SURFACES);
/// Brackets, braces, colons and commas, and the line numbers.
pub(super) const JSON_MUTED: Ink = Ink::text(Token::TextMuted, SURFACES);
/// The frame of a match of Find, and the edge of the current line.
pub(super) const JSON_FRAME: Ink = Ink::graphic(Token::Accent, SURFACES);

/// Draws the view.
pub fn json_view(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    state: &mut JsonViewState,
    input: &JsonViewInput<'_>,
) -> Vec<JsonViewAction> {
    let id = ui.make_persistent_id(id_salt);
    let mut actions = Vec::new();
    state.prepare(input);
    let palette = *Palette::of(ui.visuals().dark_mode);

    match &input.edit {
        EditOffer::Offered => {
            if feedback::banner(
                ui,
                Status::Info,
                &tr!("This JSON is read-only."),
                Some(&tr!("Edit as Typed JSON")),
            ) {
                actions.push(JsonViewAction::Edit);
            }
        }
        EditOffer::NotOffered => {
            feedback::banner(ui, Status::Info, &tr!("This JSON is read-only."), None);
        }
        EditOffer::Disabled(reason) => {
            feedback::banner(
                ui,
                Status::Info,
                &tr!("This JSON is read-only. {reason}", reason = reason.as_str()),
                None,
            );
        }
    }
    if state.prepared.large {
        feedback::banner(
            ui,
            Status::Warning,
            &tr!(
                "This value is larger than 1 MiB: coloring and folding are off. Find and copy still work."
            ),
            None,
        );
    }
    toolbar(ui, state, input);
    let events = find::find_bar(ui, &mut state.find, state.matches.len());
    // A query set by the caller is found as one typed would be.
    let stale = state.found_for.0 != state.find.query || state.found_for.1 != state.find.match_case;
    if events.changed || stale {
        state.find_matches();
        state.reveal_match();
    }
    if events.moved {
        state.reveal_match();
    }
    body(ui, id, state, input, &palette);
    actions
}

fn toolbar(ui: &mut Ui, state: &mut JsonViewState, input: &JsonViewInput<'_>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::S;
        let mut form = usize::from(state.form == JsonForm::Plain);
        choice::segmented(
            ui,
            &tr!("JSON form"),
            &mut form,
            &[tr!("Typed JSON"), tr!("Plain JSON")],
            None,
        );
        state.form = if form == 0 {
            JsonForm::Typed
        } else {
            JsonForm::Plain
        };
        if state.form == JsonForm::Plain {
            chip::chip(
                ui,
                &tr!("Plain JSON does not preserve types"),
                Some(Icon::TriangleAlert),
                Tone::Neutral,
            );
        }
        if Button::quiet(tr!("Copy JSON"))
            .icon(Icon::Copy)
            .show(ui)
            .clicked()
        {
            ui.ctx().copy_text(state.prepared.text.clone());
        }
        let no_folding = state
            .prepared
            .large
            .then(|| tr!("Folding is off for a value larger than 1 MiB."));
        if Button::quiet(tr!("Fold all"))
            .disabled_if(no_folding.clone())
            .show(ui)
            .clicked()
        {
            state.fold_all();
        }
        if Button::quiet(tr!("Unfold all"))
            .disabled_if(no_folding)
            .show(ui)
            .clicked()
        {
            state.unfold_all();
        }
        if Button::quiet(tr!("Find"))
            .icon(Icon::Search)
            .show(ui)
            .clicked()
        {
            state.find.open();
        }
        let _ = input;
    });
}

/// The colors of the pieces of a line.
fn piece_color(piece: Piece, palette: &Palette) -> Color32 {
    match piece {
        Piece::Key => JSON_KEY.color(palette),
        Piece::Marker | Piece::Number | Piece::Literal => JSON_ACCENT.color(palette),
        Piece::Punctuation => JSON_MUTED.color(palette),
        Piece::String | Piece::Space | Piece::Other => JSON_TEXT.color(palette),
    }
}

/// One line laid out: its pieces in their colors, and a frame around each match, the current
/// one wider (UX-108).
pub(super) fn line_job(
    ctx: &egui::Context,
    line: &str,
    markers: &Markers,
    colored: bool,
    matches: &[(Range<usize>, bool)],
    font: &FontId,
    palette: &Palette,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    append_line(
        &mut job,
        &LineLook {
            ctx,
            markers,
            colored,
            matches,
            underline: None,
            font,
            palette,
        },
        line,
    );
    job
}

/// How a line is drawn: its colors, its matches, and where the mark of a problem starts.
pub(super) struct LineLook<'a> {
    pub ctx: &'a egui::Context,
    pub markers: &'a Markers,
    pub colored: bool,
    pub matches: &'a [(Range<usize>, bool)],
    /// The byte of the line from which the text is underlined: the first problem's place.
    pub underline: Option<(usize, Color32)>,
    pub font: &'a FontId,
    pub palette: &'a Palette,
}

/// Appends `line` to `job`, drawn as `look` says.
pub(super) fn append_line(job: &mut LayoutJob, look: &LineLook<'_>, line: &str) {
    let tokens = if look.colored {
        lex_line(line, look.markers)
    } else {
        vec![super::json::Token {
            range: 0..line.len(),
            piece: Piece::String,
        }]
    };
    let mut cuts = BTreeSet::new();
    cuts.insert(0);
    cuts.insert(line.len());
    for token in &tokens {
        cuts.insert(token.range.start);
        cuts.insert(token.range.end);
    }
    for (range, _) in look.matches {
        cuts.insert(range.start.min(line.len()));
        cuts.insert(range.end.min(line.len()));
    }
    if let Some((from, _)) = look.underline {
        cuts.insert(from.min(line.len()));
    }
    let cuts = cuts.into_iter().collect::<Vec<_>>();
    for (start, end) in cuts.iter().zip(cuts.iter().skip(1)) {
        let Some(text) = line.get(*start..*end) else {
            continue;
        };
        let piece = tokens
            .iter()
            .find(|token| token.range.start <= *start && *start < token.range.end)
            .map_or(Piece::Other, |token| token.piece);
        let mut format = TextFormat::simple(look.font.clone(), piece_color(piece, look.palette));
        if let Some((_, current)) = look
            .matches
            .iter()
            .find(|(range, _)| range.start <= *start && *start < range.end)
        {
            let width = if *current {
                stroke::MARK
            } else {
                stroke::HAIRLINE
            };
            format.background_stroke = Stroke::new(width, JSON_FRAME.color(look.palette));
        }
        if let Some((from, color)) = look.underline
            && *start >= from
        {
            format.underline = Stroke::new(stroke::MARK, color);
        }
        let (text, _) = value::drawable(look.ctx, look.font, text);
        job.append(&text, 0.0, format);
    }
    // A problem at the end of the line is marked on a space after it.
    if let Some((from, color)) = look.underline
        && from >= line.len()
    {
        let mut format = TextFormat::simple(look.font.clone(), JSON_TEXT.color(look.palette));
        format.underline = Stroke::new(stroke::MARK, color);
        job.append(" ", 0.0, format);
    }
}

fn body(
    ui: &mut Ui,
    id: egui::Id,
    state: &mut JsonViewState,
    input: &JsonViewInput<'_>,
    palette: &Palette,
) {
    let font = input.settings.data_font_id();
    let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font)) + space::XS;
    let char_width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
    let gutter = LINE_NUMBER_WIDTH + FOLD_GUTTER;
    let rows = state.visible.len();
    let width = gutter + char_width * state.prepared.widest as f32 + space::L;
    let height = row_height * rows as f32;
    let region_id = id.with(ident!("lines"));
    let label = input.label.to_owned();
    let description = tr!(
        one: "{count} line of JSON, read-only",
        other: "{count} lines of JSON, read-only",
        count = state.prepared.outline.len(),
    );
    keyboard(ui, region_id, state);
    let reveal = std::mem::take(&mut state.reveal);
    let cursor_row = state.visible.iter().position(|line| *line == state.cursor);
    ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::List)
            .accessibility_label(label.as_str()),
        |ui| {
            ScrollArea::both()
                .id_salt(id.with(ident!("scroll")))
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, viewport| {
                    ui.set_min_size(Vec2::new(width.max(viewport.width()), height));
                    let origin = ui.min_rect().min;
                    let region =
                        Rect::from_min_size(origin, Vec2::new(width.max(viewport.width()), height));
                    let response = ui.interact(
                        viewport.translate(origin.to_vec2()),
                        region_id,
                        Sense::click(),
                    );
                    let description = description.clone();
                    a11y::node(&response, |node| {
                        node.set_role(Role::Document);
                        node.set_label(label.as_str());
                        node.set_description(description.as_str());
                    });
                    if response.clicked() {
                        response.request_focus();
                    }
                    if reveal && let Some(row) = cursor_row {
                        let top = origin.y + row_height * row as f32;
                        ui.scroll_to_rect(
                            Rect::from_min_size(
                                Pos2::new(origin.x, top),
                                Vec2::new(gutter, row_height),
                            ),
                            None,
                        );
                    }
                    let first = ((viewport.min.y.max(0.0)) / row_height).floor() as usize;
                    let last = ((viewport.max.y.max(0.0) / row_height).ceil() as usize)
                        .saturating_add(1)
                        .min(rows);
                    let painter = ui
                        .painter()
                        .with_clip_rect(region.intersect(ui.clip_rect()));
                    let markers = state
                        .markers
                        .clone()
                        .unwrap_or_else(|| Markers::new(input.this));
                    let current = state.matches.get(state.find.current).cloned();
                    for row in first.min(last)..last {
                        let Some(line) = state.visible.get(row).copied() else {
                            continue;
                        };
                        let top = origin.y + row_height * row as f32;
                        let row_rect = Rect::from_min_size(
                            Pos2::new(origin.x, top),
                            Vec2::new(width.max(viewport.width()), row_height),
                        );
                        if line == state.cursor && response.has_focus() {
                            painter.rect_stroke(
                                row_rect,
                                0.0,
                                Stroke::new(stroke::HAIRLINE, JSON_FRAME.color(palette)),
                                StrokeKind::Inside,
                            );
                        }
                        draw_line(
                            ui,
                            &painter,
                            id,
                            state,
                            &markers,
                            current.as_ref(),
                            line,
                            row,
                            row_rect,
                            gutter,
                            &font,
                            palette,
                        );
                    }
                });
        },
    );
}

#[allow(
    clippy::too_many_arguments,
    reason = "one line of the body: where, what and how it is drawn"
)]
fn draw_line(
    ui: &mut Ui,
    painter: &egui::Painter,
    id: egui::Id,
    state: &mut JsonViewState,
    markers: &Markers,
    current: Option<&Match>,
    line: usize,
    row: usize,
    row_rect: Rect,
    gutter: f32,
    font: &FontId,
    palette: &Palette,
) {
    let text = state
        .prepared
        .outline
        .line(&state.prepared.text, line)
        .to_owned();
    let text = text.as_str();
    // The number.
    let number = painter.layout_no_wrap(
        line.saturating_add(1).to_string(),
        font.clone(),
        JSON_MUTED.color(palette),
    );
    let middle = row_rect.center().y - number.size().y * shape::HALF;
    painter.galley(
        Pos2::new(
            row_rect.min.x + LINE_NUMBER_WIDTH - number.size().x - space::XS,
            middle,
        ),
        number,
        JSON_MUTED.color(palette),
    );
    // The fold toggle.
    let folds = state.prepared.outline.folds.get(line).copied().flatten();
    let folded = state.folded.contains(&line);
    let mut toggled = false;
    if let Some(end) = folds {
        let toggle_rect = Rect::from_min_size(
            Pos2::new(row_rect.min.x + LINE_NUMBER_WIDTH, row_rect.min.y),
            Vec2::new(FOLD_GUTTER, row_rect.height()),
        );
        let toggle = ui.interact(toggle_rect, id.with((ident!("fold"), line)), Sense::click());
        let icon = if folded {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        };
        let glyph = painter.layout_no_wrap(
            icon.glyph().to_string(),
            FontId::new(font.size, crate::fonts::icons()),
            JSON_MUTED.color(palette),
        );
        painter.galley(
            Pos2::new(
                toggle_rect.center().x - glyph.size().x * shape::HALF,
                toggle_rect.center().y - glyph.size().y * shape::HALF,
            ),
            glyph,
            JSON_MUTED.color(palette),
        );
        let name = if folded {
            tr!(
                "Unfold lines {first} to {last}",
                first = line.saturating_add(1).to_string(),
                last = end.saturating_add(1).to_string()
            )
        } else {
            tr!(
                "Fold lines {first} to {last}",
                first = line.saturating_add(1).to_string(),
                last = end.saturating_add(1).to_string()
            )
        };
        a11y::node(&toggle, |node| {
            node.set_role(Role::Button);
            node.set_label(name.as_str());
            node.set_expanded(!folded);
        });
        if toggle.clicked() {
            toggled = true;
        }
    }
    // The text.
    let matches = state
        .matches
        .iter()
        .filter(|found| found.line == line)
        .map(|found| (found.range.clone(), Some(found) == current))
        .collect::<Vec<_>>();
    let colored = !state.prepared.large;
    let mut job = line_job(ui.ctx(), text, markers, colored, &matches, font, palette);
    if folded {
        job.append(
            " \u{2026}",
            0.0,
            TextFormat::simple(font.clone(), JSON_MUTED.color(palette)),
        );
    }
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    painter.galley(
        Pos2::new(
            row_rect.min.x + gutter,
            row_rect.center().y - galley.size().y * shape::HALF,
        ),
        galley,
        JSON_TEXT.color(palette),
    );
    // The line, told with its position (UX-128).
    let node = ui.interact(row_rect, id.with((ident!("line"), line)), Sense::hover());
    let said = if text.trim().is_empty() {
        tr!("blank line")
    } else {
        text.to_owned()
    };
    let position = line.saturating_add(1);
    let total = state.prepared.outline.len();
    let bounds = a11y::bounds(row_rect);
    let hidden = folds.filter(|_| folded).map(|end| {
        tr!(
            one: "{count} line folded",
            other: "{count} lines folded",
            count = end.saturating_sub(line),
        )
    });
    a11y::node(&node, |node| {
        node.set_role(Role::ListItem);
        node.set_label(said.as_str());
        node.set_position_in_set(position);
        node.set_size_of_set(total);
        node.set_bounds(bounds);
        if let Some(hidden) = &hidden {
            node.set_description(hidden.as_str());
        }
    });
    let _ = row;
    if toggled {
        state.cursor = line;
        state.toggle_fold(line);
    }
}

/// The keys of the view while it holds the focus.
fn keyboard(ui: &mut Ui, region_id: egui::Id, state: &mut JsonViewState) {
    let focused = ui.memory(|memory| memory.has_focus(region_id));
    if !focused {
        return;
    }
    ui.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            region_id,
            egui::EventFilter {
                tab: false,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: false,
            },
        );
    });
    let page = isize::try_from(PAGE_ROWS).unwrap_or(1);
    let (up, down, page_up, page_down, top, bottom, fold, unfold, copy, find) =
        ui.input_mut(|input| {
            (
                input.consume_key(Modifiers::NONE, Key::ArrowUp),
                input.consume_key(Modifiers::NONE, Key::ArrowDown),
                input.consume_key(Modifiers::NONE, Key::PageUp),
                input.consume_key(Modifiers::NONE, Key::PageDown),
                input.consume_key(Modifiers::COMMAND, Key::Home),
                input.consume_key(Modifiers::COMMAND, Key::End),
                input.consume_key(Modifiers::NONE, Key::ArrowLeft),
                input.consume_key(Modifiers::NONE, Key::ArrowRight),
                input.consume_key(Modifiers::COMMAND, Key::C),
                input.consume_key(Modifiers::COMMAND, Key::F),
            )
        });
    if up {
        state.step(-1);
    }
    if down {
        state.step(1);
    }
    if page_up {
        state.step(page.saturating_neg());
    }
    if page_down {
        state.step(page);
    }
    if top {
        state.step(isize::MIN);
    }
    if bottom {
        state.step(isize::MAX);
    }
    let line = state.cursor;
    let folds = state
        .prepared
        .outline
        .folds
        .get(line)
        .copied()
        .flatten()
        .is_some();
    if fold && folds && !state.folded.contains(&line) {
        state.toggle_fold(line);
    }
    if unfold && state.folded.contains(&line) {
        state.toggle_fold(line);
    }
    if copy {
        ui.ctx().copy_text(state.prepared.text.clone());
    }
    if find {
        state.find.open();
    }
}
