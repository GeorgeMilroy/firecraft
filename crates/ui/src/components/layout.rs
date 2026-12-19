//! Layout pieces (spec 006: "Card", "Key-value list", "Breadcrumb path", "Splitter").

use egui::accesskit::Role;
use egui::{
    CornerRadius, CursorIcon, Frame, Id, Key, Margin, Rect, Response, RichText, Sense, Stroke, Ui,
    UiBuilder, Vec2, WidgetInfo,
};

use core::ops::RangeInclusive;

use crate::a11y;
use crate::appearance::Look;
use crate::components::IconButton;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::key;
use crate::tokens::{self, color::Palette, radius, shape, space, stroke};
use firecraft_i18n::tr;

/// A card: a bounded group of related content, with an optional title.
pub fn card<R>(ui: &mut Ui, title: Option<&str>, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let label = title.map(str::to_owned);
    let mut builder = UiBuilder::new().accessibility_role(Role::Group);
    if let Some(label) = &label {
        builder = builder.accessibility_label(label.as_str());
    }
    ui.scope_builder(builder, |ui| {
        Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(stroke::HAIRLINE, palette.border))
            .corner_radius(CornerRadius::same(radius::CARD))
            .inner_margin(Margin::same(crate::tokens::margin(space::L)))
            .show(ui, |ui| {
                if let Some(title) = title {
                    ui.label(
                        RichText::new(title)
                            .text_style(Type::Heading.style())
                            .color(palette.text),
                    );
                }
                contents(ui)
            })
            .inner
    })
    .inner
}

/// Draws one item of a wrapping row (`Ui::horizontal_wrapped`) that is itself a group of
/// widgets: a column, a frame, a chip.
///
/// egui decides whether an item goes on a new row by the size the item asks for before it is
/// drawn, and a group asks for all the width left in the row, so a row of groups never wraps.
/// Each item therefore asks for the size it took in the previous frame, and asks for one more
/// frame when that changes, so a row settles in its second frame.
pub fn wrap_item<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.next_auto_id().with(key!("wrap-item-size"));
    let known = ui
        .data(|data| data.get_temp::<Vec2>(id))
        .unwrap_or(Vec2::new(ui.available_width(), 0.0));
    let inner = ui.allocate_ui(known, |ui| ui.vertical(add).inner);
    let size = inner.response.rect.size();
    if size != known {
        ui.data_mut(|data| data.insert_temp(id, size));
        ui.ctx().request_repaint();
    }
    inner.inner
}

/// A key-value list: labels and values in two columns, as in the inspector. Values are data and
/// use the monospace face; they can be selected and copied.
pub fn key_value_list(
    ui: &mut Ui,
    id_salt: impl core::hash::Hash + core::fmt::Debug,
    pairs: &[(String, String)],
) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    egui::Grid::new(id_salt)
        .min_col_width(shape::KEY_COLUMN.min(ui.available_width() * shape::HALF))
        .spacing(Vec2::new(space::M, space::XS))
        .show(ui, |ui| {
            for (key, value) in pairs {
                let key_response = ui.label(
                    RichText::new(key.as_str())
                        .text_style(Type::Small.style())
                        .color(palette.text_secondary),
                );
                let value_response = ui.add(
                    egui::Label::new(
                        RichText::new(value.as_str())
                            .text_style(Type::Mono.style())
                            .color(palette.text),
                    )
                    .selectable(true)
                    .wrap(),
                );
                // Each value is named by its key, so it is read as "total: 42.50".
                let _ = value_response.labelled_by(key_response.id);
                ui.end_row();
            }
        });
}

