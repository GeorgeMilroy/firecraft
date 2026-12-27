//! A tab as a saved view shows it (UX-213): what of the tab is saved, and how it is applied.
//! While a saved view is applied, the columns are the tab's own: what the user changes of them
//! there is no change of the layout that the pattern has remembered (UX-101).

use std::sync::Arc;

use firecraft_engine::commands::data_views::SavedViewShown;
use firecraft_engine::commands::view_state::ViewState;
use firecraft_i18n::tr;
use firecraft_model::firestore::Edition;
use firecraft_model::json::{Style, Value as Json, write};

use super::arranged::Arranges as _;
use super::panels::Panels;
use super::{Collection, DataView, Kept, Outlook, PanelPath, Source};
use crate::app::front::firestore::columns::pattern;
use crate::app::front::firestore::query::index::{part_of, text};
use crate::app::front::firestore::query::local::Together;
use crate::app::front::firestore::remember::{outlook_of, state_of};
use crate::data_views::settings::DisplaySettings;
use crate::dates::SystemTime;
use crate::wire;

/// What is chosen in the panels, beside the values of the local filter.
const PANELS: &str = wire!("panels");

/// The values of a saved view with the path of its panels.
fn with_path(values: Option<String>, path: Option<String>) -> Option<String> {
    let Some(path) = path else {
        return values;
    };
    let mut members = match values.as_deref().and_then(part_of) {
        Some(Json::Object(members)) => members,
        _ => Vec::new(),
    };
    members.push((PANELS.to_owned(), Json::String(path)));
    Some(write(&Json::Object(members), Style::Compact))
}

impl Collection {
    /// The state of the tab as a saved view keeps it, and the values of its local filter apart;
    /// or why it cannot be saved.
    pub(in super::super) fn as_view(
        &self,
        edition: Edition,
    ) -> Result<(ViewState, Option<String>), String> {
        // What is chosen in the panels names documents: it is kept as the values of the filter are.
        let mut state = state_of(&Outlook {
            panels: Arc::default(),
            ..self.outlook()
        });
        let of_panels = self.looks.view == DataView::Panels;
        let path = of_panels.then(|| self.panel_path());
        let path = path.and_then(|path| path.to_text());
        let Some(taken) = self.filter.taken_apart(edition) else {
            return Ok((state, with_path(None, path)));
        };
        let (shape, values) = taken.ok_or_else(|| {
            tr!("The local filter is not finished. Finish the marked parts, or clear it.")
        })?;
        state.filter = Some(shape);
        Ok((state, with_path(values, path)))
    }

    /// Shows the rows as `view` says, and says how its local filter came: conditions that lack
    /// their values are there to be filled in, and filter nothing.
    pub(in super::super) fn show_view(
        &mut self,
        view: &SavedViewShown,
        display: (DisplaySettings, SystemTime),
        edition: Edition,
    ) -> Together {
        let mut looked = outlook_of(&view.view);
        looked.panels = view
            .filter_values
            .as_deref()
            .and_then(part_of)
            .and_then(|values| Some(PanelPath::from_text(text(&values, PANELS)?)))
            .map(Arc::new)
            .unwrap_or_default();
        self.look(looked);
        self.be_view(&view.name);
        let shape = view.view.filter.as_deref();
        let values = view.filter_values.as_deref();
        let put = |filter: &mut super::LocalFilter| {
            filter.clear();
            let together =
                shape.map_or(Together::Whole, |shape| filter.put_together(shape, values));
            filter.open |= !filter.is_empty() || together != Together::Whole;
            together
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
        self.be_no_view();
        self.change_filter(super::LocalFilter::clear, display, edition);
    }

    fn look(&mut self, looked: Outlook) {
        self.looks.view = looked.view;
        self.looks.as_table = looked.as_table;
        self.looks.previews = looked.previews;
        self.looks.section = looked.section;
        self.panels = Panels::at(&looked.panels);
        self.redraw_tree();
        self.arranged.forget_own();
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
