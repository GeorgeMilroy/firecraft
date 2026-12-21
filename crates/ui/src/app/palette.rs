//! The command palette (UX-025): one shortcut ([`super::action::PALETTE`]) opens it over
//! whatever is shown, and it lists, with fuzzy matching, what the user can reach from here.
//!
//! Its entries come from [`SOURCES`]: the commands available now, each with its shortcut (the
//! actions of [`Action`] that act on nothing chosen elsewhere), the open tabs, the saved
//! connections and the settings. Later milestones add their sources to that list: the known
//! resources of every connection (UX-316) and saved queries. Entries used in this session come
//! first, the most recent first; the rest follow by how well they match.
//!
//! It is used from the keyboard alone: typing filters, the arrows move the current entry, Enter
//! runs it and Escape closes the palette, giving the focus back to where it was. The number of
//! matches is a polite live region, so that a screen reader hears it change as the user types.

use egui::accesskit::{Live, Role};
use egui::{Atom, Context, Id, Key, Modifiers, RichText, Ui, Vec2};
use firecraft_i18n::tr;

use super::action::Action;
use super::connections;
use super::screens::Screens;
use super::settings::Setting;
use crate::a11y;
use crate::appearance::Look;
use crate::components::overlay::{self, Overlay};
use crate::components::{Button, TextField};
use crate::fonts::{self, Type};
use crate::ident;
use crate::tokens::color::{Palette as Colors, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

/// The colors of the palette (UX-064).
pub const INKS: &[Ink] = &[TITLE, DETAIL, COUNT];
/// An entry's name, on the dialog and on the entry under the pointer or chosen.
const TITLE: Ink = Ink::text(Token::Text, &[Token::Raised, Token::Hover]);
/// What kind of entry it is, and its shortcut.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Raised, Token::Hover]);
/// The number of matches.
const COUNT: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);

use crate::tokens::palette::{KIND_ONLY, LATE_START, RECENT, RUN, WORD_START};

/// Where the palette's entries come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The actions available in the current context, with their shortcuts.
    Commands,
    /// The open tabs.
    Tabs,
    /// The saved connections.
    Connections,
    /// The settings.
    Settings,
}

/// The sources of this version, in the order their entries are listed. The known resources of
/// every connection (UX-316) and saved queries join them in later milestones.
pub const SOURCES: [Source; 4] = [
    Source::Commands,
    Source::Tabs,
    Source::Connections,
    Source::Settings,
];

/// One entry: what it does, what it is called and what kind of entry it is, with a shortcut
/// when it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub action: Action,
    pub title: String,
    pub kind: String,
    pub shortcut: Option<String>,
}

impl Entry {
    /// What the entry says aloud: its name, its kind and its shortcut.
    fn spoken(&self) -> String {
        match &self.shortcut {
            Some(shortcut) => tr!(
                "{title}, {kind}, {shortcut}",
                title = self.title.as_str(),
                kind = self.kind.as_str(),
                shortcut = shortcut.as_str()
            ),
            None => tr!(
                "{title}, {kind}",
                title = self.title.as_str(),
                kind = self.kind.as_str()
            ),
        }
    }
}

/// The palette's state: whether it is open, what is typed, the current entry and what was used.
#[derive(Debug, Default)]
pub(crate) struct Palette {
    overlay: Overlay,
    query: String,
    current: usize,
    /// The search field takes the focus at the next frame.
    focus_field: bool,
    /// The actions run from the palette in this session, the most recent first.
    recent: Vec<Action>,
}

impl Palette {
    /// Opens the palette, empty, with the focus in its search field; `opener` gets the focus
    /// back when it closes.
    pub(crate) fn open(&mut self, opener: Option<Id>) {
        if self.overlay.is_open() {
            return;
        }
        self.query.clear();
        self.current = 0;
        self.focus_field = true;
        self.overlay.open_for(opener);
    }

    pub(crate) const fn is_open(&self) -> bool {
        self.overlay.is_open()
    }

    fn remember(&mut self, action: &Action) {
        self.recent.retain(|kept| kept != action);
        self.recent.insert(0, action.clone());
        self.recent.truncate(RECENT);
    }
}

