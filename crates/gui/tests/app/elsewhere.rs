//! A connection that leads to another project than before: what was read of the old one is not shown
//! any more, the tab says why, and what is typed is there to be copied or discarded, never saved.

use firecraft_engine::commands::connections::Update;
use firecraft_engine::commands::settings::{
    Choice, ConnectionChoice, Export, ExportParams, FileSection, Import, ImportParams,
};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use serde_json::{Value, json};

use crate::below::{deep, on};
use crate::editing::{beside, has, is_unsaved, select, types};
use crate::firestore::{DEFAULT, collection, says, stocked};
use crate::panel_views::along;
use crate::pictures::{first, pictures};
use crate::rig::{OTHER_PROJECT, Rig};
use crate::several::peopled;
use crate::shell::{is_sound, is_walked, windows};

/// Imports the connection `name` over the one there is, as one to the other project, and has the
/// window take it in.
fn leads_elsewhere(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    turned(rig, name);
    rig.settle(stage);
    rig.network.forget_sent();
}

/// Changes these settings of the connection `name`, as another window does.
pub fn changed(rig: &Rig, name: &str, change: &Value) {
    let of = rig.connections().into_iter().find(|it| it.name == name);
    let mut params = change.clone();
    let connection = json!(of.unwrap().id);
    let all = params.as_object_mut().unwrap();
    all.insert("connection".to_owned(), connection);
    let params = serde_json::from_value(params).unwrap();
    rig.call_elsewhere::<Update>(params, name).unwrap();
}

/// The same as another window does it, which this one has not taken in yet.
pub fn turned(rig: &Rig, name: &str) {
    turned_to(rig, name, OTHER_PROJECT);
}

/// The same with the project `project`.
pub fn turned_to(rig: &Rig, name: &str, project: &str) {
    imported(rig, name, &json!({ "projectId": project }));
}

/// The connection `name` as a file brings it over itself, with `change`.
pub fn imported(rig: &Rig, name: &str, change: &Value) {
    let of = rig.connections().into_iter().find(|it| it.name == name);
    let id = of.unwrap().id;
    let file = rig
        .call::<Export>(ExportParams {
            sections: Some(vec![FileSection::Connections]),
        })
        .unwrap();
    let mut file: Value = serde_json::from_str(&file.contents).unwrap();
    let all = file.get_mut("connections").unwrap().as_array_mut().unwrap();
    all.retain(|it| it["id"] == json!(id));
    let one = all.first_mut().unwrap().as_object_mut().unwrap();
    one.extend(change.as_object().unwrap().clone());
    let of = ["environment", "credential", "hosts", "read_only"];
    rig.call::<Import>(ImportParams {
        contents: file.to_string(),
        sections: vec![FileSection::Connections],
        apply: true,
        confirmed: of.map(|what| format!("connection:{id}:{what}")).to_vec(),
        connections: vec![ConnectionChoice {
            id,
            choice: Choice::Replace,
            name: None,
        }],
        queries: Default::default(),
    })
    .unwrap();
}

const WHY: &str = "is of another project now";

/// The collection with a document of it being edited beside it.
fn edited(rig: &Rig) -> Stage<AppView> {
    let mut stage = beside(rig, "ada");
    rig.click(&mut stage, "Button", "Edit");
    types(rig, &mut stage, "age", "Value", "37");
    stage
}

#[test]
fn a_tab_says_why_its_documents_are_gone_and_keeps_what_is_typed() {
    covers!(UI: "LOC-041", "UX-365");
    let rig = stocked();
    let mut stage = edited(&rig);
    assert!(has(&mut stage, "GridCell", "berto"));
    leads_elsewhere(&rig, &mut stage, "Shop, live");
    assert!(
        !has(&mut stage, "GridCell", "berto"),
        "a row of the old project"
    );
    assert!(says(&mut stage, WHY), "{:?}", stage.tree());
    // What is typed is in view and can be copied, not saved.
    assert!(is_unsaved(&mut stage, "users"));
    let save = stage.tree().get("Button", "Save…").clone();
    assert!(save.disabled, "{save}");
    assert!(
        save.description
            .contains("The connection leads elsewhere now.")
    );
    rig.press(&mut stage, "ctrl-s");
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    // The tab is not closed over it without a question, which cannot save it either.
    rig.press(&mut stage, "secondary-w");
    let tree = stage.tree();
    let all = tree.all("Dialog").chain(tree.all("AlertDialog"));
    assert_eq!(all.count(), 1, "{tree:?}");
    assert!(says(&mut stage, "the connection leads elsewhere now"));
    rig.press(&mut stage, "escape");
    assert!(is_unsaved(&mut stage, "users"));
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
}

