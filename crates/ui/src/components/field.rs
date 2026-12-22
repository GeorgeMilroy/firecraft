//! Text input (spec 006: "Text field, search field, number field" and "Text area and code
//! field").
//!
//! Every field has a visible label above it (a placeholder is never the only label, UX-129), an
//! optional hint below it, and inline validation: an error replaces the hint with text and an
//! icon next to the field, turns the field's edge to the danger color, and marks the field
//! invalid with the message as its description, so the error is never shown by color alone
//! (UX-123). States (UX-080): rest, hover, focused, disabled (with its reason), invalid.
//!
//! Every size a caller passes is made safe before egui sees it: a width that is not a finite,
//! positive number falls back to the default, and a text area's rows are bounded (ARC-004).
//!
//! There is no masked field here, and none of these fields may hold a secret: egui keeps an
//! undo history of every value a field held, and shows the text to anything that reads the
//! accessibility tree. Credentials are entered through the screen that owns them, which is
//! designed for that.

use egui::accesskit::Invalid;
use egui::{Atom, Color32, Margin, Rect, Response, RichText, Stroke, TextEdit, Ui, UiBuilder};

use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::components::IconButton;
use crate::fonts::Type;
use crate::icons::{Icon, IconText as _};
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{Ink, PANELS};
use crate::tokens::{self, space, stroke};
use firecraft_i18n::tr;

/// The colors fields draw (UX-064). The field's own text, edge and placeholder come from the
/// egui style ([`crate::appearance::INKS`]).
pub const INKS: &[Ink] = &[LABEL, HINT, ERROR, INVALID_EDGE, SEARCH_ICON, LINE_NUMBER];
const LABEL: Ink = Ink::text(Token::TextSecondary, PANELS);
const HINT: Ink = Ink::text(Token::TextMuted, PANELS);
const ERROR: Ink = Ink::text(Token::Danger, PANELS);
/// The edge of an invalid field, against what is around it.
const INVALID_EDGE: Ink = Ink::graphic(Token::Danger, PANELS);
const SEARCH_ICON: Ink = Ink::graphic(Token::TextSecondary, &[Token::Field]);
const LINE_NUMBER: Ink = Ink::text(Token::TextMuted, &[Token::Field]);

/// What a single-line field holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldKind {
    #[default]
    Text,
    /// A search: a leading search icon and a button that clears it.
    Search,
    /// A number, in the monospace face. The field reports text that is not a number.
    Number,
}

/// A labeled single-line field.
#[must_use = "a field does nothing until shown"]
pub struct TextField<'a> {
    label: String,
    value: &'a mut String,
    kind: FieldKind,
    hint: Option<String>,
    placeholder: Option<String>,
    error: Option<String>,
    disabled: Option<String>,
    width: f32,
}

impl<'a> TextField<'a> {
    /// A text field. `label` is translated text.
    pub fn new(label: impl Into<String>, value: &'a mut String) -> Self {
        Self {
            label: label.into(),
            value,
            kind: FieldKind::Text,
            hint: None,
            placeholder: None,
            error: None,
            disabled: None,
            width: tokens::text::FIELD_WIDTH,
        }
    }

    pub fn search(label: impl Into<String>, value: &'a mut String) -> Self {
        Self::new(label, value).kind(FieldKind::Search)
    }

    pub fn number(label: impl Into<String>, value: &'a mut String) -> Self {
        Self::new(label, value)
            .kind(FieldKind::Number)
            .width(tokens::text::NUMBER_FIELD_WIDTH)
    }

    pub fn kind(mut self, kind: FieldKind) -> Self {
        self.kind = kind;
        self
    }

    /// Help shown below the field.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// An example shown inside the empty field. Never the only label.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// A validation error, shown next to the field.
    pub fn error(mut self, error: Option<String>) -> Self {
        self.error = error;
        self
    }

    pub fn disabled(mut self, reason: impl Into<String>) -> Self {
        self.disabled = Some(reason.into());
        self
    }

    /// The field's width in points. Anything but a finite, positive number keeps the default.
    pub fn width(mut self, width: f32) -> Self {
        if width.is_finite() && width > 0.0 {
            self.width = width;
        }
        self
    }

