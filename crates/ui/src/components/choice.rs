//! Choices (spec 006: "Select, combo box", "Segmented control", "Checkbox, switch, radio
//! group").
//!
//! Checkbox and radio button are egui's. The switch is drawn here, because egui has none; it
//! has the `Switch` role and a toggled state. The radio group and the segmented control are
//! groups with a name, whose options say which one is selected in text as well as in color. The
//! select and the combo box filter their options as the user types.

use egui::accesskit::Role;
use egui::{
    Checkbox, ComboBox, Popup, PopupCloseBehavior, RadioButton, Response, RichText, Sense, Stroke,
    TextEdit, Ui, UiBuilder, Vec2, WidgetInfo,
};

use crate::a11y;
use crate::appearance::Look;
use crate::components::IconButton;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::key;
use crate::tokens::{self, color::Palette, radius, shape, stroke};
use firecraft_i18n::tr;

/// A checkbox with a label. `mixed` shows the indeterminate state of a parent of several.
pub fn checkbox(
    ui: &mut Ui,
    checked: &mut bool,
    label: &str,
    mixed: bool,
    disabled: Option<&str>,
) -> Response {
    let look = Look::of(ui.ctx());
    let response = crate::components::styled(ui, |ui| {
        ui.spacing_mut().interact_size.y = look.control_height();
        ui.add_enabled(
            disabled.is_none(),
            Checkbox::new(checked, label).indeterminate(mixed),
        )
    });
    finish(ui, response, disabled)
}

/// A switch: an on-off setting that takes effect at once.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str, disabled: Option<&str>) -> Response {
    let look = Look::of(ui.ctx());
    let palette = *Palette::of(ui.visuals().dark_mode);
    let height = look.control_height();
    let track_height = height * shape::SWITCH_HEIGHT;
    let track = Vec2::new(track_height * shape::SWITCH_ASPECT, track_height);
    let galley = egui::WidgetText::from(label).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        Type::Body.style(),
    );
    let gap = ui.spacing().icon_spacing;
    let size = Vec2::new(track.x + gap + galley.size().x, height.max(galley.size().y));
    let sense = if disabled.is_some() {
        Sense::hover()
    } else {
        Sense::click()
    };
    let (rect, mut response) = ui.allocate_exact_size(size, sense);
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let enabled = disabled.is_none();
    let state = *on;
    response.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, state, label));
    if ui.is_rect_visible(rect) {
        let position = ui.ctx().animate_bool_responsive(response.id, *on);
        let track_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left(), rect.center().y - track.y * shape::HALF),
            track,
        );
        let hovered = (response.hovered()
            || crate::preview::forced(ui) != crate::preview::Forced::Natural)
            && enabled;
        let (fill, edge, knob) = match (*on, enabled) {
            (true, true) => (palette.accent, palette.accent, palette.accent_ink),
            (false, true) => (palette.field, palette.border_strong, palette.text_secondary),
            (_, false) => (palette.field, palette.border, palette.text_muted),
        };
        let fill = if hovered && !*on { palette.hover } else { fill };
        let painter = ui.painter();
        painter.rect(
            track_rect,
            egui::CornerRadius::same(radius::PILL),
            fill,
            Stroke::new(stroke::HAIRLINE, edge),
            egui::StrokeKind::Inside,
        );
        let inset = track.y * shape::SWITCH_KNOB_INSET;
        let knob_radius = track.y * shape::HALF - inset;
        let left = track_rect.left() + inset + knob_radius;
        let right = track_rect.right() - inset - knob_radius;
        let center = egui::pos2(left + (right - left) * position, track_rect.center().y);
        painter.circle_filled(center, knob_radius, knob);
        let text_color = if enabled {
            palette.text
        } else {
            palette.text_muted
        };
        let text_pos = egui::pos2(
            track_rect.right() + gap,
            rect.center().y - galley.size().y * shape::HALF,
        );
        painter.galley(text_pos, galley, text_color);
    }
    finish(ui, response, disabled)
}

/// A radio group: a named group of options, one of which is selected.
pub fn radio_group(
    ui: &mut Ui,
    label: &str,
    selected: &mut usize,
    options: &[String],
    disabled: Option<&str>,
) -> Response {
    let look = Look::of(ui.ctx());
    ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::RadioGroup)
            .accessibility_label(label),
        |ui| {
            group_label(ui, label);
            for (index, option) in options.iter().enumerate() {
                let response = crate::components::styled(ui, |ui| {
                    ui.spacing_mut().interact_size.y = look.control_height();
                    ui.add_enabled(
                        disabled.is_none(),
                        RadioButton::new(*selected == index, option.as_str()),
                    )
                });
                if response.clicked() {
                    *selected = index;
                }
                if let Some(reason) = disabled {
                    a11y::explain_disabled(ui, &response, reason);
                }
            }
        },
    )
    .response
}

