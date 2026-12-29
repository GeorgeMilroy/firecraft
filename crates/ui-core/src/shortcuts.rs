//! The shell's keyboard shortcuts (spec 006, section 10). `Mod` is Command on macOS and Ctrl
//! elsewhere, on the web as well.

use crate::keys::{Key, Modifiers, Shortcut};

/// Makes the interface one step larger (UX-068): `Mod` with `+`, or with `=`, the key that types
/// `+` with Shift on an English keyboard.
pub const ZOOM_IN: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::Plus);
pub const ZOOM_IN_SECONDARY: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::Equals);
/// Makes the interface one step smaller.
pub const ZOOM_OUT: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::Minus);
/// Gives the interface its default scale.
pub const ZOOM_RESET: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::Num0);

/// The palette's shortcut: `Mod+K` on every platform.
pub const PALETTE: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::K);

/// Opens or closes the navigator.
pub const TOGGLE_NAVIGATOR: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::B);
/// Opens or closes the inspector.
pub const TOGGLE_INSPECTOR: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::I);
/// Goes to the next and the previous area of the window (UX-390); on the web, where the browser goes
/// to its own bars with `F6`, `Alt+Shift+]` and `Alt+Shift+[`.
pub const NEXT_AREA: Shortcut = Shortcut::new(Modifiers::NONE, Key::F6);
pub const PREVIOUS_AREA: Shortcut = Shortcut::new(Modifiers::SHIFT, Key::F6);
pub const NEXT_AREA_WEB: Shortcut =
    Shortcut::new(Modifiers::ALT.plus(Modifiers::SHIFT), Key::CloseBracket);
pub const PREVIOUS_AREA_WEB: Shortcut =
    Shortcut::new(Modifiers::ALT.plus(Modifiers::SHIFT), Key::OpenBracket);
/// Opens Settings.
pub const SETTINGS: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::Comma);
/// Lists the shortcuts (UX-142).
pub const HELP: Shortcut = Shortcut::new(Modifiers::NONE, Key::F1);
/// Minimizes the window: the desktop app on macOS only (UX-007).
pub const MINIMIZE_WINDOW: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::M);
/// Closes the window, which ends the app: the desktop app on macOS only (UX-007), while no
/// tab claims the key first.
pub const CLOSE_WINDOW: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::W);

/// Opens a tab after the focused one (UX-020); on the web, where the browser keeps `Mod+T`,
/// `Alt+T`.
pub const NEW_TAB: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::T);
pub const NEW_TAB_WEB: Shortcut = Shortcut::new(Modifiers::ALT, Key::T);
/// Closes the focused tab (UX-021); on the web, where the browser keeps `Mod+W`, `Alt+W`.
pub const CLOSE_TAB: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::W);
pub const CLOSE_TAB_WEB: Shortcut = Shortcut::new(Modifiers::ALT, Key::W);
/// The next and the previous tab of the focused pane: Ctrl, also on macOS, as the system's
/// own tab bars have it; on the web `Alt+]` and `Alt+[`.
pub const NEXT_TAB: Shortcut = Shortcut::new(Modifiers::CTRL, Key::Tab);
pub const PREVIOUS_TAB: Shortcut = Shortcut::new(Modifiers::CTRL.plus(Modifiers::SHIFT), Key::Tab);
pub const NEXT_TAB_WEB: Shortcut = Shortcut::new(Modifiers::ALT, Key::CloseBracket);
pub const PREVIOUS_TAB_WEB: Shortcut = Shortcut::new(Modifiers::ALT, Key::OpenBracket);
/// Reopens the tab closed last (UX-308); no default on the web.
pub const REOPEN_CLOSED_TAB: Shortcut =
    Shortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::T);