    /// Shows the field and returns the text edit's response.
    pub fn show(self, ui: &mut Ui) -> Response {
        let Self {
            label,
            value,
            kind,
            hint,
            placeholder,
            mut error,
            disabled,
            width,
        } = self;
        if kind == FieldKind::Number
            && error.is_none()
            && !value.trim().is_empty()
            && number_value(value).is_none()
        {
            error = Some(tr!("Enter a number"));
        }
        let palette = *Palette::of(ui.visuals().dark_mode);
        let look = Look::of(ui.ctx());
        let clears = kind == FieldKind::Search && !value.is_empty() && disabled.is_none();
        let side = look.control_height();
        ui.vertical(|ui| {
            let label_response = field_label(ui, &label);
            let response = crate::components::styled(ui, |ui| {
                if error.is_some() {
                    invalid_edges(ui, &palette);
                }
                crate::preview::settle(ui);
                let mut edit = TextEdit::singleline(&mut *value)
                    .desired_width(width.min(ui.available_width()).max(0.0))
                    .align(egui::Align2::LEFT_CENTER)
                    .min_size(egui::vec2(look.min_target(), look.control_height()));
                if let Some(placeholder) = &placeholder {
                    edit = edit.hint_text(RichText::new(placeholder.as_str()));
                }
                match kind {
                    FieldKind::Number => edit = edit.font(Type::Mono.style()),
                    FieldKind::Search => {
                        let icon: Atom<'static> = Icon::Search
                            .text(tokens::icon::S, SEARCH_ICON.color(&palette))
                            .into();
                        edit = edit.prefix(icon);
                    }
                    FieldKind::Text => {}
                }
                if clears {
                    // Room at the end of the field for the clear button drawn over it.
                    edit = edit.suffix(Atom::paint(egui::vec2(side, 0.0), |_, _| {}));
                }
                ui.add_enabled(disabled.is_none(), edit)
            });
            if clears {
                // Inside the field's end, but a control of its own in the keyboard order,
                // right after the field.
                let clear = trailing(ui, response.rect, |ui| {
                    IconButton::new(Icon::X, tr!("Clear search")).show(ui)
                });
                if clear.clicked() {
                    value.clear();
                }
            }
            let response = response.labelled_by(label_response.id);
            finish(
                ui,
                response,
                &palette,
                hint.as_deref(),
                error.as_deref(),
                disabled.as_deref(),
            )
        })
        .inner
    }
}

/// A labeled multi-line field. The code variant uses the monospace face and numbers its lines.
#[must_use = "a field does nothing until shown"]
pub struct TextArea<'a> {
    label: String,
    value: &'a mut String,
    code: bool,
    hint: Option<String>,
    error: Option<String>,
    disabled: Option<String>,
    rows: usize,
}

impl<'a> TextArea<'a> {
    pub fn new(label: impl Into<String>, value: &'a mut String) -> Self {
        Self {
            label: label.into(),
            value,
            code: false,
            hint: None,
            error: None,
            disabled: None,
            rows: tokens::text::AREA_ROWS,
        }
    }

    /// A code field: monospace, with line numbers, and Tab indents instead of moving focus.
    /// Escape, then Tab, moves on (see [`crate::focus`]), so it is no keyboard trap; its
    /// accessible description says so.
    pub fn code(label: impl Into<String>, value: &'a mut String) -> Self {
        let mut area = Self::new(label, value);
        area.code = true;
        area
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn error(mut self, error: Option<String>) -> Self {
        self.error = error;
        self
    }

    pub fn disabled(mut self, reason: impl Into<String>) -> Self {
        self.disabled = Some(reason.into());
        self
    }

    /// How many rows the area shows, from one to a bound that no screen needs to pass.
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows.clamp(1, tokens::text::AREA_ROWS_MAX);
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let Self {
            label,
            value,
            code,
            hint,
            error,
            disabled,
            rows,
        } = self;
        let palette = *Palette::of(ui.visuals().dark_mode);
        // Tab indents in a code field, so it says how to leave it.
        let hint = match hint {
            None if code => Some(tr!("Tab indents. Press Escape, then Tab, to move on.")),
            hint => hint,
        };
        ui.vertical(|ui| {
            let label_response = field_label(ui, &label);
            // A code field numbers its lines in a gutter inside its frame, left of the text,
            // painted after the field at the rows it actually laid out.
            let gutter = code.then(|| gutter_width(ui, value, rows));
            let output = crate::components::styled(ui, |ui| {
                crate::preview::settle(ui);
                ui.add_enabled_ui(disabled.is_none(), |ui| {
                    if error.is_some() {
                        invalid_edges(ui, &palette);
                    }
                    let mut edit = TextEdit::multiline(&mut *value)
                        .desired_rows(rows)
                        .desired_width(ui.available_width());
                    if let Some(gutter) = gutter {
                        let padding = ui.spacing().button_padding;
                        edit = edit.code_editor().lock_focus(true).margin(Margin {
                            left: tokens::margin(gutter + space::S + padding.x),
                            right: tokens::margin(padding.x),
                            top: tokens::margin(padding.y),
                            bottom: tokens::margin(padding.y),
                        });
                    }
                    edit.show(ui)
                })
                .inner
            });
            if let Some(gutter) = gutter {
                line_numbers(ui, gutter, &output, &palette);
                crate::focus::keep_tab(ui.ctx(), output.response.response.id);
            }
            let response = output.response.response.labelled_by(label_response.id);
            finish(
                ui,
                response,
                &palette,
                hint.as_deref(),
                error.as_deref(),
                disabled.as_deref(),
            )
        })
        .inner
    }
}

