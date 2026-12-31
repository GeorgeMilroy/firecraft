//! What happens to a question, a text and a selection while another window is in front (UX-121).

use firecraft_gui::app::AppView;
use firecraft_ports::{PlatformKind, Table};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::changing::{act, select_to};
use crate::editing::{beside, held};
use crate::firestore::{collection, menu_of, stocked};
use crate::pictures::first;
use crate::querying::building;
use crate::rig::{PROJECT, Rig};
use crate::say::{assert_says, has};

const REMOVE: &str = "Remove connection";

fn focused(stage: &mut Stage<AppView>) -> (String, String) {
    let tree = stage.tree();
    let now = tree.focused().expect("something has the focus");
    (now.name.clone(), now.value.clone())
}

/// Goes on with Tab until what is named `name` has the focus.
fn tab_to(stage: &mut Stage<AppView>, name: &str) {
    for _ in 0..200 {
        if focused(stage).0 == name {
            return;
        }
        stage.press("tab");
    }
    panic!("Tab does not reach {name}");
}

/// A key acts when it is let go. One that was pressed before another window came to the front, or
/// in that window, is not the answer to the question that is open here.
#[test]
fn a_key_that_was_pressed_in_another_window_answers_no_question() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    let before = rig.connections().len();
    rig.click(&mut stage, "Button", "Actions for Shop, live");
    rig.click(&mut stage, "MenuItem", "Remove");
    rig.read(&mut stage);
    tab_to(&mut stage, REMOVE);
    let ways = [("enter", false), ("enter", true), ("space", true)];
    for (key, repeats) in ways {
        stage.hold(key);
        stage.repeat(key);
        stage.go_away_and_back();
        assert_eq!(focused(&mut stage).0, REMOVE, "the focus comes back");
        // It may still be down, and repeat here.
        if repeats {
            stage.repeat(key);
        }
        stage.let_go(key);
        rig.settle(&mut stage);
        assert!(has(&mut stage, "Button", REMOVE), "{key} answered it");
        assert_eq!(rig.connections().len(), before);
    }
    rig.press(&mut stage, "enter");
    assert!(!has(&mut stage, "Button", REMOVE));
    assert_eq!(rig.connections().len().checked_add(1), Some(before));
}

/// Why a connection cannot be removed is said, with the kind of saved data, and nothing can be
/// confirmed then.
#[test]
fn a_connection_whose_saved_data_is_not_read_is_not_asked_about() {
    covers!(UI: "LOC-023", "ARC-050");
    let rig = stocked();
    let pointer = b"_meta/g1/current/query_history".to_vec();
    rig.saved
        .kv
        .tamper(Table::new("records"), pointer, vec![1, 2, 3]);
    let rig = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    let mut stage = rig.mount(first());
    let before = rig.connections().len();
    rig.click(&mut stage, "Button", "Actions for Shop, live");
    rig.click(&mut stage, "MenuItem", "Remove");
    assert_says(
        &mut stage,
        "This version does not read a part of your saved data",
    );
    assert_says(&mut stage, "Query history");
    let confirm = stage.node("Button", REMOVE);
    assert!(confirm.disabled, "{confirm}");
    assert_eq!(rig.connections().len(), before);
}

/// The project ID is typed, and the field has the focus. An Enter that goes down in another window
/// and is still held repeats here, and deletes nothing. One that is pressed here deletes once.
#[test]
fn an_enter_that_is_still_held_from_another_window_deletes_nothing() {
    covers!(UI: "SEC-052", "FS-216", "UX-121");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    select_to(&rig, &mut stage, "berto", "dana");
    act(&rig, &mut stage, "chidi", "Delete 3 documents…");
    stage.enter(PROJECT);
    rig.settle(&mut stage);
    stage.go_away_and_back();
    for _ in 0..3 {
        stage.repeat("enter");
        rig.settle(&mut stage);
    }
    stage.let_go("enter");
    rig.settle(&mut stage);
    assert_eq!(rig.network.commits(), 0);
    assert!(held(&rig, "users/berto").is_some());
    stage.hold("enter");
    for _ in 0..3 {
        stage.repeat("enter");
        rig.settle(&mut stage);
    }
    stage.let_go("enter");
    rig.settle(&mut stage);
    assert_eq!(rig.network.commits(), 1);
    assert!(held(&rig, "users/berto").is_none());
}

