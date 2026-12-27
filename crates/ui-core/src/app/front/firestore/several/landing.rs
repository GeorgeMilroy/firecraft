//! What a change does to the rows of a query on several targets: in every target that brought it a
//! document takes its new form, or stays marked when it was deleted or would not be found any more
//! (FS-205). Nothing is read for it (FS-012, FS-140).
//!
//! The pages of a target are read as its database was when the first of them was (FS-011), so each
//! target remembers what was changed since its own first page, and has it on those that come later.
//! A target takes the changes of what it reads alone: of its connection, its database and its
//! collections.

use std::collections::HashSet;
use std::sync::Arc;

use firecraft_model::firestore::query::Query;
use firecraft_model::firestore::{DocumentPath, Timestamp};

use super::{Body, Line, Plan, Several};
use crate::app::front::firestore::changes::{
    Change, are_too_many, deleted, place_among, was_read_after,
};
use crate::app::front::firestore::halted::Halted;
use crate::app::front::firestore::rows::changed_at;
use crate::app::front::firestore::spot::Spot;
use crate::app::front::firestore::versions::{Asks, Version};
use crate::data_views::rows::DataRow;

/// What the query asks of a document that was changed.
pub(super) struct Judge {
    asks: Asks,
    /// It asks for every document in the order of the names, so that one that was created has its
    /// place among them. Whether another query finds it is the server's to say.
    whole: bool,
}

impl Judge {
    fn of(plan: &Plan) -> Self {
        Self {
            asks: Asks::of(&plan.query, &plan.answers),
            whole: plan.query == Query::new(plan.query.target.clone()),
        }
    }

    /// The row of `version` as the target `line` has it.
    fn row_of(&self, version: &Version, path: &DocumentPath, line: &Line) -> DataRow {
        let whole_path = line.goal.way.is_group();
        version.row(path, whole_path, Some(&self.asks), line.this.as_ref())
    }
}

/// A document that is another one now, or is not there any more.
struct News<'a> {
    spot: &'a Spot,
    path: &'a DocumentPath,
    now: Option<&'a Arc<Version>>,
    /// When the version that was deleted was written, as far as that or a row says it.
    was: Option<Timestamp>,
}

impl Line {
    /// `row`, which a page of it just brought, as its document is by now.
    pub(super) fn as_it_is(&self, row: DataRow, judge: Option<&Judge>) -> DataRow {
        let Some(judge) = judge.filter(|_| !self.changes.is_empty()) else {
            return row;
        };
        let row_of = |now: &Version, path: &DocumentPath| judge.row_of(now, path, self);
        let new = self.changes.after(&self.goal.spot_of(&row), &row, row_of);
        new.unwrap_or(row)
    }

    /// Remembers `change` while a page is on its way, or one that comes is read at an earlier time.
    fn note(&mut self, spot: &Spot, change: Change) {
        let on_its_way = self.is_loading();
        if on_its_way || self.changes.are_kept(self.first_read_time.as_ref()) {
            self.changes.note(spot, change);
            if !on_its_way {
                self.settle_changes();
            }
        }
    }

    /// Whether the document at `spot` can come with a page of it that was, or is to be, read before
    /// it was changed.
    fn awaits(&self, spot: &Spot, path: &DocumentPath) -> bool {
        let first = self.first_read_time.as_ref();
        self.goal.can_hold(spot, path) && (self.is_loading() || self.changes.are_kept(first))
    }

    pub(super) fn settle_changes(&mut self) {
        self.changes.settle(self.first_read_time.as_ref());
    }

