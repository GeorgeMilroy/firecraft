//! Text that can be selected and copied, though it is no field: an error with its code, IDs and
//! paths, a license, the diagnostics.
//!
//! The text is one tab stop however many parts it has, and the selection goes across them. What
//! is copied is what is drawn: a hidden character is copied as the mark that stands for it. While
//! the text has the focus, Select all, Copy, the arrows with Shift and, once something is
//! selected, Escape are its own; every other key goes on to whatever the text lies in, so that a
//! list keeps its keys. Nothing that takes a secret is drawn with it.

use std::ops::Range;

use firecraft_i18n::tr;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, CursorStyle, ElementId, Entity, FocusHandle, HighlightStyle, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba, Role,
    SharedString, StyledText, TextLayout, Window, canvas, div, point, px,
};
use unicode_segmentation::UnicodeSegmentation as _;

use super::button::{Button, Height, Kind};
use super::{Look, focus_of, is_ringed, ring};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::{
    Led, SHOWN_CHARACTERS, Type, Typeset as _, cleaned_lines, cleaned_pieces, inert_lines,
};
use crate::theme::Theme;
use crate::{clipboard, keys};

/// A part of the text, drawn as one block.
#[derive(Clone)]
pub struct Part {
    text: SharedString,
    /// What the text is, which a copy of several parts says before it.
    name: Option<SharedString>,
    /// The line of the part before it goes on in it.
    goes_on: bool,
    step: Type,
    color: Rgba,
}

impl Part {
    /// A text of no more than [`SHOWN_CHARACTERS`]: a longer one is cut.
    #[must_use]
    pub fn new(text: &str, step: Type, color: Rgba) -> Self {
        Self {
            text: cleaned_lines(text),
            name: None,
            goes_on: false,
            step,
            color,
        }
    }

    /// Says what the text is.
    #[must_use]
    pub fn named(self, name: &str) -> Self {
        Self {
            name: Some(cleaned_lines(name)),
            ..self
        }
    }

    /// All of a text, however long: whole lines are together in a part as long as they fit.
    #[must_use]
    pub fn all_of(text: &str, step: Type, color: Rgba) -> Vec<Self> {
        let mut blocks: Vec<String> = Vec::new();
        let mut length = 0_usize;
        for line in text.split('\n').map(|line| line.trim_end_matches('\r')) {
            let more = line.chars().count().saturating_add(1);
            match blocks.last_mut() {
                Some(block) if length.saturating_add(more) <= SHOWN_CHARACTERS => {
                    block.push('\n');
                    block.push_str(line);
                    length = length.saturating_add(more);
                }
                _ => {
                    blocks.push(line.to_owned());
                    length = more;
                }
            }
        }
        blocks
            .iter()
            .flat_map(|block| {
                // Only a single line can be longer.
                let pieces = if block.chars().count() > SHOWN_CHARACTERS {
                    cleaned_pieces(block)
                } else {
                    vec![cleaned_lines(block)]
                };
                pieces.into_iter().enumerate().map(|(at, text)| Self {
                    text,
                    name: None,
                    goes_on: at > 0,
                    step,
                    color,
                })
            })
            .collect()
    }
}

/// A place in the text: the part, and the byte in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    part: usize,
    byte: usize,
}

/// What is selected, from frame to frame. It holds what is on the screen: it has no `Debug`.
#[derive(Default)]
struct Held {
    parts: Vec<Part>,
    /// Where the parts were drawn.
    layouts: Vec<TextLayout>,
    from: Place,
    /// The end that moves.
    head: Place,
    dragging: bool,
}

impl Held {
    /// Takes the parts as they are now. Another text has nothing selected.
    fn take(&mut self, parts: &[Part], layouts: Vec<TextLayout>) {
        let same = self.parts.len() == parts.len()
            && self
                .parts
                .iter()
                .zip(parts)
                .all(|(one, other)| one.text == other.text);
        if !same {
            (self.from, self.head) = (Place::default(), Place::default());
            self.dragging = false;
        }
        self.parts = parts.to_vec();
        self.layouts = layouts;
    }

    fn text(&self, part: usize) -> &str {
        self.parts.get(part).map_or("", |part| &part.text)
    }

    fn start_and_end(&self) -> (Place, Place) {
        (self.from.min(self.head), self.from.max(self.head))
    }

    fn is_empty(&self) -> bool {
        self.from == self.head
    }

