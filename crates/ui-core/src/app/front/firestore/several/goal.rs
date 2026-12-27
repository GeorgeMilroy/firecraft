//! One target of a query that runs on several (FS-211), and how a tab keeps its targets for the
//! next start.

use firecraft_engine::commands::firestore_queries::{PlaceParams, TargetParams};
use firecraft_engine::commands::view_state::{MAX_VIEW_BYTES, ViewState};
use firecraft_engine::commands::workspace_session::{TARGET_CONNECTION, TARGETS_VIEW as KIND};
use firecraft_engine::firestore::queries::MAX_TARGETS;
use firecraft_model::firestore::query::{ParentSegment, Target};
use firecraft_model::firestore::{CollectionPath, DocumentPath, check_id};
use firecraft_model::json::{Style, Value as Json, write};

use crate::app::front::firestore::columns::{self, from_json, is_arranged};
use crate::app::front::firestore::query::index::{member, part_of, text};
use crate::app::front::firestore::spot::Spot;
use crate::app::front::session::{view_joined, view_split};
use crate::data_views::layout::ColumnLayout;
use crate::data_views::rows::DataRow;
use crate::wire;

/// The collections of a database that are read: one, or all with an ID.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Way {
    /// The collection at this path.
    Collection(String),
    /// Every collection with this ID, below a document when it is named.
    Group { id: String, below: Option<String> },
}

/// Where a target is.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Goal {
    /// The connection's ID.
    pub connection: String,
    pub database: String,
    pub way: Way,
}

/// The kinds only: the names are the project's data (SEC-091).
impl std::fmt::Debug for Way {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Collection(_) => wire!("collection"),
            Self::Group { .. } => wire!("group"),
        })
    }
}

impl std::fmt::Debug for Goal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(wire!("goal")).field(&self.way).finish()
    }
}

impl Way {
    /// The collections that `target` reads; none while its path leaves an ID open.
    #[must_use]
    pub fn of(target: &Target) -> Option<Self> {
        let ids: Option<Vec<&str>> = target
            .parent
            .iter()
            .map(|segment| match segment {
                ParentSegment::Id(id) => Some(id.as_str()),
                ParentSegment::Wildcard(_) => None,
            })
            .collect();
        let mut ids = ids?;
        if target.all_descendants {
            return Some(Self::Group {
                id: target.collection_id.clone(),
                below: (!ids.is_empty()).then(|| ids.join("/")),
            });
        }
        ids.push(&target.collection_id);
        Some(Self::Collection(ids.join("/")))
    }

    /// The same as a query names them; none for what cannot be in a database.
    #[must_use]
    pub fn target(&self) -> Option<Target> {
        let segments = |path: &[String]| path.iter().cloned().map(ParentSegment::Id).collect();
        match self {
            Self::Collection(path) => {
                let path = CollectionPath::parse(path).ok()?;
                let (id, parent) = path.segments().split_last()?;
                Some(Target {
                    parent: segments(parent),
                    collection_id: id.clone(),
                    all_descendants: false,
                })
            }
            Self::Group { id, below } => {
                check_id(id).ok()?;
                let below = below.as_deref().map(DocumentPath::parse).transpose().ok()?;
                let below = below.as_ref().map_or(&[][..], |below| below.segments());
                Target::group(segments(below), id)
            }
        }
    }

    /// The path, or the ID of the collections.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::Collection(path) => path,
            Self::Group { id, .. } => id,
        }
    }

    #[must_use]
    pub const fn is_group(&self) -> bool {
        matches!(self, Self::Group { .. })
    }
}

impl Goal {
    /// The database it is in.
    #[must_use]
    pub fn base(&self) -> Spot {
        Spot::database(&self.connection, &self.database)
    }

    /// The collection it reads; for a group, the one at the top with that ID, as its tab names it.
    #[must_use]
    pub fn spot(&self) -> Spot {
        self.base().at(self.way.path())
    }

    /// Where the document of `row`, which this target brought, is.
    #[must_use]
    pub fn spot_of(&self, row: &DataRow) -> Spot {
        match &self.way {
            Way::Collection(_) => self.spot().below(&row.id),
            // A row of a collection group is named by its whole path (FS-046).
            Way::Group { .. } => self.base().at(row.id.as_str()),
        }
    }