/// How well `query` matches `text`, or `None` when it does not: every character of the query
/// in order, ignoring case. Characters that follow each other, and a match at the start of a
/// word, score higher; so does a match that starts earlier.
#[must_use]
pub fn fuzzy(query: &str, text: &str) -> Option<i32> {
    let wanted: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if wanted.is_empty() {
        return Some(0);
    }
    let mut score = 0_i32;
    let mut next = 0_usize;
    let mut previous: Option<usize> = None;
    let mut before = ' ';
    for (index, c) in text.chars().enumerate() {
        let Some(&want) = wanted.get(next) else {
            break;
        };
        if c.to_lowercase().eq(core::iter::once(want)) {
            score = score.saturating_add(1);
            if previous.is_some_and(|at| at.saturating_add(1) == index) {
                score = score.saturating_add(RUN);
            }
            if !before.is_alphanumeric() {
                score = score.saturating_add(WORD_START);
            }
            if next == 0 {
                let late = index.min(LATE_START);
                score = score.saturating_sub(i32::try_from(late).unwrap_or(i32::MAX));
            }
            previous = Some(index);
            next = next.saturating_add(1);
        }
        before = c;
    }
    (next == wanted.len()).then_some(score)
}

/// The entries matching `query`, those in `recent` first in its order, the rest by score and
/// then in the order of `entries`.
#[must_use]
pub fn ranked(entries: Vec<Entry>, query: &str, recent: &[Action]) -> Vec<Entry> {
    struct Scored {
        recency: usize,
        score: i32,
        order: usize,
        entry: Entry,
    }
    let mut scored: Vec<Scored> = entries
        .into_iter()
        .enumerate()
        .filter_map(|(order, entry)| {
            let score = fuzzy(query, &entry.title)
                .into_iter()
                .chain(fuzzy(query, &entry.kind).map(|score| score.saturating_sub(KIND_ONLY)))
                .max()?;
            let recency = recent
                .iter()
                .position(|used| *used == entry.action)
                .unwrap_or(usize::MAX);
            Some(Scored {
                recency,
                score,
                order,
                entry,
            })
        })
        .collect();
    scored.sort_by(|a, b| {
        a.recency
            .cmp(&b.recency)
            .then(b.score.cmp(&a.score))
            .then(a.order.cmp(&b.order))
    });
    scored.into_iter().map(|scored| scored.entry).collect()
}

/// Every entry of [`SOURCES`] in the current state.
fn entries(ctx: &Context, screens: &Screens) -> Vec<Entry> {
    let mac = ctx.os() == egui::os::OperatingSystem::Mac;
    let mut entries = Vec::new();
    for source in SOURCES {
        match source {
            Source::Commands => {
                for action in commands(screens) {
                    if !action.applies(screens.platform, mac) {
                        continue;
                    }
                    entries.push(Entry {
                        shortcut: action
                            .shortcut(screens.platform, mac)
                            .map(|shortcut| ctx.format_shortcut(&shortcut)),
                        title: action.title(),
                        kind: tr!("Command"),
                        action,
                    });
                }
            }
            Source::Tabs => {
                for tab in screens.workspace.model.tabs() {
                    let connection = &tab.visit().place.connection;
                    let tag = screens
                        .connections
                        .get(connection)
                        .map(|view| connections::environment(view).name())
                        .unwrap_or_default();
                    entries.push(Entry {
                        action: Action::ShowTab(tab.id()),
                        title: super::workspace::title(screens, tab),
                        kind: tr!(
                            "Open tab · {kind} · {tag}",
                            kind = super::workspace::type_name(screens, tab),
                            tag = tag
                        ),
                        shortcut: None,
                    });
                }
                // The tabs closed in this session (UX-308), and each tab's own actions (UX-028).
                for (index, closed) in screens.workspace.model.closed().iter().enumerate() {
                    entries.push(Entry {
                        action: Action::ReopenClosed(index),
                        title: closed.shown_title.clone(),
                        kind: tr!("Recently closed tab"),
                        shortcut: None,
                    });
                }
                if let Some(tab) = screens.workspace.model.focused_tab() {
                    for own in screens.workspace.type_actions(tab.id()) {
                        if own.disabled.is_none() {
                            entries.push(Entry {
                                action: Action::TabTypeAction(tab.id(), own.key),
                                title: own.title,
                                kind: tr!("Tab action"),
                                shortcut: None,
                            });
                        }
                    }
                }
            }
            Source::Connections => {
                for view in screens.connections.listed() {
                    entries.push(Entry {
                        action: Action::OpenConnection(view.id.clone()),
                        title: view.name.clone(),
                        kind: tr!(
                            "Connection · {tag}",
                            tag = connections::environment(view).name()
                        ),
                        shortcut: None,
                    });
                }
            }
            Source::Settings => {
                for setting in Setting::ALL {
                    if setting.applies(screens.platform) {
                        entries.push(Entry {
                            action: Action::ShowSetting(setting),
                            title: setting.label(),
                            kind: tr!("Setting"),
                            shortcut: None,
                        });
                    }
                }
            }
        }
    }
    entries
}