    fn end(&self) -> Place {
        let part = self.parts.len().saturating_sub(1);
        Place {
            part,
            byte: self.text(part).len(),
        }
    }

    /// What of `part` is selected.
    fn within(&self, part: usize) -> Range<usize> {
        let (start, end) = self.start_and_end();
        let length = self.text(part).len();
        if part < start.part || part > end.part {
            return 0..0;
        }
        let from = if part == start.part { start.byte } else { 0 };
        let to = if part == end.part { end.byte } else { length };
        from..to
    }

    /// What a copy writes: the selected text, and where it goes over several parts the name of
    /// each before it.
    fn copied(&self) -> String {
        let (start, end) = self.start_and_end();
        let several = start.part != end.part;
        let mut copied = String::new();
        for (at, part) in self.parts.iter().enumerate() {
            let range = self.within(at);
            if at < start.part || at > end.part || (range.is_empty() && several) {
                continue;
            }
            if !copied.is_empty() && !part.goes_on {
                copied.push('\n');
            }
            let text = part.text.get(range).unwrap_or_default();
            match &part.name {
                Some(name) if several => {
                    copied.push_str(&tr!("{name}: {value}", name = name, value = text));
                }
                _ => copied.push_str(text),
            }
        }
        copied
    }

    /// The place under `position`, or the one nearest to it.
    fn at(&self, position: Point<Pixels>) -> Place {
        let mut found = Place::default();
        for (part, layout) in self.layouts.iter().enumerate() {
            if part > 0 && position.y < layout.bounds().top() {
                break;
            }
            let (Ok(byte) | Err(byte)) = layout.index_for_position(position);
            found = self.drawn_at(part, byte);
        }
        found
    }

    /// The place whose letter is drawn at `byte` of what is drawn of `part`.
    fn drawn_at(&self, part: usize, byte: usize) -> Place {
        self.on_a_boundary(part, Led::new(self.text(part)).back(byte))
    }

    fn on_a_boundary(&self, part: usize, byte: usize) -> Place {
        let text = self.text(part);
        let mut byte = byte.min(text.len());
        while !text.is_char_boundary(byte) {
            byte = byte.saturating_sub(1);
        }
        Place { part, byte }
    }

    fn before(&self, place: Place) -> Place {
        let before = self.text(place.part).get(..place.byte).unwrap_or_default();
        match before.grapheme_indices(true).next_back() {
            Some((byte, _)) => Place { byte, ..place },
            None if place.part > 0 => {
                let part = place.part.saturating_sub(1);
                let byte = self.text(part).len();
                Place { part, byte }
            }
            None => place,
        }
    }

    fn after(&self, place: Place) -> Place {
        let after = self.text(place.part).get(place.byte..).unwrap_or_default();
        match after.graphemes(true).next() {
            Some(next) => Place {
                byte: place.byte.saturating_add(next.len()),
                ..place
            },
            None if place.part < self.end().part => Place {
                part: place.part.saturating_add(1),
                byte: 0,
            },
            None => place,
        }
    }

    /// One line up or down, as it is drawn.
    fn beyond(&self, place: Place, down: bool) -> Place {
        let edge = if down { self.end() } else { Place::default() };
        let Some(layout) = self.layouts.get(place.part) else {
            return edge;
        };
        let Some(at) = layout.position_for_index(Led::new(self.text(place.part)).at(place.byte))
        else {
            return edge;
        };
        let line = f32::from(layout.line_height());
        let middle = f32::from(at.y) + line / 2.0;
        let y = if down { middle + line } else { middle - line };
        let bounds = layout.bounds();
        if y > f32::from(bounds.top()) && y < f32::from(bounds.bottom()) {
            let (Ok(byte) | Err(byte)) = layout.index_for_position(point(at.x, px(y)));
            return self.drawn_at(place.part, byte);
        }
        let next = if down {
            place.part.checked_add(1)
        } else {
            place.part.checked_sub(1)
        };
        let Some((part, layout)) =
            next.and_then(|part| self.layouts.get(part).map(|layout| (part, layout)))
        else {
            return edge;
        };
        let bounds = layout.bounds();
        let half = f32::from(layout.line_height()) / 2.0;
        let y = if down {
            f32::from(bounds.top()) + half
        } else {
            f32::from(bounds.bottom()) - half
        };
        let (Ok(byte) | Err(byte)) = layout.index_for_position(point(at.x, px(y)));
        self.drawn_at(part, byte)
    }