    /// Whether the document at `spot`, whose path is `path`, is in a collection that it reads.
    pub(in crate::app::front::firestore) fn can_hold(
        &self,
        spot: &Spot,
        path: &DocumentPath,
    ) -> bool {
        if spot.connection != self.connection || spot.database != self.database {
            return false;
        }
        let Some((_, [parents @ .., collection])) = path.segments().split_last() else {
            return false;
        };
        match &self.way {
            Way::Collection(_) => spot.trail().iter().rev().nth(1) == Some(&self.spot()),
            Way::Group { id, below } => {
                let below = below.iter().flat_map(|below| below.split('/'));
                let mut parents = parents.iter();
                collection == id
                    && below
                        .into_iter()
                        .all(|it| parents.next().is_some_and(|p| p == it))
            }
        }
    }

    pub(super) fn params(&self) -> TargetParams {
        let place = self.place();
        TargetParams {
            connection: self.connection.clone(),
            database: Some(self.database.clone()),
            collection: place.collection,
            collection_group: place.collection_group,
            parent: place.parent,
            documents: None,
            record_history: None,
        }
    }

    pub(super) fn place(&self) -> PlaceParams {
        match &self.way {
            Way::Collection(path) => PlaceParams {
                collection: Some(path.clone()),
                ..PlaceParams::default()
            },
            Way::Group { id, below } => PlaceParams {
                collection_group: Some(id.clone()),
                parent: below.clone(),
                ..PlaceParams::default()
            },
        }
    }

    fn as_json(&self) -> Json {
        let (id, below) = match &self.way {
            Way::Collection(path) => (path, None),
            Way::Group { id, below } => (id, below.as_ref()),
        };
        let mut members = vec![
            (TARGET_CONNECTION, &self.connection),
            (wire!("database"), &self.database),
        ];
        members.push(if self.way.is_group() {
            (wire!("group"), id)
        } else {
            (wire!("collection"), id)
        });
        members.extend(below.map(|below| (wire!("below"), below)));
        let members = members.into_iter();
        Json::Object(
            members
                .map(|(name, value)| (name.to_owned(), Json::String(value.clone())))
                .collect(),
        )
    }

    /// What [`Self::as_json`] wrote; none for anything else, since what comes from the store may
    /// be damaged.
    fn read(json: &Json) -> Option<Self> {
        let of = |name: &str| text(json, name).map(str::to_owned);
        let way = match (of(wire!("collection")), of(wire!("group"))) {
            (Some(path), None) => Way::Collection(path),
            (None, Some(id)) => Way::Group {
                id,
                below: of(wire!("below")),
            },
            _ => return None,
        };
        let goal = Self {
            connection: of(TARGET_CONNECTION).filter(|id| !id.is_empty())?,
            database: of(wire!("database")).filter(|id| !id.is_empty())?,
            way,
        };
        goal.way.target().is_some().then_some(goal)
    }
}

/// `goals`, and the `layout` of their columns, in the form that the session keeps; none when the
/// goals take more room than there is, and then the tab comes back without them. A layout without
/// room goes without the columns that its rows had longest ago, or is left out.
pub(in super::super) fn kept(goals: &[Goal], layout: Option<&ColumnLayout>) -> Option<String> {
    let goals = write(
        &Json::Array(goals.iter().map(Goal::as_json).collect()),
        Style::Compact,
    );
    let none = String::from("[]");
    let others = [&goals, KIND, &none].into_iter().map(str::len);
    let others = others.fold(0_usize, usize::saturating_add);
    let room = MAX_VIEW_BYTES.checked_sub(others)?;
    let layout = layout.map(|layout| columns::kept(layout, room));
    Some(view_joined(ViewState {
        view_kind: KIND.to_owned(),
        columns: goals,
        sort: none,
        filter: None,
        preview: layout.filter(|it| it.len() <= room).unwrap_or_default(),
    }))
}

/// What [`kept`] wrote. None of the goals when one cannot be read: a part of the targets would look
/// like all of them.
pub(in super::super) fn read_kept(view: Option<&str>) -> (Vec<Goal>, Option<ColumnLayout>) {
    let read = || {
        let state = view_split(view?).filter(|state| state.view_kind == KIND)?;
        let Some(Json::Array(goals)) = part_of(&state.columns) else {
            return None;
        };
        if goals.len() > MAX_TARGETS {
            return None;
        }
        let goals = goals.iter().map(Goal::read).collect::<Option<Vec<_>>>()?;
        let layout = from_json(&state.preview).filter(is_arranged);
        Some((goals, layout))
    };
    read().unwrap_or_default()
}

/// The number of the target that `part`, a partial result, is of.
pub(super) fn target_in(part: &Json) -> Option<usize> {
    match member(part, wire!("target"))? {
        Json::Number(number) => usize::try_from(number.as_u64()?).ok(),
        _ => None,
    }
}
