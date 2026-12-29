//! Expand value: the whole of one value over its cell.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::columns::wide;
use crate::firestore::{DEFAULT, collection, menu_of, stocked};
use crate::pictures::{first, pictures};
use crate::rig::Rig;
use crate::say::{assert_says, has};

fn lines(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let dialog = tree.all("Dialog").next().unwrap().clone();
    let cells = tree.all("GridCell");
    let inside = cells.filter(|cell| tree.is_inside(cell, &dialog));
    inside.map(|cell| cell.name.clone()).collect()
}

fn expand(rig: &Rig, stage: &mut Stage<AppView>, cell: &str) {
    menu_of(rig, stage, "GridCell", cell);
    rig.click(stage, "MenuItem", "Expand value");
}

fn with(id: &str, fields: serde_json::Value) -> Rig {
    let rig = stocked();
    rig.network
        .firestore(|documents| documents.put(DEFAULT, &format!("notes/{id}"), fields.clone()));
    rig
}

#[test]
fn a_map_is_shown_whole_folds_and_is_copied() {
    covers!(UI: "UX-107", "UX-111");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let before = rig.network.sent().len();
    let cell = stage.tree().starting("GridCell", "{city:");
    // The mark that ends the value, at the right edge of its cell.
    let bounds = cell.bounds.unwrap();
    stage.click_at((bounds[2] - 12.0, f32::midpoint(bounds[1], bounds[3])));
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Dialog", "address of ada"));
    let shown = lines(&mut stage).join("\n");
    assert!(
        shown.contains("$geopoint") && shown.contains("Lisbon"),
        "{shown}"
    );
    pictures(&rig, &mut stage, "expanded-map", false);
    let all = lines(&mut stage).len();
    // The first line opens the whole of it.
    rig.press(&mut stage, "home left");
    assert!(lines(&mut stage).len() < all, "it is folded");
    rig.press(&mut stage, "secondary-c");
    assert!(stage.clipboard().unwrap().contains("Lisbon"));
    rig.press(&mut stage, "escape");
    assert_eq!(stage.tree().all("Dialog").count(), 0);
    assert_eq!(rig.network.sent().len(), before, "nothing was read");
    // The focus is in the table again, at the cell.
    let owner = stage.tree().focus_owner().unwrap().name.clone();
    assert_eq!(owner, "Documents of users");
    let focused = stage.tree().focused().unwrap().name.clone();
    assert!(focused.starts_with("{city:"), "{focused}");
}

#[test]
fn a_press_elsewhere_in_a_cell_expands_nothing() {
    covers!(UI: "UX-107");
    let rig = stocked();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    let cell = stage.tree().starting("GridCell", "{city:");
    stage.click(&cell);
    // One that fits has no such mark.
    let fits = stage.node("GridCell", "Ada Example").bounds.unwrap();
    stage.click_at((fits[2] - 12.0, f32::midpoint(fits[1], fits[3])));
    rig.settle(&mut stage);
    assert_eq!(stage.tree().all("Dialog").count(), 0);
}

#[test]
fn a_long_text_is_wrapped_and_hidden_characters_are_marked() {
    covers!(UI: "UX-107");
    let text = format!("{}\nlast\u{202e}line", "one two three ".repeat(300));
    let rig = with("long", json!({"text": {"stringValue": text.clone()}}));
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "notes");
    let cell = stage.tree().starting("GridCell", "one two");
    expand(&rig, &mut stage, &cell.name);
    let dialog = stage.tree().all("Dialog").next().unwrap().clone();
    assert_eq!(dialog.description, "String. Shown approximately");
    pictures(&rig, &mut stage, "expanded-text", true);
    let shown = lines(&mut stage);
    assert!(shown.len() > 5 && shown.iter().all(|line| line.len() < 200));
    rig.press(&mut stage, "secondary-end");
    let shown = lines(&mut stage).join("\n");
    assert!(
        shown.contains("last") && !shown.contains('\u{202e}'),
        "{shown}"
    );
    rig.click(&mut stage, "Button", "Copy value");
    assert!(
        stage.clipboard().unwrap().contains("last\u{202e}line"),
        "the exact value"
    );
}

