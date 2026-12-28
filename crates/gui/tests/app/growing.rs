//! Loading page after page: what a page asks of the application depends on that page, and not on
//! how much is loaded already. It counts the items of the loaded rows, of their order and of
//! their JSON that are read or copied; a time would tell of the machine.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "the rows and pages of a test are few"
)]

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::data_views::list::touched;
use firecraft_ui_core::data_views::listed_json::documents_written;
use firecraft_ui_core::dates::number;
use serde_json::json;

use crate::finding::position;
use crate::firestore::{DEFAULT, collection, menu_of, stocked};
use crate::rig::{Rig, window};
use crate::say::{assert_says, fill, has};

const PAGE: usize = 100;
/// How many rows are there at least when each way of looking is counted first, and again.
const FEW: usize = 400;
const MANY: usize = 4_000;

/// Holds the page `page` and the next one on the server, and no other.
fn serve(rig: &Rig, page: usize) {
    // As much text as makes the JSON of the first pages a large one already.
    let text = "word ".repeat(700);
    rig.network.firestore(|documents| {
        let name = |row: usize| format!("many/row{row:05}");
        for row in page * PAGE..(page + 2) * PAGE {
            let fields = json!({
                "group": {"stringValue": if row % 2 == 0 { "even" } else { "odd" }},
                "number": {"integerValue": row.to_string()},
                "text": {"stringValue": text},
            });
            documents.put(DEFAULT, &name(row), fields);
        }
        for row in page.saturating_sub(1) * PAGE..page * PAGE {
            documents.remove(DEFAULT, &name(row));
        }
    });
}

struct Loading {
    rig: Rig,
    stage: Stage<AppView>,
    pages: usize,
}

impl Loading {
    fn new() -> Self {
        let rig = stocked();
        rig.set("behavior.firestore_page_size", PAGE);
        rig.set("safety.large_read_items", 1_000_000);
        serve(&rig, 0);
        let mut stage = rig.mount(window(1_280.0, 800.0));
        collection(&rig, &mut stage, "many");
        Self {
            rig,
            stage,
            pages: 1,
        }
    }

    const fn rows(&self) -> usize {
        self.pages * PAGE
    }

    /// Loads one page more, and lets Find search it. How many items were read for it.
    fn more(&mut self) -> u64 {
        serve(&self.rig, self.pages);
        let before = touched();
        self.rig.click(&mut self.stage, "Button", "Load more");
        self.searched();
        self.pages += 1;
        let spent = touched() - before;
        let said = format!("{} documents loaded", number(self.rows()));
        assert_says(&mut self.stage, &said);
        spent
    }

    fn searched(&mut self) {
        while has(&mut self.stage, "Search", "Find") {
            let at = position(&mut self.stage);
            if !at.ends_with('…') && !at.ends_with("so far") {
                break;
            }
            self.stage.advance(Duration::from_millis(2));
        }
    }

    fn click(&mut self, role: &str, name: &str) {
        self.rig.click(&mut self.stage, role, name);
    }

    fn press(&mut self, keys: &str) {
        self.rig.press(&mut self.stage, keys);
    }

    fn cell(&mut self, name: &str) {
        let cell = self.stage.tree().starting("GridCell", name);
        self.stage.click(&cell);
        self.rig.settle(&mut self.stage);
    }

    fn sort(&mut self, offer: &str) {
        menu_of(&self.rig, &mut self.stage, "ColumnHeader", "ID");
        self.click("MenuItem", offer);
    }

