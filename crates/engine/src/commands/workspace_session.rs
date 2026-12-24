//! `workspace_session.get` and `workspace_session.save` (UX-024): the open panes and tabs, kept
//! in the one record of the `workspace_session` family. A record that holds a workspace no build
//! writes is one that cannot be read; what an older build, a removed connection or rounding
//! explains is repaired ([`firecraft_store::workspace::repaired`]), in a session read and in one
//! saved alike.

use std::collections::BTreeMap;
use std::fmt;

use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, ErrorCode, RunsAs, Scope, Undo};
use firecraft_model::{error_code, text};
use firecraft_ports::BoxFuture;
use firecraft_store::Found;
use firecraft_store::Store;
use firecraft_store::errors::RECORD_UNREADABLE;
use firecraft_store::records::{Connections, RecordId};
use firecraft_store::workspace::{
    self, MAX_PANES, MAX_SPLIT_DEPTH, PaneNode, SessionRefusal, WorkspaceSession,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::view_state::{Service, ViewState};
use crate::command::{Command, Context};
use crate::connections::view::{UNKNOWN, parse_id};
use crate::spec::{CommandMeta, StoreNeed};

/// The code of a saved session that cannot be read (UX-024, LOC-015): the app starts without
/// tabs, and no session is saved until the user deletes that record.
pub const SESSION_UNREADABLE: ErrorCode = error_code!("workspace_session.unreadable");

/// The code of a session to save that holds more than four panes or a deeper tree of splits than
/// four panes make; the fact `limit` is the bound it breaks.
pub const SESSION_INVALID: ErrorCode = error_code!("workspace_session.invalid");

/// The direction of a split.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Side by side.
    Horizontal,
    /// One above the other.
    Vertical,
}

/// The kind of the view of a tab that shows one query on several targets (FS-211): its `columns`
/// are the targets, as a JSON list of objects.
pub const TARGETS_VIEW: &str = "targets";
/// The member of such a target that holds its connection's ID, so that a removal finds it
/// (CON-136).
pub const TARGET_CONNECTION: &str = "connection";

/// One tab.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tab {
    /// The connection's ID.
    pub connection: String,
    /// The database ID; absent for a tab of no database.
    #[serde(default)]
    pub database: Option<String>,
    /// The service.
    pub service: Service,
    /// The tab type (UX-306).
    pub tab_type: String,
    /// The path.
    pub path: String,
    /// Its page size, when it has one of its own (FS-009).
    #[serde(default)]
    pub page_size: Option<u32>,
    /// Its query: the sequence number of its entry in the query history.
    #[serde(default)]
    pub query: Option<u64>,
    /// The state of its view, without its filter's values.
    #[serde(default)]
    pub view: Option<ViewState>,
    /// The name of the saved view applied.
    #[serde(default)]
    pub saved_view: Option<String>,
    /// The custom title (UX-307): trimmed, at most 120 characters.
    #[serde(default)]
    pub title: Option<String>,
    /// Whether it is pinned.
    #[serde(default)]
    pub pinned: bool,
}

/// A path, a title and a view name remote data (SEC-040).
impl fmt::Debug for Tab {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tab")
            .field("connection", &self.connection)
            .field("service", &self.service)
            .field("pinned", &self.pinned)
            .finish_non_exhaustive()
    }
}

/// A part of the window: a pane, or a split of two parts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Panes {
    /// A pane.
    Pane {
        /// Its tabs, in order.
        tabs: Vec<Tab>,
    },
    /// Two parts.
    Split {
        /// The direction.
        direction: Direction,
        /// The share of the first part in ten-thousandths, 0 to 10,000; any other takes 5,000.
        ratio: u16,
        /// The left or upper part.
        first: Box<Panes>,
        /// The right or lower part.
        second: Box<Panes>,
    },
}

/// The focused tab, by its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Focused {
    /// Its pane, from 0, in the order the tree lists its panes, first part first.
    pub pane: u32,
    /// Its place among the pane's tabs, from 0.
    pub tab: u32,
}

