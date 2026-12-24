//! **Peek** (UX-312, UX-314, FS-204): a document or a saved query over the tab in front, to be
//! read and nothing else. Nothing in it edits or deletes; **Open in tab** gives it a tab.

use firecraft_engine::commands::saved_queries::{SavedQueryView, ScopeView};
use firecraft_i18n::tr;
use firecraft_model::firestore::query::{Query, write_query};
use firecraft_model::firestore::{Reference, Value};
use firecraft_model::json::Style;
use firecraft_ui_core::app::front::firestore::document::{Document, Found};
use firecraft_ui_core::app::front::firestore::library::LibraryDeed;
use firecraft_ui_core::app::front::firestore::peek::{Peek, Saved, Shows};
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::front::firestore::{Reading, is_emulator};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::shell::Destination;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::shortcuts;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, FocusHandle, Role, Subscription, Window, div};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::super::parts::{empty, facts, failure, loading, say, short, short_name};
use super::panes::{Held, Surface, Way, referred};
use super::show::{fields_of, times_of};
use super::tab::read;
use crate::components::button::{Button, Height, Kind};
use crate::components::details::{Details, Opened};
use crate::components::dialog::{self, Dialog, Dismissed};
use crate::components::{popup, value};
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _};
use crate::theme::Theme;

/// The part of the window's height that the fields of a document may take.
const TALLEST: f32 = 0.55;

/// The peek while it is shown.
pub(in crate::app) struct Open {
    /// Which peek it shows.
    number: u64,
    dialog: Entity<Dialog>,
    fields: Option<Fields>,
    /// The button that has the document read.
    reads: FocusHandle,
    close: FocusHandle,
    _closes: Subscription,
}

/// The fields of the document, as it was read.
struct Fields {
    revision: u64,
    panel: Entity<Details>,
    /// What each field refers to.
    links: Vec<Option<Reference>>,
    _opened: Subscription,
}

impl AppView {
    /// Offers to peek at `spot`, and says before what that costs; none for what is no document.
    pub(super) fn peek_offer(&self, spot: &Spot, label: String) -> Deed {
        self.peek_offer_from(spot, None, label)
    }

    /// The same for the row of a result of several targets, that of its target `line`.
    pub(super) fn peek_offer_from(&self, spot: &Spot, line: Option<usize>, label: String) -> Deed {
        let tab = self.tab_in_front();
        let known = tab.and_then(|tab| self.front.firestore.known_in(tab, line, spot));
        // What was in memory when the menu opened may be gone when it is chosen, and then nothing
        // was said of a read: the peek asks for it.
        let reading = Reading::Peek {
            spot: spot.clone(),
            line,
            told: known.is_none(),
        };
        let deed = Deed::new(label, Some(Icon::Eye), vec![read(reading)]);
        if spot.kind() != SpotKind::Document {
            return deed.unless(Some(only_items()));
        }
        if known.is_some() {
            return deed;
        }
        deed.note(tr!("It is not loaded in this tab: showing it is one read."))
    }

    /// What can be peeked at in the view that `tab` shows, for the command palette: the document
    /// that is meant there, and what the reference that is pointed at refers to. The palette has no
    /// room to say what that costs, so the peek does.
    pub(in crate::app) fn peek_offers(&self, tab: TabId, cx: &gpui::App) -> Vec<Offer> {
        let peeks = |label: String, spot: Spot, line: Option<usize>, keys: bool| {
            Deed::does(label, Some(Icon::Eye), move |this, window, cx| {
                this.peek_from(spot.clone(), line, window, cx);
            })
            .shortcut(Self::peek_keys().filter(|_| keys))
        };
        let reference = self.pointed_reference(tab, cx);
        let refers = reference.is_some();
        let referred = reference.and_then(|it| self.reference_spot(tab, &it));
        let meant = self.meant(tab, None, cx).and_then(|meant| meant.one);
        let document = meant.map(|spot| {
            let document = self.name_away(tab, &spot);
            let label = tr!("Peek at the document {document}", document = document);
            let line = self.line_meant(tab, &spot, cx);
            peeks(label, spot, line, !refers).into()
        });
        let referred = referred.map(|spot| {
            let path = short_name(spot.path().unwrap_or_default());
            let label = tr!("Peek at what it refers to: {path}", path = path);
            peeks(label, spot, None, true).into()
        });
        document.into_iter().chain(referred).collect()
    }

    /// The reference that is pointed at in the view that `tab` shows.
    fn pointed_reference(&self, tab: TabId, cx: &gpui::App) -> Option<Reference> {
        let way = self.current_way(tab)?;
        let pane = self.pane(tab)?;
        let Surface::Grid(table) = pane.surface(way)? else {
            return None;
        };
        let table = table.read(cx);
        let row = table.pointed()?;
        match self.value_there(tab, way, row, &table.active_column_id())? {
            Value::Reference(reference) => Some(reference),
            _ => None,
        }
    }

