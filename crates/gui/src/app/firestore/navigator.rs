//! Firestore in the sidebar's tree (FS-001, FS-005, UX-366): the databases of the connection,
//! below them the collections and documents the user unfolded, and beside them what is loading,
//! what was refused and what else there is.
//!
//! The items are gathered when the state or the filter changes, and never while drawing: a
//! collection may have thousands.

use std::collections::HashMap;
use std::rc::Rc;

use firecraft_engine::connections::view::{ConnectionView, ServiceName};
use firecraft_engine::firestore::databases::DatabaseView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections::{self, Lock};
use firecraft_ui_core::app::emulators::running_word;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::library::LibraryDeed;
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::front::firestore::{
    self, Reading, halted::Why, is_emulator, listed::Listed, waiting, words,
};
use firecraft_ui_core::app::overview::tested_at;
use firecraft_ui_core::app::shell::Destination;
use firecraft_ui_core::app::workspace::model;
use gpui::{Context, SharedString, Window};

use super::super::AppView;
use super::super::offers::{Deed, Does, Offer, with_keys};
use super::super::overview::{outcome_word, service_details};
use super::super::parts::tone;
use super::peek::only_items;
use crate::components::button::{Button, Height, Kind};
use crate::components::menu::Place;
use crate::components::tag::Tone;
use crate::components::tree::Node;
use crate::icons::Icon;

/// What an item of the tree stands for.
#[derive(Clone)]
pub(in crate::app) enum Stands {
    Spot(Spot),
    Service,
    /// Pressing it does this.
    Does(Box<Action>),
    /// Pressing it opens the panel where a database is chosen or its ID typed.
    Chooses,
    /// A saved query, by its ID.
    Saved(String),
    /// A folder of saved queries, by its path.
    Folder(String),
}

impl Stands {
    pub(in crate::app) fn does(reading: Reading) -> Self {
        Self::Does(Box::new(read(reading)))
    }
}

/// What the items stand for, by their IDs.
pub(in crate::app) type Meaning = Rc<HashMap<SharedString, Stands>>;

/// The item of the service, and what is said of it.
const SERVICE: &str = "firestore";

/// What a line says of the item that holds it, or offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Say {
    Busy,
    Nothing,
    Failed,
    FailedAt,
    Again,
    /// What is shown is from before a refresh.
    Stale,
    Refresh,
    More,
    Unread,
    Note,
    Type,
    Unsaved,
    Save,
}

impl Say {
    /// The ID of this line about `holder`. The ID of an item that stands for a place begins with
    /// `at:`, and none of these does, so that nothing the user stores can be named like one.
    fn id(self, holder: &str) -> String {
        let kind = match self {
            Self::Busy => "busy",
            Self::Nothing => "nothing",
            Self::Failed => "failed",
            Self::FailedAt => "failed-at",
            Self::Again => "again",
            Self::Stale => "stale",
            Self::Refresh => "refresh",
            Self::More => "more",
            Self::Unread => "unread",
            Self::Note => "note",
            Self::Type => "type",
            Self::Unsaved => "unsaved",
            Self::Save => "save",
        };
        format!("{kind}:{holder}")
    }

    /// Whether a filter leaves it while it leaves its holder.
    const fn stays(self) -> bool {
        self.tells_of_more() || matches!(self, Self::Stale | Self::Refresh)
    }

    /// Whether it says that its holder has more than is shown.
    const fn tells_of_more(self) -> bool {
        matches!(
            self,
            Self::Busy | Self::Failed | Self::Again | Self::More | Self::Unread
        )
    }
}

/// The ID of the item of `spot`. No ID of a database holds a slash.
fn item_id(spot: &Spot) -> String {
    format!("at:{}/{}", spot.database, spot.path().unwrap_or_default())
}

/// The items with what they stand for, as they are gathered.
#[derive(Default)]
pub(super) struct Items {
    nodes: Vec<Node>,
    levels: Vec<usize>,
    /// What an item says of another, when it stands for nothing itself.
    says: Vec<Option<Say>>,
    meaning: HashMap<SharedString, Stands>,
}

/// The items that fit what was typed.
pub(in crate::app) struct Fitting {
    pub nodes: Vec<Node>,
    pub meaning: Meaning,
    /// More could be loaded, or was refused, below an item that is left out.
    pub more_elsewhere: bool,
    /// More could be loaded, or was refused, below any item (UX-128).
    pub more: bool,
}

