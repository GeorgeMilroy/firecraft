//! Text input (spec 006: "Text field, search field, number field" and "Text area and code
//! field").
//!
//! Every field has a visible label above it (a placeholder is never the only label, UX-129), an
//! optional hint below it, and inline validation: an error replaces the hint with text and an
//! icon next to the field, turns the field's edge to the danger color, and marks the field
//! invalid with the message as its description, so the error is never shown by color alone
//! (UX-123). States (UX-080): rest, hover, focused, disabled (with its reason), invalid.

use egui::accesskit::Invalid;
use egui::{Atom, Color32, Response, RichText, Stroke, TextEdit, Ui};

use crate::a11y;
use crate::appearance::Look;
use crate::components::IconButton;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::tokens::{self, color::Palette, space, stroke};
use firecraft_i18n::tr;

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

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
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
        // Room for the clear button beside the field, so the two stay on one line where they
        // can; on a very narrow window the button wraps below the field.
        let clear_width = if clears {
            look.control_height() + ui.spacing().item_spacing.x
        } else {
            0.0
        };
        ui.vertical(|ui| {
            let label_response = field_label(ui, &label);
            let response = ui
                .horizontal_wrapped(|ui| {
                    let response = crate::components::styled(ui, |ui| {
                        if error.is_some() {
                            invalid_edges(ui, &palette);
                        }
                        let mut edit = TextEdit::singleline(&mut *value)
                            .desired_width(width.min(ui.available_width() - clear_width))
                            .min_size(egui::vec2(look.min_target(), look.control_height()));
                        if let Some(placeholder) = &placeholder {
                            edit = edit.hint_text(RichText::new(placeholder.as_str()));
                        }
                        match kind {
                            FieldKind::Number => edit = edit.font(Type::Mono.style()),
                            FieldKind::Search => {
                                let icon: Atom<'static> = Icon::Search
                                    .text(tokens::icon::S, palette.text_secondary)
                                    .into();
                                edit = edit.prefix(icon);
                            }
                            FieldKind::Text => {}
                        }
                        ui.add_enabled(disabled.is_none(), edit)
                    });
                    if clears {
                        // Beside the field rather than in it, so it is a control of its own in
                        // the keyboard order.
                        if IconButton::new(Icon::X, tr!("Clear search"))
                            .show(ui)
                            .clicked()
                        {
                            value.clear();
                        }
                    }
                    response
                })
                .inner;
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

    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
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
            let response = ui
                .horizontal_top(|ui| {
                    // The line numbers go in a gutter left of the field, painted after it, at
                    // the rows the field actually laid out.
                    let gutter = code.then(|| gutter(ui, value, rows));
                    let output = ui
                        .add_enabled_ui(disabled.is_none(), |ui| {
                            if error.is_some() {
                                invalid_edges(ui, &palette);
                            }
                            let mut edit = TextEdit::multiline(&mut *value)
                                .desired_rows(rows)
                                .desired_width(ui.available_width());
                            if code {
                                edit = edit.code_editor().lock_focus(true);
                            }
                            edit.show(ui)
                        })
                        .inner;
                    if let Some(gutter) = gutter {
                        line_numbers(ui, gutter, &output, &palette);
                    }
                    output.response.response
                })
                .inner;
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
            .color(palette.text_secondary),
    )
}

fn invalid_edges(ui: &mut Ui, palette: &Palette) {
    let edge = Stroke::new(stroke::HAIRLINE, palette.danger);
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
            ui.label(Icon::CircleAlert.text(tokens::icon::XS, palette.danger));
            caption(ui, error, palette.danger);
        });
        a11y::node(&response, |node| {
            node.set_invalid(Invalid::True);
            node.set_description(error);
        });
    } else if let Some(hint) = hint {
        caption(ui, hint, palette.text_muted);
        a11y::describe(&response, hint);
    }
    match disabled {
        Some(reason) => a11y::explain_disabled(ui, &response, reason),
        None => response,
    }
}

fn caption(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(
        RichText::new(text)
            .text_style(Type::Caption.style())
            .color(color),
    );
}

/// Reserves the gutter for the line numbers of `text`, wide enough for the largest.
fn gutter(ui: &mut Ui, text: &str, rows: usize) -> egui::Rect {
    let lines = text.lines().count().max(rows);
    let widest = ui
        .painter()
        .layout_no_wrap(lines.to_string(), Type::Mono.font(), Color32::PLACEHOLDER)
        .size()
        .x;
    ui.allocate_exact_size(egui::vec2(widest + space::S, 0.0), egui::Sense::hover())
        .0
}

/// Paints a number beside the first row of each line of a code field. They are decoration,
/// painted rather than added as labels, so assistive technology reads only the field's text.
fn line_numbers(
    ui: &Ui,
    gutter: egui::Rect,
    output: &egui::text_edit::TextEditOutput,
    palette: &Palette,
) {
    let painter = ui
        .painter()
        .with_clip_rect(output.text_clip_rect.with_min_x(gutter.left()));
    let mut line = 0_usize;
    let mut starts_line = true;
    for row in &output.galley.rows {
        if starts_line {
            line = line.saturating_add(1);
            painter.text(
                egui::pos2(gutter.right() - space::S, output.galley_pos.y + row.pos.y),
                egui::Align2::RIGHT_TOP,
                line.to_string(),
                Type::Mono.font(),
                palette.text_muted,
            );
        }
        starts_line = row.ends_with_newline;
    }
}
