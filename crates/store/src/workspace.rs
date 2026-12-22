//! The records of the `workspace_session` and `saved_views` families (spec 004, section 2;
//! UX-024, UX-101, UX-209, UX-213), at schema version 1, and the operations their users call.
//!
//! The session is one record, whose natural key is empty. A saved view is found by its service,
//! its resource pattern and its name, framed as section 2 says; the pattern's remembered layout
//! and preview is the record whose name is empty. A saved view's local filter may hold literal
//! values of remote data (spec 004 marks the family **Possibly**): they are kept apart, with the
//! connection and database they were saved on (UX-213), and no `Debug` form shows them.

use std::fmt;

use firecraft_model::Error;
use serde::{Deserialize, Serialize};

use crate::family::{Family, FamilySpec, SAVED_VIEWS, WORKSPACE_SESSION};
use crate::queries::framed;
use crate::records::RecordId;
use crate::store::{Change, Found, RecordKey, Store};

/// A service of a connection, as a usage count, a tab or a saved view names it (spec 004,
/// section 2): Firestore, and from their stages Cloud Storage and the Realtime Database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Service {
    /// `firestore`.
    Firestore,
    /// `storage`.
    Storage,
    /// `database`.
    Database,
}

impl Service {
    /// Its name as a natural key holds it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Firestore => "firestore",
            Self::Storage => "storage",
            Self::Database => "database",
        }
    }
}

/// The state of a data view that a saved view holds (UX-213): view kind, columns, sort, local
/// filter without its values, and preview mode. Their forms are the interface's: each is kept as
/// the JSON text the interface gives, so that it reads back as written.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ViewState {
    /// The view kind (UX-200): table, tree or JSON.
    pub view_kind: String,
    /// The columns with their order, width, visibility, pinning and splitting (UX-101, UX-106),
    /// as JSON text.
    pub columns: String,
    /// The sort, as JSON text.
    pub sort: String,
    /// The local filter without its values, as JSON text; `None` without one.
    pub filter: Option<String>,
    /// The preview mode of collapsed records (UX-209), as JSON text.
    pub preview: String,
}

impl fmt::Debug for ViewState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViewState")
            .field("filter", &self.filter.is_some())
            .finish_non_exhaustive()
    }
}

/// The values of a saved view's local filter, with the connection and database they were saved
/// on: on any other the view applies without them (UX-213).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FilterValues {
    /// The connection's ID.
    pub connection_id: RecordId,
    /// The database ID.
    pub database_id: String,
    /// The values, as JSON text, as the model's writer writes it, so that every number keeps
    /// its exact token.
    pub values: String,
}

impl fmt::Debug for FilterValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilterValues")
            .field("connection_id", &self.connection_id)
            .finish_non_exhaustive()
    }
}

/// A record of the `saved_views` family (UX-213, UX-101, UX-209).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedView {
    /// The service.
    pub service: Service,
    /// The resource pattern (spec 006, section 8), shared by every connection.
    pub pattern: String,
    /// The name, unique per pattern; empty for the pattern's remembered layout and preview.
    pub name: String,
    /// Whether it is the pattern's default, applied first (UX-101).
    pub default: bool,
    /// The view's state.
    pub view: ViewState,
    /// Its local filter's values; `None` without them.
    pub filter_values: Option<FilterValues>,
}

impl fmt::Debug for SavedView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedView")
            .field("service", &self.service)
            .field("default", &self.default)
            .finish_non_exhaustive()
    }
}

impl SavedView {
    /// Its natural key: the service, the pattern and the name (spec 004, section 2).
    ///
    /// # Errors
    ///
    /// [`crate::errors::KEY_TOO_LONG`] for a part that cannot be framed.
    pub fn record_key(&self) -> Result<RecordKey, Error> {
        framed(&[
            self.service.as_str().as_bytes(),
            self.pattern.as_bytes(),
            self.name.as_bytes(),
        ])
    }
}