    /// Begins to look at the rows in one way, or ends it.
    fn look(&mut self, way: Way, begins: bool) {
        match (way, begins) {
            (Way::Table, _) => {}
            (Way::Cards, _) => {
                let width = if begins { 400.0 } else { 1_280.0 };
                self.rig.adapt(&mut self.stage, window(width, 800.0));
                self.rig.settle(&mut self.stage);
            }
            (Way::Tree, true) => {
                self.click("RadioButton", "Tree");
                self.cell("row00001");
                self.press("right");
                assert_says(&mut self.stage, "group");
            }
            (Way::Json, true) => {
                self.click("RadioButton", "JSON");
                assert_says(&mut self.stage, "without colors");
            }
            (Way::Tree | Way::Json, false) => self.click("RadioButton", "Table"),
            (Way::Find | Way::FindInJson, true) => {
                if way == Way::FindInJson {
                    self.click("RadioButton", "JSON");
                }
                self.press("secondary-f");
                self.stage.enter("even");
                self.searched();
                self.press("f3");
                assert!(position(&mut self.stage).starts_with("2 of"));
            }
            (Way::Find | Way::FindInJson, false) => {
                assert!(position(&mut self.stage).starts_with("2 of"));
                self.press("escape");
                self.click("RadioButton", "Table");
            }
            (Way::Sorted, true) => self.sort("Sort loaded rows only, falling"),
            (Way::Sorted, false) => self.sort("Back to the order as read"),
            (Way::Filtered, true) => {
                self.click("Button", "Filter loaded rows");
                self.stage.enter("even");
                self.rig.settle(&mut self.stage);
                assert_says(&mut self.stage, "loaded rows");
            }
            (Way::Filtered, false) => {
                self.click("Button", "Clear the filter");
                self.click("Button", "Filter loaded rows");
            }
            (Way::Selected, true) => {
                self.cell("row00001");
                self.press("secondary-a");
            }
            (Way::Selected, false) => self.cell("row00001"),
            (Way::Details | Way::Query, _) => {
                let name = if way == Way::Details {
                    "Details"
                } else {
                    "Query"
                };
                self.click("Button", name);
            }
            (Way::Editing, true) => {
                self.cell("even");
                self.press("enter");
                fill(&self.rig, &mut self.stage, "Value", "changed");
                // Beside Find, the rest of the window can be used while it is open.
                self.press("secondary-f");
            }
            (Way::Editing, false) => {
                assert!(has(&mut self.stage, "Group", "group of row00000"));
                self.click("Button", "Close Find");
                self.click("Button", "Cancel");
                assert!(!has(&mut self.stage, "Group", "group of row00000"));
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Table,
    Cards,
    Tree,
    Json,
    Find,
    FindInJson,
    Sorted,
    Filtered,
    Selected,
    Details,
    Query,
    Editing,
}

const WAYS: [Way; 12] = [
    Way::Table,
    Way::Cards,
    Way::Tree,
    Way::Json,
    Way::Find,
    Way::FindInJson,
    Way::Sorted,
    Way::Filtered,
    Way::Selected,
    Way::Details,
    Way::Query,
    Way::Editing,
];

#[test]
fn a_page_costs_the_same_however_much_is_loaded() {
    covers!(UI: "FS-009", "FS-053", "UX-108");
    let mut loading = Loading::new();
    let counted = |loading: &mut Loading, from: usize| {
        while loading.rows() < from {
            loading.more();
        }
        WAYS.map(|way| {
            loading.look(way, true);
            let rows = loading.rows();
            let spent = loading.more();
            loading.look(way, false);
            (rows, spent)
        })
    };
    let few = counted(&mut loading, FEW);
    let many = counted(&mut loading, MANY);
    for ((way, few), many) in WAYS.iter().zip(few).zip(many) {
        // Going through half of what was loaded in between, once, would be more than this.
        let more = u64::try_from((many.0 - few.0) / 2).unwrap();
        assert!(
            many.1 < few.1 + more,
            "{way:?}: {} items for a page after {} rows, {} after {}",
            few.1,
            few.0,
            many.1,
            many.0
        );
    }
}

#[test]
fn a_frame_of_a_large_json_writes_only_the_documents_that_come_into_view() {
    covers!(UI: "UX-111");
    let mut loading = Loading::new();
    while loading.rows() < FEW {
        loading.more();
    }
    loading.look(Way::Json, true);
    // More documents than are kept besides those in view.
    loading
        .rig
        .adapt(&mut loading.stage, window(1_280.0, 1_600.0));
    loading.rig.settle(&mut loading.stage);
    // A line is wider than the window, and its middle is not in it.
    let line = loading.stage.tree().starting("GridCell", "  \"row00003\"");
    let at = (800.0, line.middle().1);
    let mut most = 0;
    for turn in 0..40 {
        let before = documents_written();
        // Three lines, where a document has five.
        loading.stage.scroll(at, (0.0, -60.0));
        if turn > 0 {
            most = most.max(documents_written() - before);
        }
    }
    assert!(
        !has(&mut loading.stage, "GridCell", "  \"row00003\": {"),
        "it scrolled"
    );
    // A build without debug assertions does not count.
    let counted = if cfg!(debug_assertions) { 1..=2 } else { 0..=0 };
    assert!(counted.contains(&most), "{most} documents in one frame");
}
