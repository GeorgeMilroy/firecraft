//! Find (UX-108, UX-315): the one find bar of every data view. It searches the text the view
//! displays, formatted as UX-212 says, over all the view's loaded content, what is scrolled out
//! of sight included; it ignores case unless **Match case** is on, says "N of M", steps to the
//! next and previous match, closes with Escape, and says that it searches loaded content only.
//!
//! The bar is the component; the view says which of its items match ([`matches`]), keeps the
//! list, frames every match and the current one more strongly, and scrolls to the current one.
//! The table uses it here; the tree and the JSON view will use the same bar.

use egui::accesskit::{Live, Role};
use egui::{Key, Modifiers, Ui};
use firecraft_i18n::tr;

use crate::a11y;
use crate::components::chip::{self, Tone};
use crate::components::{Button, TextField, choice};
use crate::icons::Icon;
use crate::tokens::space;

/// What the find bar holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindState {
    /// Whether the bar is open.
    pub open: bool,
    /// The text searched for.
    pub query: String,
    /// Whether case must match.
    pub match_case: bool,
    /// The current match, counted from 0.
    pub current: usize,
    /// Whether the field takes the focus in the next frame.
    focus: bool,
}

impl FindState {
    /// Opens the bar with its field focused (`Mod+F`).
    pub fn open(&mut self) {
        self.open = true;
        self.focus = true;
    }

    /// Steps to the next match of `total`, after the last back to the first.
    pub fn next(&mut self, total: usize) {
        let next = self.current.saturating_add(1);
        self.current = if next >= total { 0 } else { next };
    }

    /// Steps to the previous match of `total`, before the first to the last.
    pub fn previous(&mut self, total: usize) {
        self.current = match (total, self.current) {
            (0, _) => 0,
            (_, 0) => total.saturating_sub(1),
            (_, current) => current.saturating_sub(1).min(total.saturating_sub(1)),
        };
    }
}

/// What happened in the bar this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindEvents {
    /// The text or Match case changed: the view finds again, from the first match.
    pub changed: bool,
    /// The current match moved.
    pub moved: bool,
    /// The bar closed.
    pub closed: bool,
}

/// Whether `text` holds `query`: ignoring case unless `match_case`. An empty query matches
/// nothing.
#[must_use]
pub fn matches(text: &str, query: &str, match_case: bool) -> bool {
    if query.is_empty() {
        return false;
    }
    if match_case {
        text.contains(query)
    } else {
        text.to_lowercase().contains(&query.to_lowercase())
    }
}

/// The words "N of M" of the bar, or that nothing matches.
#[must_use]
pub fn position_text(state: &FindState, total: usize) -> String {
    if total == 0 {
        tr!("No matches")
    } else {
        tr!(
            "{current} of {total}",
            current = state.current.saturating_add(1).to_string(),
            total = total.to_string()
        )
    }
}

/// Draws the find bar over `total` matches. Enter or F3 steps to the next match, Shift with
/// either to the previous one, Escape closes it (section 10).
pub fn find_bar(ui: &mut Ui, state: &mut FindState, total: usize) -> FindEvents {
    let mut events = FindEvents::default();
    if !state.open {
        return events;
    }
    if state.current >= total {
        state.current = 0;
    }
    let before = (state.query.clone(), state.match_case);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::S;
        let field = TextField::search(tr!("Find"), &mut state.query)
            .placeholder(tr!("Find in loaded rows"))
            .show(ui);
        if state.focus {
            field.request_focus();
            state.focus = false;
        }
        // Enter steps only from the field, where a single-line field gives up the focus on
        // it; F3 steps from anywhere in the view while the bar is open.
        let in_field = field.has_focus() || field.lost_focus();
        // Shift first: a key asked for without modifiers matches it with Shift held too.
        let (next, previous, escape) = ui.input_mut(|input| {
            let back = (in_field && input.consume_key(Modifiers::SHIFT, Key::Enter))
                || input.consume_key(Modifiers::SHIFT, Key::F3);
            let enter = (in_field && input.consume_key(Modifiers::NONE, Key::Enter))
                || input.consume_key(Modifiers::NONE, Key::F3);
            let escape = input.key_pressed(Key::Escape);
            (enter, back, escape)
        });
        if next {
            state.next(total);
            events.moved = true;
            if in_field {
                field.request_focus();
            }
        }
        if previous {
            state.previous(total);
            events.moved = true;
            if in_field {
                field.request_focus();
            }
        }
        choice::checkbox(ui, &mut state.match_case, &tr!("Match case"), false, None);
        let position = ui.label(position_text(state, total));
        a11y::node(&position, |node| {
            node.set_role(Role::Status);
            node.set_live(Live::Polite);
        });
        if Button::quiet(tr!("Previous match"))
            .icon(Icon::ChevronUp)
            .show(ui)
            .clicked()
        {
            state.previous(total);
            events.moved = true;
        }
        if Button::quiet(tr!("Next match"))
            .icon(Icon::ChevronDown)
            .show(ui)
            .clicked()
        {
            state.next(total);
            events.moved = true;
        }
        chip::chip(
            ui,
            &tr!("Searches loaded content only"),
            None,
            Tone::Neutral,
        );
        let close = Button::quiet(tr!("Close find")).icon(Icon::X).show(ui);
        if close.clicked() || (escape && (in_field || ui.memory(|m| m.focused().is_none()))) {
            state.open = false;
            events.closed = true;
        }
    });
    if (state.query.clone(), state.match_case) != before {
        state.current = 0;
        events.changed = true;
    }
    events
}
