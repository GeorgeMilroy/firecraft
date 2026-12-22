//! What the interface keeps through commands: the workspace session (UX-024), the saved views
//! and remembered layouts of a resource pattern (UX-213, UX-101), and the IDs made on the
//! device (UX-317).

use std::sync::Arc;

use firecraft_model::{Category, Error};
use firecraft_ports::fakes::FakeRandom;
use firecraft_store::Family;
use firecraft_store::records::RecordId;
use firecraft_store::retention::Place;
use firecraft_store::workspace::{self, PaneNode, SavedViews, SessionTab, WorkspaceSession};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;
use serde_json::{Value, json};

use super::{Rig, WITH_VAULT, rig};
use crate::commands::view_state::{MAX_VIEW_BYTES, ViewState};
use crate::commands::workspace_session::{SESSION_INVALID, SESSION_UNREADABLE};
use crate::commands::{data_views, utilities, workspace_session};
use crate::connections::view::UNKNOWN;

const GONE: &str = "99999999-9999-4999-8999-999999999999";

fn tab(connection: &str, path: &str) -> Value {
    json!({
        "connection": connection,
        "database": "(default)",
        "service": "firestore",
        "tab_type": "firestore.collection",
        "path": path,
        "page_size": 50,
        "query": 7,
        "view": {
            "view_kind": "table", "columns": "[1]", "sort": "[]", "filter": null, "preview": "{}"
        },
        "saved_view": "Open orders",
        "title": null,
        "pinned": true,
    })
}

fn pane(tabs: &[Value]) -> Value {
    json!({ "pane": { "tabs": tabs } })
}

fn split(ratio: u32, first: &Value, second: &Value) -> Value {
    json!({ "split": { "direction": "vertical", "ratio": ratio, "first": first, "second": second } })
}

impl Rig {
    fn save_session(&self, panes: &Value, focused: &Value) -> Result<Value, Error> {
        self.run(
            "workspace_session.save",
            &json!({ "session": { "panes": panes, "focused": focused } }),
        )
    }

    fn session(&self) -> Value {
        self.run("workspace_session.get", &json!({})).unwrap()["session"].clone()
    }

    fn save_view(&self, extra: &Value) -> Result<Value, Error> {
        let mut params = json!({ "service": "firestore", "pattern": "users/{uid}/orders" });
        super::merge(&mut params, extra);
        self.run("data_views.save", &params)
    }

    fn views(&self, extra: &Value) -> Value {
        let mut params = json!({ "service": "firestore", "pattern": "users/{uid}/orders" });
        super::merge(&mut params, extra);
        self.run("data_views.list", &params).unwrap()
    }
}

fn state(columns: &str) -> Value {
    json!({
        "view_kind": "table", "columns": columns, "sort": "[]", "filter": "[\"total\"]",
        "preview": "{}"
    })
}

/// The session is saved whole and restored by the next run, every member of a tab as given
/// (UX-024).
#[test]
fn the_session_is_restored_as_it_was_saved() {
    covers!("UX-024", "UX-359");
    let rig = rig();
    let id = rig.emulator();
    assert_eq!(rig.session(), Value::Null);
    let panes = split(
        3_000,
        &pane(&[tab(&id, "users"), tab(&id, "orders")]),
        &pane(&[tab(&id, "products")]),
    );
    let focused = json!({ "pane": 0, "tab": 1 });
    assert_eq!(
        rig.save_session(&panes, &focused).unwrap(),
        json!({ "tabs": 3 })
    );
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(rig.session(), json!({ "panes": panes, "focused": focused }));
}

/// A tab of each service, and a split side by side, come back as they were (UX-024).
#[test]
fn a_tab_of_each_service_and_a_split_side_by_side_are_restored() {
    covers!("UX-024");
    let rig = rig();
    let id = rig.emulator();
    let of = |service: &str| {
        let mut tab = tab(&id, "a");
        tab["service"] = json!(service);
        pane(&[tab])
    };
    let mut panes = split(5_000, &of("storage"), &of("database"));
    panes["split"]["direction"] = json!("horizontal");
    rig.save_session(&panes, &Value::Null).unwrap();
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(rig.session()["panes"], panes);
}