/// The commands the palette offers in the current state: every action that acts on nothing
/// chosen elsewhere, and the workspace's actions on the focused tab and pane (UX-028).
fn commands(screens: &Screens) -> Vec<Action> {
    let mut commands = vec![
        Action::GoHome,
        Action::GoSettings,
        Action::ShowAbout,
        Action::AddConnection,
        Action::ToggleNavigator,
        Action::ToggleInspector,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ZoomReset,
        Action::ResetSettings(None),
        Action::ToggleVerboseLogging,
        Action::ShowDiagnostics,
        Action::MinimizeWindow,
        Action::CloseWindow,
    ];
    commands.extend(super::workspace::commands(screens));
    commands
}

/// The accessible name of the list of entries.
fn list_name() -> String {
    tr!("Commands, tabs, connections and settings")
}

/// Draws the palette while it is open. Returns the action chosen, once; the palette is closed
/// then and the focus is back where it was.
pub(crate) fn show(ctx: &Context, palette: &mut Palette, screens: &Screens) -> Option<Action> {
    if !palette.is_open() {
        return None;
    }
    let all = entries(ctx, screens);
    let shown = ranked(all, &palette.query, &palette.recent);
    let count = shown.len();
    // The keys of the list, before the search field takes this frame's keys.
    let (down, up, enter) = ctx.input_mut(|input| {
        let mut times = |key: Key| {
            let mut n = 0_usize;
            while input.consume_key(Modifiers::NONE, key) {
                n = n.saturating_add(1);
            }
            n
        };
        (
            times(Key::ArrowDown),
            times(Key::ArrowUp),
            times(Key::Enter),
        )
    });
    let last = count.saturating_sub(1);
    palette.current = palette
        .current
        .saturating_add(down)
        .saturating_sub(up)
        .min(last);
    let moved = down > 0 || up > 0;
    let mut chosen = if enter > 0 {
        shown.get(palette.current).map(|entry| entry.action.clone())
    } else {
        None
    };
    let focus_field = core::mem::take(&mut palette.focus_field);
    let query_before = palette.query.clone();
    let current = palette.current;
    let query = &mut palette.query;
    let mut clicked = None;
    let answer = overlay::dialog(
        ctx,
        Id::unique(ident!("command-palette")),
        &tr!("Command palette"),
        &mut palette.overlay,
        |ui| {
            let field = TextField::search(
                tr!("Search commands, tabs, connections and settings"),
                query,
            )
            .show(ui);
            if focus_field {
                field.request_focus();
            }
            ui.add_space(space::XS);
            let colors = *Colors::of(ui.visuals().dark_mode);
            let said = ui.label(
                Type::Small
                    .wrapped(tr!(
                        one: "{count} match",
                        other: "{count} matches",
                        count = count,
                    ))
                    .color(COUNT.color(&colors)),
            );
            a11y::node(&said, |node| node.set_live(Live::Polite));
            ui.add_space(space::XS);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .accessibility_role(Role::ListBox)
                    .accessibility_label(list_name()),
                |ui| {
                    for (index, entry) in shown.iter().enumerate() {
                        let response = row(ui, entry, index == current, &colors);
                        if index == current && moved {
                            response.scroll_to_me(None);
                        }
                        if response.clicked() {
                            clicked = Some(entry.action.clone());
                        }
                    }
                },
            );
        },
        |ui| Button::quiet(tr!("Close")).show(ui).clicked(),
    );
    if palette.query != query_before {
        palette.current = 0;
    }
    chosen = chosen.or(clicked);
    let close = answer == Some(true);
    if chosen.is_some() || close {
        palette.overlay.close(ctx);
    }
    if let Some(action) = &chosen {
        palette.remember(action);
    }
    chosen
}

