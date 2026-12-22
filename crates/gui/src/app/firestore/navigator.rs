//! Firestore in the sidebar's tree (FS-001, FS-005, UX-366): the databases of the connection,
//! below them the collections and documents the user unfolded, and beside them what is loading,
//! what was refused and what else there is.

use std::collections::HashMap;
use std::rc::Rc;

use firecraft_engine::connections::view::{ConnectionView, ServiceName};
use firecraft_engine::firestore::databases::DatabaseView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections::{self, Lock};
use firecraft_ui_core::app::emulators::running_word;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::front::firestore::{self, Reading, listed::Listed, words};
use firecraft_ui_core::app::overview::tested_at;
use firecraft_ui_core::app::shell::Destination;
use firecraft_ui_core::app::view::ErrorReport;
use gpui::{Context, SharedString, Window};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::super::overview::{outcome_word, service_details};
use super::super::parts::tone;
use super::copy::copy_text;
use crate::components::button::{Button, Height, Kind};
use crate::components::menu::Place;
use crate::components::tag::Tone;
use crate::components::tree::Node;
use crate::icons::Icon;

/// What pressing an item does.
#[derive(Clone)]
pub(in crate::app) enum Press {
    Do(Action),
    /// Opens the panel where a database is chosen or its ID typed.
    Choose,
}

/// What an item of the tree stands for.
#[derive(Clone, Default)]
pub(in crate::app) struct Stands {
    press: Option<Press>,
    beside: Option<Action>,
    fold: Option<Action>,
    /// The place whose menu it has; the service itself has none.
    spot: Option<Spot>,
    service: bool,
}

/// What the items stand for, by their IDs.
pub(in crate::app) type Meaning = Rc<HashMap<SharedString, Stands>>;

/// The items with what they stand for, as they are gathered.
#[derive(Default)]
struct Items {
    nodes: Vec<Node>,
    levels: Vec<usize>,
    /// Whether an item says something of another, and goes when the tree is filtered.
    notes: Vec<bool>,
    meaning: HashMap<SharedString, Stands>,
}

impl Items {
    fn push(&mut self, id: String, level: usize, note: bool, node: Node, stands: Stands) {
        self.nodes.push(node.level(level));
        self.levels.push(level);
        self.notes.push(note);
        self.meaning.insert(id.into(), stands);
    }

    fn say(&mut self, id: String, level: usize, text: &str, icon: Icon, tone: Tone) {
        let node = Node::note(id.clone(), text.to_owned(), icon).tone(tone);
        self.push(id, level, true, node, Stands::default());
    }

    fn offer(&mut self, id: String, level: usize, text: String, icon: Icon, press: Press) {
        let node = Node::note(id.clone(), text, icon).leads();
        let stands = Stands {
            press: Some(press),
            ..Stands::default()
        };
        self.push(id, level, true, node, stands);
    }

    fn busy(&mut self, id: String, level: usize, text: String) {
        let node = Node::busy(id.clone(), text);
        self.push(id, level, true, node, Stands::default());
    }

