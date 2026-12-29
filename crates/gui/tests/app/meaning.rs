//! What an entry of the palette or of a menu is for: the documents that are selected or pointed at
//! in the view that is shown, whatever was selected in another one.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "the steps and documents of a test are few"
)]

use std::collections::{BTreeSet, HashMap};

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::changing::{act, select_to, undo};
use crate::editing::{held, select};
use crate::firestore::{DEFAULT, collection, menu_of, stocked};
use crate::querying::{last, run};
use crate::rig::{PROJECT, Rig, window};
use crate::say::{assert_says, has, says};

/// What the palette offers for `words`.
pub fn offers(rig: &Rig, stage: &mut Stage<AppView>, words: &str) -> Vec<String> {
    rig.press(stage, "secondary-k");
    stage.enter(words);
    rig.settle(stage);
    let tree = stage.tree();
    let named = tree.all("ListBoxOption").map(|node| node.name.clone());
    named.collect()
}

/// Closes the palette, whatever is typed in it.
fn leave(rig: &Rig, stage: &mut Stage<AppView>) {
    while has(stage, "Dialog", "Search or run a command") {
        rig.press(stage, "escape");
    }
}

/// The deletions that the palette offers.
pub fn deletions(rig: &Rig, stage: &mut Stage<AppView>) -> Vec<String> {
    let mut found = offers(rig, stage, "delete document");
    leave(rig, stage);
    found.retain(|name| name.starts_with("Delete "));
    found
}

/// Chooses `offer` in the palette.
fn run_offer(rig: &Rig, stage: &mut Stage<AppView>, offer: &str) {
    let found = offers(rig, stage, offer);
    assert!(found.iter().any(|name| name == offer), "{offer}: {found:?}");
    rig.click(stage, "ListBoxOption", offer);
}

/// The documents that the open question names.
fn asked_about(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let named = tree.all("Label").filter_map(|label| {
        let id = label.name.strip_prefix("users/")?;
        Some(id.to_owned())
    });
    named.collect()
}

/// Shows the rows in `view`, or as cards.
fn show(rig: &Rig, stage: &mut Stage<AppView>, view: &str) {
    let width = if view == "Cards" { 400.0 } else { 1_280.0 };
    rig.adapt(stage, window(width, 1_600.0));
    rig.settle(stage);
    let view = if view == "Cards" { "Table" } else { view };
    rig.click(stage, "RadioButton", view);
}

/// Points at the document `id` in `view`.
fn point(rig: &Rig, stage: &mut Stage<AppView>, view: &str, id: &str) {
    match view {
        // A click opens it; the menu, once closed, leaves the card the active one.
        "Cards" => {
            menu_of(rig, stage, "ListItem", id);
            rig.press(stage, "escape");
        }
        "JSON" => select(rig, stage, &format!("  \"{id}\": {{")),
        _ => select(rig, stage, id),
    }
}

fn users(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(rig, &mut stage, "users");
    stage
}

#[test]
fn the_palette_acts_on_the_document_that_is_pointed_at_in_the_view_that_is_shown() {
    covers!(UI: "UX-028", "FS-091", "FS-090", "SEC-052");
    for (view, id) in [("Tree", "dana"), ("JSON", "ada"), ("Cards", "chidi")] {
        let rig = stocked();
        let mut stage = users(&rig);
        select(&rig, &mut stage, "berto");
        assert_eq!(
            deletions(&rig, &mut stage),
            ["Delete the document berto…"],
            "in the table"
        );
        show(&rig, &mut stage, view);
        // Nothing is pointed at there yet.
        for words in ["delete document", "edit document", "duplicate document"] {
            let found = offers(&rig, &mut stage, words);
            leave(&rig, &mut stage);
            assert!(
                !found.iter().any(|name| name.contains("the document ")),
                "{view}: {found:?}"
            );
        }
        point(&rig, &mut stage, view, id);
        let offer = format!("Delete the document {id}…");
        assert_eq!(
            deletions(&rig, &mut stage),
            [offer.as_str()],
            "{view}: the only one"
        );
        run_offer(&rig, &mut stage, &format!("Duplicate the document {id}…"));
        assert!(
            has(&mut stage, "Dialog", &format!("Duplicate {id}")),
            "{view}"
        );
        rig.press(&mut stage, "escape");
        run_offer(&rig, &mut stage, &offer);
        assert_eq!(asked_about(&mut stage), [id], "{view}");
        rig.click(&mut stage, "Button", "Delete the document");
        assert!(held(&rig, &format!("users/{id}")).is_none(), "{view}");
        assert!(held(&rig, "users/berto").is_some(), "{view}");
        // What was pointed at is gone, and its neighbor was not pointed at.
        assert_eq!(deletions(&rig, &mut stage), [""; 0], "{view}");
        // The table still shows its own.
        show(&rig, &mut stage, "Table");
        assert_eq!(deletions(&rig, &mut stage), ["Delete the document berto…"]);
    }
}

