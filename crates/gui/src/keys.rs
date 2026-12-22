//! The keys every view shares: Tab and Shift+Tab move the focus (UX-121), and Escape
//! puts away a tooltip.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ElementId, IntoElement, KeyBinding, KeyDownEvent, Window, actions, div,
};

use firecraft_i18n::tr;
use firecraft_ui_core::keys::{Key, Shortcut};

use crate::components::{kept_focus, tooltip};

actions!(firecraft, [FocusNext, FocusPrevious]);

/// Binds the keys. Called once, by [`crate::install`].
pub fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
    ]);
}

/// Whether `event` is `shortcut` being pressed, with exactly its modifiers. `command` is Cmd on
/// macOS and Ctrl elsewhere.
#[must_use]
pub fn is(shortcut: Shortcut, event: &KeyDownEvent) -> bool {
    let (wanted, held) = (shortcut.modifiers, event.keystroke.modifiers);
    let mac = cfg!(target_os = "macos");
    let key = event.keystroke.key.as_str();
    let (name, _) = named(shortcut.key);
    // On most keyboards the plus is typed with Shift, and it is reported as the key it is on.
    let plus = shortcut.key == Key::Plus && (key == "+" || (key == "=" && held.shift));
    (key == name || plus)
        && held.alt == wanted.alt
        && (held.shift == wanted.shift || plus)
        && held.control == (wanted.ctrl || (wanted.command && !mac))
        && held.platform == (wanted.command && mac)
}

/// The shortcut as the system writes it, such as Ctrl+B.
#[must_use]
pub fn shown(shortcut: Shortcut) -> String {
    let mac = cfg!(target_os = "macos");
    let held = shortcut.modifiers;
    let mut parts = Vec::new();
    if held.ctrl || (held.command && !mac) {
        parts.push(tr!(context: "key", "Ctrl"));
    }
    if held.alt {
        parts.push(if mac {
            tr!(context: "key", "Option")
        } else {
            tr!(context: "key", "Alt")
        });
    }
    if held.shift {
        parts.push(tr!(context: "key", "Shift"));
    }
    if held.command && mac {
        parts.push(tr!(context: "key", "Cmd"));
    }
    parts.push(named(shortcut.key).1);
    parts.join("+")
}

/// The toolkit's name of a key, and the one people read.
fn named(key: Key) -> (&'static str, String) {
    let same = |name: &'static str| (name, name.to_uppercase());
    match key {
        Key::B => same("b"),
        Key::C => same("c"),
        Key::I => same("i"),
        Key::K => same("k"),
        Key::M => same("m"),
        Key::P => same("p"),
        Key::R => same("r"),
        Key::T => same("t"),
        Key::W => same("w"),
        Key::Comma => same(","),
        Key::Tab => ("tab", tr!(context: "key", "Tab")),
        Key::Backslash => same("\\"),
        Key::CloseBracket => same("]"),
        Key::OpenBracket => same("["),
        Key::ArrowLeft => ("left", tr!(context: "key", "Left")),
        Key::ArrowRight => ("right", tr!(context: "key", "Right")),
        Key::Plus => same("+"),
        Key::Equals => same("="),
        Key::Minus => same("-"),
        Key::Num0 => same("0"),
        Key::Num1 => same("1"),
        Key::Num2 => same("2"),
        Key::Num3 => same("3"),
        Key::Num4 => same("4"),
        Key::Num5 => same("5"),
        Key::Num6 => same("6"),
        Key::Num7 => same("7"),
        Key::Num8 => same("8"),
        Key::Num9 => same("9"),
        Key::F1 => same("f1"),
    }
}

/// The outermost element of a window: `content`, with Tab and Shift+Tab moving the focus through
/// the tab stops, round and round. While nothing has the focus it holds it itself, because keys
/// reach only what lies on the way to the focus.
pub fn root(content: impl IntoElement) -> Root {
    Root {
        content: content.into_any_element(),
    }
}

/// See [`root`].
#[derive(IntoElement)]
pub struct Root {
    content: AnyElement,
}

impl RenderOnce for Root {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = kept_focus(&ElementId::from("root"), false, window, cx);
        if window.focused(cx).is_none() {
            window.focus(&focus, cx);
        }
        div()
            .size_full()
            .track_focus(&focus)
            .capture_key_down(|event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && tooltip::escape(window, cx) {
                    cx.stop_propagation();
                }
            })
            .on_action(|_: &FocusNext, window, cx| {
                tooltip::focus_moves(cx);
                window.focus_next(cx);
            })
            .on_action(|_: &FocusPrevious, window, cx| {
                tooltip::focus_moves(cx);
                window.focus_prev(cx);
            })
            .child(self.content)
    }
}
