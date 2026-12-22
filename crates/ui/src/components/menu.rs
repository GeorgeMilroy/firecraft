//! Menus (spec 006: "Menu and context menu: lists of actions with shortcuts shown").
//!
//! egui provides the menus, with arrow-key navigation and Escape to close. FireCraft adds what
//! UX-028 and UX-121 need on top: a context menu that also opens from the keyboard (Shift+F10
//! or the Menu key on the focused item), and focus that returns to what opened a menu when it
//! closes.
//!
//! A menu item reserves the icon's place whether it has an icon or not, so the labels of a menu
//! line up, and shows its shortcut at the right edge, formatted for the platform (Ctrl on
//! Windows and Linux, the Command sign on macOS) by egui from a [`KeyboardShortcut`].

use egui::accesskit::Role;
use egui::containers::menu::MenuButton;
use egui::{
    Atom, Id, InnerResponse, Key, KeyboardShortcut, Modifiers, Popup, PopupAnchor, Response,
    RichText, SetOpenCommand, Ui, Vec2,
};

use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::fonts::Type;
use crate::icons::{Icon, IconText as _};
use crate::ident;
use crate::tokens;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;

/// The colors menus draw (UX-064): on the menu's raised surface, and on a hovered item.
pub const INKS: &[Ink] = &[
    BUTTON_TEXT,
    CHEVRON,
    ITEM,
    DANGER_ITEM,
    SHORTCUT,
    DISABLED_ITEM,
];
const MENU: &[Token] = &[Token::Raised, Token::Hover];
const BUTTON_TEXT: Ink = Ink::text(Token::Text, &[Token::Field, Token::Hover]);
const CHEVRON: Ink = Ink::graphic(Token::TextSecondary, &[Token::Field, Token::Hover]);
const ITEM: Ink = Ink::text(Token::Text, MENU);
const DANGER_ITEM: Ink = Ink::text(Token::Danger, MENU);
const SHORTCUT: Ink = Ink::text(Token::TextSecondary, MENU);
const DISABLED_ITEM: Ink = Ink::text(Token::TextMuted, &[Token::Raised]);

/// A button that opens a menu. `label` is translated text. Returns the button's response and,
/// while the menu is open, what `add_contents` returned.
pub fn menu_button<R>(
    ui: &mut Ui,
    label: &str,
    icon: Option<Icon>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    let look = Look::of(ui.ctx());
    let palette = *Palette::of(ui.visuals().dark_mode);
    let mut atoms = Vec::<Atom<'_>>::new();
    if let Some(icon) = icon {
        atoms.push(
            icon.text(tokens::icon::S, BUTTON_TEXT.color(&palette))
                .into(),
        );
    }
    // The label, not the icon, is what gets shorter when the room is short.
    atoms.push(egui::AtomExt::atom_shrink(RichText::new(label), true));
    atoms.push(
        Icon::ChevronDown
            .text(tokens::icon::XS, CHEVRON.color(&palette))
            .into(),
    );
    // A label longer than the room it is given is cut short; its accessible name stays whole.
    let button = egui::Button::new(egui::Atoms::from(atoms))
        .min_size(Vec2::new(look.min_target(), look.control_height()))
        .truncate();
    let (response, inner) = MenuButton::from_button(button).ui(ui, add_contents);
    // The chevron glyph is decoration: the menu's name is its label.
    let name = label.to_owned();
    a11y::node(&response, |node| {
        node.set_label(name.as_str());
        node.set_role(Role::Button);
    });
    return_focus_on_close(ui, &response, Popup::default_response_id(&response));
    InnerResponse::new(inner.map(|inner| inner.inner), response)
}

/// One action in a menu: an optional icon, the action's name, its shortcut, shown at the end of
/// the row and given to assistive technology, and a reason when it is unavailable (UX-083).
#[derive(Clone, Debug)]
#[must_use = "a menu item does nothing until shown"]
pub struct MenuItem {
    label: String,
    icon: Option<Icon>,
    shortcut: Option<KeyboardShortcut>,
    danger: bool,
    disabled: Option<String>,
}

