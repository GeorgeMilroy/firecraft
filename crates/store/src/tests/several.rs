//! A deletion over several families in one batch (CON-136, ARC-024), a record set aside as
//! unreadable deleted with the copy kept before a migration (LOC-015, LOC-073), and the session
//! reader's refusals (UX-024).

use firecraft_ports::KvStore;
use firecraft_ports::fakes::{FakeKvStore, FakeRandom};
use firecraft_testkit::covers;

use super::{Rig, run};
use crate::errors::{FAMILY_UNKNOWN, PREMIGRATION_NOT_REMOVED, SAME_FAMILY};
use crate::family::{FAMILIES, Family};
use crate::layout::RECORDS;
use crate::queries::{self, KnownName, KnownNames};
use crate::records::RecordId;
use crate::store::{Change, Deletion, Fencing, Found, Store};
use crate::usage::{self, UsageDay, UsageHistory};
use crate::workspace::{
    self, Direction, MAX_NESTING, PaneNode, Service, Session, SessionRefusal, SessionTab,
    WorkspaceSession, check_session, nested_within,
};

fn id(n: u64) -> RecordId {
    RecordId::new(&FakeRandom::with_seed(n)).unwrap()
}

fn open(rig: &Rig) -> Store {
    rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap()
}

fn name(path: &str) -> KnownName {
    KnownName {
        connection_id: id(1),
        database_id: String::from("(default)"),
        path: path.to_owned(),
        last_seen: 1_797_811_200_000,
    }
}

fn day() -> UsageDay {
    UsageDay {
        connection_id: id(1),
        service: Service::Firestore,
        resource: String::from("(default)"),
        day: String::from("2026-12-21"),
        counts: Vec::new(),
    }
}

fn tab() -> SessionTab {
    SessionTab {
        connection_id: id(1),
        database_id: Some(String::from("(default)")),
        service: Service::Firestore,
        tab_type: String::from("firestore.collection"),
        path: String::from("users"),
        page_size: None,
        query: None,
        view: None,
        saved_view: None,
        title: None,
        pinned: false,
    }
}

fn pane() -> PaneNode {
    PaneNode::Pane { tabs: vec![tab()] }
}

fn split(first: PaneNode, second: PaneNode) -> PaneNode {
    PaneNode::Split {
        direction: Direction::Horizontal,
        ratio: 5_000,
        first: Box::new(first),
        second: Box::new(second),
    }
}

fn session(panes: PaneNode) -> WorkspaceSession {
    WorkspaceSession {
        panes,
        focused: None,
    }
}

/// The session the store holds, when it can be read.
fn stored(store: &Store) -> Option<WorkspaceSession> {
    match run(workspace::load_session(store)).unwrap() {
        Found::Present(session) => Some(session),
        _ => None,
    }
}

fn count<F: Family>(store: &Store) -> usize {
    run(store.list::<F>()).unwrap().records.len()
}

/// Three families are changed in one batch: every change applies, and a failed write applies
/// none.
#[test]
fn a_deletion_over_several_families_applies_all_or_nothing() {
    covers!("CON-136", "ARC-024");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::see_names(
        &mut store,
        vec![name("users"), name("orders")],
    ))
    .unwrap();
    run(usage::save_days(&mut store, vec![day()])).unwrap();
    run(workspace::save_session(&mut store, session(pane()))).unwrap();
    let deletion = || {
        Deletion::new()
            .with::<KnownNames>(vec![Change::Delete(name("users").record_key().unwrap())])
            .with::<UsageHistory>(vec![Change::Delete(day().record_key().unwrap())])
            .with::<Session>(vec![Change::Put(
                workspace::session_key(),
                session(PaneNode::Pane { tabs: Vec::new() }),
            )])
    };
    rig.kv.faults().fail_next(
        FakeKvStore::WRITE,
        firecraft_model::Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("test.write_failed"),
        ),
    );
    assert!(run(store.write_several_deletion(deletion())).is_err());
    assert_eq!(count::<KnownNames>(&store), 2);
    assert_eq!(count::<UsageHistory>(&store), 1);
    assert_eq!(stored(&store), Some(session(pane())));
    run(store.write_several_deletion(deletion())).unwrap();
    assert_eq!(count::<KnownNames>(&store), 1);
    assert_eq!(count::<UsageHistory>(&store), 0);
    assert_eq!(
        stored(&store),
        Some(session(PaneNode::Pane { tabs: Vec::new() }))
    );
    // A family named twice is refused before anything is written.
    let twice = Deletion::new()
        .with::<KnownNames>(vec![Change::Delete(name("orders").record_key().unwrap())])
        .with::<KnownNames>(vec![Change::Delete(name("other").record_key().unwrap())]);
    assert_eq!(
        run(store.write_several_deletion(twice)).unwrap_err().code(),
        SAME_FAMILY
    );
    assert_eq!(count::<KnownNames>(&store), 1);
}

