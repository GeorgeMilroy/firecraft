//! The keys every view shares: Tab and Shift+Tab move the focus (UX-121), and Escape
//! puts away a tooltip.

use std::cell::Cell;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, DispatchPhase, ElementId, FocusHandle, Global, IntoElement, KeyBinding,
    KeyContext, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, MouseDownEvent, Window, actions,
    canvas, div,
};

use firecraft_i18n::tr;
use firecraft_ui_core::keys::{Key, Shortcut};

use crate::components::button::Pressing;
use crate::components::{button, kept_focus, tooltip};

actions!(firecraft, [FocusNext, FocusPrevious]);

thread_local! {
    /// Whether the keyboard is a Mac's. The interface lives on one thread.
    static MAC: Cell<bool> = const { Cell::new(cfg!(target_os = "macos")) };
}

/// What Tab or Shift+Tab, or going to another area, moved the focus to last, until it was asked for.
#[derive(Default)]
struct Reached(Option<FocusHandle>);

impl Global for Reached {}

/// How often the user pressed a key other than Delete, or the pointer.
#[derive(Default)]
struct Others(u64);

impl Global for Others {}

fn is_another(cx: &mut App) {
    let others = cx.default_global::<Others>();
    others.0 = others.0.wrapping_add(1);
}

/// How often something other than Delete was pressed so far: as long as it stays the same, the next
/// Delete goes on with the last one.
pub(crate) fn others(cx: &App) -> u64 {
    cx.try_global::<Others>().map_or(0, |others| others.0)
}

/// Remembers that the user moved the focus from `before` to where it is now. Nothing was
/// reached where it stays on the only stop there is.
pub(crate) fn reached(before: Option<&FocusHandle>, window: &Window, cx: &mut App) {
    let now = window.focused(cx).filter(|now| before != Some(now));
    button::another_key(cx);
    is_another(cx);
    cx.set_global(Reached(now));
}

/// Whether it was the user who brought the focus to `focus` with Tab, Shift+Tab or going to another
/// area, and not a dialog that gave it back or a window that came to the front again. True once.
pub(crate) fn was_reached(focus: &FocusHandle, cx: &mut App) -> bool {
    cx.default_global::<Reached>().0.take().as_ref() == Some(focus)
}

/// Whether shortcuts are those of a Mac: Cmd where another system has Ctrl. In a browser this is
/// the system the browser runs on, which the build cannot know.
#[must_use]
pub fn is_mac() -> bool {
    MAC.get()
}

/// Takes the shortcuts of a Mac, or those of the other systems, whatever this machine is.
/// [`crate::install`] takes the machine's own; a test says which it is about.
pub fn set_mac(mac: bool) {
    MAC.set(mac);
}

/// Whether Cmd on a Mac, and Ctrl elsewhere, is among `held`.
#[must_use]
pub fn command(held: Modifiers) -> bool {
    if is_mac() {
        held.platform
    } else {
        held.control
    }
}

/// The key context `name`, with the system that a binding can ask for as `os == macos`. The
/// toolkit does not add the system by itself.
#[must_use]
pub fn context(name: &'static str) -> KeyContext {
    let mut context = KeyContext::default();
    context.add(name);
    context.set("os", if is_mac() { "macos" } else { "other" });
    context
}

/// Binds the keys. Called once, by [`crate::install`].
pub fn install(cx: &mut App) {
    set_mac(cx.platform_info().is_mac());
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
    let mac = is_mac();
    let key = event.keystroke.key.as_str();
    let (name, _) = named(shortcut.key);
    // On most keyboards the plus is typed with Shift, and it is reported as the key it is on.
    let plus = shortcut.key == Key::Plus && (key == "+" || (key == "=" && held.shift));
    // With Shift, the toolkit reports the sign that a key then writes, and no Shift.
    let bracket = matches!(
        (shortcut.key, key),
        (Key::CloseBracket, "}") | (Key::OpenBracket, "{")
    );
    let shifted = wanted.shift && bracket;
    (key == name || plus || shifted)
        && held.alt == wanted.alt
        && (held.shift == wanted.shift || plus || shifted)
        && held.control == (wanted.ctrl || (wanted.command && !mac))
        && held.platform == (wanted.command && mac)
}

