//! Values edited in their lines of the lists of the panels (UX-105, UX-214): F2 and a double click
//! begin it, and Enter opens as before.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::below::{deep, on};
use crate::cells::open;
use crate::changing::{act, undo};
use crate::editing::{held, is_unsaved, others_set, part};
use crate::firestore::menu_of;
use crate::guarded::mark;
use crate::menus::closes;
use crate::panel_views::{along, cells_in, wide};
use crate::panels::{choose, drawn, heads, in_use};
use crate::rig::{Rig, window};
use crate::say::{assert_says, fill, has, says};
use crate::shell::is_sound;

const ADA: &str = "users/ada";

/// The fields of ada as a list in the second panel.
fn fields(rig: &Rig) -> Stage<AppView> {
    along(rig, &["ada"], PanelView::List)
}

fn types(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    stage.press("ctrl-a");
    stage.enter(text);
    rig.settle(stage);
}

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let node = tree.focused().map(|node| node.name.clone());
    node.unwrap_or_default()
}

fn field(rig: &Rig, path: &str, name: &str) -> Value {
    held(rig, path).unwrap().get(name).unwrap().clone()
}

fn is_edited(stage: &mut Stage<AppView>, field: &str) -> bool {
    has(stage, "Group", field)
}

/// Whether any field of ada is being edited in its line.
fn edits(stage: &mut Stage<AppView>) -> bool {
    let tree = stage.tree();
    let mut groups = tree.all("Group");
    groups.any(|it| it.name.ends_with(" of ada"))
}