/// One entry: its name, then its kind and its shortcut; marked when it is the current one.
fn row(ui: &mut Ui, entry: &Entry, current: bool, colors: &Colors) -> egui::Response {
    let look = Look::of(ui.ctx());
    let mut atoms: Vec<Atom<'_>> = vec![
        egui::AtomExt::atom_shrink(
            RichText::new(entry.title.as_str())
                .family(fonts::bold())
                .color(TITLE.color(colors)),
            true,
        ),
        Atom::grow(),
        RichText::new(entry.kind.as_str())
            .text_style(Type::Caption.style())
            .color(DETAIL.color(colors))
            .into(),
    ];
    if let Some(shortcut) = &entry.shortcut {
        atoms.push(
            RichText::new(shortcut.as_str())
                .text_style(Type::MonoSmall.style())
                .color(DETAIL.color(colors))
                .into(),
        );
    }
    let button = egui::Button::new(egui::Atoms::from(atoms))
        .selected(current)
        .frame_when_inactive(current)
        .min_size(Vec2::new(
            ui.available_width().max(look.min_target()),
            look.row_height(),
        ));
    let response = crate::components::styled(ui, |ui| ui.add(button));
    let spoken = entry.spoken();
    a11y::node(&response, |node| {
        node.set_role(Role::ListBoxOption);
        node.set_label(spoken.as_str());
        node.set_selected(current);
    });
    response
}

#[cfg(test)]
mod tests {
    use super::{Action, Entry, fuzzy, ranked};
    use crate::app::settings::Setting;

    fn entry(title: &str, action: Action) -> Entry {
        Entry {
            action,
            title: title.to_owned(),
            kind: String::from("Command"),
            shortcut: None,
        }
    }

    #[test]
    fn a_query_matches_its_characters_in_order_whatever_the_case() {
        firecraft_testkit::covers!("UX-025");
        assert!(fuzzy("stgs", "Open Settings").is_some());
        assert!(fuzzy("OPSET", "Open Settings").is_some());
        assert!(fuzzy("open settings", "Open Settings").is_some());
        assert!(fuzzy("sett", "Open Settings").is_some());
        assert!(fuzzy("ngs", "Open Settings").is_some());
        assert!(fuzzy("gnittes", "Open Settings").is_none());
        assert!(fuzzy("x", "Open Settings").is_none());
        assert_eq!(fuzzy("", "anything"), Some(0));
    }

    #[test]
    fn closer_and_earlier_matches_rank_higher() {
        firecraft_testkit::covers!("UX-025");
        let together = fuzzy("set", "Settings").unwrap();
        let apart = fuzzy("set", "Show every tab").unwrap();
        assert!(together > apart, "{together} {apart}");
        let at_a_word = fuzzy("th", "Theme").unwrap();
        let inside = fuzzy("th", "Go to the shop").unwrap();
        assert!(at_a_word > inside, "{at_a_word} {inside}");
    }

    #[test]
    fn recently_used_entries_come_first_then_the_best_matches() {
        firecraft_testkit::covers!("UX-025");
        let entries = vec![
            entry("Theme", Action::ShowSetting(Setting::Theme)),
            entry("Go to Home", Action::GoHome),
            entry("Open Settings", Action::GoSettings),
        ];
        let plain = ranked(entries.clone(), "", &[]);
        assert_eq!(plain, entries, "without a query, the order of the sources");
        let recent = [Action::GoSettings, Action::GoHome];
        let titles: Vec<String> = ranked(entries.clone(), "", &recent)
            .into_iter()
            .map(|entry| entry.title)
            .collect();
        assert_eq!(titles, ["Open Settings", "Go to Home", "Theme"]);
        let titles: Vec<String> = ranked(entries, "them", &[Action::GoHome])
            .into_iter()
            .map(|entry| entry.title)
            .collect();
        assert_eq!(
            titles,
            ["Theme"],
            "a recent entry that does not match is not listed"
        );
    }
}