/// The batch deletes the copy kept before a migration first; when the copy cannot be deleted,
/// nothing is (LOC-073).
#[test]
fn a_deletion_over_several_families_takes_the_copy_first() {
    covers!("LOC-073");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::see_names(&mut store, vec![name("users")])).unwrap();
    run(rig.kv.make_backup(None)).unwrap();
    let deletion = || {
        Deletion::new()
            .with::<KnownNames>(vec![Change::Delete(name("users").record_key().unwrap())])
    };
    rig.kv.faults().fail_next(
        FakeKvStore::REMOVE_BACKUP,
        firecraft_model::Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("test.remove_failed"),
        ),
    );
    assert_eq!(
        run(store.write_several_deletion(deletion()))
            .unwrap_err()
            .code(),
        PREMIGRATION_NOT_REMOVED
    );
    assert_eq!(count::<KnownNames>(&store), 1);
    assert!(run(rig.kv.has_backup()).unwrap());
    run(store.write_several_deletion(deletion())).unwrap();
    assert_eq!(count::<KnownNames>(&store), 0);
    assert!(!run(rig.kv.has_backup()).unwrap());
}

/// Deleting a record set aside as unreadable is a deletion of saved data: the copy goes first,
/// and when it cannot, the record stays (LOC-015, LOC-073).
#[test]
fn deleting_an_unreadable_record_takes_the_copy_with_it() {
    covers!("LOC-073", "LOC-015");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::see_names(&mut store, vec![name("users")])).unwrap();
    // The record's sealed value is damaged: it no longer authenticates.
    let (key, mut value) = rig
        .kv
        .entries(RECORDS)
        .into_iter()
        .find(|(key, _)| key.starts_with(b"known_names/"))
        .unwrap();
    if let Some(last) = value.last_mut() {
        *last ^= 1;
    }
    run(rig
        .kv
        .write(firecraft_ports::WriteBatch::new().put(RECORDS, key, value)))
    .unwrap();
    let unreadable = run(store.unreadable::<KnownNames>()).unwrap();
    assert_eq!(unreadable.len(), 1);
    run(rig.kv.make_backup(None)).unwrap();
    rig.kv.faults().fail_next(
        FakeKvStore::REMOVE_BACKUP,
        firecraft_model::Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("test.remove_failed"),
        ),
    );
    assert_eq!(
        run(store.delete_unreadable::<KnownNames>(&unreadable[0]))
            .unwrap_err()
            .code(),
        PREMIGRATION_NOT_REMOVED
    );
    assert_eq!(run(store.unreadable::<KnownNames>()).unwrap().len(), 1);
    run(store.delete_unreadable::<KnownNames>(&unreadable[0])).unwrap();
    assert!(run(store.unreadable::<KnownNames>()).unwrap().is_empty());
    assert!(!run(rig.kv.has_backup()).unwrap());
}