impl Items {
    pub(super) fn push(
        &mut self,
        level: usize,
        says: Option<Say>,
        node: Node,
        stands: Option<Stands>,
    ) {
        if let Some(stands) = stands {
            self.meaning.insert(node.id().clone(), stands);
        }
        self.nodes.push(node.level(level));
        self.levels.push(level);
        self.says.push(says);
    }

    pub(super) fn say(
        &mut self,
        say: Say,
        holder: &str,
        level: usize,
        text: &str,
        icon: Icon,
        tone: Tone,
    ) {
        let node = Node::note(say.id(holder), text.to_owned(), icon)
            .about(holder.to_owned())
            .tone(tone);
        self.push(level, Some(say), node, None);
    }

    pub(super) fn offer(
        &mut self,
        say: Say,
        holder: &str,
        level: usize,
        text: String,
        icon: Icon,
        stands: Stands,
    ) {
        let node = Node::note(say.id(holder), text, icon)
            .about(holder.to_owned())
            .leads();
        self.push(level, Some(say), node, Some(stands));
    }

    fn busy(&mut self, holder: &str, level: usize, text: String) {
        let node = Node::busy(Say::Busy.id(holder), text).about(holder.to_owned());
        self.push(level, Some(Say::Busy), node, None);
    }

    /// Why something was not read, and trying again.
    fn failed(&mut self, holder: &str, level: usize, why: Why, said: &[&str], again: Reading) {
        self.why(Say::Failed, holder, level, why, said);
        self.offer(
            Say::Again,
            holder,
            level,
            tr!("Try again"),
            Icon::RefreshCw,
            Stands::does(again),
        );
    }

    fn why(&mut self, say: Say, holder: &str, level: usize, why: Why, said: &[&str]) {
        let said: Vec<&str> = said.iter().copied().filter(|it| !it.is_empty()).collect();
        let (icon, tone) = match why {
            Why::Refused => (Icon::CircleAlert, Tone::Danger),
            Why::Declined | Why::Stopped => (Icon::Info, Tone::Neutral),
        };
        self.say(say, holder, level, &said.join(" "), icon, tone);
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

    /// Leaves the items that fit `typed`, those that hold one, and what says that such an item
    /// has more.
    pub(super) fn filter(self, typed: &str) -> Fitting {
        let meaning = Rc::new(self.meaning);
        let more = self.says.iter().flatten().any(|says| says.tells_of_more());
        if typed.is_empty() {
            return Fitting {
                nodes: self.nodes,
                meaning,
                more_elsewhere: false,
                more,
            };
        }
        // The level that the item before the next one, seen from the end, must be below.
        let mut holds: Option<usize> = None;
        let mut stays: Vec<bool> = self
            .nodes
            .iter()
            .zip(&self.levels)
            .zip(&self.says)
            .rev()
            .map(|((node, level), says)| {
                let holding = holds.is_some_and(|inner| *level < inner);
                let stays =
                    says.is_none() && (holding || node.label().to_lowercase().contains(typed));
                if stays {
                    holds = Some(*level);
                }
                stays
            })
            .collect();
        stays.reverse();
        let mut more_elsewhere = false;
        // Whether each of the items that hold the one looked at stays.
        let mut above: Vec<bool> = Vec::new();
        let mut nodes = Vec::new();
        for (((node, level), says), stays) in self
            .nodes
            .into_iter()
            .zip(self.levels)
            .zip(self.says)
            .zip(stays)
        {
            above.truncate(level);
            let stays = match says {
                Some(says) if says.stays() => {
                    let held = above.last().copied().unwrap_or(false);
                    more_elsewhere |= !held && says.tells_of_more();
                    held
                }
                _ => stays,
            };
            above.push(stays);
            if stays {
                nodes.push(node);
            }
        }
        Fitting {
            nodes,
            meaning,
            more_elsewhere,
            more,
        }
    }
}

fn read(reading: Reading) -> Action {
    Action::Firestore(reading)
}

pub(in crate::app) const fn icon_of(kind: SpotKind) -> Icon {
    match kind {
        SpotKind::Database => Icon::Database,
        SpotKind::Collection => Icon::Folder,
        SpotKind::Document => Icon::FileText,
    }
}

/// The icon of what the tab at `place` shows; none for a tab that is not of Firestore.
pub(in crate::app) fn icon_of_place(place: &model::Place) -> Option<Icon> {
    if place.kind == model::KindId::QUERY_RESULT {
        return Some(Icon::Rows2);
    }
    Spot::of(place).map(|spot| icon_of(spot.kind()))
}

impl AppView {
    /// The items of Firestore in the tree of `view`, those that fit `typed`, and what they
    /// stand for.
    pub(in crate::app) fn firestore_nodes(&self, view: &ConnectionView, typed: &str) -> Fitting {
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
        items.filter(typed)
    }