/// The `Debug` forms of tabs, views and layouts, and of what saves them, hold no path, title,
/// name, column or filter (SEC-040, SEC-091).
#[test]
fn no_debug_form_of_saved_work_shows_a_name_a_path_or_a_value() {
    covers!("SEC-040", "SEC-091");
    const HIDDEN: &str = "s3cret-value";
    fn shown<T: serde::de::DeserializeOwned + std::fmt::Debug>(value: Value) -> String {
        format!("{:?}", serde_json::from_value::<T>(value).unwrap())
    }
    let mut hidden = state(HIDDEN);
    hidden["filter"] = json!(HIDDEN);
    let mut titled = tab(GONE, HIDDEN);
    titled["title"] = json!(HIDDEN);
    titled["view"] = hidden.clone();
    let values = json!({ "connection": GONE, "database": HIDDEN, "values": HIDDEN });
    let layout = json!({ "columns": HIDDEN, "preview": HIDDEN });
    let of = |extra: Value| {
        let mut params = json!({ "service": "storage", "pattern": HIDDEN });
        super::merge(&mut params, &extra);
        params
    };
    for (form, expected) in [
        (
            shown::<workspace_session::Tab>(titled),
            format!("Tab {{ connection: {GONE:?}, service: Firestore, pinned: true, .. }}"),
        ),
        (
            shown::<ViewState>(hidden.clone()),
            "ViewState { filter: true, .. }".to_owned(),
        ),
        (
            shown::<data_views::FilterValues>(values.clone()),
            format!("FilterValues {{ connection: {GONE:?}, .. }}"),
        ),
        (
            shown::<data_views::ListParams>(of(json!({ "database": HIDDEN }))),
            "ListParams { service: Storage, .. }".to_owned(),
        ),
        (
            shown::<data_views::SaveParams>(of(json!({
                "name": HIDDEN, "view": hidden, "filter_values": values, "rename_to": HIDDEN,
                "default": true,
            }))),
            "SaveParams { service: Storage, default: Some(true), replace: false, .. }".to_owned(),
        ),
        (
            shown::<data_views::DeleteParams>(of(json!({ "name": HIDDEN }))),
            "DeleteParams { service: Storage, .. }".to_owned(),
        ),
        (
            shown::<data_views::Layout>(layout.clone()),
            "Layout { .. }".to_owned(),
        ),
        (
            shown::<data_views::GetLayoutParams>(of(json!({}))),
            "GetLayoutParams { service: Storage, .. }".to_owned(),
        ),
        (
            shown::<data_views::SaveLayoutParams>(of(json!({ "layout": layout }))),
            "SaveLayoutParams { service: Storage, .. }".to_owned(),
        ),
        (
            format!(
                "{:?}",
                data_views::SavedViewShown {
                    name: HIDDEN.to_owned(),
                    default: true,
                    view: serde_json::from_value(state(HIDDEN)).unwrap(),
                    filter_values: Some(HIDDEN.to_owned()),
                    filter_values_withheld: false,
                }
            ),
            "SavedViewShown { default: true, filter_values_withheld: false, .. }".to_owned(),
        ),
        (
            format!(
                "{:?}",
                data_views::SaveOutput {
                    name: HIDDEN.to_owned(),
                    default: false,
                    replaced: true,
                    session_only: false,
                }
            ),
            "SaveOutput { default: false, replaced: true, session_only: false, .. }".to_owned(),
        ),
    ] {
        assert_eq!(form, expected);
    }
}