/// A session of four panes three splits deep, each tab with a view, is read; one more pane, one
/// split deeper, or a tree thousands of splits deep is refused, the last before anything is
/// built (UX-024).
#[test]
fn the_session_reader_refuses_a_workspace_no_build_writes() {
    covers!("UX-024");
    let mut full = tab();
    full.view = Some(workspace::ViewState {
        view_kind: String::from("table"),
        columns: String::from("[]"),
        sort: String::from("[]"),
        filter: None,
        preview: String::from("\"none\""),
    });
    let full_pane = || PaneNode::Pane {
        tabs: vec![full.clone(), full.clone()],
    };
    let deepest = session(split(
        split(split(full_pane(), full_pane()), full_pane()),
        full_pane(),
    ));
    let text = serde_json::to_vec(&deepest).unwrap();
    assert!(nested_within(&text, MAX_NESTING));
    assert_eq!(Session::decode(1, &text), Some(deepest));
    let five = session(split(
        split(pane(), pane()),
        split(pane(), split(pane(), pane())),
    ));
    assert_eq!(check_session(&five), Err(SessionRefusal::TooManyPanes));
    assert_eq!(
        Session::decode(1, &serde_json::to_vec(&five).unwrap()),
        None
    );
    // Four splits deep, which four panes cannot make, refused before it counts a fifth pane.
    let deep = session(split(
        split(
            split(split(pane(), pane()), PaneNode::Pane { tabs: vec![] }),
            pane(),
        ),
        pane(),
    ));
    assert_eq!(check_session(&deep), Err(SessionRefusal::TooDeep));
    // A text two thousand splits deep is refused by its nesting alone.
    let mut deep_text = String::from(r#"{"panes":"#);
    for _ in 0..2_000 {
        deep_text.push_str(r#"{"split":{"direction":"horizontal","ratio":1,"second":{"pane":{"tabs":[]}},"first":"#);
    }
    deep_text.push_str(r#"{"pane":{"tabs":[]}}"#);
    for _ in 0..2_000 {
        deep_text.push_str("}}");
    }
    deep_text.push_str(r#","focused":null}"#);
    assert!(!nested_within(deep_text.as_bytes(), MAX_NESTING));
    assert_eq!(Session::decode(1, deep_text.as_bytes()), None);
    // Brackets inside a text do not count.
    let quoted = format!(r#"{{"a":"{}"}}"#, "[{".repeat(100));
    assert!(nested_within(quoted.as_bytes(), 1));
    assert!(nested_within(br#"{"a":"\"[[["}"#, 1));
}

/// A stored session that is refused is set aside: it is listed as unreadable, and nothing is
/// saved over it until it is deleted (UX-024, LOC-015).
#[test]
fn a_refused_session_is_set_aside_and_not_saved_over() {
    covers!("UX-024", "LOC-015");
    let rig = Rig::new();
    let mut store = open(&rig);
    let five = session(split(
        split(pane(), pane()),
        split(pane(), split(pane(), pane())),
    ));
    // Written as a record of the family would be, by a store that does not read it back.
    run(store.write::<WrittenAsIs>(vec![Change::Put(workspace::session_key(), five)])).unwrap();
    assert!(matches!(
        run(workspace::load_session(&store)).unwrap(),
        Found::Unreadable(_)
    ));
    assert!(run(workspace::save_session(&mut store, session(pane()))).is_err());
    let unreadable = run(store.unreadable::<Session>()).unwrap();
    assert_eq!(unreadable.len(), 1);
    run(store.delete_unreadable::<Session>(&unreadable[0])).unwrap();
    run(workspace::save_session(&mut store, session(pane()))).unwrap();
    assert_eq!(stored(&store), Some(session(pane())));
}

/// The session family, written without the reader's checks.
enum WrittenAsIs {}

impl Family for WrittenAsIs {
    const SPEC: crate::family::FamilySpec = crate::family::WORKSPACE_SESSION;
    type Record = WorkspaceSession;
}

/// A deletion names the families it changes, and nothing of their records.
#[test]
fn a_deletion_shows_its_families_and_none_of_its_records() {
    covers!("CON-136", "SEC-091");
    let nothing = Deletion::new().with::<KnownNames>(Vec::new());
    assert!(nothing.is_empty());
    let deletion = nothing
        .with::<KnownNames>(vec![Change::Put(
            name("held-users").record_key().unwrap(),
            name("held-users"),
        )])
        .with::<UsageHistory>(vec![Change::Delete(day().record_key().unwrap())]);
    assert!(!deletion.is_empty());
    assert_eq!(deletion.families(), ["known_names", "usage_history"]);
    assert_eq!(
        format!("{deletion:?}"),
        r#"Deletion { families: ["known_names", "usage_history"] }"#
    );
}

/// A deletion with a family the store was not opened with writes nothing of the others, and one
/// that finds nothing stored writes no batch.
#[test]
fn a_deletion_of_an_undeclared_family_or_of_nothing_writes_nothing() {
    covers!("LOC-001", "ARC-024");
    let rig = Rig::new();
    let mut store = rig
        .open_with(&[KnownNames::SPEC], Fencing::Exclusive)
        .unwrap();
    run(queries::see_names(&mut store, vec![name("users")])).unwrap();
    let before = rig.entries();
    let deletion = Deletion::new()
        .with::<KnownNames>(vec![Change::Delete(name("users").record_key().unwrap())])
        .with::<UsageHistory>(vec![Change::Delete(day().record_key().unwrap())]);
    assert_eq!(
        run(store.write_several_deletion(deletion))
            .unwrap_err()
            .code(),
        FAMILY_UNKNOWN
    );
    assert_eq!(rig.entries(), before);

    let rig = Rig::new();
    let mut store = open(&rig);
    let committed = rig.kv.committed();
    run(store.write_several_deletion(Deletion::new())).unwrap();
    run(store.write_several_deletion(
        Deletion::new().with::<UsageHistory>(vec![Change::Delete(day().record_key().unwrap())]),
    ))
    .unwrap();
    assert_eq!(rig.kv.committed(), committed);
}
