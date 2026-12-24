//! How many documents this session read, in the status bar (PRD-016, FS-144). The requests an
//! emulator answered are counted apart and are not billed.

use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::meter::Figures;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections::Mixed;
use firecraft_ui_core::app::front::firestore::meter::{Meter, words};
use firecraft_ui_core::app::front::firestore::several::Several;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::{Reading, is_emulator, tab_name};
use firecraft_ui_core::app::layout::LayoutClass;
use gpui::Context;

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::tab::read;
use crate::components::button::{Button, Height, Kind};
use crate::icons::Icon;

/// `billed` and what emulators answered, which is not billed; nothing for a kind that is not read.
pub(super) fn of_each_kind(billed: Option<&str>, emulators: Option<&str>) -> Vec<String> {
    let billed = billed.map(str::to_owned);
    let emulators = emulators.map(|figures| tr!("{figures}, not billed", figures = figures));
    billed.into_iter().chain(emulators).collect()
}

impl AppView {
    /// What `of` counts for the databases that the result `several` reads, together: first those
    /// that are billed, and then those of emulators. None for a kind that it does not read.
    pub(super) fn of_its_databases(
        &self,
        several: &Several,
        of: impl Fn(&Meter, &Spot, bool) -> Figures,
    ) -> [Option<Figures>; 2] {
        let mut sums = [None, None];
        let mut counted: Vec<Spot> = Vec::new();
        for line in several.lines() {
            let base = line.goal.base();
            let Some(view) = self.front.connections.get(&base.connection) else {
                continue;
            };
            if counted.contains(&base) {
                continue;
            }
            let emulator = is_emulator(view);
            let figures = of(&self.front.firestore.meter, &base, emulator);
            let [billed, local] = &mut sums;
            let sum = if emulator { local } else { billed };
            sum.get_or_insert_with(Figures::default).add(&figures);
            counted.push(base);
        }
        sums
    }

    /// The count of the databases of the result in front, which are of several connections.
    pub(in crate::app) fn meter_of_result(
        &self,
        mixed: &Mixed<'_>,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let tab = self.tab_in_front()?;
        let several = self.front.firestore.several(tab)?;
        let of_all = self.of_its_databases(several, Meter::of_database);
        let own = self.of_its_databases(several, |meter, spot, emulator| {
            meter.of_tab(&tab_name(tab), spot, emulator)
        });
        let in_words = |sums: &[Option<Figures>; 2], said: bool| {
            let [billed, local] = sums.each_ref().map(|sum| {
                let figure = words(sum.as_ref()?);
                Some(if said { figure.said } else { figure.shown })
            });
            of_each_kind(billed.as_deref(), local.as_deref())
        };
        let name = tr!(
            "{figures} from the databases of this result in this session",
            figures = in_words(&of_all, true).join(" · ")
        );
        let tip = tr!(
            "{all}. This tab: {figures}.",
            all = name.as_str(),
            figures = in_words(&own, true).join(" · ")
        );
        let mut shown = in_words(&of_all, false);
        if self.class == LayoutClass::Compact {
            // There is room for one, and what is billed goes first.
            shown.truncate(1);
        }
        let named = mixed.views().iter();
        let named: Vec<(String, String)> = named
            .map(|view| (view.id.clone(), view.name.clone()))
            .collect();
        Some(
            Button::new("meter", name)
                .shown(shown.join(" · "))
                .tip(tip)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.opens_menu(
                    tr!("Session count").into(),
                    move |_| -> Vec<Offer> {
                        let named = named.iter().map(|(id, name)| {
                            Deed::new(
                                tr!("Count {connection} from zero again", connection = name),
                                Some(Icon::Eraser),
                                vec![read(Reading::ResetMeter(id.clone()))],
                            )
                            .into()
                        });
                        named.collect()
                    },
                    cx,
                )),
        )
    }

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