/// From the keyboard alone, in the table and in the tree.
#[test]
fn a_text_that_is_cut_says_how_long_it_is_and_is_reached_with_the_keys() {
    covers!(UI: "UX-107", "UX-123");
    let text = "The quick brown fox jumps over the lazy dog. ".repeat(60);
    let rig = with("long", json!({"text": {"stringValue": text.clone()}}));
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "notes");
    for view in ["Table", "Tree"] {
        rig.click(&mut stage, "RadioButton", view);
        let said = "cut short; 2,700 characters in all";
        rig.click(&mut stage, "GridCell", "long");
        rig.press(
            &mut stage,
            if view == "Table" {
                "right"
            } else {
                "right down"
            },
        );
        assert_says(&mut stage, said);
        rig.press(&mut stage, "shift-f10");
        let expand = stage.node("MenuItem", "Expand value");
        assert!(!expand.disabled);
        for _ in 0..30 {
            if stage.tree().focused().unwrap().name == "Expand value" {
                break;
            }
            rig.press(&mut stage, "down");
        }
        rig.press(&mut stage, "enter");
        assert!(has(&mut stage, "Dialog", "text of long"), "{view}");
        stage.set_clipboard("nothing");
        rig.click(&mut stage, "Button", "Copy value");
        assert_eq!(stage.clipboard().as_ref(), Some(&text), "{view}");
        rig.press(&mut stage, "escape");
        assert_eq!(stage.tree().all("Dialog").count(), 0, "{view}");
    }
}

#[test]
fn a_value_above_a_mebibyte_says_so_and_draws_only_what_is_in_view() {
    covers!(UI: "UX-107", "UX-111");
    let text = "word ".repeat(220_000);
    let rig = with("large", json!({"text": {"stringValue": text}}));
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "notes");
    let cell = stage.tree().starting("GridCell", "word word");
    expand(&rig, &mut stage, &cell.name);
    assert_says(&mut stage, "larger than 1 MiB");
    assert!(lines(&mut stage).len() < 60);
    pictures(&rig, &mut stage, "expanded-large", true);
}

#[test]
fn a_press_outside_closes_it() {
    covers!(UI: "UX-107");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let cell = stage.tree().starting("GridCell", "{city:");
    expand(&rig, &mut stage, &cell.name);
    assert!(has(&mut stage, "Dialog", "address of ada"));
    let ada = stage.node("GridCell", "ada");
    stage.click(&ada);
    rig.settle(&mut stage);
    assert_eq!(stage.tree().all("Dialog").count(), 0);
}

#[test]
fn a_value_of_the_tree_is_expanded_too() {
    covers!(UI: "UX-107", "UX-111");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "Tree");
    rig.click(&mut stage, "GridCell", "ada");
    rig.press(&mut stage, "right");
    expand(&rig, &mut stage, "address");
    assert!(has(&mut stage, "Dialog", "address of ada"));
    assert!(lines(&mut stage).join("\n").contains("$geopoint"));
    rig.press(&mut stage, "escape");
    // A document is not a value.
    menu_of(&rig, &mut stage, "GridCell", "ada");
    assert!(has(&mut stage, "MenuItem", "Copy ID"));
    assert!(!has(&mut stage, "MenuItem", "Expand value"));
}

#[test]
fn the_title_names_a_field_whole_when_it_has_a_slash() {
    covers!(UI: "UX-107");
    let rig = with(
        "n1",
        json!({"pay/secret": {"stringValue": "long ".repeat(80)}}),
    );
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "notes");
    let cell = stage.tree().starting("GridCell", "long ").name.clone();
    expand(&rig, &mut stage, &cell);
    let title = stage.tree().all("Dialog").next().unwrap().name.clone();
    assert_eq!(title, "`pay/secret` of n1");
}