    /// Whether the page that has the place `at` was read after `time`.
    fn was_read_after(&self, at: usize, time: Timestamp) -> bool {
        let mut pages = self.pages.iter().rev();
        let page = pages.find(|(start, _)| *start <= at);
        was_read_after(page.and_then(|(_, read)| read.as_ref()), time)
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

    /// When the latest version of the document at `spot` that is shown was written.
    fn written_at(&self, spot: &Spot) -> Option<Timestamp> {
        let places = (0..self.lines.len())
            .filter_map(|at| Some(self.start(at).saturating_add(self.place_in(at, spot)?)));
        places
            .filter_map(|row| changed_at(self.rows.get(row)?))
            .max()
    }

    /// Where a document that the target `at` did not bring belongs among its own: among the names
    /// of a collection that is shown whole.
    fn place_for(&self, at: usize, path: &DocumentPath, judge: &Judge) -> Option<usize> {
        let line = self.lines.get(at)?;
        if !judge.whole || !line.read || line.goal.way.is_group() {
            return None;
        }
        let rows = self.rows.iter_from(self.start(at)).take(line.shown);
        place_among(rows.map(|row| &**row), path.id(), line.next.is_some())
    }

    /// Whether the target `at` brought the document at `spot`, or has a place for it.
    fn knows(&self, at: usize, spot: &Spot, path: &DocumentPath, judge: &Judge) -> bool {
        let can_hold = |line: &Line| line.goal.can_hold(spot, path);
        self.lines.get(at).is_some_and(can_hold)
            && (self.place_in(at, spot).is_some() || self.place_for(at, path, judge).is_some())
    }

    /// Puts `row` at the place `new` among those of the target `at`.
    fn put_in(&mut self, at: usize, new: usize, row: DataRow) {
        let start = self.start(at);
        let Some(line) = self.lines.get_mut(at) else {
            return;
        };
        // What follows the last whole page is read again, and this comes with it.
        let of_whole = new < line.whole || line.shown == line.whole;
        for (start, _) in line.pages.iter_mut().filter(|(start, _)| new < *start) {
            *start = start.saturating_add(1);
        }
        if of_whole {
            line.whole = line.whole.saturating_add(1);
        }
        line.shown = line.shown.saturating_add(1);
        self.rows.insert(start.saturating_add(new), Arc::new(row));
    }

    /// Takes in the news of a document. Whether that changed a row.
    fn landed(&mut self, news: &News<'_>, judge: &Judge) -> bool {
        let mut changed = false;
        for at in 0..self.lines.len() {
            let holds = |line: &Line| line.goal.can_hold(news.spot, news.path);
            if !self.lines.get(at).is_some_and(holds) {
                continue;
            }
            let row = self.place_in(at, news.spot);
            let row = row.map(|place| self.start(at).saturating_add(place));
            let held = row.and_then(|row| self.rows.get(row));
            let read = held.and_then(|held| changed_at(held));
            // A read that began before the last change brings what the document was.
            let is_late = |now: &Arc<Version>| read.is_some_and(|read| read > now.updated);
            if news.now.is_some_and(is_late) {
                continue;
            }
            let place = match (row, news.now) {
                (None, Some(_)) => self.place_for(at, news.path, judge),
                _ => None,
            };
            let Some(line) = self.lines.get_mut(at) else {
                continue;
            };
            line.note(
                news.spot,
                Change {
                    path: news.path.clone(),
                    now: news.now.cloned(),
                    was: news.was.max(read).filter(|_| news.now.is_none()),
                },
            );
            let new = match (news.now, held) {
                (Some(now), _) => judge.row_of(now, news.path, line),
                (None, Some(held)) => deleted(held),
                (None, None) => continue,
            };
            if let Some(row) = row {
                self.rows.replace(row, Arc::new(new));
            } else if let Some(place) = place {
                self.put_in(at, place, new);
            } else {
                continue;
            }
            changed = true;
        }
        changed
    }

    /// Once a page of the target `at` ended: puts in what was created there after it was read, and
    /// lets go of the changes that no page needs any more.
    pub(super) fn make_good(&mut self, at: usize, judge: Option<&Judge>) {
        let start = self.start(at);
        let Some(line) = self.lines.get_mut(at) else {
            return;
        };
        let changes = std::mem::take(&mut line.changes);
        let mut patched = false;
        if let Some((judge, line)) = judge.zip(self.lines.get(at))
            && !changes.is_empty()
        {
            let rows = self.rows.iter_from(start).take(line.shown);
            let there = changes.among(rows.map(|row| &**row), |row| line.goal.spot_of(row));
            let there: HashSet<Spot> = there.into_iter().map(|(_, spot)| spot).collect();
            for (_, path, now) in changes.created(&there) {
                let place = self.place_for(at, path, judge);
                if let Some((place, line)) = place.zip(self.lines.get(at))
                    && !line.was_read_after(place, now.updated)
                {
                    let row = judge.row_of(now, path, line);
                    self.put_in(at, place, row);
                    patched = true;
                }
            }
        }
        if let Some(line) = self.lines.get_mut(at) {
            line.changes = changes;
            line.settle_changes();
        }
        if patched {
            self.recount();
        }
    }
}

impl Several {
    /// How many changes the target `at` remembers.
    #[cfg(test)]
    pub(in crate::app::front::firestore) fn changes_kept(&self, at: usize) -> usize {
        self.shown.lines.get(at).map_or(0, |it| it.changes.size().0)
    }

    /// What judges the documents that were changed, while any is remembered.
    pub(super) fn judge(&self) -> Option<Judge> {
        let bodies = [Some(&self.shown), self.coming.as_ref()];
        let mut lines = bodies.into_iter().flatten().flat_map(|body| &body.lines);
        let any = lines.any(|line| !line.changes.is_empty());
        self.plan.as_deref().filter(|_| any).map(Judge::of)
    }

