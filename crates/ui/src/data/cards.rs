//! The card list of the Compact class (UX-043, FS-021): each row as a card with its identifier
//! and the field columns the service names, the pinned ones first, then the next in the
//! current column order. Only the visible cards are drawn. **Show as table**, in the toolbar,
//! switches to the table and back.

use egui::accesskit::Role;
use egui::{
    Align2, FontId, Id, Key, Modifiers, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2,
};
use firecraft_i18n::tr;

use super::glyphs::DataIcon;
use super::layout::ColumnKey;
use super::settings::DataFace as _;
use super::table::{
    Column, TableAction, TableInput, TableState, card_cell, col_parts, copy_selection, is_selected,
    order, select_all, select_only,
};
use super::value::{self, ShowContext};
use super::{CARD_LABEL, CELL_TEXT, SELECTED_EDGE_INK, STAND_IN_TEXT, TYPE_ICON};
use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::fonts::Type;
use crate::ident;
use crate::tokens::color::Palette;
use crate::tokens::data::SELECTED_EDGE;
use crate::tokens::{self, radius, space, stroke};

/// The columns a card shows: the field columns, pinned first, then in the current order, as
/// many as the service names (FS-021).
fn card_columns(cols: &[Column], count: usize) -> Vec<&Column> {
    cols.iter()
        .filter(|col| matches!(col_parts(col).0, ColumnKey::Field(_)))
        .take(count)
        .collect()
}

