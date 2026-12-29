//! The single-line text field.
//!
//! It takes text from the keyboard, an input method and the clipboard, selects by keyboard and
//! pointer, undoes and redoes, and scrolls sideways to keep the caret in view. A masked field
//! shows dots, tells assistive technology nothing of its value, cannot be copied from, keeps
//! no history of what was in it, and erases its text when it is taken, replaced or dropped
//! (CON-012). Its text has room for all it may hold from the start, so that it never moves and
//! leaves a copy behind. What the toolkit makes cannot be erased: the text of a paste or a key
//! press as it hands it over.
//!
//! Control and format characters are drawn as marks, one for each, so that they can be seen,
//! selected and deleted; the text keeps them as they are (SEC-128).

mod code;
mod places;
mod rows;

use std::cell::Cell;
use std::ops::Range;

use firecraft_i18n::tr;
use firecraft_model::SecretBytes;
use firecraft_model::literal::must_escape;
use firecraft_model::outside::MARK;
use firecraft_model::secret::erase;
use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Div, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId,
    InspectorElementId, KeyBinding, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Role, ShapedLine, SharedString, Style,
    Subscription, TextRun, UTF16Selection, UnderlineStyle, Window, actions, anchored, deferred,
    div, fill, point, px, relative, size,
};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation as _};

use self::code::Code;
pub(crate) use self::code::LONGEST_ROW;
use super::button::{self, Button, Height};
use super::dialog;
use super::form::Label;
use super::popup;
use super::spinner::spinner;
use super::tooltip::{self, Tip, attach};
use super::{Look, Use, is_ringed};
use crate::clipboard;
use crate::icons::{Draw as _, Icon};
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert, inert_lines, spoken};
use crate::theme::Theme;

actions!(
    text_field,
    [
        Backspace,
        Delete,
        DeleteWordBefore,
        DeleteWordAfter,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Undo,
        Redo,
        Cut,
        Copy,
        Paste
    ]
);

/// Puts a text where the cursor is, in place of what is selected.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = firecraft, no_json)]
pub(crate) struct Insert(pub(crate) String);

/// The dot a masked character is drawn as.
const DOT: char = '•';
/// The most dots of a hidden text that are drawn.
const MOST_DOTS: usize = 400;
/// The most characters a field takes, unless it is told otherwise.
const LIMIT: usize = 10_000;
/// The most steps that can be undone.
const STEPS: usize = 200;
/// The most bytes of text that are held for it.
const HELD: usize = 16 * 1_048_576;

/// Binds the keys of text fields. Called once, by [`crate::install`].
pub(crate) fn install(cx: &mut App) {
    const ANY: Option<&str> = Some("TextField");
    const MAC: Option<&str> = Some("TextField && os == macos");
    const OTHER: Option<&str> = Some("TextField && os != macos");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ANY),
        KeyBinding::new("shift-backspace", Backspace, ANY),
        KeyBinding::new("delete", Delete, ANY),
        KeyBinding::new("left", Left, ANY),
        KeyBinding::new("right", Right, ANY),
        KeyBinding::new("shift-left", SelectLeft, ANY),
        KeyBinding::new("shift-right", SelectRight, ANY),
        KeyBinding::new("home", Home, ANY),
        KeyBinding::new("end", End, ANY),
        KeyBinding::new("shift-home", SelectHome, ANY),
        KeyBinding::new("shift-end", SelectEnd, ANY),
        KeyBinding::new("ctrl-left", WordLeft, OTHER),
        KeyBinding::new("ctrl-right", WordRight, OTHER),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, OTHER),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, OTHER),
        KeyBinding::new("ctrl-backspace", DeleteWordBefore, OTHER),
        KeyBinding::new("ctrl-delete", DeleteWordAfter, OTHER),
        KeyBinding::new("ctrl-a", SelectAll, OTHER),
        KeyBinding::new("ctrl-c", Copy, OTHER),
        KeyBinding::new("ctrl-x", Cut, OTHER),
        KeyBinding::new("ctrl-z", Undo, OTHER),
        KeyBinding::new("ctrl-shift-z", Redo, OTHER),
        KeyBinding::new("ctrl-y", Redo, OTHER),
        KeyBinding::new("alt-left", WordLeft, MAC),
        KeyBinding::new("alt-right", WordRight, MAC),
        KeyBinding::new("alt-shift-left", SelectWordLeft, MAC),
        KeyBinding::new("alt-shift-right", SelectWordRight, MAC),
        KeyBinding::new("alt-backspace", DeleteWordBefore, MAC),
        KeyBinding::new("alt-delete", DeleteWordAfter, MAC),
        KeyBinding::new("cmd-left", Home, MAC),
        KeyBinding::new("cmd-right", End, MAC),
        KeyBinding::new("cmd-shift-left", SelectHome, MAC),
        KeyBinding::new("cmd-shift-right", SelectEnd, MAC),
        KeyBinding::new("cmd-a", SelectAll, MAC),
        KeyBinding::new("cmd-c", Copy, MAC),
        KeyBinding::new("cmd-x", Cut, MAC),
        KeyBinding::new("cmd-z", Undo, MAC),
        KeyBinding::new("cmd-shift-z", Redo, MAC),
    ]);
    code::install(cx);
    // In a browser a paste arrives as an event of the page, through `EntityInputHandler::paste`.
    if cfg!(not(target_family = "wasm")) {
        cx.bind_keys([
            KeyBinding::new("ctrl-v", Paste, OTHER),
            KeyBinding::new("cmd-v", Paste, MAC),
        ]);
    }
}

/// What a field tells the view that owns it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The user changed the text.
    Changed,
    /// The user pressed Enter.
    Submitted,
    /// The focus left the field.
    Blurred,
    /// A paste would have made the text longer than the field takes; nothing was changed.
    TooLong,
    /// The text held a line break that the field does not take, as it says itself; nothing was
    /// changed.
    Lines,
    /// The browser refused to copy.
    CopyRefused,
}

