//! The connection overview as a type of tab (UX-361, UX-306): titled by its connection's name,
//! never "Not loaded", since showing it sends no request, and never replaced by another resource
//! (UX-020). It has no toolbar: it does not move from resource to resource.

use egui::Ui;
use firecraft_i18n::tr;

use super::kind::{Names, TabContent, TabCx, TabType};
use super::model::{Detail, KindId, Visit};
use crate::icons::Icon;

/// The overview's type.
pub(crate) struct OverviewType;

impl TabType for OverviewType {
    fn kind(&self) -> KindId {
        KindId::OVERVIEW
    }

    fn icon(&self) -> Icon {
        Icon::Info
    }

    fn name(&self) -> String {
        tr!("Connection overview")
    }

    fn title(&self, visit: &Visit, names: &Names<'_>) -> String {
        names
            .connection(&visit.place.connection)
            .unwrap_or_else(|| tr!("Connection"))
    }

    fn load_request(&self, _visit: &Visit) -> Option<String> {
        None
    }

    fn content(&self, _visit: &Visit) -> Box<dyn TabContent> {
        Box::new(Overview)
    }

    fn navigates(&self) -> bool {
        false
    }
}

/// An overview holds nothing of its own: the connection test lives with the screens.
struct Overview;

impl TabContent for Overview {
    fn load(&mut self, _cx: &mut TabCx<'_>) {}

    fn show(&mut self, ui: &mut Ui, cx: &mut TabCx<'_>) {
        let connection = cx.visit.place.connection.clone();
        cx.page(ui, |ui, cx| {
            crate::app::overview::show(ui, cx.screens, &connection);
        });
    }

    fn detail(&self) -> Detail {
        Detail::default()
    }
}
