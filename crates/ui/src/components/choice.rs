//! Choices (spec 006: "Select, combo box", "Segmented control", "Checkbox, switch, radio
//! group").
//!
//! Checkbox and radio button are egui's. The switch is drawn here, because egui has none; it
//! has the `Switch` role and a toggled state. The radio group and the segmented control are
//! groups with a name, whose options say which one is selected. The select and the combo box
//! filter their options as the user types.
//!
//! Selection is never shown by color alone (UX-123): a selected segment has an accent edge and
//! a bold label besides its fill, like a selected toggle button, and the select's list puts
//! a check mark before the chosen option.
//!
//! The select names its popup after its label: two selects with the same label in one parent
//! `Ui` would share an id, which egui reports as an id clash in debug builds. Give each a
//! parent of its own with `Ui::push_id` in that case.

use egui::accesskit::{Invalid, Role};
use egui::{
    Align2, Atom, Checkbox, ComboBox, Frame, Popup, PopupCloseBehavior, RadioButton, Response,
    RichText, Sense, Stroke, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo,
};

use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::components::IconButton;
use crate::fonts::{self, Type};
use crate::icons::{Icon, IconText as _};
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{GROUNDS, Ink, PANELS};
use crate::tokens::{self, radius, shape, space, stroke};
use firecraft_i18n::tr;

/// The colors the choice components draw (UX-064).
pub const INKS: &[Ink] = &[
    GROUP_LABEL,
    LABEL,
    LABEL_DISABLED,
    ON_KNOB,
    ON_EDGE,
    OFF_EDGE,
    OFF_KNOB,
    DISABLED_KNOB,
    SELECTED_TEXT,
    OPTION_TEXT,
    CHECK,
    ERROR,
];
/// The name above a group, a select or a combo box.
const GROUP_LABEL: Ink = Ink::text(Token::TextSecondary, PANELS);
/// A switch's label.
const LABEL: Ink = Ink::text(Token::Text, PANELS);
const LABEL_DISABLED: Ink = Ink::text(Token::TextMuted, PANELS);
/// The knob of a switch that is on, on the accent fill in each state.
const ON_KNOB: Ink = Ink::graphic(
    Token::AccentFillInk,
    &[
        Token::AccentFill,
        Token::AccentFillHover,
        Token::AccentFillPressed,
    ],
);
/// The edge of a switch that is on: the accent fill alone does not reach 3:1 on the light
/// canvas.
const ON_EDGE: Ink = Ink::graphic(Token::Accent, GROUNDS);
const OFF_EDGE: Ink = Ink::graphic(Token::BorderStrong, GROUNDS);
const OFF_KNOB: Ink = Ink::graphic(Token::TextSecondary, &[Token::Field, Token::Hover]);
const DISABLED_KNOB: Ink = Ink::graphic(Token::TextMuted, &[Token::Field]);
/// A selected segment's label and edge.
const SELECTED_TEXT: Ink = Ink::text(Token::Accent, &[Token::Selected, Token::Hover]);
/// An option in a select's or combo box's list.
const OPTION_TEXT: Ink = Ink::text(
    Token::Text,
    &[Token::Raised, Token::Field, Token::Hover, Token::Selected],
);
/// The check mark before the chosen option of a select.
const CHECK: Ink = Ink::graphic(
    Token::Accent,
    &[Token::Raised, Token::Hover, Token::Selected],
);
/// A combo box's validation message.
const ERROR: Ink = Ink::text(Token::Danger, PANELS);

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
        let spacing = ui.spacing_mut();
        spacing.interact_size.y = look.control_height();
        // A box the size of a medium icon, with a check mark as thick as the other marks, so
        // it does not look slight next to 16-point icons.
        spacing.icon_width = tokens::icon::M;
        spacing.icon_width_inner = tokens::icon::M * shape::HALF;
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.noninteractive,
        ] {
            state.fg_stroke.width = stroke::MARK;
        }
        crate::preview::settle(ui);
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
        let forced = crate::preview::forced(ui);
        let pressed = enabled
            && (forced == crate::preview::Forced::Pressed || response.is_pointer_button_down_on());
        let hovered = enabled && (forced == crate::preview::Forced::Hover || response.hovered());
        // The fills of the on state are the backgrounds its knob ink is declared on: rest,
        // hover, pressed.
        let fills = ON_KNOB.backgrounds;
        let on_fill = if pressed {
            fills.last()
        } else if hovered {
            fills.get(1)
        } else {
            fills.first()
        }
        .map_or(palette.accent_fill, |token| palette.get(*token));
        let (fill, edge, knob) = match (*on, enabled) {
            (true, true) => (on_fill, ON_EDGE.color(&palette), ON_KNOB.color(&palette)),
            (false, true) => {
                let fill = if hovered || pressed {
                    palette.hover
                } else {
                    palette.field
                };
                (fill, OFF_EDGE.color(&palette), OFF_KNOB.color(&palette))
            }
            (_, false) => (palette.field, palette.border, DISABLED_KNOB.color(&palette)),
        };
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
            LABEL.color(&palette)
        } else {
            LABEL_DISABLED.color(&palette)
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
                    crate::preview::settle(ui);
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
/// Tree, JSON). The selected option is filled, edged in the accent, and its label is bold
/// in the accent; assistive technology hears it as the selected radio button of a group.
/// `disabled` disables every option and says why.
pub fn segmented(
    ui: &mut Ui,
    label: &str,
    selected: &mut usize,
    options: &[String],
    disabled: Option<&str>,
) -> Response {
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
                    let mut text = RichText::new(option.as_str());
                    if is_selected {
                        text = text
                            .color(SELECTED_TEXT.color(&palette))
                            .family(fonts::bold());
                    }
                    let response = crate::components::styled(ui, |ui| {
                        crate::preview::settle(ui);
                        let mut button = egui::Button::new(text)
                            .selected(is_selected)
                            .min_size(Vec2::new(look.min_target(), look.control_height()));
                        if is_selected {
                            button = button
                                .stroke(Stroke::new(stroke::HAIRLINE, ON_EDGE.color(&palette)));
                        }
                        ui.add_enabled(disabled.is_none(), button)
                    });
                    if response.clicked() {
                        *selected = index;
                    }
                    let name = option.clone();
                    let enabled = disabled.is_none();
                    response.widget_info(|| {
                        WidgetInfo::selected(Role::RadioButton, enabled, is_selected, &name)
                    });
                    if let Some(reason) = disabled {
                        a11y::explain_disabled(ui, &response, reason);
                    }
                }
            });
        },
    )
    .response
}