#[test]
fn the_palette_edits_the_document_that_is_pointed_at() {
    covers!(UI: "UX-028", "FS-081");
    for (view, id) in [("Table", "berto"), ("Tree", "dana"), ("JSON", "ada")] {
        let rig = stocked();
        let mut stage = users(&rig);
        select(&rig, &mut stage, "berto");
        show(&rig, &mut stage, view);
        point(&rig, &mut stage, view, id);
        run_offer(&rig, &mut stage, &format!("Edit the document {id}"));
        assert_says(&mut stage, &format!("Editing {id}"));
        let found = offers(&rig, &mut stage, "save document");
        let save = format!("Save the document {id}…");
        assert!(found.contains(&save), "{view}: {found:?}");
    }
}

/// What the palette offers to peek at, and with the keys.
pub fn peeks(rig: &Rig, stage: &mut Stage<AppView>) -> Vec<(String, bool)> {
    rig.press(stage, "secondary-k");
    stage.enter(">peek at");
    rig.settle(stage);
    let tree = stage.tree();
    let named = tree.all("ListBoxOption");
    let found = named.map(|node| (node.name.clone(), !node.shortcut.is_empty()));
    let found = found.collect();
    leave(rig, stage);
    found
}

#[test]
fn the_palette_peeks_at_what_is_pointed_at_in_the_view_that_is_shown() {
    covers!(UI: "UX-028", "UX-312", "FS-204");
    for (view, id) in [
        ("Table", "berto"),
        ("Tree", "dana"),
        ("JSON", "ada"),
        ("Cards", "chidi"),
    ] {
        let rig = stocked();
        let mut stage = users(&rig);
        assert_eq!(peeks(&rig, &mut stage), [], "{view}: nothing is pointed at");
        select(&rig, &mut stage, "berto");
        show(&rig, &mut stage, view);
        point(&rig, &mut stage, view, id);
        let offer = format!("Peek at the document {id}");
        assert_eq!(peeks(&rig, &mut stage), [(offer.clone(), true)], "{view}");
        rig.network.forget_sent();
        run_offer(&rig, &mut stage, &offer);
        let title = format!("Peek at {id}");
        assert!(has(&mut stage, "Dialog", &title), "{view}");
        assert_says(&mut stage, "Nothing was read for it.");
        assert_eq!(rig.network.sent(), Vec::<String>::new(), "{view}");
    }

    // On a reference, what it refers to as well; that is not loaded, which is said first.
    let rig = stocked();
    let mut stage = users(&rig);
    rig.adapt(&mut stage, window(2_400.0, 1_000.0));
    let team = stage.tree().starting("GridCell", "teams/blue");
    stage.click(&team);
    rig.settle(&mut stage);
    let referred = "Peek at what it refers to: teams/blue";
    let both = peeks(&rig, &mut stage);
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(both[0].0.starts_with("Peek at the document ") && !both[0].1);
    assert_eq!(both[1], (referred.to_owned(), true));
    rig.network.forget_sent();
    run_offer(&rig, &mut stage, referred);
    assert!(has(&mut stage, "Dialog", "Peek at blue"));
    assert_says(&mut stage, "Showing it reads the document: one read.");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    rig.press(&mut stage, "enter");
    assert_eq!(rig.network.sent().len(), 1);
}

