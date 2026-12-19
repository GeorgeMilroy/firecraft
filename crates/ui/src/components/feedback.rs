//! Feedback (spec 006: "Toast", "Banner", "Progress bar and spinner", "Empty state", "Error
//! panel", "Skeleton rows", "Notification list").
//!
//! Status is always text and an icon as well as color (UX-123). The spinner and the
//! indeterminate progress bar animate only while on screen and only when motion is not reduced
//! (UX-125, ARC-043): otherwise they are drawn still and ask for no further frame.

use core::f32::consts::TAU;

use egui::accesskit::{Live, Role};
use egui::{
    Color32, CornerRadius, Frame, Margin, Pos2, Rect, Response, RichText, Sense, Stroke, Ui,
    UiBuilder, Vec2, WidgetInfo, epaint::PathShape, epaint::PathStroke,
};

use crate::a11y;
use crate::appearance::Look;
use crate::components::chip::Status;
use crate::components::{Button, IconButton};
use crate::fonts::Type;
use crate::icons::Icon;
use crate::tokens::{self, color::Palette, motion, radius, shape, space, stroke};
use firecraft_i18n::tr;

/// Paints the busy spinner in `rect`. It turns only while visible and while motion is not
/// reduced, and then asks for the next frame; otherwise it is a still arc.
pub fn paint_spinner(ui: &Ui, rect: Rect, color: Color32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let look = Look::of(ui.ctx());
    let start = if look.animates() {
        ui.ctx().request_repaint();
        let turn = motion::SPINNER_TURN.as_secs_f64();
        let time = ui.input(|input| input.time);
        ((time % turn) / turn) as f32 * TAU
    } else {
        0.0
    };
    let radius = rect.width().min(rect.height()) * shape::HALF - stroke::MARK;
    let sweep = TAU * shape::SPINNER_ARC;
    let points = (0..=tokens::SPINNER_POINTS)
        .map(|step| {
            let angle = start + sweep * step as f32 / tokens::SPINNER_POINTS as f32;
            let center = rect.center();
            let (sin, cos) = angle.sin_cos();
            Pos2::new(center.x + cos * radius, center.y + sin * radius)
        })
        .collect::<Vec<_>>();
    ui.painter().add(PathShape::line(
        points,
        PathStroke::new(stroke::MARK, color),
    ));
}

/// A spinner with a name: unknown progress (spec 006: "Progress bar and spinner").
pub fn spinner(ui: &mut Ui, label: &str) -> Response {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let size = Vec2::splat(tokens::icon::M);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    paint_spinner(ui, rect, palette.accent);
    let name = label.to_owned();
    response.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &name));
    a11y::node(&response, |node| node.set_busy());
    response
}

/// A progress bar. `fraction` is the share done, from 0 to 1, or `None` when unknown.
pub fn progress(ui: &mut Ui, label: &str, fraction: Option<f32>) -> Response {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let look = Look::of(ui.ctx());
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(label)
                    .text_style(Type::Small.style())
                    .color(palette.text_secondary),
            );
            if let Some(fraction) = fraction {
                let percent = (fraction.clamp(0.0, 1.0) * tokens::PERCENT).round();
                ui.label(
                    RichText::new(tr!("{percent}%", percent = percent))
                        .text_style(Type::Small.style())
                        .color(palette.text),
                );
            }
        });
        let width = ui.available_width().min(tokens::text::FIELD_WIDTH);
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(width, shape::PROGRESS_HEIGHT), Sense::hover());
        let rounding = CornerRadius::same(radius::ROW);
        if ui.is_rect_visible(rect) {
            ui.painter().rect(
                rect,
                rounding,
                palette.field,
                Stroke::new(stroke::HAIRLINE, palette.border_strong),
                egui::StrokeKind::Inside,
            );
            let filled = match fraction {
                Some(fraction) => Rect::from_min_size(
                    rect.min,
                    Vec2::new(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
                ),
                None => {
                    let segment = rect.width() * shape::PROGRESS_SEGMENT;
                    let offset = if look.animates() {
                        ui.ctx().request_repaint();
                        let turn = motion::SPINNER_TURN.as_secs_f64();
                        let time = ui.input(|input| input.time);
                        ((time % turn) / turn) as f32 * (rect.width() - segment)
                    } else {
                        0.0
                    };
                    Rect::from_min_size(
                        Pos2::new(rect.min.x + offset, rect.min.y),
                        Vec2::new(segment, rect.height()),
                    )
                }
            };
            ui.painter().rect_filled(filled, rounding, palette.accent);
        }
        let name = label.to_owned();
        response.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::ProgressIndicator, true, &name);
            info.value = fraction.map(f64::from);
            info
        });
        a11y::node(&response, |node| {
            node.set_min_numeric_value(0.0);
            node.set_max_numeric_value(1.0);
            if fraction.is_none() {
                node.set_busy();
            }
        });
        response
    })
    .inner
}

