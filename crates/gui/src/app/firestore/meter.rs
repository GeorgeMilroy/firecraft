//! How many documents this session read, in the status bar (PRD-016, FS-144). The requests an
//! emulator answered are counted apart and are not billed.

use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::{Reading, is_emulator, meter::words, tab_name};
use gpui::Context;

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::tab::read;
use crate::components::button::{Button, Height, Kind};
use crate::icons::Icon;

impl AppView {
    /// The count of the database in front, once a tab or the sidebar shows Firestore.
    pub(in crate::app) fn meter(
        &self,
        view: &ConnectionView,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let state = &self.front.firestore;
        let tab = self.front.firestore_tab().or_else(|| {
            // A result of several targets counts with its first one here, and says all below it.
            let tab = self.tab_in_front()?;
            let first = state.several(tab)?.lines().first()?;
            Some((tab, first.goal.base()))
        });
        if tab.is_none() && state.databases(&view.id).is_none() {
            return None;
        }
        let emulator = is_emulator(view);
        let spot = tab.as_ref().map_or_else(
            || Spot::database(&view.id, &view.default_database),
            |(_, spot)| spot.clone(),
        );
        let all = words(&state.meter.of_database(&spot, emulator));
        let (shown, name) = if emulator {
            (
                tr!("{figures}, not billed", figures = all.shown.as_str()),
                tr!(
                    "Emulator requests, not billed: {figures} from the database {database} in \
                     this session",
                    figures = all.said.as_str(),
                    database = spot.database.as_str()
                ),
            )
        } else {
            (
                all.shown.clone(),
                tr!(
                    "{figures} from the database {database} in this session",
                    figures = all.said.as_str(),
                    database = spot.database.as_str()
                ),
            )
        };
        let mut tip = name.clone();
        if let Some((tab, spot)) = &tab {
            let own = words(&state.meter.of_tab(&tab_name(*tab), spot, emulator));
            tip = tr!(
                "{all}. This tab: {figures}.",
                all = name.as_str(),
                figures = own.said
            );
        }
        let id = view.id.clone();
        Some(
            Button::new("meter", name)
                .shown(shown)
                .tip(tip)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.opens_menu(
                    tr!("Session count").into(),
                    move |_| -> Vec<Offer> {
                        vec![
                            Deed::new(
                                tr!("Count from zero again"),
                                Some(Icon::Eraser),
                                vec![read(Reading::ResetMeter(id.clone()))],
                            )
                            .into(),
                        ]
                    },
                    cx,
                )),
        )
    }
}