/// The open panes and tabs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionView {
    /// The panes. A window without tabs is one pane whose `tabs` are empty.
    pub panes: Panes,
    /// The focused tab, if any.
    #[serde(default)]
    pub focused: Option<Focused>,
}

/// The refusal of a session no build writes.
fn invalid(refusal: SessionRefusal) -> Error {
    let limit = match refusal {
        SessionRefusal::TooManyPanes => MAX_PANES,
        SessionRefusal::TooDeep => MAX_SPLIT_DEPTH,
    };
    Error::new(Category::InvalidInput, SESSION_INVALID).with_fact(text!("limit"), limit)
}

fn tab_to_store(tab: Tab) -> Result<workspace::SessionTab, Error> {
    Ok(workspace::SessionTab {
        connection_id: parse_id(&tab.connection)?,
        database_id: tab.database,
        service: tab.service.into(),
        tab_type: tab.tab_type,
        path: tab.path,
        page_size: tab.page_size,
        query: tab.query,
        view: tab.view.map(ViewState::into_stored).transpose()?,
        saved_view: tab.saved_view,
        title: tab.title,
        pinned: tab.pinned,
    })
}

/// The part as the store keeps it, `depth` splits below the window. A tree too deep is refused
/// at the first part beyond the bound, before the rest is walked.
fn part_to_store(part: Panes, depth: usize) -> Result<PaneNode, Error> {
    if depth > MAX_SPLIT_DEPTH {
        return Err(invalid(SessionRefusal::TooDeep));
    }
    Ok(match part {
        Panes::Pane { tabs } => PaneNode::Pane {
            tabs: tabs
                .into_iter()
                .map(tab_to_store)
                .collect::<Result<_, _>>()?,
        },
        Panes::Split {
            direction,
            ratio,
            first,
            second,
        } => PaneNode::Split {
            direction: match direction {
                Direction::Horizontal => workspace::Direction::Horizontal,
                Direction::Vertical => workspace::Direction::Vertical,
            },
            ratio,
            first: Box::new(part_to_store(*first, depth.saturating_add(1))?),
            second: Box::new(part_to_store(*second, depth.saturating_add(1))?),
        },
    })
}

impl SessionView {
    /// The session as the store keeps it, before its repairs.
    fn into_stored(self) -> Result<WorkspaceSession, Error> {
        let session = WorkspaceSession {
            panes: part_to_store(self.panes, 0)?,
            focused: self.focused.map(|focused| workspace::FocusedTab {
                pane: focused.pane,
                tab: focused.tab,
            }),
        };
        workspace::check_session(&session).map_err(invalid)?;
        Ok(session)
    }
}

fn part_shown(part: PaneNode) -> Panes {
    match part {
        PaneNode::Pane { tabs } => Panes::Pane {
            tabs: tabs
                .into_iter()
                .map(|tab| Tab {
                    connection: tab.connection_id.as_str().to_owned(),
                    database: tab.database_id,
                    service: tab.service.into(),
                    tab_type: tab.tab_type,
                    path: tab.path,
                    page_size: tab.page_size,
                    query: tab.query,
                    view: tab.view.map(ViewState::from),
                    saved_view: tab.saved_view,
                    title: tab.title,
                    pinned: tab.pinned,
                })
                .collect(),
        },
        PaneNode::Split {
            direction,
            ratio,
            first,
            second,
        } => Panes::Split {
            direction: match direction {
                workspace::Direction::Horizontal => Direction::Horizontal,
                workspace::Direction::Vertical => Direction::Vertical,
            },
            ratio,
            first: Box::new(part_shown(*first)),
            second: Box::new(part_shown(*second)),
        },
    }
}

impl From<WorkspaceSession> for SessionView {
    fn from(session: WorkspaceSession) -> Self {
        Self {
            panes: part_shown(session.panes),
            focused: session.focused.map(|focused| Focused {
                pane: focused.pane,
                tab: focused.tab,
            }),
        }
    }
}