/// A segmented control: two to five options side by side, one selected (for example Table,
/// Tree, JSON). The selected option is filled and its text is the accent, and assistive
/// technology hears it as the selected radio button of a group.
pub fn segmented(ui: &mut Ui, label: &str, selected: &mut usize, options: &[String]) -> Response {
    let look = Look::of(ui.ctx());
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::RadioGroup)
            .accessibility_label(label),
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (index, option) in options.iter().enumerate() {
                    let is_selected = *selected == index;
                    let text = if is_selected {
                        RichText::new(option.as_str()).color(palette.accent)
                    } else {
                        RichText::new(option.as_str())
                    };
                    let response = ui.add(
                        egui::Button::new(text)
                            .selected(is_selected)
                            .min_size(Vec2::new(look.min_target(), look.control_height())),
                    );
                    if response.clicked() {
                        *selected = index;
                    }
                    let name = option.clone();
                    response.widget_info(|| {
                        WidgetInfo::selected(Role::RadioButton, true, is_selected, &name)
                    });
                }
            });
        },
    )
    .response
}

/// A select: one choice from a fixed list, in a popup with a filter field at its top.
pub fn select(
    ui: &mut Ui,
    id_salt: impl core::hash::Hash + core::fmt::Debug,
    label: &str,
    selected: &mut usize,
    options: &[String],
    disabled: Option<&str>,
) -> Response {
    let look = Look::of(ui.ctx());
    ui.vertical(|ui| {
        let label_response = group_label(ui, label);
        let current = options.get(*selected).cloned().unwrap_or_default();
        let base_id = ui.make_persistent_id(&id_salt);
        let filter_id = base_id.with(key!("filter"));
        let opened_id = base_id.with(key!("opened"));
        let mut changed = false;
        let inner = ui.add_enabled_ui(disabled.is_none(), |ui| {
            ui.spacing_mut().interact_size.y = look.control_height();
            ComboBox::from_id_salt(&id_salt)
                .selected_text(current)
                .width(tokens::text::FIELD_WIDTH.min(ui.available_width()))
                .show_ui(ui, |ui| {
                    let mut filter: String =
                        ui.data(|data| data.get_temp(filter_id)).unwrap_or_default();
                    let field = ui.add(
                        TextEdit::singleline(&mut filter)
                            .hint_text(tr!("Filter"))
                            .desired_width(ui.available_width()),
                    );
                    let field = field.accessible_name(tr!("Filter options"));
                    // Typing filters at once: the filter takes focus when the list opens, and
                    // only then, so that Tab still moves on through the options.
                    let opened = ui
                        .data(|data| data.get_temp::<bool>(opened_id))
                        .unwrap_or(false);
                    if !opened {
                        field.request_focus();
                        ui.data_mut(|data| data.insert_temp(opened_id, true));
                    }
                    let needle = filter.to_lowercase();
                    for (index, option) in options.iter().enumerate() {
                        if !needle.is_empty() && !option.to_lowercase().contains(&needle) {
                            continue;
                        }
                        let response = ui.selectable_label(*selected == index, option.as_str());
                        if response.clicked() {
                            *selected = index;
                            changed = true;
                            filter.clear();
                        }
                    }
                    ui.data_mut(|data| data.insert_temp(filter_id, filter));
                })
        });
        if inner.inner.inner.is_none() {
            ui.data_mut(|data| data.insert_temp(opened_id, false));
        }
        let mut response = inner.inner.response.labelled_by(label_response.id);
        if changed {
            response.mark_changed();
        }
        crate::components::menu::return_focus_on_close(
            ui,
            &response,
            Popup::default_response_id(&response),
        );
        finish(ui, response, disabled)
    })
    .inner
}

/// A combo box: a text field that also offers a list of suggestions, filtered by what is typed.
pub fn combo_box(ui: &mut Ui, label: &str, value: &mut String, suggestions: &[String]) -> Response {
    let look = Look::of(ui.ctx());
    ui.vertical(|ui| {
        let label_response = group_label(ui, label);
        // The suggestions button sits beside the field, or below it on a very narrow window.
        ui.horizontal_wrapped(|ui| {
            let button = look.control_height() + ui.spacing().item_spacing.x;
            let field = ui.add(
                TextEdit::singleline(value)
                    .desired_width(tokens::text::FIELD_WIDTH.min(ui.available_width() - button))
                    .min_size(Vec2::new(look.min_target(), look.control_height())),
            );
            let field = field.labelled_by(label_response.id);
            a11y::node(&field, |node| node.set_role(Role::EditableComboBox));
            let toggle = IconButton::new(Icon::ChevronDown, tr!("Show suggestions")).show(ui);
            let needle = value.to_lowercase();
            Popup::menu(&toggle)
                .close_behavior(PopupCloseBehavior::CloseOnClick)
                .show(|ui| {
                    let mut any = false;
                    for suggestion in suggestions {
                        if suggestion.to_lowercase().contains(&needle) {
                            any = true;
                            if ui.button(suggestion.as_str()).clicked() {
                                value.clone_from(suggestion);
                            }
                        }
                    }
                    if !any {
                        ui.label(tr!("No suggestions match"));
                    }
                });
            field
        })
        .inner
    })
    .inner
}

fn group_label(ui: &mut Ui, label: &str) -> Response {
    let palette = Palette::of(ui.visuals().dark_mode);
    ui.label(
        RichText::new(label)
            .text_style(Type::Small.style())
            .color(palette.text_secondary),
    )
}

fn finish(ui: &mut Ui, response: Response, disabled: Option<&str>) -> Response {
    match disabled {
        Some(reason) => a11y::explain_disabled(ui, &response, reason),
        None => response,
    }
}
