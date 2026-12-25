//! Saving a query in one step, under a name made from its collection and the time (FS-213).

use firecraft_engine::commands::saved_queries::{MAX_NAME_CHARACTERS, NAME_EXISTS};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{Invoker, LeadsTo};
use firecraft_i18n::tr;
use firecraft_model::firestore::query::Query;

use super::super::several::picks::Picks;
use super::super::spot::Spot;
use super::{Library, Mark, Naming, News, Reach, Saving, ended, report};
use crate::app::workspace::model::TabId;
use crate::data_views::value::inert;
use crate::tokens::data::NAME_NUMBERS;

/// A query on its way to be saved.
pub(super) struct Quick {
    saving: Saving,
    /// The name without a number.
    base: String,
    number: u32,
}

/// `id` with `at`, within the bounds of a name with a number after it. What cannot be in a name
/// is replaced by the mark that is shown for it.
fn base_of(id: &str, at: &str) -> String {
    // The longest number, and the space before the time.
    let number = format!(" ({NAME_NUMBERS})").chars().count();
    let rest = at.chars().count().saturating_add(number).saturating_add(1);
    let most = MAX_NAME_CHARACTERS.saturating_sub(rest);
    let id: String = inert(id).0.trim().chars().take(most).collect();
    format!("{id} {at}")
}

impl Library {
    /// Saves `query`, which the tab `of` holds and which is of `spot`, under a name of its own.
    pub(in super::super) fn save_now(
        &mut self,
        engine: &Invoker,
        (tab, mark): (TabId, Mark),
        query: Query,
        (view, spot): (&ConnectionView, &Spot),
    ) {
        // Twice in a moment is once.
        if self
            .quick
            .iter()
            .any(|it| it.saving.what == Naming::Written(tab))
        {
            return;
        }
        let base = base_of(&query.target.collection_id, &self.now);
        let mut saving = Saving {
            what: Naming::Written(tab),
            name: base.clone(),
            folder: String::new(),
            reach: Reach::Database,
            databases: Picks::none(),
            ask_ids: false,
            taken: false,
            problem: None,
            query: Some(query),
            mark: Some(mark),
            connection: view.id.clone(),
            leads: Some(LeadsTo::of(view)),
            database: spot.database.clone(),
            number: 0,
            waits: None,
            moves: None,
        };
        saving.send(engine, false);
        self.quick.push(Quick {
            saving,
            base,
            number: 1,
        });
    }

    pub(super) fn follow_quick(&mut self, engine: &Invoker, news: &mut Vec<News>) {
        for mut quick in std::mem::take(&mut self.quick) {
            let Some(result) = quick.saving.waits.as_mut().and_then(ended) else {
                self.quick.push(quick);
                continue;
            };
            quick.saving.waits = None;
            match result {
                Ok(saved) => {
                    self.named = Some((saved.id.clone(), saved.name.clone()));
                    self.saved.stale = true;
                    news.extend(quick.saving.saved(saved));
                }
                Err(error) if error.code() == NAME_EXISTS && quick.number < NAME_NUMBERS => {
                    quick.number = quick.number.saturating_add(1);
                    quick.saving.name = format!("{} ({})", quick.base, quick.number);
                    quick.saving.send(engine, false);
                    self.quick.push(quick);
                }
                Err(error) => {
                    let what = tr!("The query was not saved. It is still in its tab.");
                    self.problem = Some(report(&error, &what));
                }
            }
        }
    }

    /// The query that was just saved in one step, once: its ID and its name, when it can be
    /// renamed.
    pub fn just_named(&mut self) -> Option<(String, String)> {
        let known = self
            .named
            .as_ref()
            .is_some_and(|(id, _)| self.query(id).is_some());
        if known { self.named.take() } else { None }
    }
}
