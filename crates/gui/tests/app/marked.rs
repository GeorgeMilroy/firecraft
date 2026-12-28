//! The rows of documents that a change left behind: deleted, or no longer found by the query.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::Modifiers;
use serde_json::Value;

use crate::cells::open;
use crate::changing::{act, undo};
use crate::firestore::{ids, menu_of, select};
use crate::meaning::deletions;
use crate::pictures::pictures;
use crate::querying::{last, run};
use crate::rig::Rig;
use crate::say::{assert_says, has, says};
use crate::several::{peopled, result};

const RESULT: &str = "users, several targets";

/// The people above forty in a tab of their own and in the result of two targets, of which berto
/// is 41 and fumiko and dana are older. Berto becomes younger, and fumiko is deleted.
fn changed(rig: &Rig) -> Stage<AppView> {
    let mut stage = result(rig);
    rig.click(&mut stage, "Tab", "users");
    run(rig, &mut stage);
    assert_eq!(ids(&mut stage), ["berto", "fumiko", "dana"]);
    open(rig, &mut stage, "41");
    stage.press("ctrl-a");
    stage.enter("30");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    // That of the query is behind the question.
    let save = last(&mut stage, "Button", "Save");
    stage.click(&save);
    rig.settle(&mut stage);
    act(rig, &mut stage, "fumiko", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    stage
}

/// Closes the notices, which lie over what is at the bottom.
fn dismiss(rig: &Rig, stage: &mut Stage<AppView>) {
    while has(stage, "Button", "Dismiss") {
        let dismiss = last(stage, "Button", "Dismiss");
        Rig::comes(stage, "Dismiss");
        stage.click(&dismiss);
        rig.settle(stage);
    }
}

/// What the menu of the row `id` offers.
fn offered(rig: &Rig, stage: &mut Stage<AppView>, id: &str) -> Vec<String> {
    menu_of(rig, stage, "GridCell", id);
    let tree = stage.tree();
    let all = tree.all("MenuItem").map(|it| it.name.clone()).collect();
    rig.press(stage, "escape");
    all
}

#[test]
fn a_row_says_that_it_was_deleted_or_no_longer_matches() {
    covers!(UI: "FS-205", "UX-123");
    let rig = peopled();
    let mut stage = changed(&rig);
    let marked = ["berto · No longer matches", "fumiko · Deleted", "dana"];
    assert_eq!(ids(&mut stage), marked);
    assert_says(&mut stage, "2 documents, all loaded");
    assert_says(&mut stage, "1 deleted since");
    assert_says(&mut stage, "1 no longer matches the query");
    let reads = rig.network.sent().len();
    rig.click(&mut stage, "Tab", RESULT);
    let shown: Vec<String> = {
        let tree = stage.tree();
        let cells = tree.all("GridCell").filter(|it| it.column == Some(1));
        cells.map(|it| it.name.clone()).collect()
    };
    assert_eq!(shown[..3], marked);
    assert_says(&mut stage, "4 documents loaded");
    assert_says(&mut stage, "1 deleted since");
    assert_eq!(rig.network.sent().len(), reads);
    // Until the rows are read again.
    rig.click(&mut stage, "Button", "Refresh");
    assert!(!says(&mut stage, "Deleted") && !says(&mut stage, "No longer matches"));
    rig.click(&mut stage, "Tab", "users");
    undo(&rig, &mut stage);
    assert_eq!(
        ids(&mut stage),
        ["berto · No longer matches", "fumiko", "dana"]
    );
    rig.click(&mut stage, "Button", "Refresh");
    assert_eq!(ids(&mut stage), ["fumiko", "dana"]);
}

#[test]
fn nothing_is_done_with_a_deleted_document_but_what_its_row_asks_for() {
    covers!(UI: "FS-205", "SEC-052", "FS-211");
    let rig = peopled();
    let mut stage = changed(&rig);
    let commits = rig.network.commits();
    let of_it = offered(&rig, &mut stage, "fumiko");
    for word in ["Delete", "Edit", "Duplicate", "Start after", "Remove"] {
        assert!(!of_it.iter().any(|it| it.contains(word)), "{of_it:?}");
    }
    assert!(
        of_it.iter().any(|it| it == "Create a document…"),
        "{of_it:?}"
    );
    let of_other = offered(&rig, &mut stage, "berto");
    assert!(of_other.iter().any(|it| it == "Delete the document…"));
    select(&rig, &mut stage, "fumiko", Modifiers::none());
    assert_eq!(deletions(&rig, &mut stage), [""; 0]);
    for keys in ["delete", "secondary-d"] {
        select(&rig, &mut stage, "fumiko", Modifiers::none());
        rig.press(&mut stage, keys);
        assert!(!has(&mut stage, "AlertDialog", "Delete fumiko?"), "{keys}");
        rig.press(&mut stage, "escape");
    }
    // The cell beside it, whose value is still shown, is not edited either.
    let cell = stage.tree().starting("GridCell", "47");
    stage.click(&cell);
    rig.press(&mut stage, "enter");
    assert!(!has(&mut stage, "Group", "age of fumiko"));
    assert_eq!(rig.network.commits(), commits);
}

#[test]
fn the_foot_says_how_many_of_the_selected_rows_are_deleted() {
    covers!(UI: "FS-205", "FS-216", "FS-211");
    let rig = peopled();
    let mut stage = changed(&rig);
    let selects = |stage: &mut Stage<AppView>, [first, last]: [&str; 2], says: &str| {
        select(&rig, stage, first, Modifiers::none());
        select(&rig, stage, last, Modifiers::shift());
        assert_says(stage, says);
    };
    let two = ["berto", "fumiko"];
    selects(&mut stage, two, "2 selected, 1 of them deleted");
    let three = ["berto", "dana"];
    selects(&mut stage, three, "3 selected, 1 of them deleted");
    let of_all = offered(&rig, &mut stage, "dana");
    assert!(
        of_all.iter().any(|it| it.starts_with("Delete 2 documents")),
        "{of_all:?}"
    );
    rig.click(&mut stage, "Tab", RESULT);
    selects(&mut stage, three, "3 selected, 1 of them deleted");
    // Read again, none is.
    rig.click(&mut stage, "Button", "Refresh");
    selects(&mut stage, ["dana", "zoe"], "2 selected");
    assert!(!says(&mut stage, "of them deleted"));
}

#[test]
fn a_result_of_several_targets_acts_on_no_deleted_document() {
    covers!(UI: "FS-205", "FS-211", "SEC-061");
    let rig = peopled();
    let mut stage = changed(&rig);
    rig.click(&mut stage, "Tab", RESULT);
    let of_it = offered(&rig, &mut stage, "fumiko");
    for word in ["Start after", "Copy the document"] {
        assert!(!of_it.iter().any(|it| it.starts_with(word)), "{of_it:?}");
    }
    let of_other = offered(&rig, &mut stage, "dana");
    assert!(of_other.iter().any(|it| it == "Start after this document"));
    select(&rig, &mut stage, "fumiko", Modifiers::none());
    assert_eq!(deletions(&rig, &mut stage), [""; 0]);
    // What it shows can be copied.
    dismiss(&rig, &mut stage);
    act(&rig, &mut stage, "fumiko", "Copy the rows as Typed JSON");
    let copied: Value = serde_json::from_str(&stage.clipboard().unwrap()).unwrap();
    assert_eq!(copied[0]["__id__"], "fumiko");
}

#[test]
fn pictures_of_marked_rows() {
    covers!(UI: "UX-046");
    let rig = peopled();
    let mut stage = changed(&rig);
    dismiss(&rig, &mut stage);
    pictures(&rig, &mut stage, "marked", false);
    rig.click(&mut stage, "Tab", RESULT);
    pictures(&rig, &mut stage, "targets-marked", false);
}
