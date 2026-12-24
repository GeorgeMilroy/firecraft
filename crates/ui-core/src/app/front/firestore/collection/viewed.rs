//! A tab as a saved view shows it (UX-213): what of the tab is saved, and how it is applied.
//! While a saved view is applied, the columns are the tab's own: what the user changes of them
//! there is no change of the layout that the pattern has remembered (UX-101).

use std::sync::Arc;

use firecraft_engine::commands::data_views::SavedViewShown;
use firecraft_engine::commands::view_state::ViewState;
use firecraft_i18n::tr;
use firecraft_model::firestore::Edition;

use super::arranged::Applied;
use super::{Collection, Kept, Outlook, Source};
use crate::app::front::firestore::columns::pattern;
use crate::app::front::firestore::remember::{outlook_of, state_of};
use crate::data_views::settings::DisplaySettings;
use crate::dates::SystemTime;

impl Collection {
    /// The name of the saved view that the tab was opened with or saved as.
    #[must_use]
    pub fn saved_view(&self) -> Option<&str> {
        self.arranged.applied.as_ref().map(|it| &*it.name)
    }

    /// Whether the default view of its pattern may still be applied: the tab was opened, and it
    /// is not known yet which one that is.
    pub(in super::super) const fn is_fresh(&self) -> bool {
        self.arranged.fresh
    }

    pub(in super::super) const fn is_settled(&mut self) {
        self.arranged.fresh = false;
    }

    /// The tab shows what is saved under `name` by now.
    pub(in super::super) fn be_view(&mut self, name: &str) {
        let pattern = self.pattern();
        let name = Arc::from(name);
        self.arranged.applied = Some(Applied { name, pattern });
        self.arranged.fresh = false;
    }

    /// The state of the tab as a saved view keeps it, and the values of its local filter apart;
    /// or why it cannot be saved.
    pub(in super::super) fn as_view(
        &self,
        edition: Edition,
    ) -> Result<(ViewState, Option<String>), String> {
        let mut state = state_of(&self.outlook());
        let Some(taken) = self.filter.taken_apart(edition) else {
            return Ok((state, None));
        };
        let (shape, values) = taken.ok_or_else(|| {
            tr!("The local filter is not finished. Finish the marked parts, or clear it.")
        })?;
        state.filter = Some(shape);
        Ok((state, values))
    }

    /// Shows the rows as `view` says. Whether its local filter came with all of its values; the
    /// conditions that lack theirs are there to be filled in, and filter nothing.
    pub(in super::super) fn show_view(
        &mut self,
        view: &SavedViewShown,
        display: (DisplaySettings, SystemTime),
        edition: Edition,
    ) -> bool {
        let looked = outlook_of(&view.view);
        self.look(looked);
        self.be_view(&view.name);
        let shape = view.view.filter.as_deref();
        let values = view.filter_values.as_deref();
        let put = |filter: &mut super::LocalFilter| {
            filter.clear();
            let whole = shape.is_none_or(|shape| filter.put_together(shape, values));
            filter.open |= !filter.is_empty() || !whole;
            whole
        };
        self.change_filter(put, display, edition)
    }

    /// Shows the rows without a saved view: as the pattern's layout says, which is taken over
    /// next, in the order they were read in and without a local filter.
    pub(in super::super) fn leave_view(
        &mut self,
        display: (DisplaySettings, SystemTime),
        edition: Edition,
    ) {
        self.look(Outlook::default());
        self.arranged.applied = None;
        self.arranged.of = None;
        self.arranged.fresh = false;
        self.change_filter(super::LocalFilter::clear, display, edition);
    }

    fn look(&mut self, looked: Outlook) {
        self.looks.view = looked.view;
        self.looks.as_table = looked.as_table;
        self.arranged.own = None;
        self.lay(looked.columns);
        self.sort_by(looked.sort);
    }
}

impl Kept {
    /// The saved view `from` of `of` is named `to` now.
    pub(in super::super) fn was_renamed(&mut self, of: &str, from: &str, to: &str) {
        let group = match &self.by {
            Source::Listing => false,
            Source::Query(asked) => asked.query.target.all_descendants,
        };
        let path = self.builder.spot().path().unwrap_or_default();
        if self.looked.saved.as_deref() == Some(from) && pattern(path, group) == of {
            let mut looked = (*self.looked).clone();
            looked.saved = Some(Arc::from(to));
            self.looked = Arc::new(looked);
        }
    }
}