/// What a field does with the line breaks of a text that is pasted into it. Nothing here puts
/// another character in place of one, which would give what is typed another meaning without a
/// word: a text is taken, or refused as a whole with the reason (UX-084).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Breaks {
    /// Refuses a text with any, one at its end too, and says this: what is typed names something
    /// or is kept to the letter, and may have been meant with them.
    Refused(SharedString),
    /// Leaves out those at the end, where they mean nothing: a number, a time, or a text that is
    /// looked for. A text with others is refused.
    AtEnd,
    /// Takes them: a text of several lines, or one that is hidden, whose key files have them. A
    /// field that is neither draws a mark for each.
    Kept,
}

impl Breaks {
    /// For the name of something.
    #[must_use]
    pub fn of_name() -> Self {
        Self::Refused(
            tr!(
                "What was pasted holds a line break, which a field of one line cannot show. It \
                 was not taken."
            )
            .into(),
        )
    }

    /// For a text that is a value; `way` says where one with line breaks is written.
    #[must_use]
    pub fn of_text(way: &str) -> Self {
        Self::Refused(
            tr!(
                "What was pasted holds a line break, which a field of one line cannot show. It \
                 was not taken. {way}",
                way = way
            )
            .into(),
        )
    }

    /// For a path or an ID.
    #[must_use]
    pub fn of_path() -> Self {
        Self::Refused(
            tr!(
                "What was pasted holds a line break, which a path or an ID in one line cannot \
                 show. It was not taken."
            )
            .into(),
        )
    }
}

/// The text and the selection at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Moment {
    text: String,
    selected: Range<usize>,
}

/// What kind of change an edit is: changes of one kind in a row are undone together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
    Typed,
    Erased,
    Whole,
}

#[derive(Debug, Default)]
struct History {
    past: Vec<Moment>,
    future: Vec<Moment>,
    last: Option<Edit>,
}

impl History {
    /// Forgets what was first when it holds more steps, or more text, than it keeps.
    fn shorten(&mut self) {
        let size: usize = self.past.iter().map(|moment| moment.text.len()).sum();
        let over = self.past.len() > STEPS || size > HELD;
        if over && self.past.len() > 1 {
            self.past.remove(0);
        }
    }
}

/// See the module documentation.
pub struct TextField {
    focus: FocusHandle,
    label: SharedString,
    label_at: Label,
    placeholder: SharedString,
    hint: SharedString,
    error: Option<SharedString>,
    /// Why the last paste was not taken, until the text is another one.
    refused: Option<SharedString>,
    /// The view draws the error, where there is more room for it.
    error_apart: bool,
    repeats: bool,
    usable: Use,
    icon: Option<Icon>,
    mono: bool,
    compact: bool,
    search: bool,
    /// Several lines of a text with a syntax.
    code: Option<Code>,
    look: Look,
    /// Masked, with the names of the button that reveals the text and hides it again.
    masked: bool,
    reveal: Option<(SharedString, SharedString)>,
    revealed: bool,
    breaks: Breaks,
    limit: usize,

    text: String,
    selected: Range<usize>,
    /// Whether the caret is at the start of the selection.
    reversed: bool,
    /// What an input method is composing.
    marked: Option<Range<usize>>,
    history: History,

    line: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    /// How far the text is scrolled to the left.
    scrolled: f32,
    /// How often the caret was to be brought into view.
    asked: usize,
    /// The row of the caret is to be seen in the next frame, whatever has the focus: another text
    /// was put here.
    shows_caret: bool,
    dragging: bool,
    /// It had the focus before, and nobody asked for it anew.
    was_in: Cell<bool>,
    _focus: [Subscription; 2],
}

impl EventEmitter<Event> for TextField {}

impl TextField {
    /// An empty field. `label` is drawn above it and is its name; `breaks` says what becomes of
    /// the line breaks in what is pasted.
    pub fn new(
        label: impl Into<SharedString>,
        breaks: Breaks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let subscriptions = [
            cx.on_focus(&focus, window, |this, window, cx| {
                // A dialog that gives the focus back, and a window that comes to the front again,
                // leave the caret where the user had it: what is typed on replaces nothing.
                let is_new = !this.was_in.replace(true);
                let goes_there = keys::was_reached(&this.focus, cx) || is_new;
                if goes_there && this.code.is_some() {
                    this.ask_for_caret();
                    cx.notify();
                }
                if goes_there
                    && window.last_input_was_keyboard()
                    && !this.dragging
                    && this.code.is_none()
                {
                    this.selected = 0..this.text.len();
                    this.reversed = false;
                    cx.notify();
                }
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                this.history.last = None;
                this.dragging = false;
                cx.emit(Event::Blurred);
            }),
        ];
        Self {
            focus,
            label: label.into(),
            label_at: Label::default(),
            placeholder: SharedString::default(),
            hint: SharedString::default(),
            error: None,
            refused: None,
            error_apart: false,
            repeats: false,
            usable: Use::default(),
            icon: None,
            mono: false,
            compact: false,
            search: false,
            code: None,
            look: Look::default(),
            masked: false,
            reveal: None,
            revealed: false,
            breaks,
            limit: LIMIT,
            text: String::new(),
            selected: 0..0,
            reversed: false,
            marked: None,
            history: History::default(),
            line: None,
            bounds: None,
            scrolled: 0.0,
            asked: 0,
            shows_caret: false,
            dragging: false,
            was_in: Cell::new(false),
            _focus: subscriptions,
        }
    }