    /// Why something was not read, and trying again.
    fn failed(&mut self, id: &str, level: usize, report: &ErrorReport, again: Action) {
        let said = [&report.message, &report.next_step]
            .into_iter()
            .filter(|part| !part.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        self.say(
            format!("{id}/!"),
            level,
            &said,
            Icon::CircleAlert,
            Tone::Danger,
        );
        self.offer(
            format!("{id}/!again"),
            level,
            tr!("Try again"),
            Icon::RefreshCw,
            Press::Do(again),
        );
    }

    /// Marks the item of `here`, or of the nearest place above it that the tree shows.
    fn mark(&mut self, here: &Spot) {
        for id in here.trail().iter().rev().map(item_id) {
            if let Some(node) = self.nodes.iter_mut().find(|node| *node.id() == id) {
                node.set_here();
                return;
            }
        }
    }

    /// Leaves the items that fit `typed`, and those that hold one.
    fn filter(self, typed: &str) -> (Vec<Node>, HashMap<SharedString, Stands>) {
        if typed.is_empty() {
            return (self.nodes, self.meaning);
        }
        let mut kept = Vec::new();
        // The level that the item before the next one, seen from the end, must be below.
        let mut holds: Option<usize> = None;
        for ((node, level), note) in self
            .nodes
            .into_iter()
            .zip(self.levels)
            .zip(self.notes)
            .rev()
        {
            let holding = holds.is_some_and(|inner| level < inner);
            if !note && (holding || node.label().to_lowercase().contains(typed)) {
                holds = Some(level);
                kept.push(node);
            }
        }
        kept.reverse();
        (kept, self.meaning)
    }
}

fn read(reading: Reading) -> Action {
    Action::Firestore(reading)
}

/// The ID of the item of `spot`. No database's ID holds a slash, and no other item's has a colon.
fn item_id(spot: &Spot) -> String {
    format!("at:{}/{}", spot.database, spot.path().unwrap_or_default())
}

pub(in crate::app) const fn icon_of(kind: SpotKind) -> Icon {
    match kind {
        SpotKind::Database => Icon::Database,
        SpotKind::Collection => Icon::Folder,
        SpotKind::Document => Icon::FileText,
    }
}

impl AppView {
    /// The items of Firestore in the tree of `view`, those that fit `typed`, and what they
    /// stand for.
    pub(in crate::app) fn firestore_nodes(
        &self,
        view: &ConnectionView,
        typed: &str,
    ) -> (Vec<Node>, Meaning) {
        let here = self
            .front
            .firestore_tab()
            .map(|(_, spot)| spot)
            .filter(|_| self.front.destination == Destination::Overview);
        let mut items = Items::default();
        self.service_node(view, &mut items);
        let offered = firestore::is_offered(view) && connections::usable(view);
        if offered && self.front.firestore.is_service_open(&view.id) {
            self.database_nodes(view, &mut items);
        }
        if let Some(here) = here {
            items.mark(&here);
        }
        let (nodes, meaning) = items.filter(typed);
        (nodes, Rc::new(meaning))
    }

    fn service_node(&self, view: &ConnectionView, items: &mut Items) {
        let state = &self.front.firestore;
        let mut node = Node::new("firestore", tr!("Firestore"), Icon::Database);
        let mut stands = Stands {
            service: true,
            ..Stands::default()
        };
        if !firestore::is_offered(view) {
            let why = words::no_emulator();
            node = node.detail(tr!("Unavailable")).hint(why.clone());
            items.push(String::from("firestore"), 0, false, node, stands);
            items.say(
                String::from("firestore/!"),
                1,
                &why,
                Icon::Info,
                Tone::Neutral,
            );
            return;
        }
        if firestore::is_emulator(view) {
            let emulator = view
                .emulators
                .iter()
                .find(|emulator| emulator.service == ServiceName::Firestore);
            if let Some(emulator) = emulator {
                let (status, word) = running_word(emulator.running);
                node = node.tone(tone(status)).detail(word);
            }
        } else if let Some((report, _)) = firestore::unreachable(view) {
            let (status, word) = outcome_word(report.outcome);
            let mut said = vec![word.clone()];
            said.extend(service_details(report, self.front.formatting()));
            node = node.tone(tone(status)).detail(word).hint(said.join(" "));
        }
        let failed = state
            .databases(&view.id)
            .and_then(|databases| databases.failed());
        if let Some((report, _)) = failed {
            node = node.tone(Tone::Danger).hint(report.message.clone());
        }
        if connections::usable(view) {
            node = node.open(state.is_service_open(&view.id));
            stands.fold = Some(read(Reading::ToggleService(view.id.clone())));
        }
        items.push(String::from("firestore"), 0, false, node, stands);
    }

    fn database_nodes(&self, view: &ConnectionView, items: &mut Items) {
        let list = || read(Reading::ListDatabases(view.id.clone()));
        let databases = self.front.firestore.databases(&view.id);
        let Some(databases) = databases.filter(|databases| databases.is_asked()) else {
            // The last test did not reach it, so nothing was sent yet (UX-366).
            if let Some((report, _)) = firestore::unreachable(view) {
                let (_, word) = outcome_word(report.outcome);
                let mut said = vec![tr!(
                    "The last test did not reach Firestore: {outcome}.",
                    outcome = word
                )];
                said.extend(service_details(report, self.front.formatting()));
                if let Some(last) = &view.last_test {
                    said.push(tr!(
                        "{when}.",
                        when = tested_at(last, self.front.formatting())
                    ));
                }
                items.say(
                    String::from("firestore/!"),
                    1,
                    &said.join(" "),
                    Icon::CloudOff,
                    Tone::Warning,
                );
            }
            items.offer(
                String::from("firestore/!again"),
                1,
                tr!("Try again"),
                Icon::RefreshCw,
                Press::Do(list()),
            );
            return;
        };
        if let Some((report, at)) = databases.failed() {
            items.failed("firestore", 1, report, list());
            items.say(
                String::from("firestore/!at"),
                1,
                &firecraft_ui_core::dates::date_time(*at, self.front.formatting()),
                Icon::History,
                Tone::Neutral,
            );
        }
        for database in databases.all() {
            self.database_node(view, database, items);
        }
        if databases.is_loading() {
            items.busy(
                String::from("firestore/busy"),
                1,
                tr!("Listing the databases"),
            );
        } else if let Some(note) = databases.note() {
            let (icon, tone) = if databases.is_refused() {
                (Icon::Lock, Tone::Warning)
            } else {
                (Icon::Info, Tone::Neutral)
            };
            items.say(String::from("firestore/note"), 1, &note, icon, tone);
        }
        items.offer(
            String::from("firestore/type"),
            1,
            tr!("Open a database by its ID"),
            Icon::Plus,
            Press::Choose,
        );
    }