/// The number a number field holds, if its text is one.
#[must_use]
pub fn number_value(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
}

fn field_label(ui: &mut Ui, label: &str) -> Response {
    let palette = Palette::of(ui.visuals().dark_mode);
    ui.label(
        RichText::new(label)
            .text_style(Type::Small.style())
            .color(LABEL.color(palette)),
    )
}

/// Draws a control over the right end of a field, a square the field's height: the clear
/// button of a search field, the suggestions button of a combo box. The field reserves the room
/// with a suffix, so its text never runs under the control.
pub(crate) fn trailing<R>(ui: &mut Ui, field: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let side = field.height();
    let rect = Rect::from_min_max(egui::pos2(field.right() - side, field.top()), field.max);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    // The control has its own look: neither the field's restyling (an invalid edge) nor a
    // state the gallery forces on the field is the control's.
    child.set_style(child.ctx().global_style());
    // No padding: the control is exactly the square, so it never sticks out of the field.
    child.spacing_mut().button_padding = egui::Vec2::ZERO;
    crate::preview::with(&mut child, crate::preview::Forced::Natural, add)
}

/// Turns a field's edge to the danger color in every state, focus included.
pub(crate) fn invalid_edges(ui: &mut Ui, palette: &Palette) {
    let edge = Stroke::new(stroke::HAIRLINE, INVALID_EDGE.color(palette));
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.bg_stroke = edge;
    widgets.hovered.bg_stroke = edge;
    widgets.active.bg_stroke = edge;
    ui.visuals_mut().selection.stroke = edge;
}

/// The hint or error below a field, and the accessibility state that goes with them.
fn finish(
    ui: &mut Ui,
    response: Response,
    palette: &Palette,
    hint: Option<&str>,
    error: Option<&str>,
    disabled: Option<&str>,
) -> Response {
    if let Some(error) = error {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            a11y::icon_label(
                ui,
                Icon::CircleAlert,
                tokens::icon::XS,
                ERROR.color(palette),
            );
            caption(ui, error, ERROR.color(palette));
        });
        a11y::node(&response, |node| {
            node.set_invalid(Invalid::True);
            node.set_description(error);
        });
    } else if let Some(hint) = hint {
        caption(ui, hint, HINT.color(palette));
        a11y::describe(&response, hint);
    }
    match disabled {
        Some(reason) => a11y::explain_disabled(ui, &response, reason),
        None => response,
    }
}

fn caption(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(Type::Caption.wrapped(text).color(color));
}

/// The width of the widest line number of `text`, in points.
fn gutter_width(ui: &Ui, text: &str, rows: usize) -> f32 {
    let lines = text.lines().count().max(rows);
    ui.painter()
        .layout_no_wrap(lines.to_string(), Type::Mono.font(), Color32::PLACEHOLDER)
        .size()
        .x
}

/// Paints a number beside the first row of each line of a code field, right-aligned in the
/// gutter inside the field's left edge. They are decoration, painted rather than added as
/// labels, so assistive technology reads only the field's text.
fn line_numbers(ui: &Ui, gutter: f32, output: &egui::text_edit::TextEditOutput, palette: &Palette) {
    let field = output.response.response.rect;
    let painter = ui.painter().with_clip_rect(field);
    let right = field.left() + ui.spacing().button_padding.x + gutter;
    let mut line = 0_usize;
    let mut starts_line = true;
    for row in &output.galley.rows {
        if starts_line {
            line = line.saturating_add(1);
            painter.text(
                egui::pos2(right, output.galley_pos.y + row.pos.y),
                egui::Align2::RIGHT_TOP,
                line.to_string(),
                Type::Mono.font(),
                LINE_NUMBER.color(palette),
            );
        }
        starts_line = row.ends_with_newline;
    }
}
