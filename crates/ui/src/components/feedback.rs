//! Feedback (spec 006: "Toast", "Banner", "Progress bar and spinner", "Empty state", "Error
//! panel", "Skeleton rows", "Notification list").
//!
//! Status is always text and an icon as well as color (UX-123). The spinner and the
//! indeterminate progress bar animate only while on screen and only when motion is not reduced
//! (UX-125, ARC-043): otherwise they are drawn still and ask for no further frame. Still, the
//! indeterminate bar is a dashed track across its whole width, which no share of work done
//! looks like.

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
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{GROUNDS, Ink, PANELS, TINTS};
use crate::tokens::{self, motion, radius, shape, space, stroke};
use firecraft_i18n::tr;

/// The colors feedback components draw (UX-064). Status icons and stripes use the status inks
/// of [`Status::ink`].
pub const INKS: &[Ink] = &[
    SPINNER,
    PROGRESS_LABEL,
    PROGRESS_VALUE,
    PROGRESS_TRACK,
    PROGRESS_FILL,
    MESSAGE,
    MESSAGE_ON_TINT,
    SECONDARY,
    EMPTY_ICON,
    DANGER_TEXT,
    UNREAD,
    TIME,
];
const SPINNER: Ink = Ink::graphic(Token::Accent, PANELS);
const PROGRESS_LABEL: Ink = Ink::text(Token::TextSecondary, PANELS);
const PROGRESS_VALUE: Ink = Ink::text(Token::Text, PANELS);
const PROGRESS_TRACK: Ink = Ink::graphic(Token::BorderStrong, GROUNDS);
/// The done share of a progress bar, against its track.
const PROGRESS_FILL: Ink = Ink::graphic(Token::Accent, &[Token::Field]);
/// The message of a toast, the title of an empty state or an error panel, a notification's
/// title (on a hovered row too).
const MESSAGE: Ink = Ink::text(
    Token::Text,
    &[Token::Canvas, Token::Surface, Token::Raised, Token::Hover],
);
/// A banner's message, on its status tint.
const MESSAGE_ON_TINT: Ink = Ink::text(Token::Text, TINTS);
/// Explanations, next steps, details.
const SECONDARY: Ink = Ink::text(Token::TextSecondary, PANELS);
const EMPTY_ICON: Ink = Ink::graphic(Token::TextSecondary, PANELS);
/// An error panel's category.
const DANGER_TEXT: Ink = Ink::text(Token::Danger, &[Token::Surface]);
/// "New" on an unread notification.
const UNREAD: Ink = Ink::text(
    Token::Accent,
    &[Token::Surface, Token::Raised, Token::Hover],
);
const TIME: Ink = Ink::text(
    Token::TextSecondary,
    &[Token::Surface, Token::Raised, Token::Hover],
);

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
    paint_spinner(ui, rect, SPINNER.color(&palette));
    let name = label.to_owned();
    response.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &name));
    a11y::node(&response, |node| node.set_busy());
    response
}