/// Placeholder rows while the first results load (spec 006: "Skeleton rows"). Still blocks,
/// with no shimmer, so they cost no frames. Assistive technology hears one busy status.
pub fn skeleton_rows(ui: &mut Ui, rows: usize) -> Response {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let look = Look::of(ui.ctx());
    let response = ui
        .scope_builder(
            UiBuilder::new()
                .accessibility_role(Role::Status)
                .accessibility_label(tr!("Loading")),
            |ui| {
                for _ in 0..rows {
                    let width = ui.available_width();
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(width, look.row_height()), Sense::hover());
                    let mut x = rect.left();
                    for share in shape::SKELETON_WIDTHS {
                        let bar = Rect::from_min_size(
                            egui::pos2(
                                x,
                                rect.center().y
                                    - look.row_height() * shape::SKELETON_LINE * shape::HALF,
                            ),
                            Vec2::new(width * share, look.row_height() * shape::SKELETON_LINE),
                        );
                        ui.painter().rect_filled(
                            bar,
                            CornerRadius::same(radius::ROW),
                            palette.hover,
                        );
                        x = bar.right() + space::L;
                    }
                }
            },
        )
        .response;
    a11y::node(&response, |node| node.set_busy());
    response
}

/// What the user did with a toast.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToastEvents {
    pub undo: bool,
    pub dismissed: bool,
}

/// A toast: a brief report of a finished action, with Undo when it can be undone. It is a
/// polite live region, so assistive technology reads it without moving focus. The toast never
/// times out by itself (UX-130); the shell decides how long it stays.
pub fn toast(ui: &mut Ui, status: Status, message: &str, undo: bool) -> ToastEvents {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let inner = ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::Status)
            .accessibility_label(message),
        |ui| {
            Frame::new()
                .fill(palette.raised)
                .stroke(Stroke::new(stroke::HAIRLINE, palette.border))
                .corner_radius(CornerRadius::same(radius::CARD))
                .shadow(egui::Shadow {
                    offset: tokens::elevation::POPOVER_OFFSET,
                    blur: tokens::elevation::POPOVER_BLUR,
                    spread: tokens::elevation::SPREAD,
                    color: palette.shadow,
                })
                .inner_margin(Margin::same(crate::tokens::margin(space::M)))
                .show(ui, |ui| {
                    ui.set_max_width(tokens::text::MEASURE.min(ui.available_width()));
                    ui.horizontal_wrapped(|ui| {
                        ui.label(status.icon().text(tokens::icon::S, status.color(&palette)));
                        ui.label(RichText::new(message).color(palette.text));
                        let undo = undo
                            && Button::quiet(tr!("Undo"))
                                .icon(Icon::Undo)
                                .show(ui)
                                .clicked();
                        let dismissed = IconButton::new(Icon::X, tr!("Dismiss")).show(ui).clicked();
                        ToastEvents { undo, dismissed }
                    })
                    .inner
                })
                .inner
        },
    );
    a11y::node(&inner.response, |node| node.set_live(Live::Polite));
    inner.inner
}

/// A banner: a persistent condition of the view (offline, read-only, partial results), with an
/// optional action. Returns whether the action was clicked.
pub fn banner(ui: &mut Ui, status: Status, message: &str, action: Option<&str>) -> bool {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let inner = ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::Status)
            .accessibility_label(message),
        |ui| {
            let frame = Frame::new()
                .fill(status.tint(&palette))
                .corner_radius(CornerRadius::same(radius::CONTROL))
                .inner_margin(Margin {
                    left: crate::tokens::margin(space::L),
                    right: crate::tokens::margin(space::M),
                    top: crate::tokens::margin(space::S),
                    bottom: crate::tokens::margin(space::S),
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(status.icon().text(tokens::icon::S, status.color(&palette)));
                        ui.label(RichText::new(message).color(palette.text));
                        action.is_some_and(|action| Button::new(action).show(ui).clicked())
                    })
                    .inner
                });
            let rect = frame.response.rect;
            let stripe = Rect::from_min_max(
                rect.min,
                egui::pos2(rect.left() + stroke::STRIPE, rect.bottom()),
            );
            ui.painter().rect_filled(
                stripe,
                CornerRadius {
                    nw: radius::CONTROL,
                    sw: radius::CONTROL,
                    ne: 0,
                    se: 0,
                },
                status.color(&palette),
            );
            frame.inner
        },
    );
    inner.inner
}

