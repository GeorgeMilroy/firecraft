//! The chips over the results of a collection (FS-213): the saved queries that fit it, each with a
//! pencil, and the active query saved in one step.

use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::Edition;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::Collection;
use firecraft_ui_core::app::front::firestore::library::LibraryDeed;
use firecraft_ui_core::app::front::firestore::library::chips::Chip;
use firecraft_ui_core::app::front::firestore::query::in_short;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::value::inert;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Role, div};

use super::super::super::AppView;
use super::super::super::offers::{Deed, Offer};
use super::super::tab::{read, strip};
use crate::components::button::{Button, Height, Kind};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::theme::Theme;

/// The most chips, and those there is room for in a narrow window. The rest are in a menu.
const MOST: usize = 8;
const MOST_NARROW: usize = 2;
/// The most characters of a name on a chip.
const LETTERS: usize = 28;
/// The most queries in the menu. The navigator has all of them.
const LISTED: usize = 50;

/// What the chips of a tab were made of.
#[derive(Clone, PartialEq)]
struct Made {
    revision: u64,
    spot: Spot,
    group: bool,
    edition: Edition,
    /// What the state of the connection says.
    state: Option<String>,
}

/// The chips of a tab, made anew only when one of the things that they follow changed.
pub(in crate::app) struct Chips {
    of: Made,
    all: Rc<Vec<Chip>>,
}

fn short(name: &str) -> String {
    let name = inert(name).0;
    if name.chars().count() <= LETTERS {
        return name;
    }
    let cut: String = name.chars().take(LETTERS.saturating_sub(1)).collect();
    format!("{}\u{2026}", cut.trim_end())
}

impl AppView {
    /// Finds the saved queries that fit the collections in view.
    pub(super) fn sync_chips(&mut self) {
        let front = &self.front;
        let chips = &mut self.held.chips;
        chips.retain(|tab, _| front.firestore.collection(*tab).is_some());
        for tab in front.tabs_in_view(self.class) {
            let Some(collection) = front.firestore.collection(tab) else {
                continue;
            };
            let spot = collection.spot();
            let Some(view) = front.connections.get(&spot.connection) else {
                chips.remove(&tab);
                continue;
            };
            let library = &front.firestore.library;
            let said = firecraft_ui_core::app::connections::said(view);
            let of = Made {
                revision: library.saved_revision(),
                spot: spot.clone(),
                group: collection.is_group(),
                edition: front.firestore.edition_in(tab),
                state: said.map(|said| said.next_step),
            };
            if chips.get(&tab).is_some_and(|chips| chips.of == of) {
                continue;
            }
            let all = library.chips(&of.spot, of.group, view, of.edition);
            let all = Rc::new(all);
            chips.insert(tab, Chips { of, all });
        }
    }

    /// Saving what is written in `tab` in one step.
    pub(in crate::app) fn save_now_offer(&self, tab: TabId) -> Option<Deed> {
        let collection = self.front.firestore.collection(tab)?;
        let edition = self.front.firestore.edition_in(tab);
        let checked = collection.builder.checked(edition);
        Some(
            Deed::new(
                tr!("Save current query"),
                Some(Icon::Star),
                vec![read(Reading::Library(LibraryDeed::SaveNow(tab)))],
            )
            .unless(checked.refusal().map(|problem| problem.message.clone()))
            .unless(self.is_kept(tab, collection)),
        )
    }

    /// Why the query of `tab` need not be saved again.
    fn is_kept(&self, tab: TabId, collection: &Collection) -> Option<String> {
        let edition = self.front.firestore.edition_in(tab);
        let same = collection.origin().is_some() && !collection.is_unsaved(edition);
        same.then(|| tr!("Nothing changed since it was saved."))
    }