/// A breadcrumb path (UX-027): each segment but the last opens that level; the last is the
/// current item. A copy button copies the whole path. Returns the index of a segment the user
/// clicked, and whether they asked to copy.
pub fn breadcrumb(ui: &mut Ui, segments: &[String]) -> (Option<usize>, bool) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let look = Look::of(ui.ctx());
    let mut clicked = None;
    let mut copy = false;
    ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::Navigation)
            .accessibility_label(tr!("Path")),
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = space::XXS;
                let last = segments.len().saturating_sub(1);
                for (index, segment) in segments.iter().enumerate() {
                    let text = RichText::new(segment.as_str()).text_style(Type::Mono.style());
                    if index == last {
                        let current = ui.label(text.color(palette.text));
                        a11y::describe(&current, &tr!("Current item"));
                    } else {
                        let response = ui.add(
                            egui::Button::new(text.color(palette.accent))
                                .frame_when_inactive(false)
                                .min_size(Vec2::new(look.min_target(), look.min_target())),
                        );
                        if response.clicked() {
                            clicked = Some(index);
                        }
                        let separator =
                            ui.label(Icon::ChevronRight.text(tokens::icon::XS, palette.text_muted));
                        a11y::node(&separator, |node| node.set_hidden());
                    }
                }
                copy = IconButton::new(Icon::Copy, tr!("Copy path"))
                    .show(ui)
                    .clicked();
            });
        },
    );
    (clicked, copy)
}

/// Which way a splitter divides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    /// Regions side by side; the splitter is a vertical line moved left and right.
    Horizontal,
    /// Regions above each other; the splitter is a horizontal line moved up and down.
    Vertical,
}

/// A splitter between two regions (spec 006: "Splitter"). `position` is the size of the first
/// region in points, kept within `limits`. It moves by dragging, and by the arrow keys while
/// focused (Shift for larger steps, Home and End for the limits), and exposes its position to
/// assistive technology as the value of a `Splitter`.
pub fn splitter(
    ui: &mut Ui,
    id: Id,
    name: &str,
    split: Split,
    position: &mut f32,
    limits: RangeInclusive<f32>,
    length: f32,
) -> Response {
    let (min, max) = (*limits.start(), *limits.end());
    let palette = *Palette::of(ui.visuals().dark_mode);
    let look = Look::of(ui.ctx());
    let grab = shape::SPLITTER_GRAB.max(look.min_target());
    let size = match split {
        Split::Horizontal => Vec2::new(grab, length),
        Split::Vertical => Vec2::new(length, grab),
    };
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let (forward, backward) = match split {
        Split::Horizontal => (Key::ArrowRight, Key::ArrowLeft),
        Split::Vertical => (Key::ArrowDown, Key::ArrowUp),
    };
    let before = *position;
    if response.dragged() {
        let delta = response.drag_delta();
        *position += match split {
            Split::Horizontal => delta.x,
            Split::Vertical => delta.y,
        };
    }
    if response.has_focus() {
        let (forward_pressed, backward_pressed, home, end, large) = ui.input(|input| {
            (
                input.key_pressed(forward),
                input.key_pressed(backward),
                input.key_pressed(Key::Home),
                input.key_pressed(Key::End),
                input.modifiers.shift,
            )
        });
        let step = if large {
            shape::SPLITTER_STEP_LARGE
        } else {
            shape::SPLITTER_STEP
        };
        if forward_pressed {
            *position += step;
        }
        if backward_pressed {
            *position -= step;
        }
        if home {
            *position = min;
        }
        if end {
            *position = max;
        }
    }
    *position = position.clamp(min, max);
    let mut response = response;
    if (*position - before).abs() > f32::EPSILON {
        response.mark_changed();
    }
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(match split {
            Split::Horizontal => CursorIcon::ResizeHorizontal,
            Split::Vertical => CursorIcon::ResizeVertical,
        });
    }
    let active = response.hovered() || response.dragged() || response.has_focus();
    let color = if active {
        palette.accent
    } else {
        palette.border_strong
    };
    let line = match split {
        Split::Horizontal => {
            Rect::from_center_size(rect.center(), Vec2::new(stroke::HAIRLINE, length))
        }
        Split::Vertical => {
            Rect::from_center_size(rect.center(), Vec2::new(length, stroke::HAIRLINE))
        }
    };
    ui.painter().rect_filled(line, CornerRadius::ZERO, color);
    let value = f64::from(*position);
    let label = name.to_owned();
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Splitter, true, &label);
        info.value = Some(value);
        info
    });
    a11y::node(&response, |node| {
        node.set_min_numeric_value(f64::from(min));
        node.set_max_numeric_value(f64::from(max));
        node.set_numeric_value_step(f64::from(shape::SPLITTER_STEP));
    });
    response
}
