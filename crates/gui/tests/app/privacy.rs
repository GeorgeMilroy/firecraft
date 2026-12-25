//! The privacy statement held to what a session sends (SEC-093): every request belongs to a row
//! that names its host and speaks of its kind. That the statement speaks of everything the code
//! can send is held by `crates/testkit/tests/privacy.rs`.

use std::collections::BTreeSet;

use firecraft_engine::commands::firestore_queries::{Aggregate, RunQuery};
use firecraft_engine::commands::firestore_writes::CreateDocument;
use firecraft_testkit::covers;
use firecraft_testkit::requests::kind_of;
use firecraft_ui_core::app::privacy::{Block, HostRow, statement};
use serde_json::{Value, json};

use crate::adding::to_account;
use crate::firestore::{collection, stocked};
use crate::rig::{Rig, window};

fn rows() -> Vec<HostRow> {
    statement()
        .into_iter()
        .filter_map(|block| match block {
            Block::Host(row) => Some(row),
            _ => None,
        })
        .collect()
}

const DEFAULT: &str = "(default)";

/// The kinds the rows of `host` speak of.
fn said_of(host: &str) -> BTreeSet<String> {
    rows()
        .iter()
        .filter(|row| {
            row.hosts
                .split([' ', ',', '(', ')'])
                .any(|named| named == host)
        })
        .flat_map(|row| row.requests.iter().map(|kind| format!("{kind:?}")))
        .collect()
}

/// The project's documents, an emulator's, a Google account, a program that prints tokens,
/// the connection test, and the reads and the change that no screen of this version
/// offers yet.
#[test]
fn everything_a_session_sends_is_in_the_statement() {
    covers!("SEC-093");
    let setup = window(1_280.0, 4_000.0);
    let rig = stocked();
    let mut stage = rig.mount(setup);
    collection(&rig, &mut stage, "users");
    // Unfolded in the navigator, then a document of the table.
    rig.press(&mut stage, "right");
    let document = stage.tree().starting("Row", "ada");
    stage.click(&document);
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    let shop = rig.connections()[0].id.clone();
    let query = |also: Value| {
        let mut query = json!({
            "firecraft": "query", "formatVersion": 1, "parent": "",
            "structuredQuery": {"from": [{"collectionId": "users"}]},
        });
        if !also.is_null() {
            query["aggregations"] = also;
        }
        json!({"connection": shop, "query": query})
    };
    let read = serde_json::from_value(query(Value::Null)).unwrap();
    let _ = rig.call::<RunQuery>(read).unwrap();
    let count = json!([{"alias": "all", "count": {}}]);
    let count = serde_json::from_value(query(count)).unwrap();
    // The project of these tests answers no count, which is asked for all the same.
    let _ = rig.call::<Aggregate>(count);
    // No screen changes a document yet; the engine does.
    let create = serde_json::from_value(json!({
        "connection": shop, "database": DEFAULT, "collection": "users", "id": "new",
    }));
    rig.call_elsewhere::<CreateDocument>(create.unwrap(), "")
        .unwrap();

    let local = stocked();
    let mut stage = local.mount(setup);
    local.open_project(&mut stage, "On this machine");
    local.click(&mut stage, "Button", "Open Firestore");
    local.click(&mut stage, "TreeItem", DEFAULT);
    local.click(&mut stage, "TreeItem", "drafts");

    let account = Rig::open();
    let _ = account.sign_in();
    let mut stage = account.mount(setup);
    account.click(&mut stage, "Button", "Show projects");
    account.click(&mut stage, "Button", "Sign out");
    account.confirm(&mut stage);

    let program = Rig::open();
    program.with_gcloud(true);
    let _ = to_account(&program, setup);

    let mut seen = BTreeSet::new();
    for rig in [&rig, &local, &account, &program] {
        for sent in rig.network.ever_sent() {
            let (host, path) = sent.split_once(' ').unwrap();
            let kind = kind_of(path).unwrap_or_else(|| panic!("{path} is of no kind"));
            assert!(said_of(host).contains(kind), "{host}: {kind} is not said");
            let _ = seen.insert(kind.to_owned());
        }
    }
    // And the statement speaks of nothing that never happened here.
    let said: BTreeSet<String> = rows()
        .iter()
        .flat_map(|row| row.requests.iter().map(|kind| format!("{kind:?}")))
        .collect();
    assert_eq!(seen, said);
}
