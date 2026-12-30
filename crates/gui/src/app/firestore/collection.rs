//! The tab of a collection (FS-006 to FS-029): its documents as a table, a tree or JSON, as
//! cards in a narrow window, with how many are loaded and whether there are more.

use firecraft_i18n::tr;
use firecraft_model::UtcTime;
use firecraft_model::firestore::Timestamp;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::{Collection, DataView};
use firecraft_ui_core::app::front::firestore::spot::SpotKind;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::json_state::{JsonForm, JsonViewState};
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::dates;
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Window, canvas, div, px};

use super::super::AppView;
use super::super::offers::{Deed, Does, Offer, with_keys};
use super::super::parts::{banner, empty, say, short, told};
use super::copying::cells_words;
use super::panes::{Surface, Way, server_counted};
use super::path::is_roomy;
use super::show::read_only_words;
use super::tab::{foot_strip, middle, read, strip};
use crate::components::Use;
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item};
use crate::components::tag::{Tag, Tone};
use crate::icons::Icon;
use crate::keys;
use crate::text::Type;
use crate::theme::Theme;

const MICROS_PER_MILLI: i64 = 1_000;

const fn icon_of(view: DataView) -> Icon {
    match view {
        DataView::Table => Icon::Table,
        DataView::Tree => Icon::ListTree,
        DataView::Json => Icon::Braces,
        DataView::Panels => Icon::Columns2,
    }
}

const fn id_of(view: DataView) -> &'static str {
    match view {
        DataView::Table => "table",
        DataView::Tree => "tree",
        DataView::Json => "json",
        DataView::Panels => "panels",
    }
}

/// What previews maps and arrays in one view.
fn previews_name() -> String {
    tr!("Previews of maps and arrays in this view")
}