/// A progress bar. `fraction` is the share done, from 0 to 1, or `None` when unknown. A share
/// outside that range is shown at the nearer end, and one that is not a number as none done.
pub fn progress(ui: &mut Ui, label: &str, fraction: Option<f32>) -> Response {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let look = Look::of(ui.ctx());
    let fraction = fraction.map(|fraction| {
        if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        }
    });
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(label)
                    .text_style(Type::Small.style())
                    .color(PROGRESS_LABEL.color(&palette)),
            );
            if let Some(fraction) = fraction {
                let percent = (fraction * tokens::PERCENT).round();
                ui.label(
                    RichText::new(tr!("{percent}%", percent = percent))
                        .text_style(Type::Small.style())
                        .color(PROGRESS_VALUE.color(&palette)),
                );
            }
        });
        let width = ui.available_width().clamp(0.0, tokens::text::FIELD_WIDTH);
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(width, shape::PROGRESS_HEIGHT), Sense::hover());
        let rounding = CornerRadius::same(radius::ROW);
        if ui.is_rect_visible(rect) {
            let fill = PROGRESS_FILL.color(&palette);
            ui.painter().rect(
                rect,
                rounding,
                palette.field,
                Stroke::new(stroke::HAIRLINE, PROGRESS_TRACK.color(&palette)),
                egui::StrokeKind::Inside,
            );
            match fraction {
                Some(fraction) => {
                    let done = Rect::from_min_size(
                        rect.min,
                        Vec2::new(rect.width() * fraction, rect.height()),
                    );
                    ui.painter().rect_filled(done, rounding, fill);
                }
                None if look.animates() => {
                    let segment = rect.width() * shape::PROGRESS_SEGMENT;
                    ui.ctx().request_repaint();
                    let turn = motion::SPINNER_TURN.as_secs_f64();
                    let time = ui.input(|input| input.time);
                    let offset = ((time % turn) / turn) as f32 * (rect.width() - segment);
                    let moving = Rect::from_min_size(
                        Pos2::new(rect.min.x + offset, rect.min.y),
                        Vec2::new(segment, rect.height()),
                    );
                    ui.painter().rect_filled(moving, rounding, fill);
                }
                None => paint_dashes(ui, rect, fill),
            }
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

/// The still form of an indeterminate progress bar: dashes across the whole track, so that it
/// cannot be read as a share done.
fn paint_dashes(ui: &Ui, rect: Rect, color: Color32) {
    // A rectangle without finite edges would never end the loop below.
    if !rect.is_finite() {
        return;
    }
    let rounding = CornerRadius::same(radius::ROW);
    let step = shape::PROGRESS_DASH + shape::PROGRESS_DASH;
    let mut x = rect.left();
    while x < rect.right() {
        let right = (x + shape::PROGRESS_DASH).min(rect.right());
        let dash = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(right, rect.bottom()));
        ui.painter().rect_filled(dash, rounding, color);
        x += step;
    }
}

