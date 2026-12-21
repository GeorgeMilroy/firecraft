//! What a package implements to add a type of tab (UX-306): a [`TabType`] says what its tabs
//! are called and show before they load, and makes a [`TabContent`] for each tab, which holds
//! what the tab shows and draws it. The workspace does the rest: the tab bar, the panes, the
//! history, **Recently closed**, the session, the "Not loaded" state and the confirmation of
//! unsaved edits (spec 006, section 4).
//!
//! A type is registered once, with [`crate::app::App::with_tab_type`] or, inside the crate, in
//! the list the app starts with. Its tabs are opened by a [`Visit`] whose place names the type.

use egui::{Id, Ui};

use super::model::{Detail, KindId, TabId, Visit};
use crate::app::action::Action;
use crate::app::screens::Screens;
use crate::app::shell::Via;
use crate::icons::Icon;

/// A type of tab: what the workspace needs to know of it before any of its tabs is loaded.
pub trait TabType {
    /// The name the session keeps for it (UX-024), lower-case words joined by dots.
    fn kind(&self) -> KindId;

    /// The icon its tabs show (UX-306).
    fn icon(&self) -> Icon;

    /// What it is called, in a tab's accessible description after the connection and its
    /// environment tag (UX-306): "Collection".
    fn name(&self) -> String;

