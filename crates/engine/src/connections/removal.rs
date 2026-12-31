//! What goes with a connection that is removed (CON-136): its query history, its known names,
//! its usage history, its tabs of the workspace session, the filter values of saved views saved
//! on it and its undo snapshots, the entries that named those marked (JOB-139); and its activity
//! entries when the user chose so. All of it is one batch with the connection's own deletion
//! (ARC-024), and the copy kept before a migration goes first (LOC-073).

use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_ports::{KeyRange, KvStore};
use firecraft_store::activity::{self, Activity, ActivityEntry, SnapshotsRemoved, UndoSnapshots};
use firecraft_store::family::{
    CREDENTIALS, QUERY_HISTORY, SAVED_QUERIES, SAVED_VIEWS, UNDO_SNAPSHOTS,
};
use firecraft_store::layout::RECORDS;
use firecraft_store::queries::{KnownName, KnownNames, QueryHistory};
use firecraft_store::records::RecordId;
use firecraft_store::retention::Place;
use firecraft_store::usage::UsageHistory;
use firecraft_store::workspace::{
    self, PaneNode, SavedView, SavedViews, Session, SessionTab, ViewState, WorkspaceSession,
};
use firecraft_store::{Change, Found, RecordKey};
use firecraft_store::{Deletion, Store};
use serde_json::Value;

use crate::commands::data::DataFamily;
use crate::commands::workspace_session::{TARGET_CONNECTION, TARGETS_VIEW};

/// The code of a removal refused on the web below the root of the origin, while the store holds
/// records the app does not save there (SEC-079): the connection is removed from the app at the
/// root of this origin.
pub const NOT_AT_ROOT: ErrorCode = error_code!("vault.not_at_root");

/// The families the app does not save below the root of the origin (SEC-079). The activity log is
/// saved there, so its records refuse nothing.
const NOT_SAVED_BELOW_ROOT: [&str; 5] = [
    CREDENTIALS.id(),
    SAVED_QUERIES.id(),
    QUERY_HISTORY.id(),
    UNDO_SNAPSHOTS.id(),
    SAVED_VIEWS.id(),
];

/// The families that hold what was saved for a connection, in the order of spec 004: a removal
/// reads each of them whole ([`saved_for`]).
const SEARCHED: [DataFamily; 7] = [
    DataFamily::WorkspaceSession,
    DataFamily::QueryHistory,
    DataFamily::KnownNames,
    DataFamily::Activity,
    DataFamily::UndoSnapshots,
    DataFamily::UsageHistory,
    DataFamily::SavedViews,
];

/// Refuses the removal while a family that can hold something of the connection is not used by this
/// version as it is stored (LOC-021, LOC-023): what it holds could neither be found nor deleted, and
/// would stay behind (CON-136).
///
/// # Errors
///
/// The store's, with the first such family in its fact `family`.
pub(crate) fn searchable(store: &Store) -> Result<(), Error> {
    used(store, &SEARCHED)
}

/// The same for the known names alone, which go when a connection comes to lead to another project,
/// or to an emulator in place of the real project or the other way round (LOC-041).
///
/// # Errors
///
/// As [`searchable`].
pub(crate) fn names_searchable(store: &Store) -> Result<(), Error> {
    used(store, &[DataFamily::KnownNames])
}

fn used(store: &Store, families: &[DataFamily]) -> Result<(), Error> {
    let unusable = |family: &DataFamily| {
        let error = store.unusable(family.id().as_str())?;
        Some(error.with_fact(text!("family"), family.id()))
    };
    families.iter().find_map(unusable).map_or(Ok(()), Err)
}

/// Refuses the removal below the root of the origin while the store holds any record of a family
/// not saved there, told by its key alone, or a copy kept before a migration, whose keys the
/// `KvStore` port does not list: it may hold one (SEC-079).
///
/// # Errors
///
/// [`NOT_AT_ROOT`]; or the store's error.
pub(crate) async fn allowed(place: Place, store: &Store, kv: &dyn KvStore) -> Result<(), Error> {
    if place == Place::Root {
        return Ok(());
    }
    let mut held = store.has_copy().await?;
    for family in NOT_SAVED_BELOW_ROOT {
        if held {
            break;
        }
        let range = KeyRange::prefix(format!("{family}/").as_bytes());
        held = !kv.scan(RECORDS, range, 1).await?.is_empty();
    }
    if held {
        return Err(Error::new(Category::Unsupported, NOT_AT_ROOT));
    }
    Ok(())
}

/// The readable activity entries of `connections`, with their numbers, among `entries`.
fn entries_of<'a>(
    entries: &'a [(u64, ActivityEntry)],
    connections: &'a [RecordId],
) -> impl Iterator<Item = &'a (u64, ActivityEntry)> {
    entries
        .iter()
        .filter(|(_, entry)| connections.contains(&entry.connection_id))
}

/// How many changes can no longer be undone once `connections` are removed: their activity
/// entries whose undo snapshots are still kept (CON-136).
///
/// # Errors
///
/// The store's error.
pub(crate) async fn undo_lost(store: &Store, connections: &[RecordId]) -> Result<u64, Error> {
    if connections.is_empty() {
        return Ok(0);
    }
    let entries = activity::entries(store).await?;
    let lost = entries_of(&entries, connections)
        .filter(|(_, entry)| entry.keeps_snapshots())
        .count();
    Ok(u64::try_from(lost).unwrap_or(u64::MAX))
}