    fn service_node(&self, view: &ConnectionView, items: &mut Items) {
        let state = &self.front.firestore;
        let mut node = Node::new(SERVICE, tr!("Firestore"), Icon::Database);
        if !firestore::is_offered(view) {
            let why = words::no_emulator();
            node = node.detail(tr!("Unavailable")).hint(why.clone());
            items.push(0, None, node, Some(Stands::Service));
            items.say(Say::Note, SERVICE, 1, &why, Icon::Info, Tone::Neutral);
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
        }
        items.push(0, None, node, Some(Stands::Service));
    }

    fn database_nodes(&self, view: &ConnectionView, items: &mut Items) {
        let list = || Reading::ListDatabases(view.id.clone());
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
                let said = said.join(" ");
                let icon = Icon::CloudOff;
                items.say(Say::Failed, SERVICE, 1, &said, icon, Tone::Warning);
            }
            items.offer(
                Say::Again,
                SERVICE,
                1,
                tr!("Try again"),
                Icon::RefreshCw,
                Stands::does(list()),
            );
            return;
        };
        if let Some((report, at)) = databases.failed() {
            let said = [report.message.as_str(), &report.next_step];
            items.failed(SERVICE, 1, Why::Refused, &said, list());
            let at = firecraft_ui_core::dates::date_time(*at, self.front.formatting());
            items.say(Say::FailedAt, SERVICE, 1, &at, Icon::History, Tone::Neutral);
        }
        for database in databases.all() {
            self.database_node(view, database, items);
        }
        if databases.is_loading() {
            items.busy(SERVICE, 1, tr!("Listing the databases"));
        } else if let Some(note) = databases.note() {
            let (icon, tone) = if databases.is_refused() {
                (Icon::Lock, Tone::Warning)
            } else {
                (Icon::Info, Tone::Neutral)
            };
            items.say(Say::Note, SERVICE, 1, &note, icon, tone);
        }
        for spot in self.front.firestore.unsaved_in(&view.id) {
            let Some(report) = self.front.firestore.unsaved(spot) else {
                continue;
            };
            let said = format!("{}: {} {}", spot.database, report.message, report.next_step);
            let id = item_id(spot);
            let icon = Icon::CircleAlert;
            items.say(Say::Unsaved, &id, 1, said.trim_end(), icon, Tone::Danger);
            items.offer(
                Say::Save,
                &id,
                1,
                tr!("Save {database} again", database = spot.database.as_str()),
                Icon::RefreshCw,
                Stands::does(Reading::SaveTyped(spot.clone())),
            );
        }
        items.offer(
            Say::Type,
            SERVICE,
            1,
            tr!("Open a database by its ID"),
            Icon::Plus,
            Stands::Chooses,
        );
    }

    fn database_node(&self, view: &ConnectionView, database: &DatabaseView, items: &mut Items) {
        let spot = Spot::database(&view.id, &database.id);
        if let Some(why) = words::shut(database) {
            let word = if database.gone {
                tr!("Gone")
            } else {
                tr!("Not supported")
            };
            let node = Node::new(item_id(&spot), database.id.clone(), Icon::Database)
                .data()
                .detail(word)
                .hint(why);
            // The panel of the databases says why, with its attributes.
            items.push(1, None, node.leads(), Some(Stands::Chooses));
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
        } else if let Some((count, taken)) = self.count_words(spot) {
            node = node.detail(count);
            if let Some(taken) = taken {
                node = node.hint(taken);
            }
        }
        items.push(level, None, node, Some(Stands::Spot(spot.clone())));
        if !open {
            return;
        }
        let inner = level.saturating_add(1);
        if let Some(listed) = state.listed(spot) {
            for entry in listed.entries() {
                let detail = entry.missing.then(|| tr!("No document"));
                self.spot_node(&entry.spot, inner, detail, items);
            }
            let emulator =
                (self.front.connections.known(&spot.connection)).is_some_and(is_emulator);
            let waits = (state.listing_waits(spot)).map(|it| waiting::said(&it, emulator));
            Self::rest((spot, waits), &id, inner, listed, items);
        }
    }

    /// What is below the last item that `spot` holds.
    fn rest(
        (spot, waits): (&Spot, Option<String>),
        id: &str,
        level: usize,
        listed: &Listed,
        items: &mut Items,
    ) {
        if listed.unread() > 0 {
            let text = tr!(
                one: "{count} document could not be read here",
                other: "{count} documents could not be read here",
                count = listed.unread()
            );
            let icon = Icon::TriangleAlert;
            items.say(Say::Unread, id, level, &text, icon, Tone::Warning);
        }
        if listed.is_loading() {
            items.busy(id, level, waits.unwrap_or_else(|| tr!("Loading")));
        }
        if let Some(stale) = listed.not_refreshed() {
            let said = [stale.report.message.as_str(), &stale.report.next_step];
            items.why(Say::Stale, id, level, stale.why, &said);
        }
        if listed.is_loading() {
            return;
        }
        if listed.not_refreshed().is_some() {
            items.offer(
                Say::Refresh,
                id,
                level,
                tr!("Try again"),
                Icon::RefreshCw,
                Stands::does(Reading::List(spot.clone(), None)),
            );
        }
        if let Some(halted) = listed.halted() {
            let report = &halted.report;
            let said = [report.message.as_str(), &report.next_step];
            let again = Reading::ListAgain(spot.clone(), None);
            items.failed(id, level, halted.why, &said, again);
        }
        if listed.offers_more() {
            items.offer(
                Say::More,
                id,
                level,
                tr!("Load more"),
                Icon::Ellipsis,
                Stands::does(Reading::More(spot.clone(), None)),
            );
        } else if listed.is_read() && listed.entries().is_empty() && listed.unread() == 0 {
            let text = match spot.kind() {
                SpotKind::Database => tr!("No collections"),
                SpotKind::Collection => tr!("No documents"),
                SpotKind::Document => tr!("No subcollections"),
            };
            items.say(Say::Nothing, id, level, &text, Icon::Inbox, Tone::Neutral);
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
        match meaning.get(id).cloned() {
            Some(Stands::Spot(spot)) => {
                self.perform(read(Reading::Open(spot.clone())), window, cx);
                // A database shows its collections in the tree and in its tab: one listing, which
                // the tab has asked for by now.
                if spot.kind() == SpotKind::Database && !self.front.firestore.is_open(&spot) {
                    self.perform(read(Reading::Toggle(spot)), window, cx);
                }
            }
            Some(Stands::Does(action)) => self.perform(*action, window, cx),
            Some(Stands::Chooses) => self.open_picker(window, cx),
            Some(Stands::Saved(id)) => {
                self.open_kept(LibraryDeed::OpenSaved { id, run: false }, window, cx);
            }
            Some(Stands::Folder(path)) => {
                self.perform(read(Reading::Library(LibraryDeed::Fold(path))), window, cx);
            }
            Some(Stands::Service) | None => {}
        }
    }

    pub(in crate::app) fn press_item_beside(
        &mut self,
        meaning: &Meaning,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match meaning.get(id) {
            Some(Stands::Spot(spot)) => {
                self.perform(read(Reading::OpenInNewTab(spot.clone())), window, cx);
            }
            _ => self.press_item(meaning, id, window, cx),
        }
    }

    /// Peeks at the item `id`, when it is a document or a saved query.
    pub(in crate::app) fn peek_item(
        &mut self,
        meaning: &Meaning,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match meaning.get(id) {
            Some(Stands::Spot(spot)) => self.peek_at(spot.clone(), window, cx),
            Some(Stands::Saved(id)) => self.peek_at_saved(id, window, cx),
            _ => self.say_briefly(only_items(), window, cx),
        }
    }

    pub(in crate::app) fn fold_item(
        &mut self,
        meaning: &Meaning,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reading = match meaning.get(id) {
            Some(Stands::Spot(spot)) => Reading::Toggle(spot.clone()),
            Some(Stands::Folder(path)) => Reading::Library(LibraryDeed::Fold(path.clone())),
            Some(Stands::Service) => match self.front.shown() {
                Some(view) => Reading::ToggleService(view.id.clone()),
                None => return,
            },
            _ => return,
        };
        self.perform(read(reading), window, cx);
    }

    pub(in crate::app) fn item_menu(
        &mut self,
        meaning: &Meaning,
        id: &SharedString,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, offers)) = self.item_offers(meaning, id) else {
            return;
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

    /// What is offered for the item `id`, and its name.
    pub(in crate::app) fn item_offers(
        &self,
        meaning: &Meaning,
        id: &SharedString,
    ) -> Option<(String, Vec<Offer>)> {
        Some(match meaning.get(id)? {
            Stands::Spot(spot) => (spot.id().to_owned(), self.spot_offers(spot)),
            Stands::Service => (tr!("Firestore"), Self::service_offers(self.front.shown()?)),
            Stands::Saved(id) => {
                let query = self.front.firestore.library.query(id);
                let name = query.map(|it| it.name.clone()).unwrap_or_default();
                (name, self.saved_offers(id))
            }
            Stands::Folder(path) => (path.clone(), self.folder_offers(path)),
            Stands::Does(_) | Stands::Chooses => return None,
        })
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
        if spot.kind() == SpotKind::Document {
            let peek = self.peek_offer(spot, tr!("Peek"));
            offers.push(peek.shortcut(Self::peek_keys()).into());
        }
        offers.push(Offer::Line);
        offers.extend(self.named_offers(spot));
        offers.push(Offer::Line);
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
                    vec![read(Reading::List(spot.clone(), None))],
                )
                .into(),
            );
        }
        offers.extend(Self::name_copies(spot));
        with_keys(offers, &[Does::New, Does::Delete], self.is_web())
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
        if let Err(why) = self.front.connections.view(&view.id) {
            button.disabled(why)
        } else if !connections::usable(view) {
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

#[cfg(test)]
mod tests {
    use super::{Items, Say, Stands, item_id};
    use crate::components::tag::Tone;
    use crate::components::tree::Node;
    use crate::icons::Icon;
    use firecraft_testkit::covers;
    use firecraft_ui_core::app::front::firestore::Reading;
    use firecraft_ui_core::app::front::firestore::spot::Spot;
    use std::collections::HashSet;

    const SAYS: [Say; 13] = [
        Say::Busy,
        Say::Nothing,
        Say::Failed,
        Say::FailedAt,
        Say::Again,
        Say::Stale,
        Say::Refresh,
        Say::More,
        Say::Unread,
        Say::Note,
        Say::Type,
        Say::Unsaved,
        Say::Save,
    ];

    #[test]
    fn no_line_of_the_navigators_own_shares_an_id_with_a_place() {
        covers!("FS-005");
        let root = Spot::database("c", "(default)");
        let mut names: Vec<String> = SAYS.iter().map(|say| say.id("")).collect();
        names.extend(SAYS.iter().map(|say| say.id("").replace(':', "")));
        names.extend(
            [
                "!",
                "!again",
                "!at",
                "none",
                "at:",
                "firestore",
                "at:(default)",
            ]
            .map(String::from),
        );
        let mut places = vec![root.clone()];
        for name in &names {
            places.push(root.at(name));
            places.push(root.at(format!("things/{name}")));
            places.push(root.at(format!("things/{name}/{name}")));
        }
        let mut ids: HashSet<String> = HashSet::from([String::from(super::SERVICE)]);
        for place in &places {
            let id = item_id(place);
            for say in SAYS {
                assert!(ids.insert(say.id(&id)), "{say:?} {id}");
            }
            assert!(ids.insert(id.clone()), "{id}");
        }
    }

    #[test]
    fn a_filter_leaves_what_says_that_there_is_more() {
        covers!(UI: "UX-161");
        let root = Spot::database("c", "(default)");
        let gather = || {
            let mut items = Items::default();
            for (name, inner) in [("users", "ada"), ("orders", "first")] {
                let spot = root.at(name);
                let id = item_id(&spot);
                for (level, spot) in [(0, spot.clone()), (1, spot.below(inner))] {
                    let node = Node::new(item_id(&spot), spot.id().to_owned(), Icon::Folder);
                    items.push(level, None, node, Some(Stands::Spot(spot)));
                }
                items.say(Say::Note, &id, 1, "a note", Icon::Info, Tone::Neutral);
                let more = Stands::does(Reading::More(spot, None));
                items.offer(Say::More, &id, 1, "Load more".into(), Icon::Ellipsis, more);
            }
            items
        };
        let names = |typed: &str| {
            let fitting = gather().filter(typed);
            let names: Vec<String> = fitting
                .nodes
                .iter()
                .map(|it| it.label().to_owned())
                .collect();
            (names, fitting.more_elsewhere)
        };
        assert_eq!(names("").0.len(), 8);
        let users = ["users", "ada", "Load more"].map(String::from).to_vec();
        assert_eq!(names("ada"), (users, true));
        assert_eq!(names("nobody"), (Vec::new(), true));
    }
}