#[test]
fn a_node_and_a_line_stand_for_the_document_they_are_in() {
    covers!(UI: "UX-028", "UX-110", "UX-111");
    let rig = stocked();
    let mut stage = users(&rig);
    show(&rig, &mut stage, "Tree");
    select(&rig, &mut stage, "chidi");
    rig.press(&mut stage, "right down down");
    assert_eq!(deletions(&rig, &mut stage), ["Delete the document chidi…"]);
    // Folded away, it gives its place to the document.
    let chidi = stage.node("GridCell", "chidi");
    let chevron = (chidi.bounds.unwrap()[0] + 12.0, chidi.middle().1);
    stage.push(chevron, MouseButton::Left, Modifiers::none(), 1);
    stage.release(chevron, MouseButton::Left, Modifiers::none());
    rig.settle(&mut stage);
    assert_eq!(deletions(&rig, &mut stage), ["Delete the document chidi…"]);
    show(&rig, &mut stage, "JSON");
    point(&rig, &mut stage, "JSON", "ada");
    rig.press(&mut stage, "down down");
    assert_eq!(deletions(&rig, &mut stage), ["Delete the document ada…"]);
    // The line that opens the whole text is of no document.
    rig.press(&mut stage, "secondary-home");
    assert_eq!(deletions(&rig, &mut stage), [""; 0]);
}

#[test]
fn a_document_that_was_just_taken_out_of_the_selection_is_not_meant() {
    covers!(UI: "UX-104", "UX-028");
    let also = Modifiers {
        control: true,
        ..Modifiers::none()
    };
    for view in ["Table", "Tree"] {
        let rig = stocked();
        let mut stage = users(&rig);
        show(&rig, &mut stage, view);
        select(&rig, &mut stage, "berto");
        for _ in 0..2 {
            crate::firestore::select(&rig, &mut stage, "dana", also);
        }
        assert_eq!(deletions(&rig, &mut stage), ["Delete the document berto…"]);
        crate::firestore::select(&rig, &mut stage, "berto", also);
        assert_eq!(deletions(&rig, &mut stage), [""; 0], "{view}");
    }
}

#[test]
fn several_are_offered_where_they_are_selected_and_nowhere_else() {
    covers!(UI: "FS-216", "FS-218", "FS-301");
    let rig = stocked();
    let mut stage = users(&rig);
    select_to(&rig, &mut stage, "ada", "chidi");
    assert!(says(&mut stage, "3 selected"));
    for view in ["Tree", "JSON", "Cards"] {
        show(&rig, &mut stage, view);
        assert_eq!(deletions(&rig, &mut stage), [""; 0], "{view}");
        let found = offers(&rig, &mut stage, "selected remove a field");
        assert!(!found.iter().any(|it| it.contains("selected")), "{found:?}");
        leave(&rig, &mut stage);
        assert!(!says(&mut stage, "3 selected"), "{view}");
    }
    show(&rig, &mut stage, "Tree");
    select_to(&rig, &mut stage, "berto", "emil");
    // From the menu of one of them and from the palette alike.
    act(&rig, &mut stage, "dana", "Delete 4 documents…");
    let four = ["berto", "chidi", "dana", "emil"];
    assert_eq!(asked_about(&mut stage), four);
    rig.press(&mut stage, "escape");
    run_offer(&rig, &mut stage, "Delete 4 documents…");
    assert_eq!(asked_about(&mut stage), four);
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete 4 documents");
    for id in ["ada", "fumiko", "ghost"] {
        assert!(held(&rig, &format!("users/{id}")).is_some(), "{id}");
    }
    assert_eq!(asked_about(&mut stage), [""; 0]);
    // Of what was selected in the table, one is left.
    show(&rig, &mut stage, "Table");
    assert_eq!(deletions(&rig, &mut stage), ["Delete the document ada…"]);
}

#[test]
fn what_is_selected_all_at_once_is_everything_in_every_view() {
    covers!(UI: "SEC-061", "FS-216");
    for unread in [true, false] {
        for view in ["Table", "Tree", "JSON"] {
            let rig = stocked();
            if unread {
                rig.network.firestore(|firestore| {
                    let odd = json!({"x": {"laterValue": 1}});
                    firestore.put(DEFAULT, "teams/odd", odd);
                });
            }
            let mut stage = rig.mount(window(1_280.0, 1_600.0));
            collection(&rig, &mut stage, "teams");
            show(&rig, &mut stage, view);
            point(&rig, &mut stage, view, "blue");
            assert_eq!(deletions(&rig, &mut stage), ["Delete the document blue…"]);
            rig.press(&mut stage, "secondary-a");
            let found = deletions(&rig, &mut stage);
            assert_eq!(found.is_empty(), unread, "{view}: {found:?}");
            // Another view of it points at none, and offers none of the table's.
            let other = if view == "Tree" { "JSON" } else { "Tree" };
            show(&rig, &mut stage, other);
            assert_eq!(deletions(&rig, &mut stage), [""; 0], "{view}, {other}");
        }
    }
}