/// A select: one choice from a fixed list, in a popup with a filter field at its top.
///
/// Its id comes from the parent `Ui` and `label`; see the module documentation.
pub fn select(
    ui: &mut Ui,
    label: &str,
    selected: &mut usize,
    options: &[String],
    disabled: Option<&str>,
) -> Response {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.vertical(|ui| {
        let label_response = group_label(ui, label);
        let current = options.get(*selected).cloned().unwrap_or_default();
        let base_id = ui.make_persistent_id((ident!("select"), label));
        let filter_id = base_id.with(ident!("filter"));
        let opened_id = base_id.with(ident!("opened"));
        let mut changed = false;
        let inner = crate::components::styled(ui, |ui| {
            crate::preview::settle(ui);
            ui.add_enabled_ui(disabled.is_none(), |ui| {
                ComboBox::from_id_salt(base_id)
                    .selected_text(current)
                    .width(tokens::text::FIELD_WIDTH.min(ui.available_width()).max(0.0))
                    .icon(move |ui, rect, visuals, open| {
                        let icon = if open {
                            Icon::ChevronUp
                        } else {
                            Icon::ChevronDown
                        };
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            icon.glyph(),
                            egui::FontId::new(tokens::icon::S, fonts::icons()),
                            visuals.fg_stroke.color,
                        );
                    })
                    .show_ui(ui, |ui| {
                        let mut filter: String =
                            ui.data(|data| data.get_temp(filter_id)).unwrap_or_default();
                        let field = ui.add(
                            TextEdit::singleline(&mut filter)
                                .hint_text(tr!("Filter"))
                                .align(Align2::LEFT_CENTER)
                                .min_size(Vec2::new(0.0, Look::of(ui.ctx()).control_height()))
                                .desired_width(ui.available_width()),
                        );
                        let field = field.accessible_name(tr!("Filter options"));
                        // Typing filters at once: the filter takes focus when the list opens,
                        // and only then, so that Tab still moves on through the options.
                        let opened = ui
                            .data(|data| data.get_temp::<bool>(opened_id))
                            .unwrap_or(false);
                        if !opened {
                            field.request_focus();
                            ui.data_mut(|data| data.insert_temp(opened_id, true));
                        }
                        if options_list(ui, selected, options, &filter, &palette) {
                            changed = true;
                            filter.clear();
                        }
                        ui.data_mut(|data| data.insert_temp(filter_id, filter));
                    })
            })
        });
        if inner.inner.inner.is_none() {
            ui.data_mut(|data| data.insert_temp(opened_id, false));
        }
        let mut response = inner.inner.response.labelled_by(label_response.id);
        if changed {
            response.mark_changed();
        }
        let popup_id = Popup::default_response_id(&response);
        let open = Popup::is_id_open(ui.ctx(), popup_id);
        a11y::node(&response, |node| node.set_expanded(open));
        crate::components::menu::return_focus_on_close(ui, &response, popup_id);
        finish(ui, response, disabled)
    })
    .inner
}