/// The connections the tabs of a checked session name, each with whether the store holds it. One
/// whose record cannot be read is held: its tabs wait for it (LOC-015).
async fn connections_of(
    store: &Store,
    panes: &PaneNode,
) -> Result<BTreeMap<RecordId, bool>, Error> {
    let mut named = BTreeMap::new();
    let mut waiting = vec![panes];
    while let Some(part) = waiting.pop() {
        match part {
            PaneNode::Split { first, second, .. } => waiting.extend([&**second, &**first]),
            PaneNode::Pane { tabs } => {
                for tab in tabs {
                    if named.contains_key(&tab.connection_id) {
                        continue;
                    }
                    let found = store
                        .get::<Connections>(&tab.connection_id.record_key())
                        .await?;
                    named.insert(tab.connection_id.clone(), !matches!(found, Found::Missing));
                }
            }
        }
    }
    Ok(named)
}

// ----- workspace_session.get -------------------------------------------------------------------

/// `workspace_session.get` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetParams {}

/// What `workspace_session.get` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GetOutput {
    /// The session last saved, repaired; `null` when none was saved.
    pub session: Option<SessionView>,
}

/// `workspace_session.get` (UX-024). It sends no request.
#[derive(Clone, Copy, Debug, Default)]
pub struct Get;

impl Command for Get {
    type Params = GetParams;
    type Output = GetOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("workspace_session.get"),
        title: key!("Read the open tabs"),
        summary: key!("Reads the panes and tabs that were open when they were last saved."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        _params: GetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<GetOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let session = match workspace::load_session(store).await? {
                Found::Missing => return Ok(GetOutput { session: None }),
                Found::Unreadable(_) => {
                    return Err(Error::new(Category::Conflict, SESSION_UNREADABLE));
                }
                Found::Present(session) => session,
            };
            // Removing a connection deletes its tabs (CON-136); a session saved before that
            // rule may still name one.
            let held = connections_of(store, &session.panes).await?;
            let session = workspace::repaired(session, |tab| {
                held.get(&tab.connection_id).copied().unwrap_or(false)
            });
            Ok(GetOutput {
                session: Some(session.into()),
            })
        })
    }
}

// ----- workspace_session.save ------------------------------------------------------------------

/// `workspace_session.save`: the whole session, which replaces the one saved.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveParams {
    /// The session.
    pub session: SessionView,
}

/// What `workspace_session.save` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SaveOutput {
    /// How many tabs were saved.
    pub tabs: u64,
}

/// `workspace_session.save` (UX-024).
#[derive(Clone, Copy, Debug, Default)]
pub struct Save;

fn tabs_in(panes: &PaneNode) -> usize {
    let mut waiting = vec![panes];
    let mut count = 0_usize;
    while let Some(part) = waiting.pop() {
        match part {
            PaneNode::Split { first, second, .. } => waiting.extend([&**second, &**first]),
            PaneNode::Pane { tabs } => count = count.saturating_add(tabs.len()),
        }
    }
    count
}

impl Command for Save {
    type Params = SaveParams;
    type Output = SaveOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("workspace_session.save"),
        title: key!("Save the open tabs"),
        summary: key!("Saves the open panes and tabs, so that they are restored on restart."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: SaveParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SaveOutput, Error>> {
        Box::pin(async move {
            let session = params.session.into_stored()?;
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let held = connections_of(store, &session.panes).await?;
            if held.values().any(|held| !held) {
                return Err(Error::new(Category::NotFound, UNKNOWN));
            }
            let session = workspace::repaired(session, |_| true);
            let tabs = u64::try_from(tabs_in(&session.panes)).unwrap_or(u64::MAX);
            workspace::save_session(store, session)
                .await
                .map_err(|error| {
                    if error.code() == RECORD_UNREADABLE {
                        Error::new(Category::Conflict, SESSION_UNREADABLE)
                    } else {
                        error
                    }
                })?;
            Ok(SaveOutput { tabs })
        })
    }
}