#[test]
fn what_is_left_of_a_selection_is_offered_without_the_current_document() {
    covers!(UI: "FS-216", "UX-028");
    let rig = stocked();
    let mut stage = users(&rig);
    select_to(&rig, &mut stage, "berto", "ghost");
    show(&rig, &mut stage, "Tree");
    act(&rig, &mut stage, "ghost", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    assert_eq!(deletions(&rig, &mut stage), [""; 0]);
    show(&rig, &mut stage, "Table");
    run_offer(&rig, &mut stage, "Delete 5 documents…");
    let five = ["berto", "chidi", "dana", "emil", "fumiko"];
    assert_eq!(asked_about(&mut stage), five);
}

#[test]
fn a_refresh_and_a_run_end_the_selection_in_every_view() {
    covers!(UI: "UX-207");
    for again in ["Refresh", "Run"] {
        for view in ["Table", "Tree", "JSON"] {
            let rig = stocked();
            let mut stage = users(&rig);
            show(&rig, &mut stage, view);
            if again == "Run" {
                rig.click(&mut stage, "Button", "Query");
            }
            point(&rig, &mut stage, view, "berto");
            rig.press(&mut stage, "shift-down");
            assert_eq!(selected(&mut stage).len(), 2, "{view}");
            if again == "Run" {
                run(&rig, &mut stage);
            } else {
                rig.click(&mut stage, "Button", again);
            }
            assert_eq!(selected(&mut stage).len(), 0, "{again}, {view}");
            assert_eq!(deletions(&rig, &mut stage), [""; 0], "{again}, {view}");
        }
    }
    // The tab of a document, and one that is not in front while it is read again.
    let rig = stocked();
    let mut stage = users(&rig);
    show(&rig, &mut stage, "Tree");
    select_to(&rig, &mut stage, "berto", "dana");
    show(&rig, &mut stage, "Table");
    rig.click(&mut stage, "Button", "Refresh");
    show(&rig, &mut stage, "Tree");
    assert_eq!(selected(&mut stage).len(), 0);
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "enter");
    select_to(&rig, &mut stage, "age", "name");
    assert!(selected(&mut stage).len() > 1);
    rig.click(&mut stage, "Button", "Refresh");
    assert_eq!(selected(&mut stage).len(), 0);
}

/// The rows that are shown as selected.
fn selected(stage: &mut Stage<AppView>) -> Vec<Node> {
    let tree = stage.tree();
    let rows = tree.all("Row").filter(|row| row.selected == Some(true));
    rows.cloned().collect()
}

#[test]
fn a_selected_text_stays_whole_when_it_is_folded_and_when_a_page_comes() {
    covers!(UI: "UX-105", "UX-111", "UX-207");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 5_000.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "JSON");
    point(&rig, &mut stage, "JSON", "ada");
    rig.press(&mut stage, "secondary-a secondary-c");
    let whole = stage.clipboard().unwrap();
    assert!(whole.starts_with("{\n") && whole.ends_with("\n}"));
    for keys in ["left", "right"] {
        rig.press(&mut stage, keys);
        rig.press(&mut stage, "secondary-c");
        assert_eq!(stage.clipboard().unwrap(), whole, "{keys}");
    }
    // Folded as a whole and opened again.
    for button in ["Fold all", "Unfold all"] {
        rig.click(&mut stage, "Button", button);
        assert!(!selected(&mut stage).is_empty());
    }
    let row = stage.tree().starting("GridCell", "  \"ada\"");
    menu_of(&rig, &mut stage, "GridCell", &row.name);
    rig.press(&mut stage, "escape secondary-c");
    assert_eq!(stage.clipboard().unwrap(), whole);

    collection_again(&rig, &mut stage);
    point(&rig, &mut stage, "JSON", "0000");
    rig.press(&mut stage, "secondary-a");
    rig.click(&mut stage, "Button", "Load more");
    let line = stage.tree().starting("GridCell", "  \"0001\"");
    menu_of(&rig, &mut stage, "GridCell", &line.name);
    rig.press(&mut stage, "escape secondary-c");
    let text = stage.clipboard().unwrap();
    assert!(text.starts_with("{\n") && text.contains("\"0049\"") && !text.contains("\"0050\""));
}

