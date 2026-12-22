//! Layout pieces (spec 006: "Card", "Key-value list", "Breadcrumb path", "Splitter").
//!
//! The splitter names its id after its accessible name, within its parent `Ui`: two splitters
//! with the same name in one parent would share an id, which egui reports as an id clash in
//! debug builds. Give each a parent of its own with `Ui::push_id` in that case.

use egui::accesskit::Role;
use egui::{
    Align, CornerRadius, CursorIcon, Frame, Key, Layout, Margin, Rect, Response, RichText, Sense,
    Stroke, Ui, UiBuilder, Vec2, WidgetInfo,
};

use core::ops::RangeInclusive;

use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::components::IconButton;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{GROUNDS, Ink, PANELS};
use crate::tokens::{self, radius, shape, space, stroke};
use firecraft_i18n::tr;

/// The colors the layout pieces draw (UX-064).
pub const INKS: &[Ink] = &[
    TITLE,
    KEY,
    VALUE,
    LINK,
    CURRENT,
    SEPARATOR,
    LINE,
    LINE_ACTIVE,
];
const TITLE: Ink = Ink::text(Token::Text, &[Token::Surface]);
const KEY: Ink = Ink::text(Token::TextSecondary, PANELS);
const VALUE: Ink = Ink::text(Token::Text, PANELS);
/// A breadcrumb segment that opens its level, at rest or hovered.
const LINK: Ink = Ink::text(
    Token::Accent,
    &[Token::Canvas, Token::Surface, Token::Hover],
);
const CURRENT: Ink = Ink::text(Token::Text, PANELS);
const SEPARATOR: Ink = Ink::graphic(Token::TextMuted, PANELS);
/// A splitter's line at rest, and while hovered, dragged or focused.
const LINE: Ink = Ink::graphic(Token::BorderStrong, GROUNDS);
const LINE_ACTIVE: Ink = Ink::graphic(Token::Accent, GROUNDS);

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
                            .color(TITLE.color(&palette)),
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
    let id = ui.next_auto_id().with(ident!("wrap-item-size"));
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

/// How a value of a key-value list is set: as data, in the monospace face and selectable, or as
/// words (a platform's name, a state), in the text face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Face {
    #[default]
    Data,
    Words,
}

/// A key-value list: labels and values in two columns, as in the inspector. Values are data and
/// use the monospace face; they can be selected and copied. The label column is
/// [`shape::KEY_COLUMN`] wide (half the width on a narrow panel), and a value wraps only when it
/// does not fit in the rest of the row.
pub fn key_value_list(ui: &mut Ui, pairs: &[(String, String)]) {
    key_value_rows(
        ui,
        pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str(), Face::Data)),
    );
}

/// A key-value list whose values each have their own [`Face`]: data as in [`key_value_list`],
/// words in the text face, not selectable.
pub fn key_value_rows<'a>(ui: &mut Ui, rows: impl IntoIterator<Item = (&'a str, &'a str, Face)>) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let key_width = shape::KEY_COLUMN
        .min(ui.available_width() * shape::HALF)
        .max(0.0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(space::M, space::XS);
        for (key, value, face) in rows {
            ui.horizontal_top(|ui| {
                let key_response = ui
                    .allocate_ui_with_layout(
                        Vec2::new(key_width, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(key_width);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(key)
                                        .text_style(Type::Small.style())
                                        .color(KEY.color(&palette)),
                                )
                                .wrap(),
                            )
                        },
                    )
                    .inner;
                let style = match face {
                    Face::Data => Type::Mono,
                    Face::Words => Type::Body,
                };
                let value_response = ui.add(
                    egui::Label::new(
                        RichText::new(value)
                            .text_style(style.style())
                            .color(VALUE.color(&palette)),
                    )
                    .selectable(face == Face::Data)
                    .wrap(),
                );
                // Each value is named by its key, so it is read as "total: 42.50".
                let _ = value_response.labelled_by(key_response.id);
            });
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
                        let current = ui.label(text.color(CURRENT.color(&palette)));
                        a11y::describe(&current, &tr!("Current item"));
                    } else {
                        let response = ui.add(
                            egui::Button::new(text.color(LINK.color(&palette)))
                                .frame_when_inactive(false)
                                .min_size(Vec2::new(look.min_target(), look.min_target())),
                        );
                        if response.clicked() {
                            clicked = Some(index);
                        }
                        a11y::icon_label(
                            ui,
                            Icon::ChevronRight,
                            tokens::icon::XS,
                            SEPARATOR.color(&palette),
                        );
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

/// The limits of a splitter as given, made safe to clamp with: a start that is not a finite
/// number becomes 0, an end that is not one becomes the start, and an end below the start is
/// raised to it. `f32::clamp` panics on inverted or NaN bounds, and a shell computes these
/// limits from the window size, which can be anything (ARC-004).
#[must_use]
pub fn safe_limits(limits: &RangeInclusive<f32>) -> (f32, f32) {
    let start = *limits.start();
    let min = if start.is_finite() { start } else { 0.0 };
    let end = *limits.end();
    let max = if end.is_finite() { end.max(min) } else { min };
    (min, max)
}

/// A splitter between two regions (spec 006: "Splitter"). `position` is the size of the first
/// region in points, kept within `limits` (made safe first, see [`safe_limits`]; a position
/// that is not a number starts at the lower limit). It moves by dragging, and by the arrow keys
/// while focused (Shift for larger steps, Home and End for the limits), and exposes its
/// position to assistive technology as the value of a `Splitter`. `length` is how long its line
/// is; anything but a finite, positive number draws none.
///
/// Its id comes from the parent `Ui` and `name`; see the module documentation.
pub fn splitter(
    ui: &mut Ui,
    name: &str,
    split: Split,
    position: &mut f32,
    limits: RangeInclusive<f32>,
    length: f32,
) -> Response {
    let (min, max) = safe_limits(&limits);
    if !position.is_finite() {
        *position = min;
    }
    let length = if length.is_finite() {
        length.max(0.0)
    } else {
        0.0
    };
    let palette = *Palette::of(ui.visuals().dark_mode);
    let look = Look::of(ui.ctx());
    let grab = shape::SPLITTER_GRAB.max(look.min_target());
    let size = match split {
        Split::Horizontal => Vec2::new(grab, length),
        Split::Vertical => Vec2::new(length, grab),
    };
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = ui.make_persistent_id((ident!("splitter"), name));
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
        // The arrow keys move the splitter, not the focus to the next control.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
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
    let forced = crate::preview::forced(ui) != crate::preview::Forced::Natural;
    let active = forced || response.hovered() || response.dragged() || response.has_focus();
    let color = if active {
        LINE_ACTIVE.color(&palette)
    } else {
        LINE.color(&palette)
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