#[test]
fn the_new_project_is_read_once_what_is_typed_was_let_go() {
    covers!(UI: "LOC-041", "UX-365");
    let rig = peopled();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "On this machine");
    rig.click(&mut stage, "Button", "Open Firestore");
    rig.click(&mut stage, "TreeItem", "(default)");
    rig.click(&mut stage, "TreeItem", "users");
    select(&rig, &mut stage, "zoe");
    rig.click(&mut stage, "Button", "Details");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "age", "Value", "45");
    leads_elsewhere(&rig, &mut stage, "On this machine");
    for width in [1_280.0, 360.0] {
        stage.resize(width, 800.0);
        rig.settle(&mut stage);
        // The tab is a collection's, so it says which document this is.
        assert!(has(&mut stage, "Label", "users/zoe"), "{width}");
    }
    rig.click(&mut stage, "Button", "Try again");
    let asked = "Leave changes that are not saved?";
    assert!(has(&mut stage, "Dialog", asked));
    assert!(stage.tree().get("Button", "Save").disabled);
    rig.click(&mut stage, "Button", "Stay");
    assert!(is_unsaved(&mut stage, "users"));
    assert!(rig.network.sent().is_empty());
    rig.click(&mut stage, "Button", "Try again");
    rig.click(&mut stage, "Button", "Discard the changes");
    assert!(!is_unsaved(&mut stage, "users"));
    assert!(!has(&mut stage, "Button", "Save…"));
    let sent = rig.network.sent();
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|it| it.contains(OTHER_PROJECT)), "{sent:?}");
}

#[test]
fn a_document_tab_does_the_same() {
    covers!(UI: "LOC-041", "UX-365");
    let rig = stocked();
    let mut stage = edited(&rig);
    rig.click(&mut stage, "Button", "Discard…");
    rig.confirm(&mut stage);
    crate::firestore::menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "age", "Value", "37");
    leads_elsewhere(&rig, &mut stage, "Shop, live");
    assert!(says(&mut stage, WHY), "{:?}", stage.tree());
    assert!(is_unsaved(&mut stage, "ada"));
    assert!(stage.tree().get("Button", "Save…").disabled);
    rig.click(&mut stage, "Button", "Discard…");
    rig.confirm(&mut stage);
    assert!(!is_unsaved(&mut stage, "ada"));
    assert!(!has(&mut stage, "Button", "Save…"));
    assert!(says(&mut stage, WHY));
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
}

#[test]
fn a_tab_without_its_documents_speaks_and_is_walked_in_every_window() {
    covers!(UI: "UX-044", "UX-121");
    let rig = stocked();
    let mut stage = edited(&rig);
    leads_elsewhere(&rig, &mut stage, "Shop, live");
    for setup in windows(&[Pointer::Fine]) {
        rig.adapt(&mut stage, setup);
        rig.settle(&mut stage);
        is_sound("elsewhere", setup, &mut stage);
        is_walked("elsewhere", setup.width, &mut stage);
    }
}

#[test]
fn pictures_of_a_connection_that_leads_elsewhere() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    leads_elsewhere(&rig, &mut stage, "Shop, live");
    pictures(&rig, &mut stage, "elsewhere", false);

    let rig = stocked();
    let mut stage = edited(&rig);
    leads_elsewhere(&rig, &mut stage, "Shop, live");
    pictures(&rig, &mut stage, "elsewhere-edit", false);
}

/// The panels are kept and not drawn: what had the focus in them is not there to take it.
#[test]
fn the_focus_is_on_something_when_a_tab_stops_drawing_its_panels() {
    covers!(UI: "UX-121", "LOC-041");
    for view in [PanelView::List, PanelView::Table, PanelView::Tree] {
        for edits in [false, true] {
            if edits && view == PanelView::List {
                continue;
            }
            for by_itself in [false, true] {
                let rig = deep();
                let mut stage = along(&rig, &["ada", "orders"], view);
                if view == PanelView::Tree {
                    on(&rig, &mut stage, "o-02", "right");
                    on(
                        &rig,
                        &mut stage,
                        "total",
                        if edits { "enter" } else { "up" },
                    );
                } else {
                    let cell = if edits { "2" } else { "o-02" };
                    on(&rig, &mut stage, cell, if edits { "enter" } else { "down" });
                }
                assert_eq!(has(&mut stage, "TextInput", "Value"), edits, "{view:?}");
                if by_itself {
                    // Nothing is left of the collection.
                    rig.network.firestore(|firestore| {
                        for name in ["ada", "berto", "chidi", "dana", "emil", "fumiko", "ghost"] {
                            firestore.remove(DEFAULT, &format!("users/{name}"));
                        }
                    });
                    rig.press(&mut stage, "secondary-r");
                } else {
                    leads_elsewhere(&rig, &mut stage, "Shop, live");
                }
                let said = format!("{view:?} {edits} {by_itself}");
                assert!(stage.tree().focus_owner().is_some(), "{said}");
                rig.press(&mut stage, "tab");
                assert!(stage.tree().focused().is_some(), "{said}");
            }
        }
    }
}