    /// Starts with `text`.
    #[must_use]
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self.forget_places();
        self.selected = self.text.len()..self.text.len();
        self
    }

    /// Does not draw the label. It stays the field's name.
    #[must_use]
    pub fn label_hidden(mut self) -> Self {
        self.label_at = Label::Hidden;
        self
    }

    /// Draws the label beside it, as a row of a form.
    #[must_use]
    pub fn beside(mut self) -> Self {
        self.label_at = Label::Beside;
        self
    }

    /// An example shown while the field is empty.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// What to enter, below the field.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = hint.into();
        self
    }

    /// Data, a path or an ID: drawn in the monospaced family.
    #[must_use]
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// As low as a compact button, for a row of many controls.
    #[must_use]
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// A search: it has the magnifying glass and the role that says so.
    #[must_use]
    pub fn search(mut self) -> Self {
        self.search = true;
        self.icon = Some(Icon::Search);
        self
    }

    /// Enter goes on for as long as it is held, as from match to match. Only for what may be done
    /// any number of times: elsewhere a press of Enter submits once.
    #[must_use]
    pub fn repeats(mut self) -> Self {
        self.repeats = true;
        self
    }

    /// Shows dots in place of the text. With `reveal`, the names of the actions that show the
    /// text and hide it again, a button offers them.
    #[must_use]
    pub fn masked(mut self, reveal: Option<(SharedString, SharedString)>) -> Self {
        self.masked = true;
        self.reveal = reveal;
        self.text = String::with_capacity(self.limit);
        self
    }

    /// Takes at most `limit` characters, or bytes when it is masked or its text has a syntax.
    #[must_use]
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        if self.masked {
            self.text = String::with_capacity(limit);
        }
        self
    }

    /// Draws a state for the gallery.
    #[must_use]
    pub fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }

    /// The text as it is, with every character it holds.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.text
    }

    /// Replaces the text and forgets the history. A masked text is hidden again, and one with a
    /// syntax is shown from its beginning. Emits nothing.
    pub fn set(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        if self.masked {
            self.wipe();
            self.text = String::with_capacity(self.limit);
            let mut given = text.into();
            if given.len() <= self.limit {
                self.text.push_str(&given);
            }
            wipe(&mut given);
        } else {
            self.text = text.into();
        }
        self.forget_places();
        self.shows_caret = self.is_code();
        let at = if self.shows_caret { 0 } else { self.text.len() };
        self.selected = at..at;
        self.reversed = false;
        self.marked = None;
        self.revealed = false;
        self.refused = None;
        self.history = History::default();
        self.scrolled = 0.0;
        self.ask_for_caret();
        cx.notify();
    }

    /// Selects the text from byte `from` to its end; the caret stands there when nothing is after.
    pub fn select_from(&mut self, from: usize, cx: &mut Context<Self>) {
        let from = self.text.floor_char_boundary(from);
        self.selected = from..self.text.len();
        self.reversed = false;
        self.ask_for_caret();
        cx.notify();
    }

    /// Takes the text out and leaves the field empty, with no copy of it in the history.
    pub fn take(&mut self, cx: &mut Context<Self>) -> String {
        let text = std::mem::take(&mut self.text);
        self.set("", cx);
        text
    }

    /// Moves the text of a masked field out as a secret, without a copy, and leaves it empty.
    pub fn take_secret(&mut self, cx: &mut Context<Self>) -> SecretBytes {
        let text = std::mem::take(&mut self.text);
        self.set("", cx);
        SecretBytes::new(text.into_bytes())
    }

    /// Whether the field holds nothing but white space.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn wipe(&mut self) {
        wipe(&mut self.text);
    }

    /// Leaves drawing the error to the view, which has more room for it. The field is marked and
    /// described with it all the same.
    #[must_use]
    pub fn error_apart(mut self) -> Self {
        self.error_apart = true;
        self
    }

    /// Marks the text as one that cannot be accepted, and says why below (UX-129).
    /// Names it anew, where what it is of was renamed.
    pub fn set_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.label = label.into();
        cx.notify();
    }

    pub fn set_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        if error.is_some() && self.error != error {
            // It is about what happened since.
            self.refused = None;
        }
        self.error = error;
        cx.notify();
    }

    pub fn set_usable(&mut self, usable: Use, cx: &mut Context<Self>) {
        if self.usable != usable {
            self.usable = usable;
            cx.notify();
        }
    }

    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        if self.placeholder != text {
            self.placeholder = text;
            cx.notify();
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected = 0..self.text.len();
        self.reversed = false;
        self.ask_for_caret();
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        // Where it has the focus already, nobody is told that it comes, and the text would be
        // taken whole at a later return.
        if !self.focus.is_focused(window) {
            self.was_in.set(false);
        }
        window.focus(&self.focus, cx);
    }

    fn hides(&self) -> bool {
        self.masked && !self.revealed
    }

    fn shown_char(&self, c: char) -> char {
        if self.hides() {
            DOT
        } else if must_escape(c) {
            MARK
        } else {
            c
        }
    }

    /// The text as it is drawn. Of a hidden one no more dots than fit any window, so that a
    /// pasted key costs no more to draw than a password.
    fn shown(&self) -> String {
        let most = if self.hides() { MOST_DOTS } else { usize::MAX };
        self.text
            .chars()
            .take(most)
            .map(|c| self.shown_char(c))
            .collect()
    }

    /// The place in the drawn text of the place `at` in the text.
    fn to_shown(&self, at: usize) -> usize {
        if self.hides() {
            let before = self.text.get(..at).map_or(0, |text| text.chars().count());
            return before.min(MOST_DOTS).saturating_mul(DOT.len_utf8());
        }
        self.text
            .char_indices()
            .take_while(|(index, _)| *index < at)
            .map(|(_, c)| self.shown_char(c).len_utf8())
            .sum()
    }

    /// The place in the text of the place `at` in the drawn text.
    fn place_of_shown(&self, at: usize) -> usize {
        let mut drawn = 0_usize;
        for (index, c) in self.text.char_indices() {
            if drawn >= at {
                return index;
            }
            drawn = drawn.saturating_add(self.shown_char(c).len_utf8());
            if self.hides() && drawn >= MOST_DOTS.saturating_mul(DOT.len_utf8()) {
                break;
            }
        }
        self.text.len()
    }

    fn utf16(&self, at: usize) -> usize {
        self.text
            .get(..at)
            .map_or(0, |text| text.encode_utf16().count())
    }

    fn utf8(&self, at: usize) -> usize {
        let mut units = 0_usize;
        for (index, c) in self.text.char_indices() {
            if units >= at {
                return index;
            }
            units = units.saturating_add(c.len_utf16());
        }
        self.text.len()
    }

    fn range_of_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let start = self.utf8(range.start);
        start..self.utf8(range.end).max(start)
    }

    fn head(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn before(&self, at: usize) -> usize {
        let at = self.within(&(at..at)).start;
        let mut cursor = GraphemeCursor::new(at, self.text.len(), true);
        let before = cursor.prev_boundary(&self.text, 0);
        before.ok().flatten().unwrap_or(0)
    }

    fn after(&self, at: usize) -> usize {
        let at = self.within(&(at..at)).start;
        let mut cursor = GraphemeCursor::new(at, self.text.len(), true);
        let after = cursor.next_boundary(&self.text, 0);
        after.ok().flatten().unwrap_or(self.text.len())
    }

    /// Where the letter that the place `at` is in begins: no caret stands inside of one.
    fn letter_at(&self, at: usize) -> usize {
        let at = self.within(&(at..at)).start;
        let mut cursor = GraphemeCursor::new(at, self.text.len(), true);
        match cursor.is_boundary(&self.text, 0) {
            Ok(false) => self.before(at),
            _ => at,
        }
    }

    /// Where the line that `at` is in begins, and the line. No word goes on in the next line, so
    /// that one is looked for in it alone.
    fn line_around(&self, at: usize) -> (usize, &str) {
        let start = self.line_start(at);
        let line = self.text.get(start..self.line_end(at));
        (start, line.unwrap_or_default())
    }

    /// The start of the word before `at`. In a masked field, which must not tell where its words
    /// are, the start of the text.
    fn word_before(&self, at: usize) -> usize {
        if self.hides() {
            return 0;
        }
        let mut from = at;
        loop {
            let (start, line) = self.line_around(from);
            let words = line.unicode_word_indices();
            let words = words.map(|(index, _)| start.saturating_add(index));
            let before = words.take_while(|index| *index < at).last();
            match (before, start.checked_sub(1)) {
                (Some(before), _) => return before,
                (None, None) => return 0,
                (None, Some(above)) => from = above,
            }
        }
    }

    fn word_after(&self, at: usize) -> usize {
        if self.hides() {
            return self.text.len();
        }
        let mut from = at;
        loop {
            let (start, line) = self.line_around(from);
            let words = line.unicode_word_indices();
            let mut ends =
                words.map(|(index, word)| start.saturating_add(index).saturating_add(word.len()));
            if let Some(end) = ends.find(|end| *end > at) {
                return end;
            }
            let end = start.saturating_add(line.len());
            if end >= self.text.len() {
                return self.text.len();
            }
            from = end.saturating_add(1);
        }
    }

    /// The word around `at`, or what stands between two.
    fn word_around(&self, at: usize) -> Range<usize> {
        let (start, line) = self.line_around(at);
        let end = start.saturating_add(line.len());
        // What ends the line is a part of it here.
        let line = self.text.get(start..end.saturating_add(1)).unwrap_or(line);
        let words = line.split_word_bound_indices().map(|(index, word)| {
            let from = start.saturating_add(index);
            from..from.saturating_add(word.len())
        });
        let mut words = words.filter(|word| word.contains(&at) || word.end == self.text.len());
        words.next().unwrap_or(at..at)
    }

    fn move_to(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected = at..at;
        self.reversed = false;
        self.moved(window, cx);
    }

    fn select_to(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        let anchor = if self.reversed {
            self.selected.end
        } else {
            self.selected.start
        };
        self.reversed = at < anchor;
        self.selected = at.min(anchor)..at.max(anchor);
        self.moved(window, cx);
    }

    fn select(&mut self, range: Range<usize>, window: &Window, cx: &mut Context<Self>) {
        self.selected = range;
        self.reversed = false;
        self.moved(window, cx);
    }

    /// Whatever is done at the caret is seen, also where it changes no place.
    const fn ask_for_caret(&mut self) {
        self.asked = self.asked.wrapping_add(1);
    }

    /// The user moved the caret or selected something, also where that changes nothing.
    fn moved(&mut self, window: &Window, cx: &mut Context<Self>) {
        dialog::was_used(window, cx);
        self.ask_for_caret();
        self.leave_column();
        self.history.last = None;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn moment(&self) -> Moment {
        Moment {
            text: self.text.clone(),
            selected: self.selected.clone(),
        }
    }

    /// `range` as far as the text goes, at the edges of characters: an input method and the
    /// platform may name a place in a text that has changed since.
    fn within(&self, range: &Range<usize>) -> Range<usize> {
        let edge = |at: usize| {
            let mut at = at.min(self.text.len());
            while !self.text.is_char_boundary(at) {
                at = at.saturating_sub(1);
            }
            at
        };
        let start = edge(range.start);
        start..edge(range.end).max(start)
    }

    /// Replaces `range` with `new`, which ends what an input method composes. Returns whether it
    /// did.
    fn edit(
        &mut self,
        range: Range<usize>,
        new: &str,
        kind: Edit,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let range = self.within(&range);
        if !self.usable.is_ready() {
            return false;
        }
        self.ask_for_caret();
        cx.notify();
        if range.is_empty() && new.is_empty() {
            return false;
        }
        dialog::was_used(window, cx);
        let cut = self.text.get(range.clone()).unwrap_or_default();
        let of = |text: &str| {
            if self.masked || self.is_code() {
                text.len()
            } else {
                text.chars().count()
            }
        };
        let (taken, put) = (of(cut), of(new));
        let longer = of(&self.text).saturating_sub(taken).saturating_add(put);
        // One that is too long already can be made shorter.
        if longer > self.limit && put > taken {
            cx.emit(Event::TooLong);
            return false;
        }
        if !self.masked {
            // What an input method composes is one step, from its first character to the last.
            let composing = self.marked.is_some();
            let continues = kind != Edit::Whole && self.history.last == Some(kind);
            if !(composing || continues) {
                let moment = self.moment();
                self.history.past.push(moment);
                self.history.shorten();
            }
            self.history.future.clear();
        }
        self.leave_column();
        self.refused = None;
        self.text.replace_range(range.clone(), new);
        self.keep_places(&range, new.len());
        // Its place is in the text that was.
        self.marked = None;
        let at = range.start.saturating_add(new.len());
        self.selected = at..at;
        self.reversed = false;
        // A space ends a step, so that undoing goes back word by word.
        let ends = kind == Edit::Whole || new.ends_with(char::is_whitespace);
        self.history.last = (!ends).then_some(kind);
        window.notify_text_input_changed(&self.focus);
        cx.emit(Event::Changed);
        cx.notify();
        true
    }

    fn erase(&mut self, to: usize, window: &Window, cx: &mut Context<Self>) {
        dialog::was_used(window, cx);
        let range = if self.selected.is_empty() {
            let at = self.head();
            at.min(to)..at.max(to)
        } else {
            self.selected.clone()
        };
        self.marked = None;
        self.edit(range, "", Edit::Erased, window, cx);
    }

    fn go(&mut self, back: bool, window: &Window, cx: &mut Context<Self>) {
        dialog::was_used(window, cx);
        if !self.usable.is_ready() {
            return;
        }
        let from = if back {
            self.history.past.pop()
        } else {
            self.history.future.pop()
        };
        let Some(moment) = from else { return };
        self.ask_for_caret();
        let now = self.moment();
        if back {
            self.history.future.push(now);
        } else {
            self.history.past.push(now);
        }
        self.refused = None;
        self.text = moment.text;
        self.forget_places();
        self.selected = moment.selected;
        self.reversed = false;
        self.marked = None;
        self.history.last = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(Event::Changed);
        cx.notify();
    }

    fn paste_text(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        dialog::was_used(window, cx);
        if self.refuses(text, cx) {
            return;
        }
        self.marked = None;
        let range = self.selected.clone();
        if self.masked {
            // A key keeps its line breaks, by which the engine says where it is wrong, and no
            // second copy of it is made. One at its end is no part of a key or a passphrase.
            let text = text.trim_end_matches(['\r', '\n']);
            self.edit(range, text, Edit::Whole, window, cx);
        } else {
            self.edit(
                range.clone(),
                &self.taken(range.start, text),
                Edit::Whole,
                window,
                cx,
            );
        }
    }

    /// Copies the selected text. A masked field is never copied from.
    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        if self.masked || self.selected.is_empty() {
            return false;
        }
        let Some(text) = self.text.get(self.selected.clone()) else {
            return false;
        };
        let writing = clipboard::write(text.to_owned(), cx);
        cx.spawn(async move |this, cx| {
            if writing.await.is_err() {
                // The field may be gone by the time the browser answers.
                let _ = this.update(cx, |_, cx| cx.emit(Event::CopyRefused));
            }
        })
        .detach();
        true
    }

    /// Whether `text` is refused for its line breaks, which is said below the field.
    fn refuses(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if !self.usable.is_ready() {
            return false;
        }
        let said = match &self.breaks {
            Breaks::Refused(said) if text.contains(ends_line) => said.clone(),
            Breaks::AtEnd if text.trim_end_matches(ends_line).contains(ends_line) => tr!(
                "What was pasted has several lines, and this field takes one. It was not taken."
            )
            .into(),
            _ => return false,
        };
        self.refused = Some(said);
        cx.emit(Event::Lines);
        cx.notify();
        true
    }

    /// `text`, which was not refused, as this field takes it at the place `at`.
    fn taken(&self, at: usize, text: &str) -> String {
        if self.code.is_some() {
            self.taken_in_lines(at, text)
        } else if self.breaks == Breaks::AtEnd {
            text.trim_end_matches(ends_line).to_owned()
        } else {
            text.to_owned()
        }
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        if self.code.is_some() {
            return self.letter_at(self.place_in_lines(position));
        }
        let (Some(bounds), Some(line)) = (&self.bounds, &self.line) else {
            return 0;
        };
        if self.text.is_empty() {
            return 0;
        }
        let x = f32::from(position.x) - f32::from(bounds.left()) + self.scrolled;
        self.place_of_shown(line.closest_index_for_x(px(x)))
    }

    fn pointer_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        button::taken_by(cx.entity().downgrade().into(), false, cx);
        self.dragging = true;
        window.focus(&self.focus, cx);
        window.request_virtual_keyboard();
        let at = self.index_at(event.position);
        match event.click_count {
            2 if !self.hides() => self.select(self.word_around(at), window, cx),
            3 if self.code.is_some() => {
                self.select(self.line_start(at)..self.line_end(at), window, cx);
            }
            count if count >= 2 => self.select(0..self.text.len(), window, cx),
            _ if event.modifiers.shift => self.select_to(at, window, cx),
            _ => self.move_to(at, window, cx),
        }
    }
}