/// Whether `event` types a sign in the text field that has the focus, though Ctrl and Alt are held:
/// that is how AltGr arrives, and `}` or a grave accent may need it. Such a key is no shortcut
/// there. A browser reports the sign alone, without saying that it is preferred.
#[must_use]
pub fn types(event: &KeyDownEvent, window: &Window) -> bool {
    let held = event.keystroke.modifiers;
    let sign = event.keystroke.key_char.as_ref();
    let composed = held.control && held.alt && sign.is_some_and(|sign| !sign.is_empty());
    (event.prefer_character_input || composed) && is_typing(window)
}

/// Whether a text field has the focus, where these keys change the text.
#[must_use]
pub(crate) fn is_typing(window: &Window) -> bool {
    let focused = window.context_stack();
    focused.iter().any(|context| context.contains("TextField"))
}

/// The shortcut as the system writes it, such as Ctrl+B.
#[must_use]
pub fn shown(shortcut: Shortcut) -> String {
    let mac = is_mac();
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
        Key::A => same("a"),
        Key::B => same("b"),
        Key::C => same("c"),
        Key::F => same("f"),
        Key::I => same("i"),
        Key::K => same("k"),
        Key::M => same("m"),
        Key::N => same("n"),
        Key::P => same("p"),
        Key::R => same("r"),
        Key::S => same("s"),
        Key::T => same("t"),
        Key::V => same("v"),
        Key::W => same("w"),
        Key::Comma => same(","),
        Key::Tab => ("tab", tr!(context: "key", "Tab")),
        Key::Enter => ("enter", tr!(context: "key", "Enter")),
        Key::Escape => ("escape", tr!(context: "key", "Esc")),
        Key::Delete => ("delete", tr!(context: "key", "Delete")),
        Key::Space => ("space", tr!(context: "key", "Space")),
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
        Key::F2 => same("f2"),
        Key::F3 => same("f3"),
        Key::F6 => same("f6"),
        Key::F10 => same("f10"),
    }
}

/// The key that is held and makes a control act once it is let go.
#[derive(Default)]
struct Held {
    key: Option<String>,
    was_active: bool,
}

fn acts(key: &str) -> bool {
    matches!(key, "enter" | "space")
}

impl Held {
    /// Forgets the key when the window goes behind another.
    fn comes_or_goes(&mut self, active: bool) {
        if std::mem::replace(&mut self.was_active, active) && !active {
            self.key = None;
        }
    }

    /// Whether what goes down is meant for this window. A repeat is no press: it is meant for it
    /// only when the key went down here.
    fn press(&mut self, key: &str, repeats: bool) -> bool {
        if repeats && acts(key) {
            return self.key.as_deref() == Some(key);
        }
        self.key = acts(key).then(|| key.to_owned());
        true
    }