    fn value_there(&self, tab: TabId, way: Way, row: usize, column: &str) -> Option<Value> {
        match self.pane(tab)?.held(way)? {
            Held::Documents(documents) => documents.value(row, column),
            Held::Nodes(nodes) => nodes.value(row).cloned(),
            _ => None,
        }
    }

    /// The key that peeks at the focused item, for its entry in a menu.
    pub(in crate::app) fn peek_keys() -> Option<String> {
        Some(keys::shown(shortcuts::PEEK))
    }

    /// Peeks at `spot`, as a key or a press with Alt asks. What a read costs is said first.
    pub(in crate::app) fn peek_at(
        &mut self,
        spot: Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.peek_from(spot, None, window, cx);
    }

    /// The same for the row of a result of several targets, that of its target `line`.
    pub(super) fn peek_from(
        &mut self,
        spot: Spot,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if spot.kind() == SpotKind::Document {
            let told = false;
            self.perform(read(Reading::Peek { spot, line, told }), window, cx);
        } else {
            self.say_briefly(only_items(), window, cx);
        }
    }

    pub(in crate::app) fn peek_at_saved(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.perform(read(Reading::PeekSaved(id.to_owned())), window, cx);
    }

    /// Peeks at what is at `row` and `column`: what a reference refers to, or else the document
    /// (FS-204).
    pub(super) fn peek_row(
        &mut self,
        tab: TabId,
        way: Way,
        (row, column): (usize, &str),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = self.value_there(tab, way, row, column);
        let spot = if let Some(Value::Reference(reference)) = &value {
            let spot = self.reference_spot(tab, reference);
            if spot.is_none() {
                let said =
                    tr!("It refers to another project, which this connection does not read.");
                self.say_briefly(said, window, cx);
                return;
            }
            spot
        } else {
            self.document_at(tab, way, row)
        };
        match spot {
            Some(spot) => self.peek_at(spot, window, cx),
            None => self.say_briefly(only_items(), window, cx),
        }
    }

