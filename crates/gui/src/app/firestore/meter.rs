//! How many documents this session read, in the status bar (PRD-016, FS-144). The requests an
//! emulator answered are counted apart and are not billed.

use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::meter::Figures;
use firecraft_i18n::tr;
use firecraft_model::firestore::Edition;
use firecraft_ui_core::app::connections::Mixed;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::meter::{Meter, notes, words};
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

/// A count: what the bar shows, its whole name, and what is said when the pointer rests on it.
struct Said {
    shown: String,
    name: String,
    tip: String,
}

/// `tip` with what there is to say of `figures`.
fn with_notes(tip: String, figures: &Figures, edition: Edition) -> String {
    let said: Vec<_> = (std::iter::once(tip).chain(notes(figures, edition))).collect();
    said.join(" ")
}

/// The connections that are counted from zero again, each by its ID, and by name when there are
/// several.
fn counted(view: &ConnectionView, mixed: Option<&Mixed<'_>>) -> Vec<(String, Option<String>)> {
    match mixed {
        None => vec![(view.id.clone(), None)],
        Some(mixed) => (mixed.views().iter())
            .map(|view| (view.id.clone(), Some(view.name.clone())))
            .collect(),
    }
}

/// What can be done about the count: from zero again, all of it by day, and not to show it.
fn deeds(counted: &[(String, Option<String>)]) -> Vec<Deed> {
    let deed = |(id, name): &(String, Option<String>)| {
        let label = name.as_ref().map_or_else(
            || tr!("Count from zero again"),
            |name| tr!("Count {connection} from zero again", connection = name),
        );
        let reset = read(Reading::ResetMeter(id.clone()));
        Deed::new(label, Some(Icon::Eraser), vec![reset])
    };
    let history = Deed::new(
        tr!("Usage history"),
        Some(Icon::Hash),
        vec![Action::OpenUsage],
    );
    let hide = Deed::new(
        tr!("Hide this count"),
        Some(Icon::EyeOff),
        vec![Action::HideMeter],
    );
    let resets = counted.iter().map(deed);
    resets.chain([history, hide]).collect()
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
            let Some(view) = self.front.connections.known(&base.connection) else {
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

    /// Whether any database that `several` reads is of the Enterprise edition: what is counted for
    /// all of them is an estimate then.
    pub(super) fn edition_of(&self, several: &Several) -> Edition {
        let state = &self.front.firestore;
        let mut lines = several.lines().iter();
        if lines.any(|line| state.edition(&line.goal.base()) == Edition::Enterprise) {
            Edition::Enterprise
        } else {
            Edition::Standard
        }
    }

    /// The count of the databases of the result in front, which are of several connections.
    fn result_words(&self) -> Option<Said> {
        let tab = self.tab_in_front()?;
        let several = self.front.firestore.several(tab)?;
        let of_all = self.of_its_databases(several, Meter::of_database);
        let own = self.of_its_databases(several, |meter, spot, emulator| {
            meter.of_tab(&tab_name(tab), spot, emulator)
        });
        let edition = self.edition_of(several);
        let in_words = |sums: &[Option<Figures>; 2], said: bool| {
            let [billed, local] = sums.each_ref().map(|sum| {
                let figure = words(sum.as_ref()?, edition);
                Some(if said { figure.said } else { figure.shown })
            });
            let mut all = of_each_kind(billed.as_deref(), local.as_deref());
            if self.class == LayoutClass::Compact {
                // There is room for one, and what is billed goes first.
                all.truncate(1);
            }
            all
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
        let mut sum = Figures::default();
        (of_all.iter().flatten()).for_each(|figures| sum.add(figures));
        let tip = with_notes(tip, &sum, edition);
        Some(Said {
            shown: in_words(&of_all, false).join(" · "),
            name,
            tip,
        })
    }

    fn meter_words(&self, view: &ConnectionView, mixed: Option<&Mixed<'_>>) -> Option<Said> {
        if !self.front.preferences().cost_meter {
            return None;
        }
        match mixed {
            Some(_) => self.result_words(),
            None => self.database_words(view),
        }
    }

    /// The count of what is in front: of the databases of `mixed`, or of the one of `view`.
    pub(in crate::app) fn meter(
        &self,
        view: &ConnectionView,
        mixed: Option<&Mixed<'_>>,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let said = self.meter_words(view, mixed)?;
        let named = counted(view, mixed);
        Some(
            Button::new("meter", said.name)
                .shown(said.shown)
                .tip(said.tip)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.opens_menu(
                    tr!("Session count").into(),
                    move |_| deeds(&named).into_iter().map(Into::into).collect(),
                    cx,
                )),
        )
    }

    /// The same as entries of a menu, the first of which says the count.
    pub(in crate::app) fn meter_offers(
        &self,
        view: &ConnectionView,
        mixed: Option<&Mixed<'_>>,
    ) -> Vec<Offer> {
        let Some(said) = self.meter_words(view, mixed) else {
            return Vec::new();
        };
        let mut note = Some(said.name);
        let deeds = deeds(&counted(view, mixed)).into_iter();
        deeds
            .map(|deed| match note.take() {
                Some(note) => deed.note(note).into(),
                None => deed.into(),
            })
            .collect()
    }

    /// The count of the database in front, once a tab or the sidebar shows Firestore.
    fn database_words(&self, view: &ConnectionView) -> Option<Said> {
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
        let edition = state.edition(&spot);
        let figures = state.meter.of_database(&spot, emulator);
        let all = words(&figures, edition);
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
            let own = state.meter.of_tab(&tab_name(*tab), spot, emulator);
            let own = words(&own, edition);
            tip = tr!(
                "{all}. This tab: {figures}.",
                all = name.as_str(),
                figures = own.said
            );
        }
        let tip = with_notes(tip, &figures, edition);
        Some(Said { shown, name, tip })
    }
}