    /// Where the end that moves goes with `key`, with Shift.
    fn moved(&self, key: &str) -> Option<Place> {
        let head = self.head;
        Some(match key {
            "left" => self.before(head),
            "right" => self.after(head),
            "up" => self.beyond(head, false),
            "down" => self.beyond(head, true),
            "home" => Place::default(),
            "end" => self.end(),
            _ => return None,
        })
    }

    /// The word at `place`.
    fn word(&self, place: Place) -> (Place, Place) {
        let text = self.text(place.part);
        let word = text
            .split_word_bound_indices()
            .map(|(byte, word)| byte..byte.saturating_add(word.len()))
            .find(|word| word.contains(&place.byte) || word.end == text.len());
        let word = word.unwrap_or(place.byte..place.byte);
        let at = |byte| Place { byte, ..place };
        (at(word.start), at(word.end))
    }

    fn press(&mut self, event: &MouseDownEvent) {
        let at = self.at(event.position);
        self.dragging = true;
        (self.from, self.head) = match event.click_count {
            2 => self.word(at),
            count if count > 2 => {
                let byte = self.text(at.part).len();
                (Place { byte: 0, ..at }, Place { byte, ..at })
            }
            _ if event.modifiers.shift => (self.from, at),
            _ => (at, at),
        };
    }
}

/// How the drawn parts are laid out.
type Arrange = Box<dyn FnOnce(Vec<AnyElement>, &Theme) -> AnyElement>;

/// See the module documentation.
#[derive(IntoElement)]
pub struct Selectable {
    id: ElementId,
    name: SharedString,
    parts: Vec<Part>,
    arrange: Option<Arrange>,
}

impl Selectable {
    /// `name` says what the text is, to those who reach it with the keyboard and do not see it.
    #[must_use]
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>, parts: Vec<Part>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            parts,
            arrange: None,
        }
    }

    /// Lays the parts out as `arrange` does with what is drawn of each, rather than one below
    /// the other. It says to assistive technology what each part holds.
    #[must_use]
    pub fn arranged(
        self,
        arrange: impl FnOnce(Vec<AnyElement>, &Theme) -> AnyElement + 'static,
    ) -> Self {
        Self {
            arrange: Some(Box::new(arrange)),
            ..self
        }
    }
}

/// What is drawn of each part, which says its text to assistive technology. A name has no lines,
/// so that a space is said for the end of one.
fn said_of(parts: &[Part], blocks: Vec<AnyElement>) -> impl Iterator<Item = impl IntoElement> {
    let blocks = parts.iter().zip(blocks).enumerate();
    blocks.map(|(at, (part, block))| {
        let text = part.text.replace('\n', " ");
        let said = match &part.name {
            Some(name) => tr!("{name}: {value}", name = name, value = text),
            None => text,
        };
        div()
            .id(("part", at))
            .min_w_0()
            .semantics(Role::Label, said, States::default())
            .child(block)
    })
}

/// Answers to a key that is the text's own.
fn key(held: &Entity<Held>, event: &KeyDownEvent, cx: &mut App) {
    let pressed = &event.keystroke;
    let with = pressed.modifiers;
    let command = keys::command(with) && !with.alt && !with.shift;
    let name = pressed.key.as_str();
    let done = held.update(cx, |held, cx| {
        let shift_alone = with.shift && !(with.control || with.alt || with.platform);
        if command && name == "a" {
            (held.from, held.head) = (Place::default(), held.end());
        } else if command && name == "c" && !held.is_empty() {
            clipboard::write(held.copied(), cx).detach();
        } else if name == "escape" && !with.modified() && !held.is_empty() {
            held.head = held.from;
        } else if let Some(to) = shift_alone.then(|| held.moved(name)).flatten() {
            held.head = to;
        } else {
            return false;
        }
        cx.notify();
        true
    });
    if done {
        cx.stop_propagation();
    }
}

/// Selects up to the pointer wherever it goes, until the button is released.
fn follow_pointer(held: &Entity<Held>, window: &mut Window) {
    let moved = held.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase.bubble() && event.dragging() {
            moved.update(cx, |held, cx| {
                let at = held.at(event.position);
                if held.dragging && at != held.head {
                    held.head = at;
                    cx.notify();
                }
            });
        }
    });
    let released = held.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() {
            released.update(cx, |held, cx| {
                held.dragging = false;
                cx.notify();
            });
        }
    });
}

