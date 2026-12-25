//! What a change does to the rows of a query on several targets: in every target that brought it a
//! document takes its new form, or stays marked when it was deleted or would not be found any more
//! (FS-205). Nothing is read for it (FS-012, FS-140).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use firecraft_model::firestore::{DocumentPath, Timestamp};

use super::{Body, Line, Several};
use crate::app::front::firestore::rows::changed_at;
use crate::app::front::firestore::spot::Spot;
use crate::app::front::firestore::versions::{Asks, Version};
use crate::data_views::rows::{DataRow, Mark};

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
    asks: Option<Rc<Asks>>,
}

/// The row of `version` as the target `line` has it.
fn row_of(version: &Version, path: &DocumentPath, line: &Line, asks: Option<&Asks>) -> DataRow {
    version.row(path, line.goal.way.is_group(), asks, line.this.as_ref())
}

impl Landings {
    pub(super) fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// `row`, which the target `line` just brought, as its document is by now; none when it is not
    /// there any more.
    pub(super) fn as_it_is(&self, line: &Line, row: DataRow) -> Option<DataRow> {
        if self.all.is_empty() {
            return Some(row);
        }
        let Some(landing) = self.all.get(&line.goal.spot_of(&row)) else {
            return Some(row);
        };
        let read = changed_at(&row);
        match &landing.now {
            Some(now) if read.is_none_or(|read| read < now.updated) => {
                Some(row_of(now, &landing.path, line, self.asks.as_deref()))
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
        asks: Option<&Asks>,
    ) -> bool {
        let mut changed = false;
        for at in 0..self.lines.len() {
            let start = self.start(at);
            let place = self.place_in(at, spot);
            let row = place.map(|place| start.saturating_add(place));
            let (Some(line), Some(row)) = (self.lines.get(at), row) else {
                // Whether a query finds one that it did not bring is the server's to say.
                continue;
            };
            let Some(held) = self.rows.get(row) else {
                continue;
            };
            let new = match now {
                // A read that began before the last change brings what the document was.
                Some(now) if changed_at(held).is_some_and(|held| held > now.updated) => continue,
                Some(now) => row_of(now, path, line, asks),
                // It shows what it was.
                None => DataRow {
                    mark: Some(Mark::Deleted),
                    ..DataRow::clone(held)
                },
            };
            self.rows.replace(row, Arc::new(new));
            changed = true;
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
        let asks = plan.map(|plan| Rc::new(Asks::of(&plan.query, &plan.answers)));
        if self.is_loading() {
            let landing = Landing {
                path: path.clone(),
                now: now.cloned(),
                was: was.max(self.found(spot).and_then(changed_at)),
            };
            self.landed.all.insert(spot.clone(), landing);
            self.landed.asks.clone_from(&asks);
        }
        for body in [Some(&mut self.shown), self.coming.as_mut()] {
            let changed = body.is_some_and(|body| body.landed((spot, path), now, asks.as_deref()));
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