    fn database_node(&self, view: &ConnectionView, database: &DatabaseView, items: &mut Items) {
        let spot = Spot::database(&view.id, &database.id);
        if let Some(why) = words::shut(database) {
            let id = item_id(&spot);
            let word = if database.gone {
                tr!("Gone")
            } else {
                tr!("Not supported")
            };
            let node = Node::new(id.clone(), database.id.clone(), Icon::Database)
                .data()
                .detail(word)
                .hint(why);
            // The panel of the databases says why, with its attributes.
            let stands = Stands {
                press: Some(Press::Choose),
                ..Stands::default()
            };
            items.push(id, 1, false, node.leads(), stands);
            return;
        }
        // What is refused everywhere is said once, in the bars; here only what differs.
        let detail = match connections::lock_in(view, &database.id) {
            Lock::Database => Some(tr!("Read-only")),
            Lock::Connection | Lock::None => database.added_by_hand.then(|| tr!("Added by hand")),
        };
        self.spot_node(&spot, 1, detail, items);
    }

    fn spot_node(&self, spot: &Spot, level: usize, detail: Option<String>, items: &mut Items) {
        let state = &self.front.firestore;
        let id = item_id(spot);
        let open = state.is_open(spot);
        let mut node = Node::new(id.clone(), spot.id().to_owned(), icon_of(spot.kind()))
            .data()
            .leads()
            .open(open);
        if let Some(detail) = detail {
            node = node.detail(detail);
        }
        let stands = Stands {
            press: Some(Press::Do(read(Reading::Open(spot.clone())))),
            beside: Some(read(Reading::OpenInNewTab(spot.clone()))),
            fold: Some(read(Reading::Toggle(spot.clone()))),
            spot: Some(spot.clone()),
            service: false,
        };
        items.push(id.clone(), level, false, node, stands);
        if !open {
            return;
        }
        let inner = level.saturating_add(1);
        if let Some(listed) = state.listed(spot) {
            for entry in listed.entries() {
                let detail = entry.missing.then(|| tr!("No document"));
                self.spot_node(&entry.spot, inner, detail, items);
            }
            Self::rest(spot, &id, inner, listed, items);
        }
    }

    /// What is below the last item that `spot` holds.
    fn rest(spot: &Spot, id: &str, level: usize, listed: &Listed, items: &mut Items) {
        if listed.is_loading() {
            items.busy(format!("{id}/busy"), level, tr!("Loading"));
        } else if let Some(report) = listed.failed() {
            let again = if listed.is_read() && listed.more_exist() {
                Reading::More(spot.clone())
            } else {
                Reading::List(spot.clone())
            };
            items.failed(id, level, report, read(again));
        } else if listed.more_exist() {
            items.offer(
                format!("{id}/more"),
                level,
                tr!("Load more"),
                Icon::Ellipsis,
                Press::Do(read(Reading::More(spot.clone()))),
            );
        } else if listed.is_read() && listed.entries().is_empty() {
            let text = match spot.kind() {
                SpotKind::Database => tr!("No collections"),
                SpotKind::Collection => tr!("No documents"),
                SpotKind::Document => tr!("No subcollections"),
            };
            items.say(
                format!("{id}/none"),
                level,
                &text,
                Icon::Inbox,
                Tone::Neutral,
            );
        }
    }