/// The options of a select's list, those that contain `filter`: the chosen one with a check
/// mark before it, the others with the same space, so their labels line up. Returns whether an
/// option was chosen.
pub fn options_list(
    ui: &mut Ui,
    selected: &mut usize,
    options: &[String],
    filter: &str,
    palette: &Palette,
) -> bool {
    let look = Look::of(ui.ctx());
    let needle = filter.to_lowercase();
    let mut chosen = false;
    for (index, option) in options.iter().enumerate() {
        if !needle.is_empty() && !option.to_lowercase().contains(&needle) {
            continue;
        }
        let is_selected = *selected == index;
        let mark: Atom<'_> = if is_selected {
            Icon::Check
                .text(tokens::icon::S, CHECK.color(palette))
                .into()
        } else {
            Atom::paint(Vec2::splat(tokens::icon::S), |_, _| {})
        };
        let text = RichText::new(option.as_str()).color(OPTION_TEXT.color(palette));
        let response = ui.add(
            egui::Button::selectable(is_selected, (mark, text))
                .min_size(Vec2::new(ui.available_width(), look.row_height())),
        );
        let name = option.clone();
        response
            .widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, is_selected, &name));
        a11y::node(&response, |node| node.set_selected(is_selected));
        if response.clicked() {
            *selected = index;
            chosen = true;
        }
    }
    chosen
}

/// The open list of a select drawn in place, as the gallery shows it: the popup's frame, its
/// filter field and its options.
pub fn select_list_frame(ui: &mut Ui, label: &str, selected: &mut usize, options: &[String]) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.vertical(|ui| {
        group_label(ui, label);
        Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(tokens::text::FIELD_WIDTH.min(ui.available_width()).max(0.0));
            let mut filter = String::new();
            ui.add(
                TextEdit::singleline(&mut filter)
                    .hint_text(tr!("Filter"))
                    .align(Align2::LEFT_CENTER)
                    .min_size(Vec2::new(0.0, Look::of(ui.ctx()).control_height()))
                    .desired_width(ui.available_width()),
            )
            .accessible_name(tr!("Filter options"));
            ui.scope_builder(
                UiBuilder::new()
                    .accessibility_role(Role::ListBox)
                    .accessibility_label(label),
                |ui| options_list(ui, selected, options, &filter, &palette),
            );
        });
    });
}

/// A combo box: a text field that also offers a list of suggestions, filtered by what is typed.
/// The button that shows them sits inside the field's right end. `error` marks the value
/// invalid and says why below the field; `disabled` disables it and says why.
pub fn combo_box(
    ui: &mut Ui,
    label: &str,
    value: &mut String,
    suggestions: &[String],
    error: Option<&str>,
    disabled: Option<&str>,
) -> Response {
    let look = Look::of(ui.ctx());
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.vertical(|ui| {
        let label_response = group_label(ui, label);
        let side = look.control_height();
        let field = crate::components::styled(ui, |ui| {
            if error.is_some() {
                crate::components::field::invalid_edges(ui, &palette);
            }
            crate::preview::settle(ui);
            ui.add_enabled(
                disabled.is_none(),
                TextEdit::singleline(value)
                    // The width includes the suffix below.
                    .desired_width(tokens::text::FIELD_WIDTH.min(ui.available_width()).max(0.0))
                    .align(egui::Align2::LEFT_CENTER)
                    .min_size(Vec2::new(look.min_target(), look.control_height()))
                    // Room for the suggestions button, which is drawn over the field's end.
                    .suffix(Atom::paint(Vec2::new(side, 0.0), |_, _| {})),
            )
        });
        let field = field.labelled_by(label_response.id);
        a11y::node(&field, |node| node.set_role(Role::EditableComboBox));
        if disabled.is_none() {
            let toggle = crate::components::field::trailing(ui, field.rect, |ui| {
                IconButton::new(Icon::ChevronDown, tr!("Show suggestions")).show(ui)
            });
            let needle = value.to_lowercase();
            Popup::menu(&toggle)
                .close_behavior(PopupCloseBehavior::CloseOnClick)
                .show(|ui| {
                    let mut any = false;
                    for suggestion in suggestions {
                        if suggestion.to_lowercase().contains(&needle) {
                            any = true;
                            let text = RichText::new(suggestion.as_str())
                                .color(OPTION_TEXT.color(&palette));
                            if ui.button(text).clicked() {
                                value.clone_from(suggestion);
                            }
                        }
                    }
                    if !any {
                        ui.label(tr!("No suggestions match"));
                    }
                });
        }
        if let Some(error) = error {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = space::XS;
                a11y::icon_label(
                    ui,
                    Icon::CircleAlert,
                    tokens::icon::XS,
                    ERROR.color(&palette),
                );
                ui.label(Type::Caption.wrapped(error).color(ERROR.color(&palette)));
            });
            a11y::node(&field, |node| {
                node.set_invalid(Invalid::True);
                node.set_description(error);
            });
        }
        finish(ui, field, disabled)
    })
    .inner
}

fn group_label(ui: &mut Ui, label: &str) -> Response {
    let palette = Palette::of(ui.visuals().dark_mode);
    ui.label(
        RichText::new(label)
            .text_style(Type::Small.style())
            .color(GROUP_LABEL.color(palette)),
    )
}

fn finish(ui: &mut Ui, response: Response, disabled: Option<&str>) -> Response {
    match disabled {
        Some(reason) => a11y::explain_disabled(ui, &response, reason),
        None => response,
    }
}
