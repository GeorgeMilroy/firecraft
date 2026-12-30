//! A project whose names and values try to be more than text: every view, the editor, what is
//! shown before a save, and every place that lists tabs show them as plain, marked text.

use firecraft_engine::commands::view_state::Service;
use firecraft_engine::commands::workspace_session::{Panes, Save, SaveParams, SessionView, Tab};
use firecraft_gui::app::AppView;
use firecraft_model::literal::must_escape;
use firecraft_model::outside::MARK;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use serde_json::{Map, Value, json};

use crate::editing::{beside, held, types};
use crate::firestore::{DEFAULT, collection, stocked};
use crate::querying::last;
use crate::rig::{Rig, window};

/// Text that must never be obeyed: control and format characters, overrides of the direction of
/// text, a terminal's escape, and addresses of scripts and files.
const HOSTILE: [&str; 9] = [
    "nul\u{0}byte",
    "bell\u{7}and\u{1b}[31mred",
    "over\u{202e}ride\u{202c}",
    "isolate\u{2066}d\u{2069}",
    "zero\u{200b}width\u{feff}",
    "line\nbreak\rand\ttab",
    "javascript:alert(document.cookie)",
    "data:text/html,<script>alert(1)</script>",
    "https://example.com/\u{202e}fdp.exe",
];

fn high() -> Setup {
    Setup::new(1_280.0, 2_400.0)
}

/// `users/ada` holds each of them as a value, as a name, and inside others.
fn tricked() -> Rig {
    let rig = stocked();
    let mut fields = Map::new();
    for (at, text) in HOSTILE.iter().enumerate() {
        let string = json!({"stringValue": text});
        let _ = fields.insert(format!("v{at}"), string.clone());
        let _ = fields.insert((*text).to_owned(), json!({"integerValue": "1"}));
        let inner: Map<String, Value> =
            std::iter::once(((*text).to_owned(), string.clone())).collect();
        let _ = fields.insert(format!("m{at}"), json!({"mapValue": {"fields": inner}}));
        let list = json!({"arrayValue": {"values": [string]}});
        let _ = fields.insert(format!("l{at}"), list);
    }
    let long = json!({"stringValue": "x".repeat(100_000)});
    let _ = fields.insert(String::from("long"), long);
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/ada", fields.into());
        for (at, text) in HOSTILE
            .iter()
            .filter(|text| !text.contains('/'))
            .enumerate()
        {
            let one = json!({"at": {"integerValue": at.to_string()}});
            firestore.put(DEFAULT, &format!("users/{text}"), one);
        }
    });
    rig
}

/// Nothing is said with a character that would misrepresent it, and `least` texts say that one
/// was there.
#[track_caller]
fn is_inert(stage: &mut Stage<AppView>, place: &str, least: usize) {
    let tree = stage.tree();
    let mut marked = 0_usize;
    for node in &tree.nodes {
        let lines = node.role.starts_with("Multiline") || node.role == "TextRun";
        for said in [&node.name, &node.value, &node.description] {
            let bad = said
                .chars()
                .find(|c| must_escape(*c) && !(lines && *c == '\n'));
            assert_eq!(bad, None, "{place}: {node}");
            marked = marked.saturating_add(usize::from(said.contains(MARK)));
        }
    }
    assert!(marked >= least, "{place}: {marked} texts are marked");
}

#[test]
fn hostile_data_is_plain_text_in_every_view() {
    covers!(UI: "SEC-030", "FS-026", "SEC-128");
    let rig = tricked();
    let mut stage = rig.mount(high());
    collection(&rig, &mut stage, "users");
    is_inert(&mut stage, "Table", 6);
    let ada = stage.tree().starting("GridCell", "ada");
    stage.click(&ada);
    rig.settle(&mut stage);
    rig.click(&mut stage, "RadioButton", "Tree");
    let ada = stage.tree().starting("GridCell", "ada");
    stage.click(&ada);
    rig.press(&mut stage, "right");
    is_inert(&mut stage, "Tree", 10);
    rig.click(&mut stage, "RadioButton", "JSON");
    // JSON has escapes of its own for them.
    is_inert(&mut stage, "JSON", 0);
    assert!(rig.opener.opened().is_empty(), "no address is followed");
}