/// An empty state: what belongs here and the one action that starts it (UX-160). Returns
/// whether the action was clicked.
pub fn empty_state(ui: &mut Ui, icon: Icon, title: &str, explanation: &str, action: &str) -> bool {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.vertical_centered(|ui| {
        ui.add_space(space::L);
        ui.label(icon.text(tokens::icon::L, palette.text_secondary));
        ui.label(
            RichText::new(title)
                .text_style(Type::Heading.style())
                .color(palette.text),
        );
        ui.label(RichText::new(explanation).color(palette.text_secondary));
        ui.add_space(space::S);
        let clicked = Button::primary(action).icon(Icon::Plus).show(ui).clicked();
        ui.add_space(space::L);
        clicked
    })
    .inner
}

/// What an error panel says (ARC-050): the kind of error, what happened, what to do next, and
/// the technical detail, folded away.
#[derive(Clone, Debug)]
pub struct ErrorReport {
    pub category: String,
    pub message: String,
    pub next_step: String,
    pub detail: String,
}

/// An error panel. Returns whether the user asked to copy the detail.
pub fn error_panel(ui: &mut Ui, report: &ErrorReport) -> bool {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let inner = ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::Alert)
            .accessibility_label(report.message.as_str()),
        |ui| {
            Frame::new()
                .fill(palette.surface)
                .stroke(Stroke::new(stroke::HAIRLINE, palette.danger))
                .corner_radius(CornerRadius::same(radius::CARD))
                .inner_margin(Margin::same(crate::tokens::margin(space::L)))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(Icon::CircleAlert.text(tokens::icon::M, palette.danger));
                        ui.label(
                            RichText::new(report.category.as_str())
                                .text_style(Type::Small.style())
                                .color(palette.danger),
                        );
                    });
                    ui.label(
                        RichText::new(report.message.as_str())
                            .text_style(Type::Heading.style())
                            .color(palette.text),
                    );
                    ui.label(
                        RichText::new(report.next_step.as_str()).color(palette.text_secondary),
                    );
                    let mut copy = false;
                    egui::CollapsingHeader::new(tr!("Details"))
                        .id_salt(crate::key!("error-details"))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(report.detail.as_str())
                                    .text_style(Type::MonoSmall.style())
                                    .color(palette.text_secondary),
                            );
                            copy = Button::quiet(tr!("Copy details"))
                                .icon(Icon::Copy)
                                .show(ui)
                                .clicked();
                        });
                    copy
                })
                .inner
        },
    );
    inner.inner
}

/// One entry of the notification list (UX-354).
#[derive(Clone, Debug)]
pub struct Notification {
    pub status: Status,
    pub title: String,
    /// When it happened, already formatted for display.
    pub time: String,
    pub unread: bool,
}

/// The notification list. Returns the index of the entry the user opened, if any.
pub fn notification_list(ui: &mut Ui, label: &str, entries: &[Notification]) -> Option<usize> {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let look = Look::of(ui.ctx());
    let mut opened = None;
    ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::List)
            .accessibility_label(label),
        |ui| {
            for (index, entry) in entries.iter().enumerate() {
                let mut atoms = Vec::<egui::Atom<'_>>::new();
                atoms.push(
                    entry
                        .status
                        .icon()
                        .text(tokens::icon::S, entry.status.color(&palette))
                        .into(),
                );
                atoms.push(
                    RichText::new(entry.title.as_str())
                        .color(palette.text)
                        .into(),
                );
                if entry.unread {
                    // Unread is said in words, not only by a dot.
                    atoms.push(
                        RichText::new(tr!("New"))
                            .text_style(Type::Caption.style())
                            .color(palette.accent)
                            .into(),
                    );
                }
                atoms.push(egui::Atom::grow());
                atoms.push(
                    RichText::new(entry.time.as_str())
                        .text_style(Type::Caption.style())
                        .color(palette.text_secondary)
                        .into(),
                );
                let response = ui.add(
                    egui::Button::new(egui::Atoms::from(atoms))
                        .frame_when_inactive(false)
                        .min_size(Vec2::new(ui.available_width(), look.row_height())),
                );
                let name = entry.title.clone();
                let unread = entry.unread;
                let time = entry.time.clone();
                a11y::node(&response, |node| {
                    node.set_role(Role::ListItem);
                    node.set_label(name.as_str());
                    let description = if unread {
                        tr!("New, {time}", time = time)
                    } else {
                        time.clone()
                    };
                    node.set_description(description);
                });
                if response.clicked() {
                    opened = Some(index);
                }
            }
        },
    );
    opened
}