#[test]
fn a_value_is_edited_in_its_line_by_f2_and_by_a_double_click() {
    covers!(UI: "UX-105", "UX-214", "FS-095");
    let rig = deep();
    let mut stage = fields(&rig);
    let line = stage.tree().starting("GridCell", "age").clone();
    for by_key in [true, false] {
        if by_key {
            on(&rig, &mut stage, "age", "f2");
        } else {
            open(&rig, &mut stage, "age");
        }
        let input = part(&mut stage, "age of ada", "TextInput", "Value");
        assert_eq!(input.value, "36", "{by_key}");
        assert_eq!(focused(&mut stage), "Value");
        // It lies over its line, which says the name too.
        part(&mut stage, "age of ada", "Label", "age");
        let editor = stage.node("Group", "age of ada").bounds.unwrap();
        let at = line.bounds.unwrap();
        assert!((editor[1] - at[1]).abs() < 2.0, "{editor:?} {at:?}");
        types(&rig, &mut stage, "37");
        assert!(is_unsaved(&mut stage, "users"));
        rig.press(&mut stage, "escape");
        assert!(!edits(&mut stage) && !is_unsaved(&mut stage, "users"));
        assert_eq!(in_use(&mut stage), "ada");
    }
    assert_eq!(rig.network.commits(), 0);
    on(&rig, &mut stage, "age", "f2");
    types(&rig, &mut stage, "37");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Dialog", "Save ada?"));
    assert!(has(&mut stage, "ListItem", "Changed: age"));
    assert_eq!(rig.network.commits(), 0);
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(field(&rig, ADA, "age"), json!({"integerValue": "37"}));
    assert_eq!(rig.network.commits(), 1);
    assert!(focused(&mut stage).starts_with("age"), "the focus returns");
    assert!(focused(&mut stage).contains("37"));
    assert_eq!(heads(&mut stage), ["users", "ada"]);
    undo(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Undo the change");
    assert_eq!(field(&rig, ADA, "age"), json!({"integerValue": "36"}));
}

#[test]
fn enter_opens_as_before_and_so_do_f2_and_a_double_click_on_what_holds_others() {
    covers!(UI: "UX-105", "UX-214");
    let rig = deep();
    let mut stage = fields(&rig);
    // A value is shown whole.
    on(&rig, &mut stage, "name", "enter");
    assert!(!edits(&mut stage));
    assert!(stage.tree().all("Dialog").count() > 0);
    rig.press(&mut stage, "escape");
    for (line, into) in [
        ("address", "address"),
        ("tags", "tags"),
        ("orders", "orders"),
    ] {
        for start in ["enter", "f2", "twice"] {
            if start == "twice" {
                open(&rig, &mut stage, line);
            } else {
                on(&rig, &mut stage, line, start);
            }
            assert_eq!(heads(&mut stage), ["users", "ada", into], "{start}");
            assert_eq!(in_use(&mut stage), into, "{line} {start}");
            assert!(!edits(&mut stage), "{line} {start}");
            choose(&rig, &mut stage, "name");
            assert_eq!(heads(&mut stage), ["users", "ada"]);
        }
    }
    // What a reference refers to is opened by Enter alone.
    on(&rig, &mut stage, "team", "f2");
    assert!(is_edited(&mut stage, "team of ada"));
    rig.press(&mut stage, "escape");
    on(&rig, &mut stage, "team", "enter");
    assert!(!stage.tree().starting("Tab", "blue").name.is_empty());
    for start in ["enter", "f2", "twice"] {
        let mut stage = fields(&rig);
        if start == "twice" {
            open(&rig, &mut stage, "berto");
        } else {
            on(&rig, &mut stage, "berto", start);
        }
        assert!(!stage.tree().starting("Tab", "berto").name.is_empty());
        assert!(!has(&mut stage, "TextInput", "Value"), "{start}");
    }
}

#[test]
fn a_double_click_over_two_lines_edits_neither() {
    covers!(UI: "UX-105");
    let rig = deep();
    let mut stage = fields(&rig);
    let first = stage.tree().starting("GridCell", "age").middle();
    let second = stage.tree().starting("GridCell", "active").middle();
    stage.click_at(first);
    stage.push(second, MouseButton::Left, Modifiers::none(), 2);
    stage.release(second, MouseButton::Left, Modifiers::none());
    rig.settle(&mut stage);
    assert!(!edits(&mut stage));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_value_in_a_map_is_edited_in_its_own_panel_and_from_its_menu() {
    covers!(UI: "UX-105", "UX-214", "FS-095");
    let rig = deep();
    // The same name stands beside the map, and in another document.
    let city = json!({"city": {"stringValue": "Braga"}});
    others_set(&rig, ADA, &city);
    let mut stage = along(&rig, &["ada", "address"], PanelView::List);
    let grid = stage.node("Grid", "Items of address");
    let tree = stage.tree();
    let mut lines = tree.all("GridCell").filter(|it| tree.is_inside(it, &grid));
    let line = lines.find(|it| it.name.starts_with("city")).unwrap();
    stage.click(line);
    rig.press(&mut stage, "f2");
    let input = part(&mut stage, "address.city of ada", "TextInput", "Value");
    assert_eq!(input.value, "Lisbon");
    types(&rig, &mut stage, "Porto");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Save");
    let there = |rig: &Rig| {
        let address = field(rig, ADA, "address");
        address["mapValue"]["fields"]["city"].clone()
    };
    assert_eq!(there(&rig), json!({"stringValue": "Porto"}));
    assert_eq!(field(&rig, ADA, "city"), city["city"]);
    // The menu begins it too.
    act(&rig, &mut stage, "age", "Edit the value");
    assert!(is_edited(&mut stage, "age of ada"));
    rig.press(&mut stage, "escape");
    assert_eq!(rig.network.commits(), 1);
}

#[test]
fn a_value_that_is_not_edited_in_its_line_says_why() {
    covers!(UI: "UX-105", "FS-095");
    let rig = deep();
    let odd = json!({
        "none": {"nullValue": null},
        "text": {"stringValue": "one\ntwo"},
        "wordy": {"stringValue": "large ".repeat(60_000)},
    });
    others_set(&rig, ADA, &odd);
    let mut stage = fields(&rig);
    for line in ["none", "text", "wordy"] {
        on(&rig, &mut stage, line, "f2");
        assert!(!edits(&mut stage), "{line}");
        assert_says(&mut stage, "This value is not typed in its cell.");
        // The menu opens the document at it.
        menu_of(&rig, &mut stage, "GridCell", line);
        assert!(has(&mut stage, "MenuItem", "Edit the value"), "{line}");
        closes(&rig, &mut stage);
    }
    let mut stage = along(&rig, &["ada", "tags"], PanelView::List);
    open(&rig, &mut stage, "[0]");
    assert!(!has(&mut stage, "TextInput", "Value"));
    assert_says(&mut stage, "It is in an array.");
    let mut stage = fields(&rig);
    act(&rig, &mut stage, "ada", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    assert!(held(&rig, ADA).is_none());
    on(&rig, &mut stage, "age", "f2");
    assert!(!edits(&mut stage));
    assert_says(&mut stage, "The document was deleted");
}

#[test]
fn a_read_only_database_is_not_written_from_a_line() {
    covers!(UI: "FS-095", "UX-105");
    let rig = deep();
    let mut stage = fields(&rig);
    mark(&rig, true);
    rig.settle(&mut stage);
    on(&rig, &mut stage, "age", "f2");
    assert!(!edits(&mut stage));
    assert_says(&mut stage, "read-only");
    menu_of(&rig, &mut stage, "GridCell", "age");
    let item = stage.tree().get("MenuItem", "Edit the value").clone();
    assert!(item.disabled && item.description.contains("read-only"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn what_others_wrote_meanwhile_is_not_overwritten_from_a_line() {
    covers!(UI: "FS-095", "UX-105");
    let rig = deep();
    let mut stage = fields(&rig);
    on(&rig, &mut stage, "age", "f2");
    types(&rig, &mut stage, "37");
    let theirs = json!({"age": {"integerValue": "50"}});
    others_set(&rig, ADA, &theirs);
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Save");
    let said = "ada changed while you edited it";
    assert!(has(&mut stage, "Dialog", said));
    assert_eq!(field(&rig, ADA, "age"), theirs["age"]);
}

#[test]
fn a_line_that_is_out_of_view_is_named_and_led_back_to() {
    covers!(UI: "UX-105", "UX-108", "UX-365");
    let rig = deep();
    let many = (0..80).map(|at| (format!("zone{at:02}"), json!({"integerValue": "1"})));
    others_set(&rig, ADA, &Value::Object(many.collect()));
    let mut stage = fields(&rig);
    on(&rig, &mut stage, "age", "f2");
    types(&rig, &mut stage, "37");
    let line = "You are editing age of ada, whose cell is not in view.";
    assert!(!says(&mut stage, line));
    rig.press(&mut stage, "secondary-f");
    stage.enter("zone79");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    assert!(!edits(&mut stage));
    assert_says(&mut stage, line);
    rig.click(&mut stage, "Button", "Go on editing ada");
    let input = part(&mut stage, "age of ada", "TextInput", "Value");
    assert_eq!(input.value, "37");
    assert_eq!(focused(&mut stage), "Value");
    assert!(!says(&mut stage, line));
    // The filter takes its line away, and what was typed stays.
    rig.press(&mut stage, "secondary-f");
    fill(&rig, &mut stage, "Filter ada", "zone5");
    assert!(!edits(&mut stage));
    let line = "You are editing age of ada, which its panel does not show now.";
    assert_says(&mut stage, line);
    // Another filter moves it, and it is typed in its own line there.
    fill(&rig, &mut stage, "Filter ada", "ag");
    let input = part(&mut stage, "age of ada", "TextInput", "Value");
    assert_eq!(input.value, "37");
    let editor = stage.node("Group", "age of ada").bounds.unwrap();
    let shown = stage.tree().starting("GridCell", "age").bounds.unwrap();
    assert!((editor[1] - shown[1]).abs() < 2.0, "{editor:?} {shown:?}");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn what_was_typed_in_a_line_is_kept_when_its_panel_goes() {
    covers!(UI: "UX-365", "UX-105");
    let rig = deep();
    let mut stage = fields(&rig);
    on(&rig, &mut stage, "age", "f2");
    types(&rig, &mut stage, "many");
    // The first press leaves the cell.
    let berto = stage.tree().starting("GridCell", "berto").middle();
    stage.click_at(berto);
    rig.settle(&mut stage);
    choose(&rig, &mut stage, "berto");
    assert_eq!(heads(&mut stage), ["users", "berto"]);
    // The field of the same name of the other document is not being edited.
    assert!(!has(&mut stage, "TextInput", "Value"));
    assert!(is_unsaved(&mut stage, "users"));
    rig.click(&mut stage, "Button", "Go on editing ada");
    let input = part(&mut stage, "age", "TextInput", "Value");
    assert_eq!(input.value, "many");
    assert_eq!(rig.network.commits(), 0);
}

/// The panel can come to be of something else that has a field of the same name.
#[test]
fn the_editor_is_over_no_line_of_another_document_or_map() {
    covers!(UI: "UX-105", "UX-108");
    let rig = deep();
    let home = json!({"home": {"mapValue": {"fields": {"city": {"stringValue": "Braga"}}}}});
    others_set(&rig, ADA, &home);
    let chooses = |stage: &mut Stage<AppView>, level: usize, row: usize| {
        stage.change(|view, window, cx| view.choose_in_panel(level, row, window, cx));
        rig.settle(stage);
    };
    let mut stage = fields(&rig);
    on(&rig, &mut stage, "age", "f2");
    types(&rig, &mut stage, "37");
    chooses(&mut stage, 0, 1);
    assert_eq!(heads(&mut stage), ["users", "berto"]);
    assert!(!is_edited(&mut stage, "age of ada"));
    assert!(is_unsaved(&mut stage, "users"));
    let mut stage = along(&rig, &["ada", "address"], PanelView::List);
    on(&rig, &mut stage, "city", "f2");
    types(&rig, &mut stage, "Porto");
    assert!(is_edited(&mut stage, "address.city of ada"));
    chooses(&mut stage, 1, 5);
    assert_eq!(heads(&mut stage), ["users", "ada", "home"]);
    assert!(!is_edited(&mut stage, "address.city of ada"));
    assert_says(&mut stage, "Go on editing");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_line_that_is_edited_is_sound_and_pictured() {
    covers!(UI: "UX-044", "UX-046");
    let rig = deep();
    let mut stage = fields(&rig);
    on(&rig, &mut stage, "age", "f2");
    types(&rig, &mut stage, "37");
    is_sound("a line in a panel", wide(), &mut stage);
    drawn(&rig, &mut stage, "panels-edit-list");
    rig.adapt(&mut stage, window(360.0, 700.0));
    assert!(is_edited(&mut stage, "age of ada"));
    is_sound("a line in one panel", window(360.0, 700.0), &mut stage);
    let shown = cells_in(&mut stage, "Items of ada");
    assert!(shown.iter().any(|it| it.starts_with("age")), "{shown:?}");
}