    /// The saved queries that fit the collection in `tab`, over its results.
    pub(in crate::app::firestore) fn chips(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let all = self.held.chips.get(&tab).map(|chips| Rc::clone(&chips.all));
        let all = all.unwrap_or_default();
        let edition = self.front.firestore.edition_in(tab);
        let checked = collection.builder.checked(edition);
        // What was asked for, and is not saved as it is.
        let saves = collection.query().and_then(in_short).is_some()
            && checked.refusal().is_none()
            && self.is_kept(tab, collection).is_none();
        let compact = self.class_in(tab) == LayoutClass::Compact;
        // Over the builder's own actions a line for it alone would take room from the documents.
        if all.is_empty() && (!saves || compact || collection.builder.open) {
            return None;
        }
        let most = if compact { MOST_NARROW } else { MOST };
        let shown = all.iter().take(most).enumerate();
        let shown: Vec<AnyElement> = shown.map(|(at, chip)| Self::chip(at, chip, cx)).collect();
        let more = (all.len() > most).then(|| {
            let rest = Rc::clone(&all);
            Button::new("more-chips", tr!("More"))
                .tip(tr!("The other saved queries that fit this collection"))
                .trailing(Icon::ChevronDown)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.opens_menu(
                    tr!("More saved queries").into(),
                    move |_| offers_of(rest.get(most..).unwrap_or_default()),
                    cx,
                ))
        });
        let save = saves.then(|| {
            Button::new("save-now", tr!("Save current query"))
                .icon(Icon::Star)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(read(Reading::Library(LibraryDeed::SaveNow(tab))), cx))
        });
        Some(
            strip("saved-chips", theme)
                .semantics(
                    Role::Toolbar,
                    tr!("Saved queries for this collection"),
                    States::default(),
                )
                .border_b(theme.hairline)
                .children(shown)
                .children(more)
                .children(save)
                .into_any_element(),
        )
    }

    fn chip(at: usize, chip: &Chip, cx: &mut Context<Self>) -> AnyElement {
        let name = inert(&chip.name).0;
        let open = |run: bool| {
            let id = chip.id.clone();
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                let id = id.clone();
                this.open_kept(LibraryDeed::OpenSaved { id, run }, window, cx);
            })
        };
        let run = Button::new(("run-chip", at), tr!("Run {name}", name = &name))
            .shown(short(&chip.name))
            .height(Height::Compact);
        let run = match &chip.why_not {
            Some(reason) => run.disabled(reason.clone()),
            None => run.on_click(open(true)),
        };
        let edit = Button::icon_only(
            ("edit-chip", at),
            Icon::Pencil,
            tr!("Edit {name}", name = name),
        )
        .kind(Kind::Quiet)
        .height(Height::Compact)
        .on_click(open(false));
        div()
            .flex_none()
            .flex()
            .items_center()
            .child(run)
            .child(edit)
            .into_any_element()
    }
}

/// The queries that no chip has room for, each to be run or edited.
fn offers_of(rest: &[Chip]) -> Vec<Offer> {
    let mut offers: Vec<Offer> = rest
        .iter()
        .take(LISTED)
        .map(|chip| {
            let open = |run: bool| {
                let id = chip.id.clone();
                move |this: &mut AppView, window: &mut gpui::Window, cx: &mut Context<AppView>| {
                    let id = id.clone();
                    this.open_kept(LibraryDeed::OpenSaved { id, run }, window, cx);
                }
            };
            let name = inert(&chip.name).0;
            let run = Deed::does(tr!("Run"), None, open(true)).unless(chip.why_not.clone());
            let edit = Deed::does(tr!("Edit"), Some(Icon::Pencil), open(false));
            Deed::new(name, Some(Icon::Star), Vec::new())
                .inner(vec![run.into(), edit.into()])
                .into()
        })
        .collect();
    let left = rest.len().saturating_sub(LISTED);
    if left > 0 {
        let said = tr!(
            one: "{count} more is in the navigator",
            other: "{count} more are in the navigator",
            count = left
        );
        offers.push(
            Deed::new(said, None, Vec::new())
                .unless(Some(tr!("Find it there by its name.")))
                .into(),
        );
    }
    offers
}