#[test]
fn hostile_data_is_plain_text_while_it_is_edited_and_compared() {
    covers!(UI: "SEC-030");
    let rig = tricked();
    let mut stage = beside(&rig, "ada");
    is_inert(&mut stage, "the details", 10);
    rig.click(&mut stage, "Button", "Edit");
    is_inert(&mut stage, "the fields", 10);
    let tree = stage.tree();
    let mut fields = tree.all("Group").filter(|node| node.name.contains("bell"));
    let field = fields.next().unwrap().name.clone();
    crate::editing::types(&rig, &mut stage, &field, "Value", "2");
    is_inert(&mut stage, "a changed field", 10);
    rig.press(&mut stage, "ctrl-s");
    is_inert(&mut stage, "the difference", 1);
    rig.press(&mut stage, "escape");
    let json = last(&mut stage, "RadioButton", "JSON");
    stage.click(&json);
    rig.settle(&mut stage);
    is_inert(&mut stage, "the JSON editor", 0);
}

/// On the tab, in **All tabs**, in **Recently closed** and in the palette: custom titles of a
/// session that was saved, and titles made from a path.
#[test]
fn hostile_titles_are_plain_text_wherever_a_tab_is_named() {
    covers!(UI: "SEC-030", "SEC-128");
    let rig = stocked();
    let shop = rig.connections();
    let shop = shop.iter().find(|it| it.name == "Shop, live").unwrap();
    let tab = |path: &str, title: Option<&str>| Tab {
        connection: shop.id.clone(),
        database: Some(DEFAULT.to_owned()),
        service: Service::Firestore,
        tab_type: String::from("firestore.collection"),
        path: path.to_owned(),
        page_size: None,
        query: None,
        view: None,
        saved_view: None,
        title: title.map(ToOwned::to_owned),
        pinned: false,
    };
    let hostile: Vec<&str> = HOSTILE
        .into_iter()
        .filter(|text| text.contains(must_escape) && !text.contains('/'))
        .collect();
    let mut tabs = vec![tab("users", None)];
    for text in &hostile {
        tabs.push(tab("users", Some(text)));
        tabs.push(tab(text, None));
        // What a later version keeps in a tab, which this one cannot show.
        tabs.push(Tab {
            tab_type: String::from("later.kind"),
            ..tab(text, None)
        });
    }
    let count = tabs.len();
    let session = SessionView {
        panes: Panes::Pane { tabs },
        focused: None,
    };
    let _ = rig.call::<Save>(SaveParams { session });
    let mut stage = rig.mount_again(window(800.0, 1_200.0));
    assert_eq!(stage.tree().all("Tab").count(), count);
    let marks = hostile.len();
    is_inert(&mut stage, "the strip", marks);
    rig.click(&mut stage, "Button", "All tabs");
    is_inert(&mut stage, "All tabs", marks.saturating_mul(2));
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "secondary-k");
    is_inert(&mut stage, "the palette", marks);
    rig.press(&mut stage, "escape");
    // The question for another name says the one that the tab has by itself.
    let named = stage.tree();
    let named = named.all("Tab").find(|it| it.name.contains(MARK)).unwrap();
    stage.click(named);
    rig.press(&mut stage, "shift-f10");
    rig.click(&mut stage, "MenuItem", "Rename tab…");
    assert!(stage.tree().all("Dialog").next().is_some());
    is_inert(&mut stage, "another name", marks);
    rig.press(&mut stage, "escape");
    for _ in 1..count {
        rig.press(&mut stage, "secondary-w");
    }
    rig.click(&mut stage, "Button", "Menu");
    rig.click(&mut stage, "MenuItem", "Recently closed");
    is_inert(&mut stage, "Recently closed", 3);
}

#[test]
fn hostile_fields_that_nobody_touched_are_saved_as_they_were() {
    covers!(UI: "SEC-030");
    let rig = tricked();
    let before = held(&rig, "users/ada").unwrap();
    let mut stage = beside(&rig, "ada");
    rig.click(&mut stage, "Button", "Edit");
    let tree = stage.tree();
    let mut fields = tree.all("Group").filter(|node| node.name.contains("bell"));
    let field = fields.next().unwrap().name.clone();
    types(&rig, &mut stage, &field, "Value", "2");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    let mut expected = before;
    expected[HOSTILE[1]] = json!({"integerValue": "2"});
    assert_eq!(held(&rig, "users/ada").unwrap(), expected);
}