/// What rounding, an older build or a removed connection explains is repaired; a tab whose
/// connection does not exist and a workspace no build writes are refused, and change nothing
/// (UX-024, UX-022).
#[test]
fn a_session_is_repaired_or_refused_as_a_whole() {
    covers!("UX-024", "UX-022", "UX-307");
    let rig = rig();
    let id = rig.emulator();
    let mut titled = tab(&id, "orders");
    titled["title"] = json!(format!("  {}", "x".repeat(200)));
    let mut untitled = tab(&id, "users");
    untitled["title"] = json!("   ");
    // An empty pane between two others, a ratio out of its range, two titles, and a focus that
    // names no tab of the last pane.
    let panes = split(
        60_000,
        &pane(&[untitled]),
        &split(5_000, &pane(&[]), &pane(&[titled, tab(&id, "a")])),
    );
    rig.save_session(&panes, &json!({ "pane": 2, "tab": 9 }))
        .unwrap();
    let mut kept = tab(&id, "orders");
    kept["title"] = json!("x".repeat(120));
    let expected = json!({
        "panes": split(
            5_000,
            &pane(&[tab(&id, "users")]),
            &pane(&[kept, tab(&id, "a")]),
        ),
        "focused": { "pane": 1, "tab": 0 },
    });
    assert_eq!(rig.session(), expected);

    let refused = rig
        .save_session(&pane(&[tab(GONE, "users")]), &Value::Null)
        .unwrap_err();
    assert_eq!(refused.code(), UNKNOWN);
    let one = pane(&[tab(&id, "users")]);
    let two = split(5_000, &one, &one);
    let five = split(5_000, &split(5_000, &two, &one), &two);
    let refused = rig.save_session(&five, &Value::Null).unwrap_err();
    assert_eq!(refused.code(), SESSION_INVALID);
    let deep = (0..4).fold(one.clone(), |panes, _| split(5_000, &panes, &pane(&[])));
    let refused = rig.save_session(&deep, &Value::Null).unwrap_err();
    assert_eq!(refused.code(), SESSION_INVALID);
    assert_eq!(refused.fact("limit"), Some(3_u64.into()));
    assert_eq!(rig.session(), expected, "nothing was changed");
}