/// Placeholder rows while the first results load (spec 006: "Skeleton rows"). Still blocks,
/// with no shimmer, so they cost no frames. Assistive technology hears one busy status. At most
/// [`tokens::SKELETON_ROWS_MAX`] rows are drawn, whatever `rows` asks for.
pub fn skeleton_rows(ui: &mut Ui, rows: usize) -> Response {
    let rows = rows.min(tokens::SKELETON_ROWS_MAX);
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
                    ui.set_max_width(tokens::text::MEASURE.min(ui.available_width()).max(0.0));
                    ui.horizontal_wrapped(|ui| {
                        a11y::icon_label(
                            ui,
                            status.icon(),
                            tokens::icon::S,
                            status.color(&palette),
                        );
                        ui.label(Type::Body.wrapped(message).color(MESSAGE.color(&palette)));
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
                        a11y::icon_label(
                            ui,
                            status.icon(),
                            tokens::icon::S,
                            status.color(&palette),
                        );
                        ui.label(
                            Type::Body
                                .wrapped(message)
                                .color(MESSAGE_ON_TINT.color(&palette)),
                        );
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
    empty(ui, icon, title, explanation, Some(action))
}

/// An empty state with no action, for a place the user fills from elsewhere: the inspector
/// with nothing selected, a list with nothing to show yet.
pub fn empty_note(ui: &mut Ui, icon: Icon, title: &str, explanation: &str) {
    let _ = empty(ui, icon, title, explanation, None);
}

fn empty(ui: &mut Ui, icon: Icon, title: &str, explanation: &str, action: Option<&str>) -> bool {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.vertical_centered(|ui| {
        ui.add_space(space::L);
        a11y::icon_label(ui, icon, tokens::icon::L, EMPTY_ICON.color(&palette));
        ui.label(
            RichText::new(title)
                .text_style(Type::Heading.style())
                .color(MESSAGE.color(&palette)),
        );
        ui.label(
            Type::Body
                .wrapped(explanation)
                .color(SECONDARY.color(&palette)),
        );
        let clicked = action.is_some_and(|action| {
            ui.add_space(space::S);
            Button::primary(action).icon(Icon::Plus).show(ui).clicked()
        });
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
    /// The error's category and code, when the report is of an engine error: what the
    /// diagnostics bundle counts (ARC-082). Never the message or the detail, which may name a
    /// project or a path.
    pub source: Option<(firecraft_model::Category, firecraft_model::ErrorCode)>,
}

/// The key of the errors shown in this session, in the context's memory.
fn recent_errors_id() -> egui::Id {
    egui::Id::unique(crate::ident!("recent-errors"))
}

/// Notes that the error of `source` was shown, for the diagnostics bundle (ARC-082): its
/// category and code only, the most recent first, each once however many frames show it.
pub(crate) fn note_shown(
    ctx: &egui::Context,
    source: (firecraft_model::Category, firecraft_model::ErrorCode),
) {
    ctx.data_mut(|data| {
        let list = data.get_temp_mut_or_default::<Vec<(firecraft_model::Category, firecraft_model::ErrorCode)>>(
            recent_errors_id(),
        );
        if list.first() == Some(&source) {
            return;
        }
        list.retain(|kept| *kept != source);
        list.insert(0, source);
        list.truncate(tokens::palette::RECENT_ERRORS);
    });
}

/// The errors error panels showed in this session, by category and code, the most recent first
/// (ARC-082). Nothing else of them is kept.
#[must_use]
pub fn recent_errors(
    ctx: &egui::Context,
) -> Vec<(firecraft_model::Category, firecraft_model::ErrorCode)> {
    ctx.data(|data| data.get_temp(recent_errors_id()))
        .unwrap_or_default()
}

/// An error panel. Returns whether the user asked to copy the detail.
pub fn error_panel(ui: &mut Ui, report: &ErrorReport) -> bool {
    let palette = *Palette::of(ui.visuals().dark_mode);
    if let Some(source) = report.source {
        note_shown(ui.ctx(), source);
    }
    let inner = ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::Alert)
            .accessibility_label(report.message.as_str()),
        |ui| {
            Frame::new()
                .fill(palette.surface)
                .stroke(Stroke::new(
                    stroke::HAIRLINE,
                    Status::Danger.color(&palette),
                ))
                .corner_radius(CornerRadius::same(radius::CARD))
                .inner_margin(Margin::same(crate::tokens::margin(space::L)))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        a11y::icon_label(
                            ui,
                            Icon::CircleAlert,
                            tokens::icon::M,
                            Status::Danger.color(&palette),
                        );
                        ui.label(
                            RichText::new(report.category.as_str())
                                .text_style(Type::Small.style())
                                .color(DANGER_TEXT.color(&palette)),
                        );
                    });
                    ui.label(
                        Type::Heading
                            .wrapped(report.message.as_str())
                            .color(MESSAGE.color(&palette)),
                    );
                    ui.label(
                        Type::Body
                            .wrapped(report.next_step.as_str())
                            .color(SECONDARY.color(&palette)),
                    );
                    let mut copy = false;
                    egui::CollapsingHeader::new(tr!("Details"))
                        .id_salt(crate::ident!("error-details"))
                        .icon(disclosure_icon)
                        .show(ui, |ui| {
                            ui.label(
                                Type::MonoSmall
                                    .wrapped(report.detail.as_str())
                                    .color(SECONDARY.color(&palette)),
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

/// The icon of a disclosure (`egui::CollapsingHeader::icon`): Lucide's chevron, pointing right
/// when closed and down when open, as every disclosure in the app draws it.
pub fn disclosure_icon(ui: &mut Ui, openness: f32, response: &Response) {
    let icon = if openness > shape::HALF {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let color = ui.style().interact(response).fg_stroke.color;
    ui.painter().text(
        // egui hands the icon its own square.
        response.rect.center(),
        egui::Align2::CENTER_CENTER,
        icon.glyph(),
        egui::FontId::new(tokens::icon::S, fonts::icons()),
        color,
    );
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
                        .color(MESSAGE.color(&palette))
                        .into(),
                );
                if entry.unread {
                    // Unread is said in words, not only by a dot.
                    atoms.push(
                        RichText::new(tr!("New"))
                            .text_style(Type::Caption.style())
                            .color(UNREAD.color(&palette))
                            .into(),
                    );
                }
                atoms.push(egui::Atom::grow());
                atoms.push(
                    RichText::new(entry.time.as_str())
                        .text_style(Type::Caption.style())
                        .color(TIME.color(&palette))
                        .into(),
                );
                let response = ui.add(
                    egui::Button::new(egui::Atoms::from(atoms))
                        .frame_when_inactive(false)
                        .min_size(Vec2::new(ui.available_width().max(0.0), look.row_height())),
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