    fn close_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.perform(read(Reading::ClosePeek), window, cx);
    }

    /// Opens what is peeked at in a tab.
    fn open_peeked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let peek = self.front.firestore.peek();
        let saved = match peek.map(Peek::shows) {
            Some(Shows::Saved(saved)) => Some(saved.id.clone()),
            _ => None,
        };
        if let Some(id) = saved {
            self.close_peek(window, cx);
            self.open_kept(LibraryDeed::OpenSaved { id, run: false }, window, cx);
        } else {
            self.perform(read(Reading::OpenPeeked), window, cx);
        }
    }

    /// Opens and closes the overlay, and brings what it shows in line with what was read.
    pub(in crate::app) fn sync_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.front.firestore.peek().is_some() && self.front.destination != Destination::Overview
        {
            self.front.firestore.close_peek();
        }
        let number = self.front.firestore.peek().map(Peek::number);
        if self
            .peek
            .as_ref()
            .is_some_and(|open| Some(open.number) != number)
            && let Some(open) = self.peek.take()
        {
            open.dialog
                .update(cx, |dialog, cx| dialog.close(window, cx));
        }
        let Some(peek) = self.front.firestore.peek() else {
            return;
        };
        if self.peek.is_none() {
            let (title, text) = self.peek_words(peek);
            let dialog = cx.new(|cx| Dialog::open(title, text, window, cx));
            let closes = cx.subscribe_in(&dialog, window, |this, _, _: &Dismissed, window, cx| {
                this.close_peek(window, cx);
            });
            let open = Open {
                number: peek.number(),
                dialog,
                fields: None,
                reads: cx.focus_handle().tab_stop(true),
                close: cx.focus_handle().tab_stop(true),
                _closes: closes,
            };
            if peek.asks() {
                window.focus(&open.reads, cx);
            }
            self.peek = Some(open);
        }
        let document = peek.shown_document();
        let row = document.and_then(|it| Some((it.revision(), it.spot().clone(), it.row()?)));
        let Some((revision, spot, row)) = row else {
            if let Some(open) = &mut self.peek {
                open.fields = None;
            }
            return;
        };
        let shown = self.peek.as_ref().and_then(|open| open.fields.as_ref());
        if shown.is_some_and(|fields| fields.revision == revision) {
            return;
        }
        let Some(this) = document.map(|it| it.this().clone()) else {
            return;
        };
        let (fields, links) = fields_of(row, &self.showing(&this));
        if let Some(shown) = self.peek.as_mut().and_then(|open| open.fields.as_mut()) {
            shown.revision = revision;
            shown.links = links;
            shown.panel.update(cx, |panel, cx| panel.renew(fields, cx));
            return;
        }
        let name = tr!("Fields of {document}", document = spot.id());
        let panel = cx.new(|cx| Details::new(name, fields, window, cx).bare());
        let opened = cx.subscribe_in(&panel, window, |this, _, event: &Opened, window, cx| {
            this.on_peeked(*event, window, cx);
        });
        if let Some(open) = &mut self.peek {
            open.fields = Some(Fields {
                revision,
                panel,
                links,
                _opened: opened,
            });
        }
    }

    /// A field of the document was asked to lead to what it refers to.
    fn on_peeked(&mut self, event: Opened, window: &mut Window, cx: &mut Context<Self>) {
        let (Opened::Field(at) | Opened::Peek(at)) = event else {
            return;
        };
        let links = self.peek.as_ref().and_then(|open| open.fields.as_ref());
        let link = links.and_then(|fields| fields.links.get(at)?.as_ref());
        let peek = self.front.firestore.peek().and_then(Peek::shown_document);
        let Some(spot) = link.zip(peek).map(|(to, from)| referred(from.spot(), to)) else {
            return;
        };
        if matches!(event, Opened::Peek(_)) {
            self.peek_at(spot, window, cx);
        } else {
            self.close_peek(window, cx);
            self.open_spot(Some(spot), window, cx);
        }
    }

    /// The title of a peek, and the place of what it shows.
    fn peek_words(&self, peek: &Peek) -> (String, String) {
        match peek.shows() {
            Shows::Document(document) => {
                let spot = document.spot();
                let path = spot.path().unwrap_or_default();
                (
                    tr!("Peek at {name}", name = short(&inert(spot.id()).0)),
                    format!("{} / {}", inert(&spot.database).0, inert(path).0),
                )
            }
            Shows::Saved(saved) => {
                let query = self.front.firestore.library.query(&saved.id);
                let name = query
                    .map(|it| short(&inert(&it.name).0))
                    .unwrap_or_default();
                (tr!("Peek at {name}", name = name), tr!("Saved query"))
            }
        }
    }

    pub(in crate::app) fn peek_layer(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.peek.as_ref()?;
        let peek = self.front.firestore.peek()?;
        let content = match peek.shows() {
            Shows::Document(document) => {
                self.peeked_document(peek, document, open, theme, window, cx)
            }
            Shows::Saved(saved) => self.peeked_query(saved, theme),
        };
        let actions = vec![
            Button::new("close-peek", tr!("Close"))
                .focus(open.close.clone())
                .on_click(cx.listener(|this, _, window, cx| this.close_peek(window, cx)))
                .into_any_element(),
            Button::new("open-peeked", tr!("Open in tab"))
                .icon(Icon::ExternalLink)
                .kind(Kind::Primary)
                .on_click(cx.listener(|this, _, window, cx| this.open_peeked(window, cx)))
                .into_any_element(),
        ];
        let layer = dialog::layer(&open.dialog, Some(content), actions);
        Some(layer.width(theme.widths.peek).into_any_element())
    }

    fn peeked_document(
        &self,
        peek: &Peek,
        document: &Document,
        open: &Open,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let body = div().w_full().flex().flex_col().gap(theme.space.m);
        let note = |text: &str| say(text, Type::Small, c.text_secondary, theme);
        if peek.asks() {
            let reads = Button::new("read-peeked", tr!("Read the document"))
                .icon(Icon::RefreshCw)
                .focus(open.reads.clone())
                .on_click(self.on(read(Reading::ReadPeek), cx));
            return body
                .child(note(&tr!(
                    "It is not loaded in this tab. Showing it reads the document: one read."
                )))
                .child(div().flex().child(reads))
                .into_any_element();
        }
        if document.is_loading() {
            return body
                .child(loading("loading", &tr!("Reading the document"), theme))
                .child(
                    div().flex().child(
                        Button::new("stop", tr!("Stop"))
                            .height(Height::Compact)
                            .on_click(self.on(read(Reading::StopPeek), cx)),
                    ),
                )
                .into_any_element();
        }
        let halted = document.halted();
        let halted =
            halted.map(|halted| self.halted(halted, document.spot(), Reading::ReadPeek, theme, cx));
        let body = body.children(halted);
        match document.found() {
            None => body.into_any_element(),
            Some(Found::Missing { .. }) => body
                .child(empty(
                    Icon::File,
                    &tr!("No document at this path"),
                    &tr!("Nothing is stored here. Collections may still lie below it."),
                    None,
                    theme,
                ))
                .into_any_element(),
            Some(Found::Document(row)) => {
                let stacked = self.drawn_class() == LayoutClass::Compact;
                let show = self.showing(document.this());
                let times = times_of(row, &show).into_iter();
                let times: Vec<_> = times
                    .map(|(name, time)| (name, time, Type::MonoSmall))
                    .collect();
                let emulated = self.front.connections.get(&document.spot().connection);
                let from = if peek.is_from_tab() {
                    tr!("Read-only, as the tab has loaded it. Nothing was read for it.")
                } else if emulated.is_some_and(is_emulator) {
                    tr!("Read-only, as the emulator has it now.")
                } else {
                    tr!("Read-only, as it was just read: one read.")
                };
                let fields = open.fields.as_ref().map(|fields| {
                    let room = f32::from(popup::room(theme, window)) * TALLEST;
                    let tall = fields.panel.read(cx).tall(theme).min(room);
                    div()
                        .w_full()
                        .h(gpui::px(tall))
                        .border(theme.hairline)
                        .border_color(c.border)
                        .child(fields.panel.clone())
                });
                let none = row.fields.is_empty();
                body.child(note(&from))
                    .children(fields.filter(|_| !none))
                    .when(none, |el| {
                        el.child(note(&tr!("The document exists and holds no field.")))
                    })
                    .child(facts(&times, stacked, theme))
                    .into_any_element()
            }
        }
    }

    fn peeked_query(&self, saved: &Saved, theme: &Theme) -> AnyElement {
        let (view, query) = match &saved.read {
            Load::Loading => {
                return loading("loading", &tr!("Reading the saved query"), theme)
                    .into_any_element();
            }
            Load::Failed(report) => {
                return failure("not-read", report, Vec::new(), theme).into_any_element();
            }
            Load::Ready(read) => (&read.0, &read.1),
        };
        let c = theme.colors;
        let stacked = self.drawn_class() == LayoutClass::Compact;
        let rows = self.query_facts(view, query);
        let text = write_query(query, Style::Indented);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.m)
            .child(say(
                &tr!("Read-only, from this device. Nothing was run."),
                Type::Small,
                c.text_secondary,
                theme,
            ))
            .child(facts(&rows, stacked, theme))
            .child(
                div()
                    .id("query-json")
                    .semantics(Role::Label, tr!("Query"), States::default())
                    .valued(text.clone())
                    .w_full()
                    .typeset(Type::MonoSmall, theme)
                    .child(value::json(&text, theme))
                    .p(theme.space.m)
                    .border(theme.hairline)
                    .border_color(c.border)
                    .bg(c.surface),
            )
            .into_any_element()
    }

    /// Where a saved query is kept and runs, and what it asks.
    fn query_facts(&self, view: &SavedQueryView, query: &Query) -> Vec<(String, String, Type)> {
        let named = |id: &str| {
            let view = self.front.connections.get(id);
            view.map_or_else(|| tr!("A connection that is gone"), |it| it.name.clone())
        };
        let (runs_on, base) = match &view.scope {
            ScopeView::All => (tr!("Every connection"), None),
            ScopeView::Connection(on) => (named(&on.id), Some((on.id.as_str(), None))),
            ScopeView::Databases(all) => (
                all.iter()
                    .map(|on| format!("{} / {}", named(&on.connection), inert(&on.database).0))
                    .collect::<Vec<_>>()
                    .join(", "),
                all.first()
                    .map(|on| (on.connection.as_str(), Some(on.database.as_str()))),
            ),
        };
        let shown = self.front.shown();
        let base = base.or_else(|| Some((shown?.id.as_str(), None)));
        let asks = base.map(|(connection, database)| {
            let default = self.front.connections.get(connection);
            let default = default.map_or("", |view| view.default_database.as_str());
            self.told(
                query,
                &Spot::database(connection, database.unwrap_or(default)),
            )
        });
        let reads = view.query.target.as_ref().map(|target| {
            let path = inert(&target.path).0;
            if target.collection_group {
                tr!("Every {id}", id = path)
            } else {
                path
            }
        });
        let folder = (!view.folder.is_empty()).then(|| inert(&view.folder).0);
        [
            (tr!("Folder"), folder, Type::Small),
            (tr!("Reads"), reads, Type::MonoSmall),
            (tr!("Asks"), asks, Type::MonoSmall),
            (tr!("Runs on"), Some(runs_on), Type::Small),
        ]
        .into_iter()
        .filter_map(|(name, value, step)| Some((name, value?, step)))
        .collect()
    }
}

/// Why something cannot be peeked at.
pub(super) fn only_items() -> String {
    tr!("Only a document or a saved query can be peeked at. Open this instead.")
}
