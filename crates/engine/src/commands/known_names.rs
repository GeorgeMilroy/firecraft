//! `known_names.list` (UX-026, UX-316): the names the listings of a connection saw, read from
//! the `known_names` family for completion, with no remote request. The listings write them
//! ([`crate::firestore::remember_known_names`]).

use firecraft_i18n::key;
use firecraft_model::{Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::queries::{KnownName, KnownNames};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, Context};
use crate::connections::view::parse_id;
use crate::spec::{CommandMeta, StoreNeed};

/// The most names one answer holds: what Go to path shows (UX-026).
pub const MAX_NAMES: usize = 20;

/// `known_names.list`: `{"connection": "<ID>"}` for its databases, with `"database"` for that
/// database's collections; `"prefix"` keeps the names that begin with it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// The connection.
    pub connection: String,
    /// The database whose collection paths are listed; without it, the connection's database
    /// IDs are.
    #[serde(default)]
    pub database: Option<String>,
    /// Only the names that begin with this text: the segment being typed, with the path before
    /// it.
    #[serde(default)]
    pub prefix: Option<String>,
}

/// One name seen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Name {
    /// The database ID: the name itself in a listing of databases.
    pub database: String,
    /// The collection path; empty for a database's own name.
    pub path: String,
    /// When a listing last saw it, in milliseconds since the Unix epoch.
    pub last_seen: i64,
}

/// What `known_names.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListOutput {
    /// At most [`MAX_NAMES`] names, in the order of their text.
    pub names: Vec<Name>,
    /// More names begin with the prefix than the answer holds.
    pub more: bool,
}

/// `known_names.list` (UX-026, UX-316).
#[derive(Clone, Copy, Debug, Default)]
pub struct List;

impl Command for List {
    type Params = ListParams;
    type Output = ListOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("known_names.list"),
        title: key!("List known names"),
        summary: key!(
            "Lists the database and collection names a connection's listings saw, for \
             completion, without a request."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn connection(params: &ListParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn run<'a>(
        &'a self,
        params: ListParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ListOutput, Error>> {
        Box::pin(async move {
            let connection = parse_id(&params.connection)?;
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let prefix = params.prefix.unwrap_or_default();
            let mut names: Vec<KnownName> = store
                .list::<KnownNames>()
                .await?
                .records
                .into_iter()
                .map(|listed| listed.record)
                .filter(|name| {
                    name.connection_id == connection
                        && match &params.database {
                            None => name.path.is_empty() && name.database_id.starts_with(&prefix),
                            Some(database) => {
                                !name.path.is_empty()
                                    && name.database_id == *database
                                    && name.path.starts_with(&prefix)
                            }
                        }
                })
                .collect();
            names.sort_by(|a, b| (&a.database_id, &a.path).cmp(&(&b.database_id, &b.path)));
            let more = names.len() > MAX_NAMES;
            names.truncate(MAX_NAMES);
            Ok(ListOutput {
                names: names
                    .into_iter()
                    .map(|name| Name {
                        database: name.database_id,
                        path: name.path,
                        last_seen: name.last_seen,
                    })
                    .collect(),
                more,
            })
        })
    }
}