/// The direction of a split of panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    /// Side by side.
    Horizontal,
    /// One above the other.
    Vertical,
}

/// One tab of the session (UX-024).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionTab {
    /// The connection's ID.
    pub connection_id: RecordId,
    /// The database ID; `None` for a tab of no database.
    pub database_id: Option<String>,
    /// The service.
    pub service: Service,
    /// The tab type (UX-306).
    pub tab_type: String,
    /// The path.
    pub path: String,
    /// Its page size, when it has one of its own (FS-009).
    pub page_size: Option<u32>,
    /// Its query, as the sequence number of its entry in `query_history` (LOC-072).
    pub query: Option<u64>,
    /// The view state that a saved view holds, without a local filter's values (UX-213).
    pub view: Option<ViewState>,
    /// The name of the saved view applied, if any.
    pub saved_view: Option<String>,
    /// The custom title (UX-307).
    pub title: Option<String>,
    /// Whether it is pinned.
    pub pinned: bool,
}

impl fmt::Debug for SessionTab {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionTab")
            .field("connection_id", &self.connection_id)
            .field("service", &self.service)
            .field("pinned", &self.pinned)
            .finish_non_exhaustive()
    }
}

/// The panes as a tree of splits (UX-024).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum PaneNode {
    /// Two parts, side by side or one above the other.
    Split {
        /// The direction.
        direction: Direction,
        /// The share of the first part, in ten-thousandths, from 0 to 10,000: a whole number,
        /// which reads back exactly as written.
        ratio: u16,
        /// The first part.
        first: Box<PaneNode>,
        /// The second part.
        second: Box<PaneNode>,
    },
    /// A pane, with its tabs in order.
    Pane {
        /// The tabs.
        tabs: Vec<SessionTab>,
    },
}

/// Which tab is focused: its pane, counted in the order the tree lists its panes, first part
/// first, and its place among the pane's tabs, both from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FocusedTab {
    /// The pane.
    pub pane: u32,
    /// The tab.
    pub tab: u32,
}

/// The record of the `workspace_session` family (UX-024).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceSession {
    /// The panes.
    pub panes: PaneNode,
    /// The focused tab, if any.
    pub focused: Option<FocusedTab>,
}

/// The `workspace_session` family.
#[derive(Debug)]
pub enum Session {}

impl Family for Session {
    const SPEC: FamilySpec = WORKSPACE_SESSION;
    type Record = WorkspaceSession;

    /// A session that holds a workspace no build writes is a record that cannot be read
    /// (UX-024): it is set aside as LOC-015 says, and nothing is saved over it until the user
    /// deletes it. Its depth is bounded before it is parsed, so that a tree thousands of splits
    /// deep is refused without being built.
    fn decode(schema_version: u32, plaintext: &[u8]) -> Option<WorkspaceSession> {
        if schema_version != Self::SPEC.schema_version() || !nested_within(plaintext, MAX_NESTING) {
            return None;
        }
        let session: WorkspaceSession = serde_json::from_slice(plaintext).ok()?;
        check_session(&session).ok()?;
        Some(session)
    }
}

/// The most panes a window holds (UX-022).
pub const MAX_PANES: usize = 4;

/// The deepest a split tree of [`MAX_PANES`] panes can be: one split fewer than panes (UX-024).
pub const MAX_SPLIT_DEPTH: usize = MAX_PANES - 1;

/// The deepest nesting of objects and arrays a session's text is read with. A session of
/// [`MAX_SPLIT_DEPTH`] splits whose tabs each hold a view nests 12 deep; anything deeper than
/// this bound is refused before a value is built, and what lies between is refused by
/// [`check_session`] on a tree a few levels deep.
pub const MAX_NESTING: usize = 16;

/// Why a stored session is refused whole (UX-024).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionRefusal {
    /// More than [`MAX_PANES`] panes, empty ones counted.
    TooManyPanes,
    /// A split tree deeper than [`MAX_SPLIT_DEPTH`].
    TooDeep,
}

