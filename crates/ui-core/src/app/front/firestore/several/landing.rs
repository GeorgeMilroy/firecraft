//! What a change does to the rows of a query on several targets: a document takes its new form, or
//! goes, in every target that brought it, and nothing is read for it (FS-012, FS-140).

use std::collections::HashMap;
use std::sync::Arc;

use firecraft_model::firestore::{DocumentPath, FieldPath, Timestamp};

use super::goal::Goal;
use super::{Body, Several};
use crate::app::front::firestore::rows::{changed_at, in_part};
use crate::app::front::firestore::spot::Spot;
use crate::app::front::firestore::versions::{Version, only};
use crate::data_views::rows::DataRow;

/// A document that a change took out of the rows.
pub(super) struct Left {
    /// Its target, and its place among the documents of that.
    pub(super) line: usize,
    pub(super) place: usize,
    spot: Spot,
}

/// A change that was made while a page was on its way, which may hold the document as it was.
struct Landing {
    path: DocumentPath,
    /// None when the document was deleted.
    now: Option<Version>,
    /// When the version that was deleted was written.
    was: Option<Timestamp>,
}

/// Those that are waited for, by where each document is.
#[derive(Default)]
pub(super) struct Landings {
    all: HashMap<Spot, Landing>,
    /// The fields that the query asks for, when it asks for some (FS-045).
    fields: Option<Vec<FieldPath>>,
}

/// The row of `version` with the `fields` that were asked for.
fn row_of(
    version: &Version,
    path: &DocumentPath,
    goal: &Goal,
    fields: Option<&[FieldPath]>,
) -> DataRow {
    let mut row = version.row(path, goal.way.is_group());
    if let Some(fields) = fields {
        row.fields = only(&row.fields, fields);
        in_part(&mut row);
    }
    row
}

impl Landings {
    pub(super) fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// `row`, which the target `goal` just brought, as its document is by now; none when it is not
    /// there any more.
    pub(super) fn as_it_is(&self, goal: &Goal, row: DataRow) -> Option<DataRow> {
        if self.all.is_empty() {
            return Some(row);
        }
        let Some(landing) = self.all.get(&goal.spot_of(&row)) else {
            return Some(row);
        };
        let read = changed_at(&row);
        match &landing.now {
            Some(now) if read.is_none_or(|read| read < now.updated) => {
                let fields = self.fields.as_deref();
                Some(row_of(now, &landing.path, goal, fields))
            }
            Some(_) => Some(row),
            // What was written since is another document.
            None => (landing.was.is_some() && read > landing.was).then_some(row),
        }
    }
}

impl Body {
    /// The place of the document at `spot` among those of the target `at`.
    pub(super) fn place_in(&self, at: usize, spot: &Spot) -> Option<usize> {
        let line = self.lines.get(at)?;
        let goal = &line.goal;
        if goal.connection != spot.connection || goal.database != spot.database {
            return None;
        }
        // Most rows are told apart by their ID, without the path of each being made.
        let path = spot.path().unwrap_or_default();
        let mut rows = self.rows.iter_from(self.start(at)).take(line.shown);
        rows.position(|row| path.ends_with(row.id.as_str()) && goal.spot_of(row) == *spot)
    }

    /// The document at `spot` is `now`, or is not there any more. Whether that changed a row.
    fn landed(
        &mut self,
        (spot, path): (&Spot, &DocumentPath),
        now: Option<&Version>,
        fields: Option<&[FieldPath]>,
    ) -> bool {
        let mut changed = false;
        for at in 0..self.lines.len() {
            let start = self.start(at);
            let place = self.place_in(at, spot);
            let row = place.map(|place| start.saturating_add(place));
            let Some(line) = self.lines.get_mut(at) else {
                continue;
            };
            match (place.zip(row), now) {
                (Some((_, row)), Some(now)) => {
                    let held = self.rows.get(row).and_then(|row| changed_at(row));
                    // A read that began before the last change brings what the document was.
                    if held.is_none_or(|held| held <= now.updated) {
                        let new = row_of(now, path, &line.goal, fields);
                        self.rows.replace(row, Arc::new(new));
                        changed = true;
                    }
                }
                (Some((place, row)), None) => {
                    let _ = self.rows.remove(row);
                    line.shown = line.shown.saturating_sub(1);
                    if place < line.whole {
                        line.whole = line.whole.saturating_sub(1);
                    }
                    let after = self.left.iter_mut();
                    for it in after.filter(|it| it.line == at && it.place > place) {
                        it.place = it.place.saturating_sub(1);
                    }
                    self.left.push(Left {
                        line: at,
                        place,
                        spot: spot.clone(),
                    });
                    changed = true;
                }
                // Undone: it goes back where it was. Whether a query finds another one is the
                // server's to say.
                (None, Some(now)) => {
                    let was = |it: &Left| it.line == at && it.spot == *spot;
                    let Some(was) = self.left.iter().position(was) else {
                        continue;
                    };
                    let place = self.left.remove(was).place.min(line.whole);
                    let new = row_of(now, path, &line.goal, fields);
                    self.rows.insert(start.saturating_add(place), Arc::new(new));
                    line.shown = line.shown.saturating_add(1);
                    line.whole = line.whole.saturating_add(1);
                    let after = self.left.iter_mut();
                    for it in after.filter(|it| it.line == at && it.place >= place) {
                        it.place = it.place.saturating_add(1);
                    }
                    changed = true;
                }
                (None, None) => {}
            }
        }
        changed
    }
}

impl Several {
    /// Whether a target brought the document at `spot`.
    pub(in crate::app::front::firestore) fn knows(&self, spot: &Spot) -> bool {
        let bodies = [Some(&self.shown), self.coming.as_ref()];
        let mut bodies = bodies.into_iter().flatten();
        bodies.any(|body| (0..body.lines.len()).any(|at| body.place_in(at, spot).is_some()))
    }

    /// The document at `spot` is `now`, or is not there any more: the version that was written at
    /// `was`, when that is known, was deleted. What that does to the columns is taken in by
    /// [`Several::settle_landed`], once for all that came together.
    pub(in crate::app::front::firestore) fn landed(
        &mut self,
        spot: &Spot,
        path: &DocumentPath,
        now: Option<&Version>,
        was: Option<Timestamp>,
    ) {
        let plan = self.plan.as_ref();
        let fields = plan.and_then(|plan| plan.query.projected_fields());
        let fields: Option<Vec<FieldPath>> = fields.map(<[FieldPath]>::to_vec);
        if self.is_loading() {
            let landing = Landing {
                path: path.clone(),
                now: now.cloned(),
                was: was.max(self.found(spot).and_then(changed_at)),
            };
            self.landed.all.insert(spot.clone(), landing);
            self.landed.fields.clone_from(&fields);
        }
        for body in [Some(&mut self.shown), self.coming.as_mut()] {
            let changed =
                body.is_some_and(|body| body.landed((spot, path), now, fields.as_deref()));
            self.recounts |= changed;
        }
    }

    pub(in crate::app::front::firestore) fn settle_landed(&mut self) {
        if std::mem::take(&mut self.recounts) {
            self.shown.recount();
            if let Some(coming) = &mut self.coming {
                coming.recount();
            }
            self.show();
        }
    }
}