impl Drop for TextField {
    fn drop(&mut self) {
        if self.masked {
            self.wipe();
        }
    }
}

/// Erases `text` and leaves it empty.
fn wipe(text: &mut String) {
    let mut bytes = std::mem::take(text).into_bytes();
    erase(&mut bytes);
}

/// Whether a line ends at `character`, by the rules of Unicode.
const fn ends_line(character: char) -> bool {
    matches!(
        character,
        '\n' | '\u{b}' | '\u{c}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// A line below a control: an error with its icon, or a hint.
pub(crate) fn message(text: &SharedString, error: bool, theme: &Theme) -> Div {
    let c = &theme.colors;
    let ink = if error { c.danger } else { c.text_muted };
    div()
        .flex()
        .items_start()
        .gap(theme.space.xs)
        .pt(theme.space.xs)
        .max_w_full()
        .typeset(Type::Caption, theme)
        .text_color(ink)
        .when(error, |el| {
            el.child(
                div()
                    .pt(theme.space.xxs)
                    .child(Icon::CircleAlert.draw(theme.icon_xs, ink)),
            )
        })
        .child(div().min_w_0().child(inert_lines(text)))
}

/// The label above a field or a select.
pub(crate) fn label(text: &SharedString, theme: &Theme) -> Div {
    div()
        .pb(theme.space.xs)
        .typeset(Type::Button, theme)
        .text_color(theme.colors.text)
        .child(inert(text))
}

/// The box a field and a select are drawn as.
pub(crate) fn frame(
    el: Div,
    usable: &Use,
    invalid: bool,
    focused: bool,
    look: Look,
    theme: &Theme,
) -> Div {
    let c = theme.colors;
    let disabled = matches!(usable, Use::Disabled(_));
    let edge = if disabled {
        c.border
    } else if invalid {
        c.danger
    } else if focused || look == Look::Focused {
        c.accent
    } else if look == Look::Hovered {
        c.text_muted
    } else {
        c.border_strong
    };
    el.relative()
        .flex()
        .items_center()
        .w_full()
        .h(theme.control)
        .rounded(theme.radius_control)
        .bg(if disabled { c.surface } else { c.field })
        .border(theme.hairline)
        .border_color(edge)
        .when(
            usable.is_ready() && !invalid && !focused && look == Look::Live,
            |el| el.hover(move |style| style.border_color(c.text_muted)),
        )
}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if self.masked {
            // An input method must not learn a secret from the field around it.
            return None;
        }
        let range = self.range_of_utf16(&range);
        actual.replace(self.utf16(range.start)..self.utf16(range.end));
        self.text.get(range).map(str::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16(self.selected.start)..self.utf16(self.selected.end),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.range_of_utf16(&range);
        self.select(range, window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|range| self.utf16(range.start)..self.utf16(range.end))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.history.last = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut text) = item.text() {
            self.paste_text(&text, window, cx);
            wipe(&mut text);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuses(new, cx) {
            return;
        }
        let range = range
            .map(|range| self.range_of_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selected.clone());
        let kind = if range.is_empty() {
            Edit::Typed
        } else {
            Edit::Whole
        };
        let tab = self.code.is_some() && new.contains('\t');
        let mut line = if tab || new.contains(ends_line) {
            self.taken(self.within(&range).start, new)
        } else {
            new.to_owned()
        };
        let kind = if new.is_empty() { Edit::Erased } else { kind };
        self.edit(range, &line, kind, window, cx);
        if self.masked {
            wipe(&mut line);
        }
        self.marked = None;
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        select: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuses(new, cx) {
            return;
        }
        let range = range
            .map(|range| self.range_of_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selected.clone());
        let range = self.within(&range);
        let line = self.taken(range.start, new);
        let start = range.start;
        if !self.edit(range, &line, Edit::Whole, window, cx) {
            return;
        }
        let end = start.saturating_add(line.len());
        self.marked = (!line.is_empty()).then_some(start..end);
        if let Some(select) = select {
            let base = self.utf16(start);
            let last = self.utf16(end);
            let inside = |at: usize| base.saturating_add(at).min(last);
            self.selected = self.range_of_utf16(&(inside(select.start)..inside(select.end)));
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_of_utf16(&range);
        if let Some(high) = self.code_line_height() {
            let (down, along) = self.point_of(range.start)?;
            let x = f32::from(bounds.left()) + along - self.scrolled;
            let y = f32::from(bounds.top()) + down;
            return Some(Bounds::new(
                point(px(x), px(y)),
                size(Pixels::ZERO, px(high)),
            ));
        }
        let line = self.line.as_ref()?;
        let x = |at: usize| {
            let along = f32::from(line.x_for_index(self.to_shown(at)));
            px(f32::from(bounds.left()) + along - self.scrolled)
        };
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.utf16(self.index_at(at)))
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.usable.is_ready()
    }
}

/// The text of a field, with its selection and its caret.
struct Line(Entity<TextField>);

struct Prepared {
    line: ShapedLine,
    caret: PaintQuad,
    selection: Option<PaintQuad>,
    scrolled: f32,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepared>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Prepared> {
        let theme = Theme::of(cx);
        let field = self.0.read(cx);
        let style = window.text_style();
        let empty = field.text.is_empty();
        let color = if empty {
            theme.colors.text_muted.into()
        } else {
            style.color
        };
        let run = |len: usize, marked: bool| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: marked.then_some(UnderlineStyle {
                color: Some(style.color),
                thickness: theme.hairline,
                wavy: false,
            }),
            strikethrough: None,
        };
        let shown = if empty {
            inert(&field.placeholder)
        } else {
            SharedString::from(field.shown())
        };
        let marked = field
            .marked
            .as_ref()
            .filter(|_| !empty)
            .map_or(0..0, |range| {
                field.to_shown(range.start)..field.to_shown(range.end)
            });
        let runs: Vec<TextRun> = [
            run(marked.start, false),
            run(marked.len(), true),
            run(shown.len().saturating_sub(marked.end), false),
        ]
        .into_iter()
        .filter(|run| run.len > 0)
        .collect();
        let line = window.text_system().shape_line(
            shown,
            style.font_size.to_pixels(window.rem_size()),
            &runs,
            None,
        );
        let along = |at: usize| {
            if empty {
                0.0
            } else {
                f32::from(line.x_for_index(field.to_shown(at)))
            }
        };
        let width = f32::from(bounds.size.width);
        let caret_width = f32::from(theme.mark);
        let head = along(field.head());
        let most = if empty {
            0.0
        } else {
            (f32::from(line.width) + caret_width - width).max(0.0)
        };
        let scrolled = field
            .scrolled
            .min(head)
            .max(head + caret_width - width)
            .clamp(0.0, most);
        let x = |at: usize| px(f32::from(bounds.left()) + along(at) - scrolled);
        let caret = fill(
            Bounds::new(
                point(x(field.head()), bounds.top()),
                size(theme.mark, bounds.size.height),
            ),
            theme.colors.accent,
        );
        let selection = (!field.selected.is_empty()).then(|| {
            fill(
                Bounds::from_corners(
                    point(x(field.selected.start), bounds.top()),
                    point(x(field.selected.end), bounds.bottom()),
                ),
                theme.colors.wash,
            )
        });
        Some(Prepared {
            line,
            caret,
            selection,
            scrolled,
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        prepared: &mut Option<Prepared>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(prepared) = prepared.take() else {
            return;
        };
        let field = self.0.read(cx);
        let focus = field.focus.clone();
        let focused = focus.is_focused(window) || field.look == Look::Focused;
        let ready = field.usable.is_ready();
        if ready {
            window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        }
        if field_is_dragged(&self.0, cx) {
            follow_pointer(&self.0, window);
        }
        if let Some(selection) = prepared.selection.filter(|_| focused) {
            window.paint_quad(selection);
        }
        let origin = point(
            px(f32::from(bounds.left()) - prepared.scrolled),
            bounds.top(),
        );
        // A glyph that cannot be drawn is left out; the text itself is not touched.
        let _ = prepared.line.paint(
            origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
        if focused && ready {
            window.paint_quad(prepared.caret);
        }
        self.0.update(cx, |field, _| {
            field.line = Some(prepared.line);
            field.bounds = Some(bounds);
            field.scrolled = prepared.scrolled;
        });
    }
}

fn field_is_dragged(field: &Entity<TextField>, cx: &App) -> bool {
    field.read(cx).dragging
}

/// Selects up to the pointer wherever it goes, and stops when the button is released.
fn follow_pointer(field: &Entity<TextField>, window: &mut Window) {
    let moved = field.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase.bubble() && event.dragging() {
            moved.update(cx, |field, cx| {
                let at = field.index_at(event.position);
                if field.dragging && at != field.head() {
                    field.select_to(at, window, cx);
                }
            });
        }
    });
    let released = field.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() {
            released.update(cx, |field, _| field.dragging = false);
        }
    });
}