/// Back and forward in a tab (UX-023): `Alt+Left` and `Alt+Right` on Windows and Linux,
/// `Cmd+[` and `Cmd+]` on macOS; no default on the web.
pub const BACK: Shortcut = Shortcut::new(Modifiers::ALT, Key::ArrowLeft);
pub const FORWARD: Shortcut = Shortcut::new(Modifiers::ALT, Key::ArrowRight);
pub const BACK_MAC: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::OpenBracket);
pub const FORWARD_MAC: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::CloseBracket);
/// Reads again what the view shows; on the web, where the browser reloads the page with
/// `Mod+R`, `Alt+R`.
pub const REFRESH: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::R);
pub const REFRESH_WEB: Shortcut = Shortcut::new(Modifiers::ALT, Key::R);
/// Runs the query that is written.
pub const RUN: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::Enter);
/// Creates something where the focus is; on the web, where the browser keeps `Mod+N`, `Alt+N`.
pub const NEW_ITEM: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::N);
pub const NEW_ITEM_WEB: Shortcut = Shortcut::new(Modifiers::ALT, Key::N);
/// Asks whether to delete what is selected (UX-141).
pub const DELETE: Shortcut = Shortcut::new(Modifiers::NONE, Key::Delete);
/// Copies what is selected, or the query that is written while its builder has the focus outside
/// a text field, where a query can be pasted too (UX-343).
pub const COPY: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::C);
pub const PASTE: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::V);
/// Selects every loaded row.
pub const SELECT_ALL: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::A);
/// Takes a block of cells of a table, with Left as with Right; Shift with any arrow then makes it
/// larger or smaller (UX-105).
pub const TAKE_CELLS: Shortcut = Shortcut::new(Modifiers::SHIFT, Key::ArrowRight);
/// Opens the menu of what has the focus, as the Menu key does.
pub const CONTEXT_MENU: Shortcut = Shortcut::new(Modifiers::SHIFT, Key::F10);
/// Edits what has the focus, and leaves that.
pub const EDIT: Shortcut = Shortcut::new(Modifiers::NONE, Key::F2);
pub const CANCEL: Shortcut = Shortcut::new(Modifiers::NONE, Key::Escape);
/// Shows what a save of the document that is edited changes, and asks (UX-105).
pub const SAVE: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::S);
/// Opens the database picker (CON-114); no default on the web.
pub const DATABASE_PICKER: Shortcut =
    Shortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::P);
/// Opens Go to path (UX-026).
pub const GO_TO_PATH: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::P);
/// Opens Find for what is loaded (UX-108), and goes to the next and the previous match.
pub const FIND: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::F);
pub const NEXT_MATCH: Shortcut = Shortcut::new(Modifiers::NONE, Key::F3);
pub const PREVIOUS_MATCH: Shortcut = Shortcut::new(Modifiers::SHIFT, Key::F3);
/// The same in the field of Find, which is all that a browser is sure to leave.
pub const NEXT_MATCH_WEB: Shortcut = Shortcut::new(Modifiers::NONE, Key::Enter);
pub const PREVIOUS_MATCH_WEB: Shortcut = Shortcut::new(Modifiers::SHIFT, Key::Enter);
/// Copies what is selected as Typed JSON (UX-105).
pub const COPY_JSON: Shortcut = Shortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::C);
pub const COPY_JSON_WEB: Shortcut = Shortcut::new(Modifiers::ALT.plus(Modifiers::SHIFT), Key::C);
/// Shows the focused item over the tab, to be read only (UX-312), the same on the web.
pub const PEEK: Shortcut = Shortcut::new(Modifiers::SHIFT, Key::Space);
/// Focus the next and the previous pane, and move the focused tab to the next pane
/// (UX-310), the same on the web.
pub const FOCUS_NEXT_PANE: Shortcut =
    Shortcut::new(Modifiers::COMMAND.plus(Modifiers::ALT), Key::CloseBracket);
pub const FOCUS_PREVIOUS_PANE: Shortcut =
    Shortcut::new(Modifiers::COMMAND.plus(Modifiers::ALT), Key::OpenBracket);
pub const MOVE_TAB_TO_NEXT_PANE: Shortcut = Shortcut::new(
    Modifiers::COMMAND
        .plus(Modifiers::ALT)
        .plus(Modifiers::SHIFT),
    Key::CloseBracket,
);
/// Splits the focused pane to the right (UX-022), the same on the web.
pub const SPLIT: Shortcut = Shortcut::new(Modifiers::COMMAND, Key::Backslash);

/// The keys of the numbered tabs, `1` to `8` (section 10).
const NUMBERS: [Key; crate::tokens::workspace::NUMBERED_TABS] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
];

/// The modifiers of the tab shortcuts: `Mod` on desktop, `Alt` on the web, where the
/// browser keeps `Mod` with these keys for its own tabs.
const fn tab_modifiers(web: bool) -> Modifiers {
    if web {
        Modifiers::ALT
    } else {
        Modifiers::COMMAND
    }
}

/// Goes to the tab `number`, from 1 to 8, of the focused pane.
#[must_use]
pub fn numbered_tab(number: usize, web: bool) -> Option<Shortcut> {
    let key = number.checked_sub(1).and_then(|at| NUMBERS.get(at))?;
    Some(Shortcut::new(tab_modifiers(web), *key))
}

/// Goes to the last tab of the focused pane.
#[must_use]
pub const fn last_tab(web: bool) -> Shortcut {
    Shortcut::new(tab_modifiers(web), Key::Num9)
}

/// The keys to the next and to the previous area of the window.
#[must_use]
pub const fn areas(web: bool) -> [Shortcut; 2] {
    if web {
        [NEXT_AREA_WEB, PREVIOUS_AREA_WEB]
    } else {
        [NEXT_AREA, PREVIOUS_AREA]
    }
}