/// Everything saved for `connections`, deleted or, where a record is shared, freed of them. A
/// record that cannot be read names nothing and stays as LOC-015 says. For no connection nothing is
/// read, so that an account that none uses is signed out whatever the store refuses.
///
/// # Errors
///
/// The store's error.
pub(crate) async fn saved_for(
    store: &Store,
    connections: &[RecordId],
    delete_activity: bool,
) -> Result<Deletion, Error> {
    if connections.is_empty() {
        return Ok(Deletion::new());
    }
    let numbered =
        |number: Option<u64>| number.map(|number| Change::Delete(RecordKey::Sequence(number)));
    let history = store
        .list::<QueryHistory>()
        .await?
        .records
        .into_iter()
        .filter(|listed| connections.contains(&listed.record.connection_id))
        .filter_map(|listed| numbered(listed.sequence))
        .collect();
    let names = known_names_of(store, connections).await?;
    let mut days = Vec::new();
    for listed in store.list::<UsageHistory>().await?.records {
        if connections.contains(&listed.record.connection_id) {
            days.push(Change::Delete(listed.record.record_key()?));
        }
    }
    let mut views = Vec::new();
    for listed in store.list::<SavedViews>().await?.records {
        let view = listed.record;
        if view
            .filter_values
            .as_ref()
            .is_some_and(|values| connections.contains(&values.connection_id))
        {
            views.push(Change::Put(
                view.record_key()?,
                SavedView {
                    filter_values: None,
                    ..view
                },
            ));
        }
    }
    let session = match workspace::load_session(store).await? {
        Found::Present(session) if names_any(&session.panes, connections) => {
            let session = WorkspaceSession {
                panes: without_targets(session.panes, connections),
                ..session
            };
            vec![Change::Put(
                workspace::session_key(),
                workspace::repaired(session, |tab| !connections.contains(&tab.connection_id)),
            )]
        }
        _ => Vec::new(),
    };
    let snapshots: Vec<u64> = store
        .list::<UndoSnapshots>()
        .await?
        .records
        .into_iter()
        .filter(|listed| connections.contains(&listed.record.connection_id))
        .filter_map(|listed| listed.sequence)
        .collect();
    let (gone, stay): (Vec<_>, Vec<_>) = activity::entries(store)
        .await?
        .into_iter()
        .partition(|(_, entry)| delete_activity && connections.contains(&entry.connection_id));
    let (mut entries, snapshots) = activity::removal(&stay, &snapshots, SnapshotsRemoved::Deleted);
    entries.extend(
        gone.into_iter()
            .map(|(number, _)| Change::Delete(RecordKey::Sequence(number))),
    );
    Ok(Deletion::new()
        .with::<QueryHistory>(history)
        .with::<KnownNames>(names)
        .with::<UsageHistory>(days)
        .with::<SavedViews>(views)
        .with::<Session>(session)
        .with::<Activity>(entries)
        .with::<UndoSnapshots>(snapshots))
}

/// The deletion of the names seen in the listings of `connections` (UX-026).
///
/// # Errors
///
/// The store's error.
pub(crate) async fn known_names_of(
    store: &Store,
    connections: &[RecordId],
) -> Result<Vec<Change<KnownName>>, Error> {
    let mut names = Vec::new();
    for listed in store.list::<KnownNames>().await?.records {
        if connections.contains(&listed.record.connection_id) {
            names.push(Change::Delete(listed.record.record_key()?));
        }
    }
    Ok(names)
}

/// Whether a tab of `panes` names one of `connections`.
fn names_any(panes: &PaneNode, connections: &[RecordId]) -> bool {
    match panes {
        PaneNode::Pane { tabs } => tabs
            .iter()
            .any(|tab| connections.contains(&tab.connection_id) || targets_any(tab, connections)),
        PaneNode::Split { first, second, .. } => {
            names_any(first, connections) || names_any(second, connections)
        }
    }
}

/// The targets of a tab that shows one query on several (FS-211); none for any other tab.
fn targets_of(tab: &SessionTab) -> Option<&ViewState> {
    let view = tab.view.as_ref();
    view.filter(|view| view.view_kind == TARGETS_VIEW)
}

/// Whether a target of `tab` is of one of `connections`.
fn targets_any(tab: &SessionTab, connections: &[RecordId]) -> bool {
    targets_of(tab).is_some_and(|view| {
        // Those that cannot be read may name it all the same.
        let named = |id: &RecordId| view.columns.contains(id.as_str());
        connections.iter().any(named)
    })
}

/// `panes`, whose tabs of several targets keep those of other connections than `connections`. A
/// tab keeps no target when what it holds of them cannot be read.
fn without_targets(panes: PaneNode, connections: &[RecordId]) -> PaneNode {
    match panes {
        PaneNode::Pane { tabs } => PaneNode::Pane {
            tabs: tabs
                .into_iter()
                .map(|tab| {
                    if targets_any(&tab, connections) {
                        SessionTab {
                            view: tab.view.map(|view| without_targets_of(view, connections)),
                            ..tab
                        }
                    } else {
                        tab
                    }
                })
                .collect(),
        },
        PaneNode::Split {
            direction,
            ratio,
            first,
            second,
        } => PaneNode::Split {
            direction,
            ratio,
            first: Box::new(without_targets(*first, connections)),
            second: Box::new(without_targets(*second, connections)),
        },
    }
}

fn without_targets_of(view: ViewState, connections: &[RecordId]) -> ViewState {
    let stays = |target: &Value| {
        let of = target.get(TARGET_CONNECTION).and_then(Value::as_str);
        of.is_some_and(|of| connections.iter().all(|id| id.as_str() != of))
    };
    let targets = serde_json::from_str(&view.columns).unwrap_or_default();
    let left = match targets {
        Value::Array(targets) => targets.into_iter().filter(stays).collect(),
        _ => Vec::new(),
    };
    ViewState {
        columns: Value::Array(left).to_string(),
        ..view
    }
}