/// The orders as JSON.
fn collection_again(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "TreeItem", "orders");
    rig.click(stage, "RadioButton", "JSON");
}

#[test]
fn a_selected_tree_stays_selected_when_a_node_is_folded_and_opened_again() {
    covers!(UI: "UX-105", "UX-110", "UX-207");
    let rig = stocked();
    let mut stage = users(&rig);
    show(&rig, &mut stage, "Tree");
    select(&rig, &mut stage, "ada");
    // Its fields, which stand beside each other.
    rig.press(&mut stage, "right down secondary-a");
    let names = |stage: &mut Stage<AppView>| -> Vec<String> {
        selected(stage).into_iter().map(|row| row.name).collect()
    };
    let all = names(&mut stage);
    assert!(all.len() > 7);
    rig.press(&mut stage, "left left");
    assert_eq!(names(&mut stage), [""; 0]);
    rig.press(&mut stage, "right");
    assert_eq!(names(&mut stage), all);
    // What the user selects next is all there is.
    rig.press(&mut stage, "left");
    select(&rig, &mut stage, "berto");
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "right");
    assert_eq!(names(&mut stage), ["ada"]);
}

// ----- at random ------------------------------------------------------------------------------

/// Numbers that are the same in every run.
struct Chance(u64);

impl Chance {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let count = u64::try_from(count).unwrap();
        usize::try_from((self.0 >> 16) % count).unwrap()
    }

    fn of<T: Clone>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())].clone()
    }
}

/// What a walk knows of the selection of a view.
#[derive(Default)]
struct Known {
    ids: BTreeSet<String>,
    /// Something happened while another view was shown, which may have left fewer of them.
    fewer: bool,
}

struct Walk {
    rig: Rig,
    stage: Stage<AppView>,
    view: &'static str,
    known: HashMap<&'static str, Known>,
    chance: Chance,
    /// What was done, for a report.
    done: Vec<String>,
    filtered: bool,
    made: usize,
    /// How many questions about several documents were compared, and sent.
    compared: usize,
    sent: usize,
}

const VIEWS: [&str; 3] = ["Table", "Tree", "JSON"];

impl Walk {
    fn new(seed: u64) -> Self {
        let rig = stocked();
        rig.network.firestore(|firestore| {
            for (at, id) in ["ada", "berto", "chidi", "dana", "emil", "fumiko", "ghost"]
                .into_iter()
                .enumerate()
            {
                firestore.remove(DEFAULT, &format!("users/{id}"));
                firestore.put(DEFAULT, &format!("users/{id}"), of_rank((at * 3) % 7));
            }
        });
        let stage = users(&rig);
        Self {
            rig,
            stage,
            view: "Table",
            known: HashMap::new(),
            chance: Chance(seed),
            done: Vec::new(),
            filtered: false,
            made: 0,
            compared: 0,
            sent: 0,
        }
    }

    /// The documents that are drawn, those that are marked as selected alone or all.
    fn ids(&mut self, marked: bool) -> Vec<String> {
        let json = self.view == "JSON";
        let tree = self.stage.tree();
        let rows = tree.all("Row").filter(|row| row.column.is_none());
        let rows = rows.filter(|row| !marked || row.selected == Some(true));
        let rows = rows.filter(|row| row.selected.is_some());
        rows.filter_map(|row| {
            if json {
                let (id, _) = row.name.strip_prefix("  \"")?.split_once("\": {")?;
                Some(id.to_owned())
            } else {
                // What was deleted since is shown as that, and nothing is done with it.
                let there = !row.name.contains(" · Deleted");
                (row.level.unwrap_or(1) == 1 && there).then(|| row.name.clone())
            }
        })
        .collect()
    }

    fn there(&self) -> BTreeSet<String> {
        let ids = (0..self.made).map(|at| format!("new{at}"));
        let old = ["ada", "berto", "chidi", "dana", "emil", "fumiko", "ghost"];
        ids.chain(old.map(String::from))
            .filter(|id| held(&self.rig, &format!("users/{id}")).is_some())
            .collect()
    }

    fn click(&mut self, id: &str, button: MouseButton, modifiers: Modifiers) {
        let name = if self.view == "JSON" {
            format!("  \"{id}\"")
        } else {
            id.to_owned()
        };
        let cell = self.stage.tree().starting("GridCell", &name);
        // At its beginning: a line may be wider than its cell.
        let [left, _, _, _] = cell.bounds.unwrap();
        self.stage
            .click_with((left + 40.0, cell.middle().1), button, modifiers);
        self.rig.settle(&mut self.stage);
    }