impl AppView {
    pub(super) fn collection_body(
        &self,
        tab: TabId,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return Vec::new();
        };
        let controls = self.collection_controls(tab, collection, cx);
        let mut parts = vec![self.tab_bar(tab, collection.spot(), controls, theme, cx)];
        parts.extend(self.query_panel(tab, collection, theme, window, cx));
        parts.extend(self.chips(tab, collection, theme, cx));
        parts.extend(self.totals(tab, collection, theme, cx));
        // What is typed comes before the rows, which may be another project's by now.
        if let Some(edit) = self.front.firestore.left_edit(tab) {
            let again = Reading::Again(tab);
            let why = collection
                .halted()
                .map(|halted| self.halted(halted, collection.spot(), again, theme, cx));
            parts.extend(self.left_behind(why, edit, true, theme, cx));
            return parts;
        }
        if !collection.is_read() {
            let again = Reading::Again(tab);
            parts.push(match collection.halted() {
                Some(halted) => {
                    let content = self.halted(halted, collection.spot(), again, theme, cx);
                    middle("refused", content, theme)
                }
                None if collection.is_loading() => {
                    let text = if collection.is_run() {
                        tr!("Running the query")
                    } else {
                        tr!("Reading the documents")
                    };
                    self.reading(tab, &text, theme, cx)
                }
                // A query was opened, which sends nothing.
                None if collection.asks().is_none() => {
                    let text = tr!("Nothing was read. Run the query to see its documents.");
                    middle(
                        "not-run",
                        empty(Icon::Search, &tr!("Not run yet"), &text, None, theme),
                        theme,
                    )
                }
                // The question before a large read is open.
                None => middle(
                    "waiting",
                    say(
                        &tr!("Nothing is read before you answer."),
                        Type::Small,
                        theme.colors.text_secondary,
                        theme,
                    ),
                    theme,
                ),
            });
            return parts;
        }
        // What was read before stays under them.
        let notes = [
            (
                "not-refreshed",
                collection.not_refreshed(),
                Reading::Refresh(tab),
            ),
            ("halted", collection.halted(), Reading::Again(tab)),
        ];
        for (id, halted, again) in notes {
            let Some(halted) = halted else {
                continue;
            };
            parts.push(self.halted_over((id, None), halted, collection.spot(), again, theme, cx));
        }
        // Over the rows in every view of them, for as long as it holds (UX-161).
        parts.extend(collection.unread_notice().map(|said| {
            let notice = banner("unread", Status::Warning, &said, Vec::new(), theme);
            div()
                .flex_none()
                .w_full()
                .p(theme.space.s)
                .child(notice)
                .into_any_element()
        }));
        parts.extend(self.filter_panel(tab, theme, cx));
        parts.extend(self.find_bar(tab, theme, cx));
        if collection.rows().is_empty() {
            parts.push(self.no_documents(tab, collection, theme, cx));
        } else if collection.order().is_empty() {
            let text = tr!("None of the loaded rows passes the filter.");
            parts.push(middle(
                "none-passes",
                empty(Icon::Inbox, &tr!("No rows"), &text, None, theme),
                theme,
            ));
        } else {
            parts.push(self.data(tab, collection, theme, window, cx));
        }
        parts.extend(self.cell_line(tab, theme, cx));
        parts.extend(self.edited_elsewhere(tab, theme, cx));
        parts.extend(self.unseen_edits(tab, theme, cx));
        parts.extend(self.foot(tab, collection, theme, cx));
        parts
    }

    fn collection_controls(
        &self,
        tab: TabId,
        collection: &Collection,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if self.is_tight(tab) {
            return Vec::new();
        }
        let compact = self.class_in(tab) == LayoutClass::Compact;
        let views = DataView::ALL
            .iter()
            .map(|view| {
                let item = Item::new(id_of(*view), view.name());
                // Their names take the room there is in a narrow window.
                if compact {
                    item
                } else {
                    item.icon(icon_of(*view))
                }
            })
            .collect();
        let chosen = DataView::ALL
            .iter()
            .position(|view| *view == collection.looks.view);
        let ways = Choice::segments("view-as", tr!("View as"), views, chosen).on_choose(
            cx.processor(move |this: &mut Self, at: usize, window, cx| {
                if let Some(view) = DataView::ALL.get(at) {
                    this.view_as(tab, *view, window, cx);
                }
            }),
        );
        let query = self.query_button(tab, collection, cx);
        let mut controls = if compact {
            vec![ways.into_any_element(), query]
        } else {
            vec![query, ways.into_any_element()]
        };
        if collection.looks.view != DataView::Json && is_roomy(self.class_in(tab)) {
            let on = self.previews_values(tab);
            controls.push(
                Button::icon_only("previews", Icon::Eye, previews_name())
                    .height(Height::Compact)
                    .pressed(on)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.preview_values(tab, !on, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        if collection.looks.view == DataView::Tree {
            controls.push(self.across_button(tab, cx));
        }
        let laid = match collection.looks.view {
            DataView::Table => Some(collection.laid()),
            // It stays where it is while another panel is used, and says what that one lacks.
            DataView::Panels => {
                let of = self.arranged_in(tab);
                of.and_then(|_| self.front.firestore.laid_in_use(tab))
            }
            DataView::Tree | DataView::Json => return controls,
        };
        // Where there is less room, the menu beside the path offers it alone.
        if is_roomy(self.class_in(tab)) {
            controls.push(self.columns_button(tab, laid, cx));
        }
        let of_panels = collection.looks.view == DataView::Panels;
        if of_panels && compact {
            return controls;
        }
        controls.push(if compact {
            let as_table = collection.looks.as_table;
            Button::new("as-table", tr!("Show as table"))
                .tip(tr!("Shows the documents in columns instead of as cards"))
                .height(Height::Compact)
                .pressed(as_table)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show_as_table(tab, !as_table, window, cx);
                }))
                .into_any_element()
        } else {
            let details = collection.looks.details == Some(true);
            Button::new("details", tr!("Details"))
                .icon(Icon::PanelRight)
                .shortcut(keys::shown(shortcuts::TOGGLE_INSPECTOR))
                .tip(if of_panels {
                    tr!("Shows the current document of the panel in use beside the panels")
                } else {
                    tr!("Shows the fields of the selected document beside the table")
                })
                .height(Height::Compact)
                .pressed(details)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show_details(tab, !details, window, cx);
                }))
                .into_any_element()
        });
        controls
    }

    /// Shows the documents of a narrow window in columns, or as cards.
    fn show_as_table(&mut self, tab: TabId, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.looks.as_table = on;
        }
        self.settle(window, cx);
    }

    /// What the bar over the documents offers, where that leaves its room to them.
    fn bar_offers(&self, tab: TabId, collection: &Collection) -> Vec<Offer> {
        if !self.is_tight(tab) {
            return Vec::new();
        }
        let mut offers = vec![self.query_offer(tab, collection)];
        if collection.looks.view == DataView::Table {
            let on = !collection.looks.as_table;
            let (label, icon) = if on {
                (tr!("Show as table"), Icon::Table)
            } else {
                (tr!("Show as cards"), Icon::FileText)
            };
            let deed = Deed::does(label, Some(icon), move |this, window, cx| {
                this.show_as_table(tab, on, window, cx);
            });
            offers.push(deed.into());
        }
        if collection.looks.view == DataView::Tree {
            offers.push(self.across_offer(tab));
        }
        offers
    }

    /// What the line under the documents offers, where that is one line of text.
    fn foot_offers(&self, tab: TabId, collection: &Collection) -> Vec<Offer> {
        if !self.is_low {
            return Vec::new();
        }
        let name = self.named_beside_panels(tab);
        let reads = collection
            .is_loading()
            .then(|| tr!("A page is being read."));
        let mut offers = vec![Self::unfold_filter_offer(
            tab,
            collection.filter(),
            name.as_deref(),
        )];
        let of_panels = collection.looks.view == DataView::Panels;
        if collection.has_next() && (!of_panels || self.panel_alone(tab) == Some(0)) {
            let more = if of_panels {
                Reading::Panel(tab, 0)
            } else {
                Reading::MoreInTab(tab)
            };
            let more = Deed::new(tr!("Load more"), Some(Icon::ChevronDown), vec![read(more)]);
            offers.push(more.unless(reads.clone()).into());
        }
        if collection.has_previous() {
            let label = match &name {
                Some(name) => tr!("Previous page of {collection}", collection = name),
                None => tr!("Previous page"),
            };
            let previous = vec![read(Reading::PreviousInTab(tab))];
            let previous = Deed::new(label, Some(Icon::ChevronUp), previous);
            offers.push(previous.unless(reads).into());
        }
        offers
    }

    pub(in crate::app) fn view_as(
        &mut self,
        tab: TabId,
        view: DataView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.looks.view = view;
        }
        self.settle(window, cx);
    }

    /// The views of `tab`, of which it shows one.
    fn view_as_offer(tab: TabId, now: DataView) -> Offer {
        let views = DataView::ALL.map(|view| {
            let deed = Deed::does(view.name(), Some(icon_of(view)), move |this, window, cx| {
                this.view_as(tab, view, window, cx)
            });
            deed.one_of(view == now).into()
        });
        let deed = Deed::new(tr!("View as"), Some(icon_of(now)), Vec::new());
        deed.inner(views.into()).into()
    }

    fn no_documents(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (text, action) = if collection.unread() > 0 {
            (
                tr!("None of the documents that were read can be shown here."),
                None,
            )
        } else if collection.query().is_some() {
            (tr!("No document matches the query."), None)
        } else if collection.shows_missing() {
            (tr!("Nothing is stored at this path, nor below it."), None)
        } else {
            let show = Button::new("show-missing", tr!("Show paths without documents"))
                .on_click(self.on(read(Reading::ShowMissing(tab, true)), cx));
            (
                tr!(
                    "No document is stored at this path. Documents may still lie below paths that \
                     have none themselves."
                ),
                Some(show.into_any_element()),
            )
        };
        let title = if collection.unread() > 0 {
            tr!("Nothing to show")
        } else {
            tr!("No documents")
        };
        middle(
            "no-documents",
            empty(Icon::Inbox, &title, &text, action, theme),
            theme,
        )
    }

    /// The documents, with the details of the current one beside them.
    fn data(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let way = self.way_of(tab, collection);
        let of_panels = matches!(way, Way::Panel(_));
        let pane = self.pane(tab);
        let surface = pane
            .and_then(|pane| pane.surface(way))
            .map(|surface| match surface {
                Surface::Grid(table) => table.clone().into_any_element(),
                Surface::Cards(cards) => cards.clone().into_any_element(),
            });
        let surface = if of_panels {
            self.panels_view(tab, theme, window, cx)
        } else {
            surface
        };
        let taker = (self.is_web() && matches!(way, Way::Table | Way::Panel(_)))
            .then(|| self.takes_cells(tab, cx));
        let measured = cx.entity();
        let measure = of_panels.then(|| {
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    let width = f32::from(bounds.size.width);
                    measured.update(cx, |this, cx| this.measure_panels(tab, width, window, cx));
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        });
        let edit = self.edit_in(tab);
        let details = ((way == Way::Table || of_panels) && collection.looks.details == Some(true))
            .then(|| match (edit, pane.and_then(|pane| pane.details())) {
                (Some(edit), _) => self.edit_panel(edit, true, theme, cx),
                (None, Some(details)) => details.clone().into_any_element(),
                (None, None) => div()
                    .size_full()
                    .bg(c.surface)
                    .p(theme.space.m)
                    .child(say(
                        &self.no_details(tab, cx),
                        Type::Small,
                        c.text_secondary,
                        theme,
                    ))
                    .into_any_element(),
            })
            .filter(|_| self.class_in(tab) != LayoutClass::Compact);
        let not_all = collection.why_not_all();
        let json = (way == Way::Json)
            .then(|| self.json_strip(tab, &collection.looks.json, not_all, theme, cx));
        let cell = matches!(way, Way::Table | Way::Tree | Way::Panel(_))
            .then(|| self.cell_layer(tab, cx))
            .flatten();
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .children(json)
            .children(cell)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .children(measure)
                            .children(surface),
                    )
                    .children(taker)
                    .map(|el| match details.zip(pane) {
                        Some((shown, pane)) => {
                            self.with_inspector(tab, el, shown, &pane.edge, theme, cx)
                        }
                        None => el,
                    }),
            )
            .into_any_element()
    }

    /// The line over JSON: that it is for reading only (UX-111), which JSON it is, and folding.
    /// `not_all` is why the whole text is not copied.
    pub(super) fn json_strip(
        &self,
        tab: TabId,
        json: &JsonViewState,
        not_all: Option<String>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let large = json.is_large();
        let said = read_only_words(json);
        let forms = Choice::segments(
            "json-form",
            tr!("JSON as"),
            vec![
                Item::new("typed", tr!("Typed")),
                Item::new("plain", tr!("Plain")),
            ],
            usize::from(json.form == JsonForm::Plain),
        )
        .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
            let form = if at == 0 {
                JsonForm::Typed
            } else {
                JsonForm::Plain
            };
            this.json_as(tab, form, window, cx);
        }));
        let fold = |id: &'static str, label: String, all: bool| {
            let button = Button::new(id, label)
                .height(Height::Compact)
                .kind(Kind::Quiet);
            if large {
                return button.disabled(tr!("The text is too large to fold."));
            }
            button.on_click(cx.listener(move |this, _, window, cx| {
                this.fold_json(tab, all, window, cx);
            }))
        };
        let copy_all = Button::new("copy-all", tr!("Copy all"))
            .icon(Icon::Copy)
            .kind(Kind::Quiet)
            .height(Height::Compact);
        let copy_all = match not_all {
            Some(reason) => copy_all.disabled(reason),
            None => copy_all.on_click(cx.listener(move |this, _, window, cx| {
                this.copy_json(tab, Way::Json, window, cx);
            })),
        };
        let bar = strip("json-bar", theme).border_b(theme.hairline);
        if self.is_tight(tab) {
            let said = say(&said, Type::Caption, c.text_secondary, theme);
            return bar
                .flex_nowrap()
                .child(said.flex_1().min_w_0())
                .child(self.json_button(tab, cx))
                .into_any_element();
        }
        bar.child(
            say(&said, Type::Caption, c.text_secondary, theme)
                .flex_1()
                .min_w(px(theme.widths.tab[1])),
        )
        .child(forms)
        .child(fold("fold-all", tr!("Fold all"), true))
        .child(fold("unfold-all", tr!("Unfold all"), false))
        .child(copy_all)
        .child(self.json_button(tab, cx))
        .into_any_element()
    }

    fn json_as(&mut self, tab: TabId, form: JsonForm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(json) = self.json_mut(tab, Way::Json) {
            json.form = form;
        }
        self.settle(window, cx);
    }

    fn fold_json(&mut self, tab: TabId, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(json) = self.json_mut(tab, Way::Json) {
            if all {
                json.fold_all();
            } else {
                json.unfold_all();
            }
        }
        self.folded(tab, window, cx);
    }

    /// What the line over JSON offers, where that leaves its room to the text.
    fn json_offers(&self, tab: TabId) -> Vec<Offer> {
        if !self.is_tight(tab) || self.current_way(tab) != Some(Way::Json) {
            return Vec::new();
        }
        let state = &self.front.firestore;
        let (json, not_all) = match (state.collection(tab), state.document(tab)) {
            (Some(collection), _) => (&collection.looks.json, collection.why_not_all()),
            (None, Some(document)) => (&document.json, None),
            (None, None) => return Vec::new(),
        };
        let forms = [
            (tr!("Typed"), JsonForm::Typed),
            (tr!("Plain"), JsonForm::Plain),
        ];
        let forms = forms.map(|(name, form)| {
            let deed = Deed::does(name, None, move |this, window, cx| {
                this.json_as(tab, form, window, cx);
            });
            deed.one_of(form == json.form).into()
        });
        let large = json.is_large();
        let fold = |name: String, all: bool| {
            let deed = Deed::does(name, None, move |this, window, cx| {
                this.fold_json(tab, all, window, cx);
            });
            deed.unless(large.then(|| tr!("The text is too large to fold.")))
                .into()
        };
        let copy = Deed::does(
            tr!("Copy all"),
            Some(Icon::Copy),
            move |this, window, cx| {
                this.copy_json(tab, Way::Json, window, cx);
            },
        );
        vec![
            Deed::new(tr!("JSON as"), Some(Icon::Braces), Vec::new())
                .inner(forms.into())
                .into(),
            fold(tr!("Fold all"), true),
            fold(tr!("Unfold all"), false),
            copy.unless(not_all).into(),
        ]
    }

    /// What leads from the text, which is read-only, to editing the document that it means
    /// (UX-111).
    fn json_button(&self, tab: TabId, cx: &mut Context<Self>) -> Button {
        let button = Button::new("edit-as-json", tr!("Edit as Typed JSON"))
            .icon(Icon::Pencil)
            .height(Height::Compact);
        // Of several lines none is looked for among all that are selected, in every frame.
        let of_one = match self.pane(tab).and_then(|pane| pane.surface(Way::Json)) {
            Some(Surface::Grid(table)) => table.read(cx).selected().len() <= 1,
            _ => true,
        };
        let one = of_one.then(|| self.meant(tab, None, cx)).flatten();
        let Some(spot) = one.and_then(|meant| meant.one) else {
            return button.disabled(tr!("Point at a line of one document first."));
        };
        self.begins_edit(button, &spot, cx, move |this, spot, window, cx| {
            this.edit_as_json(tab, spot, window, cx);
        })
    }

    /// The time of a read as the server gives it, in the user's form.
    pub(super) fn read_at(&self, text: &str) -> String {
        Timestamp::parse_rfc3339(text).map_or_else(
            |_| text.to_owned(),
            |at| {
                let millis = at.micros().div_euclid(MICROS_PER_MILLI);
                let at = UtcTime::from_millis_since_epoch(millis);
                dates::date_time(at, self.front.formatting())
            },
        )
    }

    /// The automatic count of the written query (FS-202), when it was taken, and whether it is of
    /// other documents than those that are shown.
    fn counted_by_itself(&self, tab: TabId, collection: &Collection) -> Option<String> {
        let edition = self.front.firestore.edition_in(tab);
        let count = collection.automatic(edition)?;
        let said = if count.is_running() {
            tr!("Counting…")
        } else if let Some(halted) = count.halted() {
            tr!("Not counted: {reason}", reason = &halted.report.message)
        } else {
            let shown = count.shown()?;
            let number = server_counted(shown.count.as_ref()?);
            let time = shown.read_time.as_ref().map(|time| self.read_at(time));
            match time {
                Some(time) => tr!("{number}, as of {time}", number = number, time = time),
                None => number,
            }
        };
        Some(if collection.is_of_the_rows(count) {
            said
        } else {
            tr!("Query as it is written now: {said}", said = said)
        })
    }

    /// What is loaded, how current it is, and the next page.
    fn foot(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = theme.colors;
        let alone = self.panel_alone(tab);
        let name = self.named_beside_panels(tab).filter(|_| alone != Some(0));
        let count = collection.count();
        let count = match &name {
            Some(_) if collection.is_group() => tr!(
                "Collection group {name}: {said}",
                name = short(collection.spot().id()),
                said = count
            ),
            Some(name) => tr!("{name}: {said}", name = name, said = count),
            None => count,
        };
        let mut said = vec![count];
        said.extend(self.counted_by_itself(tab, collection));
        said.extend(collection.marks().said());
        // Another view does not show what is selected in the table, and nothing is done with it there.
        if self.way_of(tab, collection) == Way::Table {
            let rows = collection.rows();
            let is_gone = |row: usize| rows.get(row).is_some_and(|row| row.is_deleted());
            let is_gone = (collection.marks().deleted > 0).then_some(is_gone);
            let at = (tab, collection.revision());
            said.extend(self.selected_words(at, collection.selected(), is_gone));
            // A panel says so of its own block.
            said.extend(self.block_taken(tab, cx).map(cells_words));
        }
        if self.way_of(tab, collection) == Way::Tree {
            // So does each panel of its own.
            said.extend(self.gathered_words(tab, Way::Tree, cx));
        }
        if let Some(name) = collection.laid().saved_view() {
            said.push(tr!("Saved view: {name}", name = inert(name).0));
        }
        let sorted = collection.sort().len();
        if sorted > 0 {
            said.push(match (collection.is_whole(), sorted) {
                (true, 1) => tr!("Sorted loaded rows"),
                (false, 1) => tr!("Loaded rows only are sorted"),
                (true, _) => tr!(
                    one: "Sorted loaded rows by {count} column",
                    other: "Sorted loaded rows by {count} columns",
                    count = sorted
                ),
                (false, _) => tr!(
                    one: "Loaded rows only are sorted, by {count} column",
                    other: "Loaded rows only are sorted, by {count} columns",
                    count = sorted
                ),
            });
            said.extend(collection.unread_beside());
            said.extend(collection.sort_notes());
        }
        if !collection.server_sort().is_empty() {
            said.push(tr!("Sorted by the server"));
        }
        let is_short = said.len() == 1;
        let time = |text: &str| self.read_at(text);
        match collection.read_times() {
            Some((last, Some(first))) => said.push(tr!(
                "The rows are of two times: {first} and {last}",
                first = time(first),
                last = time(last)
            )),
            Some((last, None)) => said.push(tr!("As of {time}", time = time(last))),
            None if collection.is_by_listing() => {
                said.push(tr!("Read page by page, each at its own time"));
            }
            None => {}
        }
        let with_time = said.len();
        if collection.laid().not_shown() > 0 {
            said.push(tr!(
                one: "{count} field has no column; the tree and JSON show it",
                other: "{count} fields have no column; the tree and JSON show them",
                count = collection.laid().not_shown()
            ));
        }
        let hidden = collection.laid().hidden_columns();
        if hidden > 0 && collection.looks.view == DataView::Table {
            said.push(tr!(
                one: "{count} column hidden",
                other: "{count} columns hidden",
                count = hidden
            ));
        }
        let below = self.below_progress(tab, collection, cx);
        let (progress, stop_below) = below.unzip();
        said.extend(progress);
        let loading = collection.is_loading();
        // Each panel loads what is next in it.
        let of_panels = collection.looks.view == DataView::Panels;
        let low = self.is_low;
        let more = ((collection.has_next() || loading) && !of_panels && !low).then(|| {
            let button = Button::new("load-more", tr!("Load more")).height(Height::Compact);
            if loading {
                button.usable(Use::Busy)
            } else {
                button.on_click(self.on(read(Reading::MoreInTab(tab)), cx))
            }
        });
        let previous = (collection.has_previous() && !low).then(|| {
            let label = match &name {
                Some(name) => tr!("Previous page of {collection}", collection = name),
                None => tr!("Previous"),
            };
            let button = Button::new("previous-page", label)
                .fits()
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .tip(tr!(
                    "Takes the last page out of the view. Nothing is read for that; Load more reads \
                     the page again."
                ));
            if loading {
                button.usable(Use::Disabled(tr!("A page is being read.").into()))
            } else {
                button.on_click(self.on(read(Reading::PreviousInTab(tab)), cx))
            }
        });
        let stop = loading.then(|| {
            let label = match &name {
                Some(name) => tr!("Stop reading {collection}", collection = name),
                None => tr!("Stop"),
            };
            Button::new("stop", label)
                .fits()
                .stops()
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(read(Reading::Stop(tab)), cx))
        });
        let partial = collection.is_partial().then(|| {
            Tag::new(
                "partial",
                tr!("Partial documents: only chosen fields were read"),
            )
            .tone(Tone::Info)
            .icon(Icon::Info)
        });
        let is_short = is_short && said.len() == with_time && partial.is_none() && !loading;
        if is_short && alone.is_some_and(|level| level > 0) {
            return None;
        }
        let foot = foot_strip("collection-foot", theme)
            .when(!low, |el| el.min_h(theme.control))
            .children(partial)
            .children(said.into_iter().enumerate().map(|(at, said)| {
                // It goes while something is read, so that the same number is announced again.
                if at == 0 && !loading {
                    return told("loaded", &said, &said, (Type::Caption, c.text), theme);
                }
                let ink = if at == 0 { c.text } else { c.text_secondary };
                say(&said, Type::Caption, ink, theme)
            }))
            .child(div().flex_1())
            .children(
                self.create_here_button(tab, cx)
                    .filter(|_| !low)
                    .map(|button| button.kind(Kind::Quiet).fits()),
            )
            // It is about what is loaded, unlike the query over the documents.
            .children((!low).then(|| {
                Self::filter_button(tab, collection.filter(), name.as_deref(), cx)
            }))
            .children(stop_below)
            .children(stop)
            .children(previous)
            .children(more);
        Some(foot.into_any_element())
    }

    /// What can be done with what `tab` shows.
    pub(in crate::app) fn here_offers(&self, tab: TabId) -> Vec<Offer> {
        if self.is_result(tab) {
            return self.result_here(tab);
        }
        let mut offers = Vec::new();
        if let Some(collection) = self.front.firestore.collection(tab) {
            offers.push(Self::view_as_offer(tab, collection.looks.view));
            offers.extend(self.bar_offers(tab, collection));
            offers.extend(self.json_offers(tab));
            offers.extend(self.foot_offers(tab, collection));
            offers.extend(self.panel_views_offer(tab));
            offers.push(Offer::Line);
            // Beside the panels it is said what is of the tab, and not of the one in use.
            let name = self.named_beside_panels(tab);
            let shows = collection.shows_missing();
            offers.push(
                Deed::new(
                    match (shows, &name) {
                        (true, None) => tr!("Hide paths without documents"),
                        (false, None) => tr!("Show paths without documents"),
                        (true, Some(name)) => {
                            tr!(
                                "Hide paths without documents in {collection}",
                                collection = name
                            )
                        }
                        (false, Some(name)) => {
                            tr!(
                                "Show paths without documents in {collection}",
                                collection = name
                            )
                        }
                    },
                    Some(if shows { Icon::EyeOff } else { Icon::Eye }),
                    vec![read(Reading::ShowMissing(tab, !shows))],
                )
                .into(),
            );
            if collection.looks.view != DataView::Json {
                let on = self.previews_values(tab);
                let label = if on {
                    tr!("Hide previews of maps and arrays")
                } else {
                    tr!("Show previews of maps and arrays")
                };
                let icon = if on { Icon::EyeOff } else { Icon::Eye };
                offers.push(
                    Deed::does(label, Some(icon), move |this, window, cx| {
                        this.preview_values(tab, !on, window, cx);
                    })
                    .into(),
                );
            }
            if self.arranged_in(tab).is_some() {
                offers.push(self.chooser_offer(tab, false));
            }
            offers.extend(self.preview_offer(tab));
            offers.push(self.views_offer(tab));
            offers.extend(self.count_shown_offer(tab).map(Offer::from));
            if let Some((spot, name)) = self.collection_in_use(tab) {
                let place = spot.clone();
                offers.push(
                    Deed::does(
                        match &name {
                            Some(name) => {
                                tr!("Go to a document in {collection}", collection = name)
                            }
                            None => tr!("Go to a document"),
                        },
                        Some(Icon::ChevronRight),
                        move |this, window, cx| {
                            this.open_going_to_document(place.clone(), window, cx);
                        },
                    )
                    .into(),
                );
                offers.extend(self.create_here_offer(tab).map(Offer::from));
                offers.push(
                    Deed::new(
                        match name {
                            Some(name) => tr!("Query the collection group {name}", name = name),
                            None => tr!("Query the collection group with this ID"),
                        },
                        Some(Icon::Search),
                        vec![read(Reading::OpenGroup(spot))],
                    )
                    .into(),
                );
            }
        }
        if let Some(section) = self.section_offer(tab) {
            offers.push(section);
            offers.extend(self.json_offers(tab));
            offers.push(Offer::Line);
        }
        let spot = self.front.spot_of(tab);
        if spot.is_some_and(|spot| spot.kind() == SpotKind::Collection) {
            offers.push(Self::page_size_offer(tab).into());
            offers.push(Offer::Line);
        }
        offers.extend(self.find_offer());
        offers.extend(self.whole_document_offers(tab));
        if !offers.is_empty() && !matches!(offers.last(), Some(Offer::Line)) {
            offers.push(Offer::Line);
        }
        if let Some(spot) = self.front.spot_of(tab) {
            // The database, or the document, which a collection can be below though it is not there.
            if spot.kind() != SpotKind::Collection {
                offers.push(self.collection_offer(&spot).into());
            }
            if spot.kind() == SpotKind::Database {
                offers.extend(self.database_offers(&spot));
            } else {
                offers.push(self.clear_offer(tab).into());
            }
            offers.push(
                Deed::does(
                    tr!("Edit the path"),
                    Some(Icon::Code),
                    move |this, window, cx| this.edit_path(tab, window, cx),
                )
                .into(),
            );
            offers.push(
                Deed::new(
                    tr!("Open in a new tab"),
                    Some(Icon::Plus),
                    vec![read(Reading::OpenInNewTab(spot.clone()))],
                )
                .away(tr!("Open {name} in a new tab", name = short(spot.id())))
                .into(),
            );
            offers.extend(Self::name_copies(&spot));
        }
        with_keys(offers, &[Does::New], self.is_web())
    }

    /// Asking how many documents `tab` reads at once (FS-009).
    pub(in crate::app) fn page_size_offer(tab: TabId) -> Deed {
        Deed::new(
            tr!("Page size…"),
            Some(Icon::FileText),
            vec![Action::AskPageSize(tab)],
        )
    }

    /// Emptying `tab` of what was read, with its query and its view kept (UX-311).
    pub(in crate::app) fn clear_offer(&self, tab: TabId) -> Deed {
        let loaded = self.front.workspace.tab(tab).is_some_and(|it| it.loaded());
        Deed::new(
            tr!("Clear results"),
            Some(Icon::Eraser),
            vec![read(Reading::Clear(tab))],
        )
        .unless((!loaded).then(|| tr!("Nothing is loaded.")))
    }
}