/// Draws the card list.
pub(super) fn cards(
    ui: &mut Ui,
    id: Id,
    state: &mut TableState,
    input: &TableInput<'_>,
    cols: &[Column],
    cx: &ShowContext<'_>,
    actions: &mut Vec<TableAction>,
) {
    let _ = actions;
    let shown = card_columns(cols, input.card_fields);
    let look = Look::of(ui.ctx());
    let line = look.row_height();
    let lines = shown.len().saturating_add(1) as f32;
    let card_height = line * lines + space::M + space::M;
    let step = card_height + space::S;
    let rows = order(state).len();
    let palette = *Palette::of(ui.visuals().dark_mode);
    let list_id = id.with(ident!("cards"));
    ScrollArea::vertical()
        .id_salt(id.with(ident!("cards-scroll")))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            ui.set_min_size(Vec2::new(viewport.width(), step * rows as f32));
            let origin = ui.min_rect().min;
            let screen = viewport.translate(origin.to_vec2());
            let response = ui.interact(screen, list_id, Sense::click());
            let label = input.label.to_owned();
            a11y::node(&response, |node| {
                node.set_role(Role::List);
                node.set_label(label.as_str());
                node.set_row_count(rows);
            });
            let first = (viewport.min.y.max(0.0) / step).floor() as usize;
            let last = ((viewport.max.y.max(0.0) / step).ceil() as usize)
                .saturating_add(1)
                .min(rows);
            let font = cx.settings.data_font_id();
            for position in first.min(last)..last {
                let Some(row_index) = order(state).get(position).copied() else {
                    continue;
                };
                let Some(row) = input.rows.get(row_index) else {
                    continue;
                };
                let top = origin.y + step * position as f32;
                let rect = Rect::from_min_size(
                    Pos2::new(screen.min.x, top),
                    Vec2::new(screen.width(), card_height),
                );
                let selected = is_selected(state, row_index);
                let painter = ui.painter().with_clip_rect(screen);
                painter.rect(
                    rect,
                    radius::CARD,
                    if selected {
                        palette.selected
                    } else {
                        palette.raised
                    },
                    Stroke::new(stroke::HAIRLINE, palette.border),
                    StrokeKind::Inside,
                );
                if selected {
                    painter.rect_filled(
                        Rect::from_min_size(rect.min, Vec2::new(SELECTED_EDGE, card_height)),
                        0.0,
                        SELECTED_EDGE_INK.color(&palette),
                    );
                }
                let mut y = rect.min.y + space::M;
                let id_text = value::show_id(&row.id, cx.settings).text;
                let (id_drawn, _) = value::drawable(ui.ctx(), &Type::Heading.font(), &id_text);
                painter.text(
                    Pos2::new(rect.min.x + space::M, y + line * tokens::shape::HALF),
                    Align2::LEFT_CENTER,
                    id_drawn,
                    Type::Heading.font(),
                    CELL_TEXT.color(&palette),
                );
                let mut parts = vec![id_text.clone()];
                for col in &shown {
                    y += line;
                    let (key, title, _) = col_parts(col);
                    let mut shown_value = card_cell(row, key, input.metadata, cx);
                    value::mark_missing_glyphs(ui.ctx(), &font, &mut shown_value);
                    let centre = y + line * tokens::shape::HALF;
                    let (title_drawn, _) = value::drawable(ui.ctx(), &Type::Caption.font(), title);
                    let label_galley = painter.text(
                        Pos2::new(rect.min.x + space::M, centre),
                        Align2::LEFT_CENTER,
                        title_drawn,
                        Type::Caption.font(),
                        CARD_LABEL.color(&palette),
                    );
                    let mut x = label_galley.max.x + space::S;
                    if let Some(kind) = shown_value.kind {
                        painter.text(
                            Pos2::new(x, centre),
                            Align2::LEFT_CENTER,
                            DataIcon::of(kind).glyph().to_string(),
                            FontId::new(tokens::icon::XS, crate::fonts::icons()),
                            TYPE_ICON.color(&palette),
                        );
                        x += tokens::icon::XS + space::XS;
                    }
                    let color = if shown_value.stand_in {
                        STAND_IN_TEXT.color(&palette)
                    } else {
                        CELL_TEXT.color(&palette)
                    };
                    let mut job = egui::text::LayoutJob::single_section(
                        shown_value.text.clone(),
                        egui::TextFormat::simple(font.clone(), color),
                    );
                    job.wrap = egui::text::TextWrapping {
                        max_width: (rect.max.x - space::M - x).max(0.0),
                        max_rows: 1,
                        break_anywhere: true,
                        overflow_character: Some(firecraft_model::outside::ELLIPSIS),
                    };
                    let galley = painter.layout_job(job);
                    painter.galley(
                        Pos2::new(x, centre - galley.size().y * tokens::shape::HALF),
                        galley,
                        color,
                    );
                    parts.push(tr!(
                        "{column}: {value}",
                        column = title,
                        value = shown_value.accessible.as_str()
                    ));
                }
                let card_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt((ident!("card"), row_index))
                        .max_rect(rect.intersect(screen))
                        .accessibility_parent(list_id),
                );
                let card = card_ui.interact(
                    rect.intersect(screen),
                    list_id.with((ident!("card"), row_index)),
                    Sense::click(),
                );
                let description = parts.get(1..).unwrap_or_default().join(", ");
                let bounds = a11y::bounds(card.rect);
                a11y::node(&card, |node| {
                    node.set_role(Role::ListItem);
                    node.set_bounds(bounds);
                    node.set_label(id_text.as_str());
                    node.set_description(description.as_str());
                    node.set_row_index(position);
                    if selected {
                        node.set_selected(true);
                    }
                });
                if card.clicked() {
                    select_only(state, position);
                    response.request_focus();
                }
                if state.focused_cell().map(|(at, _)| at) == Some(position) && response.has_focus()
                {
                    crate::focus::paint(&painter, rect, &palette);
                }
            }
            if response.has_focus() {
                let (down, up, all, copy) = ui.input_mut(|input| {
                    (
                        input.consume_key(Modifiers::NONE, Key::ArrowDown),
                        input.consume_key(Modifiers::NONE, Key::ArrowUp),
                        input.consume_key(Modifiers::COMMAND, Key::A),
                        input.consume_key(Modifiers::COMMAND, Key::C),
                    )
                });
                let at = state.focused_cell().map_or(0, |(at, _)| at);
                if down && rows > 0 {
                    select_only(state, at.saturating_add(1).min(rows.saturating_sub(1)));
                }
                if up {
                    select_only(state, at.saturating_sub(1));
                }
                if all {
                    select_all(state);
                }
                if copy
                    || ui.input(|input| {
                        input
                            .events
                            .iter()
                            .any(|event| matches!(event, egui::Event::Copy))
                    })
                {
                    copy_selection(ui, state, input, cols);
                }
                if (down || up)
                    && let Some((at, _)) = state.focused_cell()
                {
                    ui.scroll_to_rect(
                        Rect::from_min_size(
                            Pos2::new(screen.min.x, origin.y + step * at as f32),
                            Vec2::new(screen.width(), card_height),
                        ),
                        None,
                    );
                }
            }
        });
}