    /// Does what pressing the item `id` does.
    pub(in crate::app) fn press_item(
        &mut self,
        meaning: &Meaning,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(stands) = meaning.get(id) else {
            return;
        };
        match stands.press.clone() {
            Some(Press::Do(action)) => {
                // A database shows its collections in the tree and in its tab: one listing.
                if let Some(spot) = &stands.spot
                    && spot.kind() == SpotKind::Database
                    && !self.front.firestore.is_open(spot)
                {
                    self.perform(read(Reading::Toggle(spot.clone())), window, cx);
                }
                self.perform(action, window, cx);
            }
            Some(Press::Choose) => self.open_picker(window, cx),
            None => {}
        }
    }

    pub(in crate::app) fn press_item_beside(
        &mut self,
        meaning: &Meaning,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match meaning.get(id).and_then(|stands| stands.beside.clone()) {
            Some(action) => self.perform(action, window, cx),
            None => self.press_item(meaning, id, window, cx),
        }
    }

    pub(in crate::app) fn fold_item(
        &mut self,
        meaning: &Meaning,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(action) = meaning.get(id).and_then(|stands| stands.fold.clone()) {
            self.perform(action, window, cx);
        }
    }

    pub(in crate::app) fn item_menu(
        &mut self,
        meaning: &Meaning,
        id: &SharedString,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(stands) = meaning.get(id) else {
            return;
        };
        let (name, offers) = match &stands.spot {
            Some(spot) => (spot.id().to_owned(), self.spot_offers(spot)),
            None if stands.service => {
                let Some(view) = self.front.shown() else {
                    return;
                };
                (tr!("Firestore"), Self::service_offers(view))
            }
            None => return,
        };
        if !offers.is_empty() {
            self.open_menu(
                tr!("Actions for {name}", name = name),
                offers,
                Place::At(at),
                window,
                cx,
            );
        }
    }

    fn service_offers(view: &ConnectionView) -> Vec<Offer> {
        if !firestore::is_offered(view) || !connections::usable(view) {
            return Vec::new();
        }
        vec![
            Deed::new(
                tr!("List the databases again"),
                Some(Icon::RefreshCw),
                vec![read(Reading::ListDatabases(view.id.clone()))],
            )
            .into(),
            Deed::does(
                tr!("Open a database by its ID"),
                Some(Icon::Plus),
                Self::open_picker,
            )
            .into(),
        ]
    }

    /// What can be done with a place, wherever it is named.
    pub(in crate::app) fn spot_offers(&self, spot: &Spot) -> Vec<Offer> {
        let mut offers: Vec<Offer> = vec![
            Deed::new(
                tr!("Open"),
                Some(icon_of(spot.kind())),
                vec![read(Reading::Open(spot.clone()))],
            )
            .into(),
            Deed::new(
                tr!("Open in a new tab"),
                Some(Icon::Plus),
                vec![read(Reading::OpenInNewTab(spot.clone()))],
            )
            .into(),
        ];
        let listed = self.front.firestore.listed(spot);
        if listed.is_some_and(Listed::is_loading) {
            offers.push(
                Deed::new(
                    tr!("Stop loading"),
                    Some(Icon::X),
                    vec![read(Reading::StopListing(spot.clone()))],
                )
                .into(),
            );
        } else if listed.is_some() {
            offers.push(
                Deed::new(
                    tr!("Refresh"),
                    Some(Icon::RefreshCw),
                    vec![read(Reading::List(spot.clone()))],
                )
                .into(),
            );
        }
        offers.push(Offer::Line);
        offers.push(copy_text(tr!("Copy ID"), spot.id().to_owned()));
        if let Some(path) = spot.path() {
            offers.push(copy_text(tr!("Copy path"), path.to_owned()));
        }
        offers
    }

    /// **Open Firestore** (UX-366): shows the databases in the sidebar and goes there.
    pub(in crate::app) fn browse_button(
        &self,
        view: &ConnectionView,
        cx: &mut Context<Self>,
    ) -> Button {
        let id = view.id.clone();
        let button = Button::new("open-firestore", tr!("Open Firestore"))
            .icon(Icon::Database)
            .kind(Kind::Primary)
            .height(Height::Compact);
        if !connections::usable(view) {
            button.disabled(tr!("The connection needs a credential it can use first."))
        } else if firestore::is_offered(view) {
            button.on_click(cx.listener(move |this, _, window, cx| {
                this.perform(read(Reading::Browse(id.clone())), window, cx);
                window.focus(&this.handles.side, cx);
            }))
        } else {
            button.disabled(words::no_emulator())
        }
    }
}