/// The tabs of a connection that is gone are not restored, and the focus stays on its tab.
#[test]
fn a_tab_of_a_connection_that_is_gone_is_not_restored() {
    covers!("UX-024");
    let rig = rig();
    let id = rig.emulator();
    let gone = RecordId::parse(GONE).unwrap();
    rig.with_store(async |store| {
        let kept = |connection_id: &RecordId, path: &str| SessionTab {
            connection_id: connection_id.clone(),
            database_id: None,
            service: workspace::Service::Firestore,
            tab_type: String::from("connection.overview"),
            path: path.to_owned(),
            page_size: None,
            query: None,
            view: None,
            saved_view: None,
            title: None,
            pinned: false,
        };
        let here = RecordId::parse(&id).unwrap();
        let session = WorkspaceSession {
            panes: PaneNode::Pane {
                tabs: vec![kept(&gone, "x"), kept(&here, "y"), kept(&here, "z")],
            },
            focused: Some(workspace::FocusedTab { pane: 0, tab: 2 }),
        };
        workspace::save_session(store, session).await.unwrap();
    });
    let session = rig.session();
    let tabs = session["panes"]["pane"]["tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 2);
    assert_eq!(session["focused"], json!({ "pane": 0, "tab": 1 }));
}

/// A stored session no build writes is one that cannot be read: it is reported, nothing is
/// saved over it, and it goes when the user clears the family (UX-024, LOC-015).
#[test]
fn an_unreadable_session_is_reported_and_never_saved_over() {
    covers!("UX-024", "LOC-015");
    let rig = rig();
    let id = rig.emulator();
    rig.with_store(async |store| {
        let empty = || PaneNode::Pane { tabs: Vec::new() };
        let panes = (0..6).fold(empty(), |panes, _| PaneNode::Split {
            direction: workspace::Direction::Vertical,
            ratio: 5_000,
            first: Box::new(panes),
            second: Box::new(empty()),
        });
        let session = WorkspaceSession {
            panes,
            focused: None,
        };
        workspace::save_session(store, session).await.unwrap();
    });
    let refused = rig.run("workspace_session.get", &json!({})).unwrap_err();
    assert_eq!(refused.code(), SESSION_UNREADABLE);
    let one = pane(&[tab(&id, "users")]);
    let refused = rig.save_session(&one, &Value::Null).unwrap_err();
    assert_eq!(refused.code(), SESSION_UNREADABLE);
    rig.confirmed(
        "data.clear",
        &json!({ "family": "workspace_session" }),
        "workspace_session",
    )
    .unwrap();
    rig.save_session(&one, &Value::Null).unwrap();
    assert_eq!(rig.session()["panes"], one);
}

fn any_panes(depth: u32) -> BoxedStrategy<PaneNode> {
    let tab = (
        "[a-z]{1,4}",
        prop::option::of(" {0,2}[a-zé ]{0,130}"),
        any::<bool>(),
    )
        .prop_map(|(path, title, pinned)| SessionTab {
            connection_id: RecordId::parse(GONE).unwrap(),
            database_id: None,
            service: workspace::Service::Firestore,
            tab_type: String::from("firestore.collection"),
            path,
            page_size: None,
            query: Some(3),
            view: None,
            saved_view: None,
            title,
            pinned,
        });
    let pane = prop::collection::vec(tab, 0..3).prop_map(|tabs| PaneNode::Pane { tabs });
    pane.prop_recursive(depth, 12, 2, |inner| {
        (any::<u16>(), inner.clone(), inner).prop_map(|(ratio, first, second)| PaneNode::Split {
            direction: workspace::Direction::Horizontal,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        })
    })
    .boxed()
}

proptest! {
    #![proptest_config(config(256))]

    /// What the session's reader accepts reads back equal once written, its repairs change
    /// nothing a second time, and its focus names a tab; what the reader refuses it refuses
    /// whole (UX-024).
    #[test]
    fn a_session_the_reader_accepts_reads_back_equal(
        panes in any_panes(5),
        focused in prop::option::of((0_u32..6, 0_u32..4)),
    ) {
        covers!("UX-024");
        let session = WorkspaceSession {
            panes,
            focused: focused.map(|(pane, tab)| workspace::FocusedTab { pane, tab }),
        };
        let text = serde_json::to_vec(&session).unwrap();
        let version = workspace::Session::SPEC.schema_version();
        let read = workspace::Session::decode(version, &text);
        prop_assert_eq!(read.is_some(), workspace::check_session(&session).is_ok());
        if let Some(read) = read {
            prop_assert_eq!(&read, &session);
            let repaired = workspace::repaired(read, |_| true);
            prop_assert_eq!(&workspace::repaired(repaired.clone(), |_| true), &repaired);
            let mut tabs = Vec::new();
            let mut waiting = vec![&repaired.panes];
            while let Some(part) = waiting.pop() {
                match part {
                    PaneNode::Pane { tabs: kept } => tabs.push(kept.len()),
                    PaneNode::Split { first, second, .. } => waiting.extend([&**second, &**first]),
                }
            }
            if let Some(focused) = repaired.focused {
                prop_assert!(focused.tab < u32::try_from(tabs[focused.pane as usize]).unwrap());
            }
            let text = serde_json::to_vec(&repaired).unwrap();
            prop_assert_eq!(workspace::Session::decode(version, &text), Some(repaired));
        }
    }
}

/// A view with a filter saved on one connection shows no filter value on another connection or
/// database, and says so (UX-213).
#[test]
fn a_saved_view_gives_its_filter_values_only_where_they_were_saved() {
    covers!("UX-213", "SEC-091");
    let rig = rig();
    let here = rig.emulator();
    let other = rig.token();
    rig.save_view(&json!({
        "name": "  Big orders ", "view": state("[1]"),
        "filter_values": { "connection": here, "database": "(default)", "values": "[\"secret-value\"]" },
    }))
    .unwrap();
    let rig = rig.restarted(&WITH_VAULT);
    let on_it = rig.views(&json!({ "connection": here, "database": "(default)" }));
    assert_eq!(on_it["views"][0]["name"], "Big orders");
    assert_eq!(on_it["views"][0]["view"], state("[1]"));
    assert_eq!(on_it["views"][0]["filter_values"], "[\"secret-value\"]");
    assert_eq!(on_it["views"][0]["filter_values_withheld"], false);
    for elsewhere in [
        json!({ "connection": other, "database": "(default)" }),
        json!({ "connection": here, "database": "orders-db" }),
        json!({}),
    ] {
        let shown = rig.views(&elsewhere);
        assert_eq!(shown["views"][0]["filter_values_withheld"], true);
        assert!(!shown.to_string().contains("secret-value"), "{shown}");
    }
    assert!(!rig.logged().contains("secret-value"));
}

/// A name that exists is replaced only when the call says so, a renamed view keeps its state,
/// and a pattern has one default (UX-213, UX-101).
#[test]
fn a_view_is_replaced_renamed_and_made_the_default_as_the_call_says() {
    covers!("UX-213");
    let rig = rig();
    let code = |result: Result<Value, Error>| result.unwrap_err().code().as_str().to_owned();
    rig.save_view(&json!({ "name": "A", "view": state("[1]"), "default": true }))
        .unwrap();
    rig.save_view(&json!({ "name": "B", "view": state("[2]") }))
        .unwrap();
    assert_eq!(
        code(rig.save_view(&json!({ "name": "A", "view": state("[3]") }))),
        "data_views.name_exists"
    );
    let replaced = rig
        .save_view(&json!({ "name": "A", "view": state("[3]"), "replace": true }))
        .unwrap();
    assert_eq!(
        replaced,
        json!({ "name": "A", "default": true, "replaced": true, "session_only": false })
    );
    assert_eq!(
        code(rig.save_view(&json!({ "name": "B", "rename_to": "A" }))),
        "data_views.name_exists"
    );
    rig.save_view(&json!({ "name": "B", "rename_to": "C", "default": true }))
        .unwrap();
    let views = rig.views(&json!({}));
    let rows: Vec<_> = views["views"]
        .as_array()
        .unwrap()
        .iter()
        .map(|view| {
            (
                view["name"].clone(),
                view["default"].clone(),
                view["view"]["columns"].clone(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (json!("A"), json!(false), json!("[3]")),
            (json!("C"), json!(true), json!("[2]")),
        ]
    );
    for (params, expected) in [
        (json!({ "name": "None" }), "data_views.not_found"),
        (
            json!({ "name": "None", "rename_to": "D" }),
            "data_views.not_found",
        ),
        (
            json!({ "name": " ", "view": state("[]") }),
            "data_views.name_invalid",
        ),
        (
            json!({ "name": "x".repeat(121), "view": state("[]") }),
            "data_views.name_invalid",
        ),
        (
            json!({ "name": "D", "pattern": "", "view": state("[]") }),
            "data_views.pattern_invalid",
        ),
        (
            json!({ "name": "D", "view": state(&"x".repeat(MAX_VIEW_BYTES)) }),
            "data_views.state_too_large",
        ),
        (
            json!({ "name": "D", "view": state("[]"), "filter_values": { "connection": GONE, "database": "d", "values": "[]" } }),
            "connections.unknown",
        ),
        (
            json!({ "name": "A", "filter_values": { "connection": GONE, "database": "d", "values": "[]" } }),
            "data_views.values_without_view",
        ),
    ] {
        assert_eq!(code(rig.save_view(&params)), expected);
    }
    assert_eq!(rig.views(&json!({}))["views"].as_array().unwrap().len(), 2);
}

/// Deleting a view is confirmed with its name, and takes the copy kept before a migration with
/// it (UX-213, SEC-124, LOC-073).
#[test]
fn a_saved_view_is_deleted_on_confirmation() {
    covers!("UX-213", "SEC-124", "LOC-073");
    let rig = rig();
    rig.save_view(&json!({ "name": "A", "view": state("[1]"), "default": true }))
        .unwrap();
    rig.make_copy();
    let params = json!({ "service": "firestore", "pattern": "users/{uid}/orders", "name": "A" });
    let refused = rig.run("data_views.delete", &params).unwrap_err();
    assert_eq!(refused.code(), crate::CONFIRMATION_REQUIRED);
    assert_eq!(
        refused.fact("confirm_with").unwrap().to_string(),
        "[view_name]"
    );
    assert_eq!(refused.fact("deletes_premigration_copy"), Some(true.into()));
    assert!(rig.has_copy());
    let deleted = rig.confirmed("data_views.delete", &params, "A").unwrap();
    assert_eq!(deleted, json!({ "was_default": true }));
    assert!(!rig.has_copy());
    assert_eq!(rig.views(&json!({}))["views"], json!([]));
}

/// A pattern's layout and preview are remembered apart from its saved views (UX-101, UX-209).
#[test]
fn a_layout_is_remembered_per_pattern() {
    covers!("UX-359");
    let rig = rig();
    let of = |pattern: &str| json!({ "service": "firestore", "pattern": pattern });
    let get = |rig: &Rig, pattern| {
        rig.run("data_views.layouts.get", &of(pattern)).unwrap()["layout"].clone()
    };
    assert_eq!(get(&rig, "users"), Value::Null);
    let layout = json!({ "columns": "[{\"width\":64}]", "preview": "\"none\"" });
    let mut params = of("users");
    params["layout"] = layout.clone();
    rig.run("data_views.layouts.save", &params).unwrap();
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(get(&rig, "users"), layout);
    assert_eq!(get(&rig, "orders"), Value::Null);
    let listed = rig.run("data_views.list", &of("users")).unwrap();
    assert_eq!(listed["views"], json!([]), "a layout is not a saved view");
}

/// On the web below the root of the origin the views are kept for the session only, and those
/// the store holds are neither read nor changed (SEC-079).
#[test]
fn below_the_root_saved_views_last_for_the_session() {
    covers!("UX-213");
    let rig = rig();
    rig.save_view(&json!({ "name": "Kept", "view": state("[1]") }))
        .unwrap();
    rig.engine.set_place(Place::BelowRoot);
    assert_eq!(rig.views(&json!({}))["views"], json!([]));
    let saved = rig
        .save_view(&json!({ "name": "Here", "view": state("[2]") }))
        .unwrap();
    assert_eq!(saved["session_only"], true);
    let listed = rig.views(&json!({}));
    assert_eq!(listed["session_only"], true);
    assert_eq!(listed["views"][0]["name"], "Here");
    assert_eq!(rig.stored(SavedViews::SPEC.id()), 1);
    let rig = rig.restarted(&WITH_VAULT);
    let views = rig.views(&json!({}));
    assert_eq!(views["views"].as_array().unwrap().len(), 1);
    assert_eq!(views["views"][0]["name"], "Kept");
}

/// The views kept for the session only are replaced and deleted by name like the stored ones,
/// and lose the filter values of a connection that is removed (UX-213, CON-136).
#[test]
fn the_session_s_views_are_deleted_by_name_and_lose_a_removed_connection_s_values() {
    covers!("UX-213", "CON-136");
    let rig = rig();
    let id = rig.emulator();
    rig.engine.set_place(Place::BelowRoot);
    let values = json!({ "connection": id, "database": "d", "values": "[1]" });
    let kept = json!({ "name": "Kept", "view": state("[1]"), "filter_values": values });
    rig.save_view(&kept).unwrap();
    rig.save_view(&json!({ "name": "Gone", "view": state("[2]") }))
        .unwrap();
    let params = |name: &str| json!({ "service": "firestore", "pattern": "users/{uid}/orders", "name": name });
    rig.confirmed("data_views.delete", &params("Gone"), "Gone")
        .unwrap();
    let missing = rig.run("data_views.delete", &params("Gone")).unwrap_err();
    assert_eq!(missing.code(), data_views::NOT_FOUND);
    let here = json!({ "connection": id, "database": "d" });
    let listed = rig.views(&here);
    assert_eq!(listed["views"].as_array().unwrap().len(), 1);
    assert_eq!(listed["views"][0]["filter_values"], "[1]");
    let shown = rig.run("connections.list", &json!({})).unwrap();
    let name = shown["connections"][0]["name"].as_str().unwrap().to_owned();
    rig.confirmed("connections.remove", &json!({ "connection": id }), &name)
        .unwrap();
    let left = &rig.views(&here)["views"][0];
    assert_eq!(left["name"], "Kept");
    assert_eq!(left["filter_values"], Value::Null);
    assert_eq!(
        left["filter_values_withheld"], false,
        "none is held any more"
    );
}

/// Each kind has its form, a range is inclusive and checked, and the four kinds whose format is
/// not settled say so (UX-317).
#[test]
fn ids_are_generated_on_the_device() {
    covers!("UX-317");
    let rig = rig();
    let make = |params: Value| rig.run("utilities.ids.generate", &params);
    let value = |params: Value| make(params).unwrap()["value"].as_str().unwrap().to_owned();
    let uuid = value(json!({ "kind": "uuid_v4" }));
    assert!(RecordId::parse(&uuid).is_some(), "{uuid}");
    let alphanumeric = |text: &str| text.bytes().all(|byte| byte.is_ascii_alphanumeric());
    let short = value(json!({ "kind": "short_id" }));
    assert!(short.len() == 8 && alphanumeric(&short), "{short}");
    let document = value(json!({ "kind": "document_id" }));
    assert!(
        document.len() == 20 && alphanumeric(&document),
        "{document}"
    );
    assert_eq!(
        value(json!({ "kind": "integer", "min": -3, "max": -3 })),
        "-3"
    );
    let listed = make(json!({})).unwrap();
    assert_eq!(listed["value"], Value::Null);
    let unavailable: Vec<_> = listed["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|kind| kind["unavailable"] == "format_not_settled")
        .map(|kind| kind["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(unavailable, ["uuid_v7", "nano_id", "ksuid", "push_id"]);
    for kind in unavailable {
        let refused = make(json!({ "kind": kind })).unwrap_err();
        assert_eq!(refused.category(), Category::Unsupported);
        assert_eq!(refused.code(), utilities::KIND_UNAVAILABLE);
    }
    for params in [
        json!({ "kind": "integer", "min": 2, "max": 1 }),
        json!({ "kind": "integer", "min": 2 }),
        json!({ "kind": "uuid_v4", "max": 2 }),
        json!({ "min": 2 }),
    ] {
        assert_eq!(make(params).unwrap_err().code(), utilities::RANGE_INVALID);
    }
    assert!(!rig.logged().contains(&document), "the value is not logged");
}

/// Every value of a range can be drawn and none outside it, up to the whole signed range.
#[test]
fn an_integer_is_drawn_from_the_whole_of_its_range() {
    covers!("UX-317");
    let random = Arc::new(FakeRandom::with_seed(3));
    let drawn: std::collections::BTreeSet<i64> = (0..400)
        .map(|_| utilities::integer(&*random, -2, 3).unwrap())
        .collect();
    assert_eq!(drawn, (-2..=3).collect());
    let wide: Vec<i64> = (0..64)
        .map(|_| utilities::integer(&*random, i64::MIN, i64::MAX).unwrap())
        .collect();
    assert!(wide.iter().any(|n| *n < 0) && wide.iter().any(|n| *n > 0));
}
