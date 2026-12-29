//! The shortcuts this interface answers on this platform (UX-142), as Settings lists them.

use firecraft_i18n::tr;
use firecraft_ui_core::keys::Shortcut;
use firecraft_ui_core::shortcuts;
use gpui::prelude::*;
use gpui::{Div, Role, div};

use crate::app::AppView;
use crate::app::parts::{id_of, rows_of, titled, words};
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

impl AppView {
    /// Every shortcut with what it does, in the order they are listed.
    /// They are those of spec 006, section 10, as far as what they do is there.
    pub(in crate::app) fn shortcuts(&self) -> Vec<(String, String)> {
        let web = self.is_web();
        let mac = keys::is_mac();
        let pick = |desktop: Shortcut, page: Shortcut| if web { page } else { desktop };
        let [back, forward] = if mac {
            [shortcuts::BACK_MAC, shortcuts::FORWARD_MAC]
        } else {
            [shortcuts::BACK, shortcuts::FORWARD]
        };
        let numbered = |number| {
            shortcuts::numbered_tab(number, web)
                .map(keys::shown)
                .unwrap_or_default()
        };
        let tabs = tr!(
            "{first} to {last}",
            first = numbered(1),
            last = numbered(firecraft_ui_core::tokens::workspace::NUMBERED_TABS)
        );
        // What a browser keeps for itself has no shortcut there.
        let own = |shortcut| (!web).then_some(shortcut);
        let [next_area, previous_area] = shortcuts::areas(web);
        let mut list = vec![
            (tr!("Open the command palette"), Some(shortcuts::PALETTE)),
            (tr!("Open Settings"), Some(shortcuts::SETTINGS)),
            (tr!("List the keyboard shortcuts"), Some(shortcuts::HELP)),
            (
                tr!("Show or hide the navigator"),
                Some(shortcuts::TOGGLE_NAVIGATOR),
            ),
            (
                tr!("Show or hide the details"),
                Some(shortcuts::TOGGLE_INSPECTOR),
            ),
            (tr!("Go to the next area of the window"), Some(next_area)),
            (
                tr!("Go to the previous area of the window"),
                Some(previous_area),
            ),
            (tr!("Go to a path"), Some(shortcuts::GO_TO_PATH)),
            (tr!("Choose a database"), own(shortcuts::DATABASE_PICKER)),
            (
                tr!("Open the menu of what has the focus"),
                Some(shortcuts::CONTEXT_MENU),
            ),
            (tr!("Run the query"), Some(shortcuts::RUN)),
            (
                tr!("Read again what a tab shows"),
                Some(pick(shortcuts::REFRESH, shortcuts::REFRESH_WEB)),
            ),
            (tr!("Find in what is loaded"), Some(shortcuts::FIND)),
            (
                tr!("Go to the next match"),
                Some(pick(shortcuts::NEXT_MATCH, shortcuts::NEXT_MATCH_WEB)),
            ),
            (
                tr!("Go to the previous match"),
                Some(pick(
                    shortcuts::PREVIOUS_MATCH,
                    shortcuts::PREVIOUS_MATCH_WEB,
                )),
            ),
            (
                tr!("Create a document or a collection"),
                Some(pick(shortcuts::NEW_ITEM, shortcuts::NEW_ITEM_WEB)),
            ),
            (tr!("Edit what has the focus"), Some(shortcuts::EDIT)),
            (tr!("Save what is edited"), Some(shortcuts::SAVE)),
            (tr!("Cancel or close"), Some(shortcuts::CANCEL)),
            (tr!("Select every loaded row"), Some(shortcuts::SELECT_ALL)),
            (
                tr!("Take a block of cells, which the other arrows go on with"),
                Some(shortcuts::TAKE_CELLS),
            ),
            (
                tr!("Delete what is selected, after a question"),
                Some(shortcuts::DELETE),
            ),
            (tr!("Go back in a tab"), own(back)),
            (tr!("Go forward in a tab"), own(forward)),
            (
                tr!("Copy the selection, or the query in its builder"),
                Some(shortcuts::COPY),
            ),
            (
                tr!("Paste into the cells of a table, or a query in its builder"),
                Some(shortcuts::PASTE),
            ),
            (
                tr!("Copy the selection as typed JSON"),
                Some(pick(shortcuts::COPY_JSON, shortcuts::COPY_JSON_WEB)),
            ),
            (tr!("Peek at the selected item"), Some(shortcuts::PEEK)),
            (
                tr!("Go to the next tab"),
                Some(pick(shortcuts::NEXT_TAB, shortcuts::NEXT_TAB_WEB)),
            ),
            (
                tr!("Go to the previous tab"),
                Some(pick(shortcuts::PREVIOUS_TAB, shortcuts::PREVIOUS_TAB_WEB)),
            ),
            (tr!("Go to the last tab"), Some(shortcuts::last_tab(web))),
            (
                tr!("Open a new tab"),
                Some(pick(shortcuts::NEW_TAB, shortcuts::NEW_TAB_WEB)),
            ),
            (tr!("Split the pane to the right"), Some(shortcuts::SPLIT)),
            (tr!("Go to the next pane"), Some(shortcuts::FOCUS_NEXT_PANE)),
            (
                tr!("Go to the previous pane"),
                Some(shortcuts::FOCUS_PREVIOUS_PANE),
            ),
            (
                tr!("Move the tab to the next pane"),
                Some(shortcuts::MOVE_TAB_TO_NEXT_PANE),
            ),
            (
                tr!("Close the tab"),
                Some(pick(shortcuts::CLOSE_TAB, shortcuts::CLOSE_TAB_WEB)),
            ),
            (
                tr!("Reopen the tab closed last"),
                own(shortcuts::REOPEN_CLOSED_TAB),
            ),
            (tr!("Larger interface"), own(shortcuts::ZOOM_IN)),
            (tr!("Smaller interface"), own(shortcuts::ZOOM_OUT)),
            (tr!("Default interface scale"), own(shortcuts::ZOOM_RESET)),
        ]
        .into_iter()
        .filter_map(|(name, shortcut)| Some((name, keys::shown(shortcut?))))
        .collect::<Vec<_>>();
        list.push((tr!("Go to a tab by its place"), tabs));
        list
    }

    fn found_shortcuts(&self, query: &str) -> Vec<(String, String)> {
        let mut found = self.shortcuts();
        if !title().to_lowercase().contains(query) {
            found.retain(|(name, keys)| {
                name.to_lowercase().contains(query) || keys.to_lowercase().contains(query)
            });
        }
        found
    }

    pub(super) fn has_shortcut(&self, query: &str) -> bool {
        !self.found_shortcuts(query).is_empty()
    }

    /// The shortcuts `query` finds, or all of them for an empty one.
    pub(super) fn shortcut_list(&self, query: &str, theme: &Theme) -> Option<Div> {
        let found = self.found_shortcuts(query);
        if found.is_empty() {
            return None;
        }
        let c = theme.colors;
        let rows = found.into_iter().map(|(name, keys)| {
            div()
                .id(id_of("shortcut", &name))
                .semantics(
                    Role::Label,
                    spoken(&format!("{name}: {keys}")),
                    States::default(),
                )
                .w_full()
                .flex()
                .items_center()
                .gap(theme.space.m)
                .child(words(&name, Type::Small, c.text, theme).flex_1())
                .child(words(&keys, Type::MonoSmall, c.text_secondary, theme).flex_none())
                .into_any_element()
        });
        Some(titled(&title(), rows_of(rows, theme), theme))
    }
}

fn title() -> String {
    tr!("Keyboard shortcuts")
}