/// Whether `session` holds a workspace a build writes (UX-024): at most [`MAX_PANES`] panes and
/// a split tree at most [`MAX_SPLIT_DEPTH`] deep. The tree is walked with a list of its own, and
/// the walk stops at the first part beyond either bound. A split always has its two parts, which
/// the record's form requires.
///
/// # Errors
///
/// The first bound the session breaks.
pub fn check_session(session: &WorkspaceSession) -> Result<(), SessionRefusal> {
    let mut waiting = vec![(&session.panes, 0_usize)];
    let mut panes = 0_usize;
    while let Some((part, depth)) = waiting.pop() {
        if depth > MAX_SPLIT_DEPTH {
            return Err(SessionRefusal::TooDeep);
        }
        match part {
            PaneNode::Pane { .. } => {
                panes = panes.saturating_add(1);
                if panes > MAX_PANES {
                    return Err(SessionRefusal::TooManyPanes);
                }
            }
            PaneNode::Split { first, second, .. } => {
                let below = depth.saturating_add(1);
                waiting.push((second, below));
                waiting.push((first, below));
            }
        }
    }
    Ok(())
}

/// The share of the first part of a split whose ratio is out of its range: half (UX-024).
pub const DEFAULT_RATIO: u16 = 5_000;

/// The largest ratio: the whole split, in ten-thousandths.
pub const MAX_RATIO: u16 = 10_000;

/// The most characters of a custom title (UX-307).
pub const TITLE_CHARACTERS: usize = 120;

/// A custom title as renaming takes one (UX-307): trimmed, at most [`TITLE_CHARACTERS`]
/// characters, and an empty one gives the automatic title.
#[must_use]
pub fn custom_title(title: &str) -> Option<String> {
    let cut: String = title.trim().chars().take(TITLE_CHARACTERS).collect();
    let cut = cut.trim_end();
    (!cut.is_empty()).then(|| cut.to_owned())
}

/// Where the tabs of one pane went: each one's new place, `None` for a tab left out.
type Places = Vec<Option<usize>>;

/// `session` with what an older build, a removed connection or rounding explains repaired
/// (UX-024): the tabs `keep` refuses are left out, a pane without tabs is removed and its place
/// goes to its neighbor, a ratio out of its range takes [`DEFAULT_RATIO`], a title is taken as
/// [`custom_title`] says, and the focus stays on the tab it named, or goes to the first tab of
/// its pane, or of the first pane when its pane is gone. Repairing twice changes nothing more.
///
/// A session of no tabs is one empty pane without a focus. The session is one [`check_session`]
/// accepts: its tree is walked by recursion.
#[must_use]
pub fn repaired(
    session: WorkspaceSession,
    mut keep: impl FnMut(&SessionTab) -> bool,
) -> WorkspaceSession {
    let mut places = Vec::new();
    let Some(panes) = repaired_part(session.panes, &mut keep, &mut places) else {
        return WorkspaceSession {
            panes: PaneNode::Pane { tabs: Vec::new() },
            focused: None,
        };
    };
    WorkspaceSession {
        panes,
        focused: session.focused.map(|focused| moved_focus(focused, &places)),
    }
}

/// The focus once the panes and tabs went to `places`.
fn moved_focus(focused: FocusedTab, places: &[Places]) -> FocusedTab {
    let first = FocusedTab { pane: 0, tab: 0 };
    let index = |place: u32| usize::try_from(place).unwrap_or(usize::MAX);
    let kept = |pane: &Places| pane.iter().any(Option::is_some);
    let Some(tabs) = places.get(index(focused.pane)).filter(|pane| kept(pane)) else {
        return first;
    };
    let before = places
        .iter()
        .take(index(focused.pane))
        .filter(|pane| kept(pane))
        .count();
    let tab = tabs.get(index(focused.tab)).copied().flatten().unwrap_or(0);
    match (u32::try_from(before), u32::try_from(tab)) {
        (Ok(pane), Ok(tab)) => FocusedTab { pane, tab },
        _ => first,
    }
}

