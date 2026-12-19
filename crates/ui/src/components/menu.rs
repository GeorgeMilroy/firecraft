//! Menus (spec 006: "Menu and context menu: lists of actions with shortcuts shown").
//!
//! egui provides the menus, with arrow-key navigation and Escape to close. FireCraft adds what
//! UX-028 and UX-121 need on top: a context menu that also opens from the keyboard (Shift+F10
//! or the Menu key on the focused item), and focus that returns to what opened a menu when it
//! closes.

use egui::accesskit::Role;
use egui::containers::menu::MenuButton;
use egui::{
    Atom, Id, Key, Modifiers, Popup, PopupAnchor, Response, RichText, SetOpenCommand, Ui, Vec2,
};

use crate::a11y;
use crate::appearance::Look;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::key;
use crate::tokens::{self, color::Palette};

/// A button that opens a menu. `label` is translated text.
pub fn menu_button<R>(
    ui: &mut Ui,
    label: &str,
    icon: Option<Icon>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Response {
    let look = Look::of(ui.ctx());
    let palette = *Palette::of(ui.visuals().dark_mode);
    let mut atoms = Vec::<Atom<'_>>::new();
    if let Some(icon) = icon {
        atoms.push(icon.text(tokens::icon::S, palette.text).into());
    }
    atoms.push(RichText::new(label).into());
    atoms.push(
        Icon::ChevronDown
            .text(tokens::icon::XS, palette.text_secondary)
            .into(),
    );
    let button = egui::Button::new(egui::Atoms::from(atoms))
        .min_size(Vec2::new(look.min_target(), look.control_height()));
    let (response, _) = MenuButton::from_button(button).ui(ui, add_contents);
    // The chevron glyph is decoration: the menu's name is its label.
    let name = label.to_owned();
    a11y::node(&response, |node| {
        node.set_label(name.as_str());
        node.set_role(Role::Button);
    });
    return_focus_on_close(ui, &response, Popup::default_response_id(&response));
    response
}

/// One action in a menu: an optional icon, the action's name and its shortcut, shown at the
/// end of the row and given to assistive technology.
pub fn menu_item(ui: &mut Ui, icon: Option<Icon>, label: &str, shortcut: Option<&str>) -> Response {
    item(ui, icon, label, shortcut, false)
}

/// A destructive action in a menu, in the danger color and with its icon.
pub fn danger_item(ui: &mut Ui, icon: Icon, label: &str, shortcut: Option<&str>) -> Response {
    item(ui, Some(icon), label, shortcut, true)
}

fn item(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    shortcut: Option<&str>,
    danger: bool,
) -> Response {
    let look = Look::of(ui.ctx());
    let palette = *Palette::of(ui.visuals().dark_mode);
    let color = if danger { palette.danger } else { palette.text };
    let mut atoms = Vec::<Atom<'_>>::new();
    if let Some(icon) = icon {
        atoms.push(icon.text(tokens::icon::S, color).into());
    }
    atoms.push(RichText::new(label).color(color).into());
    // A long label wraps rather than widening the menu past a narrow window.
    let mut button = egui::Button::new(egui::Atoms::from(atoms))
        .wrap()
        .frame_when_inactive(false)
        .min_size(Vec2::new(look.min_target(), look.row_height()));
    if let Some(shortcut) = shortcut {
        button = button.shortcut_text(
            RichText::new(shortcut)
                .text_style(Type::Caption.style())
                .color(palette.text_secondary),
        );
    }
    let response = ui.add(button);
    let name = label.to_owned();
    let shortcut = shortcut.map(str::to_owned);
    a11y::node(&response, |node| {
        node.set_role(Role::MenuItem);
        node.set_label(name.as_str());
        if let Some(shortcut) = shortcut {
            node.set_keyboard_shortcut(shortcut);
        }
    });
    response
}

/// Shows a context menu for `response`: on a secondary click, as egui does, and on Shift+F10
/// or the Menu key while `response` has focus (UX-028). Returns whether the menu is open.
pub fn context_menu(ui: &Ui, response: &Response, add_contents: impl FnOnce(&mut Ui)) -> bool {
    let popup_id = Popup::default_response_id(response);
    let keyboard_id = popup_id.with(key!("keyboard"));
    let from_keyboard = response.has_focus()
        && ui.input_mut(|input| {
            input.consume_key(Modifiers::SHIFT, Key::F10)
                || input.consume_key(Modifiers::NONE, Key::Menu)
        });
    if from_keyboard {
        ui.data_mut(|data| data.insert_temp(keyboard_id, true));
    } else if response.secondary_clicked() {
        ui.data_mut(|data| data.insert_temp(keyboard_id, false));
    }
    let opened_by_keyboard = ui
        .data(|data| data.get_temp::<bool>(keyboard_id))
        .unwrap_or(false);
    let mut popup = Popup::context_menu(response);
    if from_keyboard {
        popup = popup.open_memory(Some(SetOpenCommand::Bool(true)));
    }
    if opened_by_keyboard {
        // There is no pointer position to open at: open below the item instead.
        popup = popup.anchor(PopupAnchor::ParentRect(response.rect));
    }
    let open = popup.show(add_contents).is_some();
    return_focus_on_close(ui, response, popup_id);
    open
}

/// Gives focus back to `opener` in the frame after the popup `popup_id` closes, unless the
/// user has already moved focus elsewhere (UX-121).
pub fn return_focus_on_close(ui: &Ui, opener: &Response, popup_id: Id) {
    let was_open_id = popup_id.with(key!("was-open"));
    let open = Popup::is_id_open(ui.ctx(), popup_id);
    let was_open = ui
        .data(|data| data.get_temp::<bool>(was_open_id))
        .unwrap_or(false);
    if was_open && !open {
        let focused = ui.memory(|memory| memory.focused());
        let focus_is_lost = focused.is_none_or(|id| ui.ctx().read_response(id).is_none());
        if focus_is_lost {
            opener.request_focus();
        }
    }
    if was_open != open {
        ui.data_mut(|data| data.insert_temp(was_open_id, open));
    }
}