    /// The user selected in the view that is shown: what is marked is what counts from now on.
    fn chose(&mut self) {
        let ids = self.ids(true).into_iter().collect();
        self.known.insert(self.view, Known { ids, fewer: false });
    }

    /// Documents went, came or changed their place, or were filtered.
    fn happened(&mut self) {
        for (view, known) in &mut self.known {
            known.fewer |= *view != self.view;
        }
    }

    fn step(&mut self) {
        let shown = self.ids(false);
        let shift = Modifiers {
            shift: true,
            ..Modifiers::none()
        };
        let also = Modifiers {
            control: true,
            ..Modifiers::none()
        };
        let which = self.chance.below(15);
        self.done.push(format!("{which} in {}", self.view));
        if shown.is_empty() && which < 9 {
            return;
        }
        match which {
            0 => {
                let id = self.chance.of(&shown);
                self.click(&id, MouseButton::Left, Modifiers::none());
                self.chose();
                assert_eq!(self.ids(true), [id], "{:?}", self.done);
            }
            1..=3 => {
                let id = self.chance.of(&shown);
                self.click(&id, MouseButton::Left, shift);
                self.chose();
            }
            4 | 5 => {
                let id = self.chance.of(&shown);
                self.click(&id, MouseButton::Left, also);
                self.chose();
            }
            6 => {
                let id = self.chance.of(&shown);
                self.click(&id, MouseButton::Left, Modifiers::none());
                self.rig.press(&mut self.stage, "secondary-a");
                self.chose();
                assert_eq!(self.ids(true), shown, "{:?}", self.done);
            }
            // One document alone is deleted from its menu, others being selected.
            7 => {
                let marked: BTreeSet<String> = self.ids(true).into_iter().collect();
                let id = self.chance.of(&shown);
                self.click(&id, MouseButton::Right, Modifiers::none());
                self.chose();
                let offer = "Delete the document…";
                if self.view != "JSON" && has(&mut self.stage, "MenuItem", offer) {
                    assert!(marked.len() < 2 || !marked.contains(&id));
                    let before = self.there();
                    self.rig.click(&mut self.stage, "MenuItem", offer);
                    self.rig
                        .click(&mut self.stage, "Button", "Delete the document");
                    self.went(&before, &[id]);
                } else {
                    self.rig.press(&mut self.stage, "escape");
                }
            }
            8 if self.view != "Table" => {
                // The rows have to have the keys: on the choice of the view the arrows change it.
                let id = self.chance.of(&shown);
                self.click(&id, MouseButton::Left, Modifiers::none());
                if self.chance.below(2) == 0 {
                    self.rig.press(&mut self.stage, "secondary-a");
                }
                self.chose();
                let keys = self.chance.of(&["left", "right"]);
                self.rig.press(&mut self.stage, keys);
            }
            8 => {
                let header = self.stage.tree().starting("ColumnHeader", "rank");
                self.stage.click(&header);
                self.rig.settle(&mut self.stage);
            }
            9..=11 => {
                self.view = self.chance.of(&VIEWS);
                self.rig.click(&mut self.stage, "RadioButton", self.view);
            }
            12 => {
                self.filtered = !self.filtered;
                // The notices lie over the button.
                while has(&mut self.stage, "Button", "Dismiss") {
                    let dismiss = last(&mut self.stage, "Button", "Dismiss");
                    Rig::comes(&mut self.stage, "Dismiss");
                    self.stage.click(&dismiss);
                    self.rig.settle(&mut self.stage);
                }
                self.rig
                    .click(&mut self.stage, "Button", "Filter loaded rows");
                if self.filtered {
                    let word = self.chance.of(&["odd", "even"]);
                    self.stage.enter(word);
                    self.rig.settle(&mut self.stage);
                } else {
                    self.rig
                        .click(&mut self.stage, "Button", "Clear the filter");
                    self.rig
                        .click(&mut self.stage, "Button", "Filter loaded rows");
                }
                self.happened();
            }
            13 if has(&mut self.stage, "Button", "Undo") => {
                undo(&self.rig, &mut self.stage);
                self.happened();
            }
            _ => self.others(),
        }
    }