    /// Whether letting go of `key` is for what has the focus: Enter or Space that was pressed here,
    /// or another key while neither is held. Of two that are down at once it is the later one that
    /// acts. The toolkit forgets it when it hears that any other key is let go.
    fn let_go(&mut self, key: &str) -> bool {
        self.key.take_if(|held| held == key).is_some() || (!acts(key) && self.key.is_none())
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
        let held = window.use_keyed_state(ElementId::from("root-held"), cx, |_, _| Held::default());
        held.update(cx, |held, _| held.comes_or_goes(window.is_window_active()));
        let lets_go = held.clone();
        div()
            .size_full()
            .track_focus(&focus)
            // Most controls act when Enter or Space is let go, others when it goes down. One that
            // was pressed in another window, or here before another window came to the front, is not
            // meant for what has the focus now, whether it repeats or is let go.
            .capture_key_up(move |event: &KeyUpEvent, _, cx| {
                let key = &event.keystroke.key;
                let is_ours = lets_go.update(cx, |held, _| held.let_go(key));
                if !is_ours {
                    cx.stop_propagation();
                }
            })
            .child(
                canvas(
                    |_, _, _| (),
                    |_, (), window, _| {
                        window.on_mouse_event(|event: &MouseDownEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                button::begins_anew(true, cx);
                                tooltip::pointer(cx);
                                is_another(cx);
                                if event.button == MouseButton::Left {
                                    let event = Pressing::Pointer(event.position);
                                    button::presses(&event, cx);
                                }
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                if !event.is_held {
                    button::begins_anew(false, cx);
                }
                tooltip::key(event, window, cx);
                let key = event.keystroke.key.as_str();
                if key != "delete" && !event.is_held {
                    is_another(cx);
                }
                let mut meant = held.update(cx, |held, _| held.press(key, event.is_held));
                if button::is_press(event) {
                    let moved = button::key_presses(window, cx);
                    // A space in a text is a letter of it.
                    meant &= !moved || (key == "space" && is_typing(window));
                } else if !event.is_held {
                    button::another_key(cx);
                }
                if !meant {
                    cx.stop_propagation();
                    return;
                }
                // The toolkit takes a repeat for a press of whatever has the focus by now, which
                // the press itself may have opened. A text takes repeats.
                if event.is_held && acts(key) && !is_typing(window) {
                    window.prevent_default();
                }
                // Held on, it closes nothing more: what lies under what it closed can hold what the
                // user typed.
                if key == "escape" && (event.is_held || tooltip::escape(window, cx)) {
                    cx.stop_propagation();
                }
            })
            .on_action(|_: &FocusNext, window, cx| {
                tooltip::focus_moves(cx);
                let before = window.focused(cx);
                window.focus_next(cx);
                reached(before.as_ref(), window, cx);
            })
            .on_action(|_: &FocusPrevious, window, cx| {
                tooltip::focus_moves(cx);
                let before = window.focused(cx);
                window.focus_prev(cx);
                reached(before.as_ref(), window, cx);
            })
            .child(self.content)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{KeyDownEvent, Keystroke, Modifiers};

    use firecraft_ui_core::keys::Shortcut;
    use firecraft_ui_core::shortcuts;

    use super::{is, named, set_mac};

    fn pressed(key: &str, modifiers: Modifiers) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke {
                modifiers,
                key: key.to_owned(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        }
    }

    /// Every combination of the modifiers that the toolkit reports.
    fn combinations() -> impl Iterator<Item = Modifiers> {
        (0_u8..16).map(|bits| Modifiers {
            control: bits & 1 != 0,
            alt: bits & 2 != 0,
            shift: bits & 4 != 0,
            platform: bits & 8 != 0,
            function: false,
        })
    }

    /// The modifiers of `shortcut` as the keyboard of a Mac, or of another system, reports them.
    fn own(shortcut: Shortcut, mac: bool) -> Modifiers {
        let held = shortcut.modifiers;
        Modifiers {
            control: held.ctrl || (held.command && !mac),
            alt: held.alt,
            shift: held.shift,
            platform: held.command && mac,
            function: false,
        }
    }

    #[test]
    fn a_shortcut_acts_only_with_its_own_modifiers() {
        firecraft_testkit::covers!(UI: "UX-121");
        for mac in [false, true] {
            set_mac(mac);
            for shortcut in [
                shortcuts::TOGGLE_NAVIGATOR,
                shortcuts::TOGGLE_INSPECTOR,
                shortcuts::PALETTE,
                shortcuts::SETTINGS,
                shortcuts::HELP,
                shortcuts::ZOOM_OUT,
                shortcuts::ZOOM_RESET,
                shortcuts::CLOSE_TAB_WEB,
                shortcuts::PREVIOUS_TAB,
                shortcuts::COPY_JSON,
                shortcuts::BACK,
                shortcuts::CANCEL,
            ] {
                let (key, _) = named(shortcut.key);
                for held in combinations() {
                    assert_eq!(
                        is(shortcut, &pressed(key, held)),
                        held == own(shortcut, mac),
                        "{shortcut:?} with {held:?}, mac: {mac}"
                    );
                }
            }
            // A layout may need Shift for the plus; no other modifier is let through with it.
            let plus = own(shortcuts::ZOOM_IN, mac);
            for held in combinations() {
                let but_shift = Modifiers {
                    shift: false,
                    ..held
                };
                assert_eq!(
                    is(shortcuts::ZOOM_IN, &pressed("+", held)),
                    but_shift == plus,
                    "plus with {held:?}, mac: {mac}"
                );
                assert_eq!(
                    is(shortcuts::ZOOM_IN, &pressed("=", held)),
                    held.shift && but_shift == plus,
                    "the key of the plus with {held:?}, mac: {mac}"
                );
            }
        }
    }
}