    /// Whether a target brought the document at `spot`, or has a place for it if it is there.
    pub(in crate::app::front::firestore) fn knows(&self, spot: &Spot, path: &DocumentPath) -> bool {
        let Some(judge) = self.plan.as_deref().map(Judge::of) else {
            return false;
        };
        let bodies = [Some(&self.shown), self.coming.as_ref()];
        let mut bodies = bodies.into_iter().flatten();
        bodies.any(|body| (0..body.lines.len()).any(|at| body.knows(at, spot, path, &judge)))
    }

    /// Whether a target can still bring the document at `spot` as it was before a change.
    pub(in crate::app::front::firestore) fn awaits(
        &self,
        spot: &Spot,
        path: &DocumentPath,
    ) -> bool {
        let bodies = [Some(&self.shown), self.coming.as_ref()];
        let mut lines = bodies.into_iter().flatten().flat_map(|body| &body.lines);
        lines.any(|line| line.awaits(spot, path))
    }

    /// The document at `spot` was changed, and what it is now could not be read: the pages that
    /// follow are read as it is now, those of the targets that it can be in, and a target that shows
    /// it says that this is from before.
    pub(in crate::app::front::firestore) fn lost(&mut self, spot: &Spot, path: &DocumentPath) {
        let judge = self.plan.as_deref().map(Judge::of);
        let shows = |body: &Body, at: usize| {
            let judge = judge.as_ref();
            judge.is_some_and(|judge| body.knows(at, spot, path, judge))
        };
        for at in 0..self.shown.lines.len() {
            let coming = self.coming.as_ref();
            if !shows(&self.shown, at) && !coming.is_some_and(|body| shows(body, at)) {
                continue;
            }
            let bodies = [Some(&mut self.shown), self.coming.as_mut()];
            let bodies = bodies.into_iter().flatten();
            for line in bodies.filter_map(|body| body.lines.get_mut(at)) {
                line.before = true;
                let _ = line.halted.get_or_insert_with(Halted::change_not_read);
            }
        }
        let bodies = [Some(&mut self.shown), self.coming.as_mut()];
        let lines = bodies
            .into_iter()
            .flatten()
            .flat_map(|body| &mut body.lines);
        for line in lines.filter(|line| line.awaits(spot, path)) {
            line.changes.lose();
            if !line.is_loading() {
                line.settle_changes();
            }
        }
    }

    /// The document at `spot` is `now`, or is not there any more: the version that was written at
    /// `was`, when that is known, was deleted. What that does to the columns is taken in by
    /// [`Several::settle_landed`], once for all that came together.
    pub(in crate::app::front::firestore) fn landed(
        &mut self,
        spot: &Spot,
        path: &DocumentPath,
        now: Option<&Arc<Version>>,
        was: Option<Timestamp>,
    ) {
        let Some(judge) = self.plan.as_deref().map(Judge::of) else {
            return;
        };
        // What is shown tells the refresh on its way, which has nothing of it yet, which version
        // went.
        let was = was
            .max(self.shown.written_at(spot))
            .filter(|_| now.is_none());
        let news = News {
            spot,
            path,
            now,
            was,
        };
        for body in [Some(&mut self.shown), self.coming.as_mut()] {
            self.recounts |= body.is_some_and(|body| body.landed(&news, &judge));
        }
        self.bound_changes();
    }

    /// Lets go of what is remembered of one target after the other, that with most of it first,
    /// while all of them together remember more than a result does.
    pub(super) fn bound_changes(&mut self) {
        loop {
            let bodies = [Some(&mut self.shown), self.coming.as_mut()];
            let lines = bodies.into_iter().flatten();
            let lines: Vec<&mut Line> = lines.flat_map(|body| &mut body.lines).collect();
            let (mut count, mut bytes) = (0_usize, 0_usize);
            for (its_count, its_bytes) in lines.iter().map(|line| line.changes.size()) {
                count = count.saturating_add(its_count);
                bytes = bytes.saturating_add(its_bytes);
            }
            if !are_too_many((count, bytes)) {
                return;
            }
            let of_bytes = are_too_many((0, bytes));
            let most = lines.into_iter().max_by_key(|line| {
                let (count, bytes) = line.changes.size();
                if of_bytes { bytes } else { count }
            });
            // The page on its way needs them, so that they go once it ended.
            let Some(line) = most.filter(|line| !line.is_loading()) else {
                return;
            };
            line.changes.make_room();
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