fn repaired_part(
    part: PaneNode,
    keep: &mut impl FnMut(&SessionTab) -> bool,
    places: &mut Vec<Places>,
) -> Option<PaneNode> {
    match part {
        PaneNode::Pane { tabs } => {
            let mut kept = Vec::with_capacity(tabs.len());
            let mut went = Vec::with_capacity(tabs.len());
            for mut tab in tabs {
                if !keep(&tab) {
                    went.push(None);
                    continue;
                }
                tab.title = tab.title.as_deref().and_then(custom_title);
                went.push(Some(kept.len()));
                kept.push(tab);
            }
            places.push(went);
            (!kept.is_empty()).then_some(PaneNode::Pane { tabs: kept })
        }
        PaneNode::Split {
            direction,
            ratio,
            first,
            second,
        } => {
            let first = repaired_part(*first, keep, places);
            let second = repaired_part(*second, keep, places);
            match (first, second) {
                (Some(first), Some(second)) => Some(PaneNode::Split {
                    direction,
                    ratio: if ratio > MAX_RATIO {
                        DEFAULT_RATIO
                    } else {
                        ratio
                    },
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (only, None) | (None, only) => only,
            }
        }
    }
}

/// Whether the JSON text `text` nests its objects and arrays at most `limit` deep. Reads the
/// bytes once and builds nothing: brackets inside strings, escaped quotes included, do not count.
#[must_use]
pub fn nested_within(text: &[u8], limit: usize) -> bool {
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut escaped = false;
    for byte in text {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth = depth.saturating_add(1);
                if depth > limit {
                    return false;
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    true
}

/// The `saved_views` family.
#[derive(Debug)]
pub enum SavedViews {}

impl Family for SavedViews {
    const SPEC: FamilySpec = SAVED_VIEWS;
    type Record = SavedView;
}

/// The session's record key: the family holds one record, whose natural key is empty.
#[must_use]
pub const fn session_key() -> RecordKey {
    RecordKey::Natural(Vec::new())
}

/// The saved session, as the store finds it (UX-024): an unreadable one is reported as such,
/// and nothing is saved over it until the user deletes it (LOC-015).
///
/// # Errors
///
/// The store's error.
pub async fn load_session(store: &Store) -> Result<Found<WorkspaceSession>, Error> {
    store.get::<Session>(&session_key()).await
}

/// Saves the session, replacing the one saved.
///
/// # Errors
///
/// The store's error; [`crate::errors::RECORD_UNREADABLE`] while the saved one cannot be read.
pub async fn save_session(store: &mut Store, session: WorkspaceSession) -> Result<(), Error> {
    store
        .write::<Session>(vec![Change::Put(session_key(), session)])
        .await
}

/// Saves `view`, replacing the one of the same service, pattern and name.
///
/// # Errors
///
/// [`crate::errors::KEY_TOO_LONG`]; or the store's error.
pub async fn save_view(store: &mut Store, view: SavedView) -> Result<(), Error> {
    let key = view.record_key()?;
    store
        .write::<SavedViews>(vec![Change::Put(key, view)])
        .await
}

/// Every saved view of `service` and `pattern`, the remembered layout among them, in the order
/// of their names.
///
/// # Errors
///
/// The store's error.
pub async fn views_of(
    store: &Store,
    service: Service,
    pattern: &str,
) -> Result<Vec<SavedView>, Error> {
    let mut views: Vec<SavedView> = store
        .list::<SavedViews>()
        .await?
        .records
        .into_iter()
        .map(|listed| listed.record)
        .filter(|view| view.service == service && view.pattern == pattern)
        .collect();
    views.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(views)
}