impl TextField {
    /// Why a paste was not taken, over what is below the field: one that stands in such a row or
    /// in a bar has no room of its own for it.
    fn refusal(&self, theme: &Theme) -> Option<impl IntoElement + use<>> {
        let said = self.refused.as_ref().filter(|_| self.is_low())?;
        let panel = popup::panel(theme)
            .max_w(px(theme.widths.menu))
            .px(theme.space.s)
            .pb(theme.space.xs)
            .child(message(said, true, theme));
        let over = anchored()
            .snap_to_window_with_margin(theme.space.s)
            .child(panel);
        Some(
            div()
                .absolute()
                .left_0()
                .top_full()
                .child(deferred(over).with_priority(popup::MENU)),
        )
    }

    /// Whether it stands in a bar, or in a row that says elsewhere what is wrong.
    const fn is_low(&self) -> bool {
        self.search || self.error_apart
    }

    /// The start or the end of the line of the caret, which of one line is that of the text.
    fn line_edge(&self, start: bool) -> usize {
        match (self.code.is_some(), start) {
            (true, true) => self.line_start(self.head()),
            (true, false) => self.line_end(self.head()),
            (false, true) => 0,
            (false, false) => self.text.len(),
        }
    }

    fn with_actions(el: gpui::Stateful<Div>, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        el.on_action(cx.listener(|this, _: &Left, window, cx| {
            let at = if this.selected.is_empty() {
                this.before(this.head())
            } else {
                this.selected.start
            };
            this.move_to(at, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Right, window, cx| {
            let at = if this.selected.is_empty() {
                this.after(this.head())
            } else {
                this.selected.end
            };
            this.move_to(at, window, cx);
        }))
        .on_action(cx.listener(|this, _: &WordLeft, window, cx| {
            this.move_to(this.word_before(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &WordRight, window, cx| {
            this.move_to(this.word_after(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectLeft, window, cx| {
            this.select_to(this.before(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectRight, window, cx| {
            this.select_to(this.after(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectWordLeft, window, cx| {
            this.select_to(this.word_before(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectWordRight, window, cx| {
            this.select_to(this.word_after(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &Home, window, cx| {
            this.move_to(this.line_edge(true), window, cx);
        }))
        .on_action(cx.listener(|this, _: &End, window, cx| {
            this.move_to(this.line_edge(false), window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectHome, window, cx| {
            this.select_to(this.line_edge(true), window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectEnd, window, cx| {
            this.select_to(this.line_edge(false), window, cx);
        }))
        .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
            this.select(0..this.text.len(), window, cx);
        }))
        .on_action(cx.listener(|this, _: &Backspace, window, cx| {
            this.erase(this.before(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &Delete, window, cx| {
            this.erase(this.after(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &DeleteWordBefore, window, cx| {
            this.erase(this.word_before(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &DeleteWordAfter, window, cx| {
            this.erase(this.word_after(this.head()), window, cx);
        }))
        .on_action(cx.listener(|this, _: &Undo, window, cx| this.go(true, window, cx)))
        .on_action(cx.listener(|this, _: &Redo, window, cx| this.go(false, window, cx)))
        .on_action(cx.listener(|this, _: &Copy, window, cx| {
            dialog::was_used(window, cx);
            this.copy(cx);
        }))
        .on_action(cx.listener(|this, _: &Cut, window, cx| {
            dialog::was_used(window, cx);
            if this.usable.is_ready() && this.copy(cx) {
                this.edit(this.selected.clone(), "", Edit::Whole, window, cx);
            }
        }))
        .on_action(cx.listener(|this, Insert(text): &Insert, window, cx| {
            this.paste_text(text, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Paste, window, cx| {
            // Also with no text on the clipboard.
            dialog::was_used(window, cx);
            if let Some(mut text) = clipboard::read(cx) {
                this.paste_text(&text, window, cx);
                wipe(&mut text);
            }
        }))
    }

    fn reveal_button(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Button> {
        let (show, hide) = self.reveal.clone()?;
        let (icon, name) = if self.revealed {
            (Icon::EyeOff, hide)
        } else {
            (Icon::Eye, show)
        };
        let _ = theme;
        Some(
            Button::icon_only("reveal", icon, name)
                .height(Height::Compact)
                .usable(self.usable.clone())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.revealed = !this.revealed;
                    cx.notify();
                })),
        )
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let focused = self.focus.is_focused(window);
        let error = self.refused.as_ref().or(self.error.as_ref());
        let invalid = error.is_some();
        let disabled = matches!(self.usable, Use::Disabled(_));
        let below = error
            .cloned()
            .or_else(|| (!self.hint.is_empty()).then(|| self.hint.clone()));
        let here = self.hint_here();
        let description = self.usable.reason().or_else(|| below.clone()).or(here);
        let role = if self.masked {
            Role::PasswordInput
        } else if self.code.is_some() {
            Role::MultilineTextInput
        } else if self.search {
            Role::SearchInput
        } else {
            Role::TextInput
        };
        let ringed = is_ringed(&self.focus, self.look, window);
        let input = div()
            .id("input")
            .semantics(
                role,
                spoken(&self.label),
                States {
                    invalid,
                    ..self.usable.states()
                },
            )
            .when(!self.masked, |el| match self.told(window) {
                Some(told) => el.valued_lines(told),
                None if self.code.is_some() => el,
                None => el.valued(self.text.clone()),
            })
            .when(!self.placeholder.is_empty(), |el| {
                el.with_placeholder(self.placeholder.clone())
            })
            .when_some(description, |el, text| el.described(text))
            .key_context({
                let mut context = keys::context("TextField");
                if self.code.is_some() {
                    context.add("CodeField");
                }
                context
            })
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(theme.space.s)
            .px(if self.compact {
                theme.space.s
            } else {
                theme.space.m
            })
            .cursor(if disabled {
                CursorStyle::Arrow
            } else {
                CursorStyle::IBeam
            })
            .typeset(
                match (self.mono, self.compact) {
                    (true, false) => Type::Mono,
                    (true, true) => Type::MonoSmall,
                    (false, _) => Type::Small,
                },
                &theme,
            )
            .text_color(if disabled { c.text_muted } else { c.text })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pointer_down))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter"
                    && super::is_plain(event)
                    && this.marked.is_none()
                    && this.usable.is_ready()
                {
                    cx.stop_propagation();
                    if this.code.is_some() {
                        this.begin_line(window, cx);
                    } else if this.repeats || !event.is_held {
                        // A key that is held was pressed for something else, maybe in another
                        // window: it answers no question.
                        cx.emit(Event::Submitted);
                    }
                }
            }))
            .children(self.icon.map(|icon| icon.draw(theme.icon_s, c.text_muted)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(if self.code.is_some() {
                        code::Lines(cx.entity()).into_any_element()
                    } else {
                        Line(cx.entity()).into_any_element()
                    }),
            )
            .when(self.usable == Use::Busy, |el| {
                el.child(spinner("busy", theme.icon_s, c.text_muted.into(), &theme))
            });
        let input = Self::with_actions(input, cx);
        let input = if self.code.is_some() {
            Self::with_code_actions(input, cx).py(theme.space.xs)
        } else {
            input
        };
        let tip = self.usable.reason().map(Tip::new);
        let tipped =
            ringed && self.look == Look::Live && tip.is_some() && tooltip::on_focus(window, cx);
        let input = attach(input, tip, tipped, &theme);
        let apart = if self.refused.is_some() {
            self.is_low()
        } else {
            invalid && self.error_apart
        };
        let reveal = self.reveal_button(&theme, cx);
        // The edge in the accent color is the focus of a field, whether the pointer or the
        // keyboard brought it; the ring comes on top of it with the keyboard.
        let frame = frame(div(), &self.usable, invalid, focused, self.look, &theme)
            .when(self.compact, |el| el.h(theme.control_compact))
            .when(self.code.is_some(), gpui::Styled::h_auto)
            .child(input)
            .children(reveal.map(|button| div().pr(theme.space.xs).child(button)))
            .when(ringed, |el| {
                el.child(if self.code.is_some() {
                    // The caret is what is kept in view.
                    super::still_ring(&theme, theme.radius_control)
                } else {
                    super::ring(&theme, theme.radius_control)
                })
            })
            .children(self.refusal(&theme).filter(|_| focused));
        self.label_at.within(&theme, window).place(
            div().id(ElementId::from(("field", cx.entity_id()))),
            &self.label,
            div().child(frame).children(
                below
                    .filter(|_| !apart)
                    .map(|text| message(&text, invalid, &theme)),
            ),
            &theme,
        )
    }
}
