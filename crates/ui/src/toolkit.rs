//! Between the plain values of `firecraft-ui-core` and egui's types: the one place that converts
//! them.

use firecraft_ui_core::app::diagnostics::SystemFamily;
use firecraft_ui_core::keys::{Key, Modifiers, Shortcut};
use firecraft_ui_core::tokens::color::Color;

/// `color` as egui's color type.
#[must_use]
pub const fn color(color: Color) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied_const(color.r(), color.g(), color.b(), color.a())
}

/// An opaque egui `color` as the design system writes one.
#[must_use]
pub const fn plain(color: egui::Color32) -> Color {
    Color::rgb(color.r(), color.g(), color.b())
}

/// `shortcut` as egui's: `Mod` is egui's `COMMAND`.
#[must_use]
pub const fn shortcut(shortcut: Shortcut) -> egui::KeyboardShortcut {
    egui::KeyboardShortcut::new(modifiers(shortcut.modifiers), key(shortcut.key))
}

const fn modifiers(modifiers: Modifiers) -> egui::Modifiers {
    egui::Modifiers {
        alt: modifiers.alt,
        ctrl: modifiers.ctrl,
        shift: modifiers.shift,
        // egui sets it on input alone; its own `COMMAND` leaves it off.
        mac_cmd: false,
        command: modifiers.command,
    }
}

const fn key(key: Key) -> egui::Key {
    match key {
        Key::A => egui::Key::A,
        Key::B => egui::Key::B,
        Key::C => egui::Key::C,
        Key::F => egui::Key::F,
        Key::I => egui::Key::I,
        Key::K => egui::Key::K,
        Key::M => egui::Key::M,
        Key::N => egui::Key::N,
        Key::P => egui::Key::P,
        Key::R => egui::Key::R,
        Key::S => egui::Key::S,
        Key::T => egui::Key::T,
        Key::V => egui::Key::V,
        Key::W => egui::Key::W,
        Key::Comma => egui::Key::Comma,
        Key::Tab => egui::Key::Tab,
        Key::Enter => egui::Key::Enter,
        Key::Escape => egui::Key::Escape,
        Key::Delete => egui::Key::Delete,
        Key::Space => egui::Key::Space,
        Key::Backslash => egui::Key::Backslash,
        Key::CloseBracket => egui::Key::CloseBracket,
        Key::OpenBracket => egui::Key::OpenBracket,
        Key::ArrowLeft => egui::Key::ArrowLeft,
        Key::ArrowRight => egui::Key::ArrowRight,
        Key::Plus => egui::Key::Plus,
        Key::Equals => egui::Key::Equals,
        Key::Minus => egui::Key::Minus,
        Key::Num0 => egui::Key::Num0,
        Key::Num1 => egui::Key::Num1,
        Key::Num2 => egui::Key::Num2,
        Key::Num3 => egui::Key::Num3,
        Key::Num4 => egui::Key::Num4,
        Key::Num5 => egui::Key::Num5,
        Key::Num6 => egui::Key::Num6,
        Key::Num7 => egui::Key::Num7,
        Key::Num8 => egui::Key::Num8,
        Key::Num9 => egui::Key::Num9,
        Key::F1 => egui::Key::F1,
        Key::F2 => egui::Key::F2,
        Key::F3 => egui::Key::F3,
        Key::F6 => egui::Key::F6,
        Key::F10 => egui::Key::F10,
    }
}

/// The operating system's family, as egui reports it.
#[must_use]
pub const fn system_family(system: egui::os::OperatingSystem) -> SystemFamily {
    use egui::os::OperatingSystem;
    match system {
        OperatingSystem::Windows => SystemFamily::Windows,
        OperatingSystem::Mac => SystemFamily::Mac,
        OperatingSystem::Nix => SystemFamily::Nix,
        OperatingSystem::Android => SystemFamily::Android,
        OperatingSystem::IOS => SystemFamily::Ios,
        OperatingSystem::Unknown => SystemFamily::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use egui::gui_zoom::kb_shortcuts;
    use firecraft_testkit::covers;
    use firecraft_ui_core::tokens::color::{self as core, Token};

    use crate::appearance::shortcuts;
    use crate::tokens::color::{DARK, LIGHT, Palette};

    /// The palettes egui draws with are the design system's, token by token.
    #[test]
    fn the_palettes_are_the_design_systems_in_eguis_colors() {
        covers!("UX-062", "UX-064");
        for (drawn, named) in [(&DARK, &core::DARK), (&LIGHT, &core::LIGHT)] {
            for token in Token::ALL.into_iter().chain(Token::CONNECTION) {
                let (drawn, named) = (drawn.get(token), named.get(token));
                assert_eq!(
                    drawn.to_array(),
                    [named.r(), named.g(), named.b(), u8::MAX],
                    "{}",
                    token.name()
                );
            }
            assert_eq!(drawn.shadow.to_array(), [0, 0, 0, named.shadow.a()]);
            assert_eq!(drawn.backdrop.to_array(), [0, 0, 0, named.backdrop.a()]);
        }
        assert_eq!(super::color(core::CLEAR), egui::Color32::TRANSPARENT);
        assert_eq!(Palette::of(true), &DARK);
        assert_eq!(Palette::of(false), &LIGHT);
    }

    /// The zoom keys are the ones egui itself suggests, which the browser and other apps use.
    #[test]
    fn the_zoom_shortcuts_are_the_usual_ones() {
        covers!(UI: "UX-140");
        assert_eq!(shortcuts::ZOOM_IN, kb_shortcuts::ZOOM_IN);
        assert_eq!(
            shortcuts::ZOOM_IN_SECONDARY,
            kb_shortcuts::ZOOM_IN_SECONDARY
        );
        assert_eq!(shortcuts::ZOOM_OUT, kb_shortcuts::ZOOM_OUT);
        assert_eq!(shortcuts::ZOOM_RESET, kb_shortcuts::ZOOM_RESET);
    }
}
