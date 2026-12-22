//! What goes with a connection that is removed (CON-136): its query history, its known names,
//! its usage history, its tabs of the workspace session, the filter values of saved views saved
//! on it and its undo snapshots, the entries that named those marked (JOB-139); and its activity
//! entries when the user chose so. All of it is one batch with the connection's own deletion
//! (ARC-024), and the copy kept before a migration goes first (LOC-073).

use firecraft_model::{Category, Error, ErrorCode, error_code};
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
use firecraft_store::workspace::{self, PaneNode, SavedView, SavedViews, Session};
use firecraft_store::{Change, Found, RecordKey};
use firecraft_store::{Deletion, Store};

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
    let entries = activity::entries(store).await?;
    let lost = entries_of(&entries, connections)
        .filter(|(_, entry)| entry.keeps_snapshots())
        .count();
    Ok(u64::try_from(lost).unwrap_or(u64::MAX))
}

/// Everything saved for `connections`, deleted or, where a record is shared, freed of them. A
/// record that cannot be read names nothing and stays as LOC-015 says.
///
/// # Errors
///
/// The store's error.
pub(crate) async fn saved_for(
    store: &Store,
    connections: &[RecordId],
    delete_activity: bool,
) -> Result<Deletion, Error> {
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
            .any(|tab| connections.contains(&tab.connection_id)),
        PaneNode::Split { first, second, .. } => {
            names_any(first, connections) || names_any(second, connections)
        }
    }
}