    /// Others make, change or delete a document, and the rows are read again.
    fn others(&mut self) {
        let there: Vec<String> = self.there().into_iter().collect();
        let rank = self.chance.below(9);
        if there.is_empty() || self.chance.below(3) == 0 {
            let path = format!("users/new{}", self.made);
            self.made += 1;
            self.rig
                .network
                .firestore(|firestore| firestore.put(DEFAULT, &path, of_rank(rank)));
        } else {
            let path = format!("users/{}", self.chance.of(&there));
            let goes = self.chance.below(2) == 0;
            self.rig.network.firestore(|firestore| {
                if goes {
                    firestore.remove(DEFAULT, &path);
                } else {
                    firestore.change(DEFAULT, &path, of_rank(rank));
                }
            });
        }
        self.rig.click(&mut self.stage, "Button", "Refresh");
        self.known.clear();
    }

    /// Exactly `ids` were deleted of those there were `before`.
    fn went(&mut self, before: &BTreeSet<String>, ids: &[String]) {
        let ids: BTreeSet<String> = ids.iter().cloned().collect();
        let after = self.there();
        let gone: BTreeSet<String> = before.difference(&after).cloned().collect();
        assert_eq!(gone, ids, "{:?}", self.done);
        // Undone, they come back as they were, and are not selected again.
        if let Some(known) = self.known.get_mut(self.view) {
            known.ids.retain(|id| !ids.contains(id));
        }
        self.happened();
    }

    /// What is marked as selected is what was selected, what the palette offers is for exactly
    /// that, its question names it, and if it is agreed to, it is what is sent.
    fn compare(&mut self) {
        let marked = self.ids(true);
        let shown: BTreeSet<String> = self.ids(false).into_iter().collect();
        let set: BTreeSet<String> = marked.iter().cloned().collect();
        let known = self.known.entry(self.view).or_default();
        let still: BTreeSet<String> = known.ids.intersection(&shown).cloned().collect();
        if known.fewer {
            assert!(set.is_subset(&still), "{:?}: {set:?}, {still:?}", self.done);
        } else {
            assert_eq!(set, still, "{:?}", self.done);
        }
        *known = Known {
            ids: set,
            fewer: false,
        };

        let mut offered = offers(&self.rig, &mut self.stage, "delete");
        offered.retain(|name| name.starts_with("Delete "));
        if marked.is_empty() && self.view != "Table" {
            // A field, or the document that is folded around it, may be pointed at.
            leave(&self.rig, &mut self.stage);
            assert!(offered.len() < 2 && !offered.iter().any(|it| it.contains("documents…")));
            return;
        }
        let expected = match marked.as_slice() {
            [] => Vec::new(),
            [one] => vec![format!("Delete the document {one}…")],
            many => vec![format!("Delete {} documents…", many.len())],
        };
        assert_eq!(offered, expected, "{:?}", self.done);
        let [offer] = offered.as_slice() else {
            leave(&self.rig, &mut self.stage);
            return;
        };
        self.rig.click(&mut self.stage, "ListBoxOption", offer);
        assert_eq!(asked_about(&mut self.stage), marked, "{:?}", self.done);
        self.compared += 1;
        if marked.len() > 3 || self.chance.below(3) > 0 {
            self.rig.press(&mut self.stage, "escape");
            return;
        }
        let before = self.there();
        if marked.len() > 1 {
            self.stage.enter(PROJECT);
            self.rig.settle(&mut self.stage);
        }
        self.rig.confirm(&mut self.stage);
        self.went(&before, &marked);
        self.sent += 1;
    }
}

fn of_rank(rank: usize) -> serde_json::Value {
    let word = if rank.is_multiple_of(2) {
        "even"
    } else {
        "odd"
    };
    json!({
        "rank": {"integerValue": rank.to_string()},
        "word": {"stringValue": word},
    })
}

#[test]
fn whatever_is_done_before_what_is_shown_as_selected_is_asked_about_and_sent() {
    covers!(UI: "FS-216", "SEC-052", "UX-028", "UX-207");
    let (mut compared, mut sent) = (0, 0);
    for seed in 1..=3_u64 {
        let mut walk = Walk::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        for _ in 0..12 {
            walk.step();
            walk.compare();
        }
        compared += walk.compared;
        sent += walk.sent;
    }
    // It is no proof when the walks lead to no question.
    assert!(
        compared >= 15 && sent >= 3,
        "{compared} compared, {sent} sent"
    );
}