impl MenuItem {
    /// An item named `label`, translated text.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            shortcut: None,
            danger: false,
            disabled: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The shortcut that runs the same action, which the item shows in the platform's form.
    pub fn shortcut(mut self, shortcut: KeyboardShortcut) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    /// A destructive action, drawn in the danger color.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Disables the item and says why (UX-083). `reason` is translated text.
    pub fn disabled(mut self, reason: impl Into<String>) -> Self {
        self.disabled = Some(reason.into());
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let Self {
            label,
            icon,
            shortcut,
            danger,
            disabled,
        } = self;
        let look = Look::of(ui.ctx());
        let palette = *Palette::of(ui.visuals().dark_mode);
        let color = match (disabled.is_some(), danger) {
            (true, _) => DISABLED_ITEM.color(&palette),
            (false, true) => DANGER_ITEM.color(&palette),
            (false, false) => ITEM.color(&palette),
        };
        let size = tokens::icon::S;
        let mut atoms = Vec::<Atom<'_>>::new();
        atoms.push(match icon {
            Some(icon) => icon.text(size, color).into(),
            // The icon's place is kept, so this label lines up with those that have one.
            None => Atom::paint(Vec2::splat(size), |_, _| {}),
        });
        // The label is what wraps: egui would otherwise pick the first text, the icon's glyph.
        atoms.push(egui::AtomExt::atom_shrink(
            RichText::new(label.as_str()).color(color),
            true,
        ));
        let shown = shortcut.map(|shortcut| ui.ctx().format_shortcut(&shortcut));
        // A long label wraps rather than widening the menu past a narrow window; the item
        // takes the menu's whole width, so its shortcut sits at the right edge.
        let mut button = egui::Button::new(egui::Atoms::from(atoms))
            .wrap()
            .frame_when_inactive(crate::preview::forced(ui) != crate::preview::Forced::Natural)
            .min_size(Vec2::new(
                ui.available_width().max(look.min_target()),
                look.row_height(),
            ));
        if let Some(shown) = &shown {
            button = button.shortcut_text(
                RichText::new(shown.as_str())
                    .text_style(Type::Caption.style())
                    .color(SHORTCUT.color(&palette)),
            );
        }
        let response = crate::components::styled(ui, |ui| {
            crate::preview::settle(ui);
            ui.add_enabled(disabled.is_none(), button)
        });
        a11y::node(&response, |node| {
            node.set_role(Role::MenuItem);
            node.set_label(label.as_str());
            if let Some(shown) = &shown {
                node.set_keyboard_shortcut(shown.as_str());
            }
        });
        match disabled {
            Some(reason) => a11y::explain_disabled(ui, &response, &reason),
            None => response,
        }
    }
}

/// Shows a context menu for `response`: on a secondary click, as egui does, and on Shift+F10
/// or the Menu key while `response` has focus (UX-028). Returns whether the menu is open.
pub fn context_menu(ui: &Ui, response: &Response, add_contents: impl FnOnce(&mut Ui)) -> bool {
    let popup_id = Popup::default_response_id(response);
    let keyboard_id = popup_id.with(ident!("keyboard"));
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
/// user has already moved focus elsewhere (UX-121), when the menu was used from the keyboard:
/// opened from its focused control, or with the focus on one of its items. A menu used with the
/// pointer alone leaves nothing focused, as a browser shows no focus ring after a click.
pub fn return_focus_on_close(ui: &Ui, opener: &Response, popup_id: Id) {
    let was_open_id = popup_id.with(ident!("was-open"));
    let keyboard_id = popup_id.with(ident!("used-from-keyboard"));
    let open = Popup::is_id_open(ui.ctx(), popup_id);
    let was_open = ui
        .data(|data| data.get_temp::<bool>(was_open_id))
        .unwrap_or(false);
    let focused = ui.memory(|memory| memory.focused());
    if open {
        let in_menu = focused
            .and_then(|id| ui.ctx().read_response(id))
            .is_some_and(|response| response.layer_id.id == popup_id);
        let from_opener = !was_open && focused == Some(opener.id);
        if in_menu || from_opener {
            ui.data_mut(|data| data.insert_temp(keyboard_id, true));
        } else if !was_open {
            ui.data_mut(|data| data.insert_temp(keyboard_id, false));
        }
    }
    if was_open && !open {
        let from_keyboard = ui
            .data(|data| data.get_temp::<bool>(keyboard_id))
            .unwrap_or(false);
        let focus_is_lost = focused.is_none_or(|id| ui.ctx().read_response(id).is_none());
        if focus_is_lost && from_keyboard {
            opener.request_focus();
        }
    }
    if was_open != open {
        ui.data_mut(|data| data.insert_temp(was_open_id, open));
    }
}