impl RenderOnce for Selectable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let focus: FocusHandle = focus_of(&self.id, window, cx);
        let held =
            window.use_keyed_state((self.id.clone(), "selection"), cx, |_, _| Held::default());
        let shown = focus.is_focused(window);
        let texts: Vec<StyledText> = {
            // Another text is taken first, so that no selection is drawn on it.
            held.update(cx, |held, _| held.take(&self.parts, Vec::new()));
            let held = held.read(cx);
            self.parts
                .iter()
                .enumerate()
                .map(|(at, part)| {
                    let range = held.within(at);
                    let wash = HighlightStyle {
                        background_color: Some(theme.colors.wash.into()),
                        ..HighlightStyle::default()
                    };
                    let selected = shown && !range.is_empty();
                    let drawn = Led::new(&part.text);
                    let range = drawn.range(&range);
                    StyledText::new(drawn.text).with_highlights(selected.then_some((range, wash)))
                })
                .collect()
        };
        let layouts = texts.iter().map(|text| text.layout().clone()).collect();
        held.update(cx, |held, _| held.layouts = layouts);
        let dragging = held.read(cx).dragging;
        let blocks: Vec<AnyElement> = self
            .parts
            .iter()
            .zip(texts)
            .map(|(part, text)| {
                div()
                    .min_w_0()
                    .typeset(part.step, &theme)
                    .text_color(part.color)
                    .child(text)
                    .into_any_element()
            })
            .collect();
        let content = match self.arrange {
            Some(arrange) => arrange(blocks, &theme),
            None => div()
                .w_full()
                .flex()
                .flex_col()
                .children(said_of(&self.parts, blocks))
                .into_any_element(),
        };
        let ringed = is_ringed(&focus, Look::Live, window);
        let (pressed, typed, followed) = (held.clone(), held.clone(), held);
        let taken = focus.clone();
        div()
            .id(self.id)
            .relative()
            .w_full()
            .min_w_0()
            .min_h(theme.target)
            .flex()
            .flex_col()
            .justify_center()
            .track_focus(&focus)
            .semantics(Role::Document, self.name, States::default())
            .with_shortcut(keys::shown(firecraft_ui_core::shortcuts::COPY))
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                window.focus(&taken, cx);
                pressed.update(cx, |held, cx| {
                    held.press(event);
                    cx.notify();
                });
            })
            .on_key_down(move |event, _, cx| key(&typed, event, cx))
            .child(content)
            .when(dragging, |el| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        move |_, (), window, _| follow_pointer(&followed, window),
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .when(ringed, |el| el.child(ring(&theme, theme.radius_row)))
    }
}

/// A button that copies a text at once, and says whether it could.
#[derive(IntoElement)]
pub struct CopyButton {
    id: ElementId,
    label: SharedString,
    text: String,
}

impl CopyButton {
    #[must_use]
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, text: String) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            text,
        }
    }
}

impl RenderOnce for CopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        // The text that was copied last, and whether the browser let the page do it.
        let written =
            window.use_keyed_state(
                (self.id.clone(), "copied"),
                cx,
                |_, _| None::<(String, bool)>,
            );
        let said = written
            .read(cx)
            .as_ref()
            .filter(|(text, _)| *text == self.text)
            .map(|(_, written)| {
                if *written {
                    tr!("Copied.")
                } else {
                    tr!("The browser did not let the page copy it.")
                }
            });
        let text = self.text;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.s)
            .child(
                Button::new(self.id, self.label)
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .icon(Icon::Copy)
                    .on_click(move |_, _, cx| {
                        let writing = clipboard::write(text.clone(), cx);
                        let (written, text) = (written.downgrade(), text.clone());
                        cx.spawn(async move |cx| {
                            let could = writing.await.is_ok();
                            let _ = written.update(cx, |written, cx| {
                                *written = Some((text, could));
                                cx.notify();
                            });
                        })
                        .detach();
                    }),
            )
            .children(said.map(|said| {
                div()
                    .id("said")
                    .semantics(
                        Role::Status,
                        said.clone(),
                        States {
                            live: Some(gpui::accesskit::Live::Polite),
                            ..States::default()
                        },
                    )
                    .typeset(Type::Small, &theme)
                    .text_color(theme.colors.text_secondary)
                    .child(inert_lines(&said))
            }))
    }
}