    /// The automatic title of a tab showing `visit` (UX-307), which a custom title replaces.
    fn title(&self, visit: &Visit, names: &Names<'_>) -> String;

    /// What **Load** will request for a tab showing `visit`, in a sentence (UX-024): "The first
    /// page of orders: up to 50 documents, 50 reads". `None` when showing it requests nothing,
    /// as for a connection's overview: such a tab is never "Not loaded".
    fn load_request(&self, visit: &Visit) -> Option<String>;

    /// The content of a tab showing `visit`, not loaded: it holds nothing yet, and sends no
    /// request until [`TabContent::load`]. The query and view of `visit.detail` are the ones
    /// the tab returns to (UX-023, UX-024).
    fn content(&self, visit: &Visit) -> Box<dyn TabContent>;

    /// Whether its tabs move from resource to resource, and so have a toolbar with **Back**,
    /// **Forward** and **Clear results** (UX-023, UX-311). A connection's overview does not.
    fn navigates(&self) -> bool {
        true
    }
}

/// What one tab shows: its results, its edits and its own controls. Made by
/// [`TabType::content`] whenever the tab is opened, returned to, restored or reopened.
pub trait TabContent {
    /// Loads what the tab shows: the user chose **Load**, or opened the resource (UX-020,
    /// UX-024). Only here may the content send a request.
    fn load(&mut self, cx: &mut TabCx<'_>);

    /// Draws what the tab shows, once loaded, below its toolbar.
    fn show(&mut self, ui: &mut Ui, cx: &mut TabCx<'_>);

    /// Draws the type's own controls in the tab's toolbar, after **Back**, **Forward** and
    /// **Clear results**.
    fn toolbar(&mut self, _ui: &mut Ui, _cx: &mut TabCx<'_>) {}

    /// The type's own actions on this tab, which its context menu and the command palette
    /// offer after the workspace's (UX-028).
    fn actions(&self) -> Vec<TabAction> {
        Vec::new()
    }

    /// Performs the action of [`TabContent::actions`] whose key is `key`.
    fn perform(&mut self, _key: u32, _cx: &mut TabCx<'_>) {}

    /// The query and view the tab holds now, as its history and the session keep them
    /// (UX-023, UX-024), without a local filter's values. A duplicate and a reopened tab start
    /// from it (UX-021, UX-308).
    fn detail(&self) -> Detail;

    /// Whether it holds results that **Clear results** would empty (UX-311).
    fn has_results(&self) -> bool {
        false
    }

    /// Empties the loaded results and frees their memory, keeping the query and view
    /// (UX-311).
    fn clear(&mut self) {}

    /// The documents that hold an unsaved edit, by name, for the tab's mark and for the one
    /// confirmation that names them (UX-365). Empty when there is none.
    fn unsaved(&self) -> Vec<String> {
        Vec::new()
    }

    /// Starts saving every unsaved edit, as editing saves it (UX-365).
    fn save(&mut self, _cx: &mut TabCx<'_>) {}

    /// Where the save started by [`TabContent::save`] stands.
    fn saving(&self) -> Saving {
        Saving::Done
    }

    /// Drops every unsaved edit (UX-365).
    fn discard(&mut self) {}
}

/// One action a tab type adds to its tabs' context menu and to the palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabAction {
    /// What [`TabContent::perform`] is given.
    pub key: u32,
    /// Its name, translated.
    pub title: String,
    /// Why it cannot be done now, if it cannot (UX-083).
    pub disabled: Option<String>,
}

/// Where a save of unsaved edits stands (UX-365).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saving {
    /// It has not ended.
    Running,
    /// Every edit was saved.
    Done,
    /// At least one was not: the sentence says which and why. What the user asked for does not
    /// go on.
    Failed(String),
}

/// What a tab type reads to name its tabs: the saved connections' names.
pub struct Names<'a> {
    pub(crate) screens: &'a Screens,
}

impl Names<'_> {
    /// The name of the connection `id`, as the user gave it, while it is saved.
    #[must_use]
    pub fn connection(&self, id: &str) -> Option<String> {
        self.screens
            .connections
            .get(id)
            .map(|view| view.name.clone())
    }
}

/// What a tab's content may use while it is drawn or acts: the tab it belongs to, and the
/// rest of the app.
pub struct TabCx<'a> {
    pub(crate) screens: &'a mut Screens,
    pub(crate) tab: TabId,
    pub(crate) visit: Visit,
    /// Whether the tab is in the focused pane, which shows the store's notices (LOC-016).
    pub(crate) focused_pane: bool,
}

impl TabCx<'_> {
    /// Draws `add` as a page of reading width that scrolls, below the store's notices when the
    /// tab is in the focused pane, as Home and Settings are drawn. A content that lays out its
    /// own area, such as a table, draws straight into the `Ui` it is given instead.
    pub fn page(&mut self, ui: &mut Ui, add: impl FnOnce(&mut Ui, &mut Self)) {
        let scroll = Id::unique(crate::ident!("tab-page")).with(self.tab);
        egui::ScrollArea::vertical()
            .id_salt(scroll)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                crate::app::shell::column(ui, |ui| {
                    if self.focused_pane && self.screens.notices(ui, false) {
                        self.screens.data_asked = true;
                    }
                    add(ui, self);
                });
            });
    }

    /// The tab.
    #[must_use]
    pub const fn tab(&self) -> TabId {
        self.tab
    }

    /// The resource the tab shows, with its query and view as they were when it was opened.
    #[must_use]
    pub const fn visit(&self) -> &Visit {
        &self.visit
    }

    /// The name of the tab's connection, while it is saved.
    #[must_use]
    pub fn connection_name(&self) -> Option<String> {
        self.screens
            .connections
            .get(&self.visit.place.connection)
            .map(|view| view.name.clone())
    }

    /// Opens `visit` as UX-020 says: in this tab when it shows a resource of the same
    /// connection, otherwise in a new tab after it, or always in a new tab with `new_tab`. An
    /// unsaved edit of the tab it replaces is asked about first (UX-365).
    pub fn open(&mut self, visit: Visit, new_tab: bool) {
        self.screens
            .asked
            .push((Action::Open(Box::new(visit), new_tab), Via::default()));
    }

    /// Asks for this tab to be loaded again, as **Load** does: an unsaved edit is asked about
    /// first (UX-365).
    pub fn reload(&mut self) {
        self.screens
            .asked
            .push((Action::LoadTab(self.tab), Via::default()));
    }
}