/// Repeats Enter and Space, which went down in another window, and lets them go. After each of them
/// it is as `before` says.
fn from_elsewhere(
    rig: &Rig,
    stage: &mut Stage<AppView>,
    before: impl Fn(&mut Stage<AppView>) -> bool,
) {
    for key in ["enter", "space"] {
        stage.go_away_and_back();
        stage.repeat(key);
        stage.repeat(key);
        stage.let_go(key);
        rig.settle(stage);
        assert!(before(stage), "{key} acted");
    }
}

/// A switch that has the focus is not turned by a key that is still held from another window.
#[test]
fn a_key_that_is_held_from_another_window_changes_no_setting() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Behavior");
    tab_to(&mut stage, "Say when an action succeeded");
    from_elsewhere(&rig, &mut stage, |_| {
        rig.setting("interface.success_toasts") == true
    });
    rig.press(&mut stage, "space");
    assert_eq!(rig.setting("interface.success_toasts"), false);
}

/// Neither does it open the project of production whose row on Home has the focus.
#[test]
fn a_key_that_is_held_from_another_window_opens_no_project() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    let row = stage.tree().starting("Button", "Shop, live, project ");
    tab_to(&mut stage, &row.name);
    from_elsewhere(&rig, &mut stage, |stage| {
        stage.tree().all("Tab").count() == 0
    });
    rig.press(&mut stage, "enter");
    assert_eq!(stage.tree().all("Tab").count(), 1);
}

/// The Enter that chose the entry of a menu is still held when the question comes up. It is no
/// answer to it.
#[test]
fn the_key_that_opened_a_question_does_not_answer_it() {
    covers!(UI: "UX-121", "SEC-052");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    for _ in 0..50 {
        if focused(&mut stage).0 == "Delete the document…" {
            break;
        }
        stage.press("down");
    }
    stage.hold("enter");
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Button", "Delete the document"));
    let asked = focused(&mut stage);
    for _ in 0..3 {
        stage.repeat("enter");
        rig.settle(&mut stage);
    }
    stage.let_go("enter");
    rig.settle(&mut stage);
    assert_eq!(focused(&mut stage), asked, "the question is still there");
    assert_eq!(rig.network.commits(), 0);
}

/// The part of a text that is selected is still selected after another window and after a dialog:
/// what is typed on replaces that part and nothing else.
#[test]
fn the_selected_part_of_a_text_is_as_it_was() {
    covers!(UI: "UX-372");
    let rig = stocked();
    let mut stage = building(&rig);
    let limit = "Limit";
    tab_to(&mut stage, limit);
    stage.enter("1234");
    stage.press("shift-left");
    stage.press("shift-left");
    stage.go_away_and_back();
    assert_eq!(focused(&mut stage), (limit.to_owned(), "1234".to_owned()));
    stage.enter("5");
    assert_eq!(focused(&mut stage).1, "125");
    stage.press("shift-left");
    stage.press("shift-left");
    rig.press(&mut stage, "secondary-k");
    assert_ne!(focused(&mut stage).0, limit, "the palette has the focus");
    rig.press(&mut stage, "escape");
    stage.enter("6");
    assert_eq!(focused(&mut stage), (limit.to_owned(), "16".to_owned()));
}

/// The rows that are selected, and the one that the keys act on, are the same afterwards.
#[test]
fn the_selected_rows_are_as_they_were() {
    covers!(UI: "UX-372");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "GridCell", "berto");
    rig.press(&mut stage, "shift-down");
    let selected = |stage: &mut Stage<AppView>| -> Vec<String> {
        let tree = stage.tree();
        let rows = tree.nodes.iter().filter(|it| it.selected == Some(true));
        rows.map(|it| format!("{} {}", it.role, it.name)).collect()
    };
    let (before, focus) = (selected(&mut stage), focused(&mut stage));
    assert!(before.len() > 2, "{before:?}");
    stage.go_away_and_back();
    assert_eq!(selected(&mut stage), before);
    assert_eq!(focused(&mut stage), focus);
    assert!(!stage.rings().is_empty(), "the focus is seen");
}
