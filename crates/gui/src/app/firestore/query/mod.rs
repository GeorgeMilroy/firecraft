//! The builder over the documents of a collection (spec 007, section 5): folded away until it is
//! asked for, then the conditions, the order and what is returned, each part with what is wrong
//! with it. Writing sends nothing; **Run** does.

mod asked;
mod filter;
pub(super) mod inputs;
mod totals;

use firecraft_i18n::tr;
use firecraft_model::firestore::query::{Direction, GroupOperator};
use firecraft_ui_core::app::front::firestore::collection::Collection;
use firecraft_ui_core::app::front::firestore::library::{LibraryDeed, Naming};
use firecraft_ui_core::app::front::firestore::query::check::{At, Checked, Problem, Severity};
use firecraft_ui_core::app::front::firestore::query::form::{
    Compared, ConditionForm, CursorForm, Form, Group, Node, Operator, OrderForm, PartId, is_name,
};
use firecraft_ui_core::app::front::firestore::query::text::Unread;
use firecraft_ui_core::app::front::firestore::query::{Mode, in_short};
use firecraft_ui_core::app::front::firestore::{Reading, is_emulator};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Role, Window, div, px, relative};

pub(super) use self::inputs::Inputs;
use self::inputs::{Text, Which};
pub(super) use self::totals::with_unread;
use super::super::AppView;
use super::super::offers::{Deed, Does, Offer, with_keys};
use super::super::parts::{banner, say};
use super::copy::copy_made;
use super::tab::{read, strip};
use crate::clipboard;
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item};
use crate::components::paste;
use crate::components::scroll::ScrollArea;
use crate::components::toggle::Toggle;
use crate::components::whole;
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;
use firecraft_ui_core::shortcuts;

/// What the parts of one frame are drawn from.
struct Drawn<'a> {
    tab: TabId,
    which: Which,
    form: &'a Form,
    checked: &'a Checked,
    inputs: &'a Inputs,
    theme: &'a Theme,
}

impl Drawn<'_> {
    /// What is wrong at `at`, or still missing there, beside what a control says itself.
    fn said(&self, at: At, but: impl Fn(&Problem) -> bool) -> Vec<AnyElement> {
        let c = self.theme.colors;
        self.checked
            .at(at)
            .filter(|problem| !but(problem))
            .map(|problem| {
                let ink = match problem.severity {
                    Severity::Missing => c.text_muted,
                    Severity::Wrong => c.danger,
                    Severity::Warning => c.warning,
                };
                say(&problem.message, Type::Caption, ink, self.theme).into_any_element()
            })
            .collect()
    }
}

impl AppView {
    /// The button that unfolds the builder.
    pub(super) fn query_button(
        &self,
        tab: TabId,
        collection: &Collection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = collection.builder.open;
        let label = match self.named_beside_panels(tab) {
            Some(name) => tr!("Query of {collection}", collection = name),
            None => tr!("Query"),
        };
        Button::new("query", label)
            .shown(tr!("Query"))
            .tip(tr!(
                "Conditions, order and fields for the documents to read"
            ))
            .height(Height::Compact)
            .trailing(if open {
                Icon::ChevronUp
            } else {
                Icon::ChevronDown
            })
            .expanded(open)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.unfold_query(tab, !open, window, cx);
            }))
            .into_any_element()
    }

    /// The same in the menu of the tab, where the bar has no room for the button.
    pub(super) fn query_offer(&self, tab: TabId, collection: &Collection) -> Offer {
        let open = collection.builder.open;
        let label = match (open, self.named_beside_panels(tab)) {
            (false, None) => tr!("Edit the query"),
            (true, None) => tr!("Fold the query"),
            (false, Some(name)) => tr!("Edit the query of {collection}", collection = name),
            (true, Some(name)) => tr!("Fold the query of {collection}", collection = name),
        };
        let icon = if open { Icon::ChevronUp } else { Icon::Pencil };
        Deed::does(label, Some(icon), move |this, window, cx| {
            this.unfold_query(tab, !open, window, cx);
        })
        .into()
    }

    pub(super) fn unfold_query(
        &mut self,
        tab: TabId,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.builder.open = open;
        }
        self.settle(window, cx);
    }

    /// Whether the query and the local filter of `tab` are unfolded.
    pub(super) fn unfolded(&self, tab: TabId) -> [bool; 2] {
        let query = self.front.firestore.collection(tab);
        let query = query.is_some_and(|it| it.builder.open);
        [query, self.over(tab).is_some_and(|it| it.filter().open)]
    }

    /// Sees to it that a low and narrow window, which has no room for the query and the local filter
    /// of `tab` at once, has one of them unfolded: the one that was unfolded just now, which has the
    /// focus then, whatever unfolded it. When the window became so low with both, the filter stays
    /// if the focus is in it, and otherwise the query.
    pub(in crate::app::firestore) fn fold_one(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.unfolded(tab);
        let before = self.pane(tab).and_then(|pane| pane.unfolded);
        if self.is_tight(tab) {
            let comes = |at: usize| {
                let was = before.map(|before| before.get(at) == Some(&true));
                was == Some(false) && now.get(at) == Some(&true)
            };
            let [query_comes, filter_comes] = [comes(0), comes(1)];
            if now == [true, true] {
                let pane = self.pane(tab);
                let in_filter =
                    pane.is_some_and(|pane| pane.filtering.contains_focused(window, cx));
                if filter_comes || (in_filter && !query_comes) {
                    self.fold_query(tab);
                } else {
                    self.fold_filter(tab);
                }
            }
            // The filter is given it where it is unfolded.
            if query_comes && let Some(bar) = self.pane(tab).map(|pane| pane.written.clone()) {
                window.focus(&bar, cx);
            }
        }
        let now = self.unfolded(tab);
        if let Some(pane) = self.panes.get_mut(&tab) {
            pane.unfolded = Some(now);
        }
    }

    fn fold_query(&mut self, tab: TabId) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.builder.open = false;
        }
    }

    /// Folds what is unfolded over the documents of a low and narrow window once a key led the focus
    /// to them: they may have no room under it, where nobody would see what the keys act on.
    pub(in crate::app) fn make_room(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_in_front().filter(|tab| self.is_tight(*tab)) else {
            return;
        };
        let covers = self.unfolded(tab) != [false, false];
        if !covers || !window.last_input_was_keyboard() {
            return;
        }
        // The press of a key draws the window before the key does anything, and it may lead away from
        // the documents, or bring another tab to the front.
        cx.defer_in(window, move |this, window, cx| {
            if this.tab_in_front() != Some(tab) {
                return;
            }
            let data = this.data_focus(window, cx);
            if !data.is_some_and(|data| data.contains_focused(window, cx)) {
                return;
            }
            this.fold_query(tab);
            this.fold_filter(tab);
            this.settle(window, cx);
        });
    }

    /// The builder, or while it is folded what the documents below were asked for.
    pub(super) fn query_panel(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !collection.builder.open {
            return self.query_line(tab, collection, theme, cx);
        }
        let edition = self.front.firestore.edition_in(tab);
        let pane = self.pane(tab)?;
        if collection.looks.runs {
            return Some(self.runs_panel(tab, collection, pane, theme, window, cx));
        }
        let inputs = pane.query.as_ref()?;
        let checked = collection.builder.checked(edition);
        let drawn = Drawn {
            tab,
            which: Which::Query(tab),
            form: collection.builder.form(),
            checked: &checked,
            inputs,
            theme,
        };
        let parts = if collection.builder.mode() == Mode::Json {
            // The field says what cannot be read.
            inputs
                .json()
                .map(IntoElement::into_any_element)
                .into_iter()
                .collect()
        } else {
            let mut parts = vec![
                self.source_row(&drawn, collection, cx),
                self.row(
                    &tr!("Where"),
                    self.conditions_of(&drawn, drawn.form.root(), true, cx),
                    theme,
                ),
                self.orders_row(&drawn, cx),
                self.limits_row(&drawn),
                self.fields_row(&drawn, cx),
                self.totals_row(&drawn, collection, cx),
            ];
            // After the orders, whose values the cursors are.
            let cursors = self.cursors_row(&drawn, collection, cx);
            parts.splice(3..3, cursors);
            parts
        };
        // A narrow window has no room for it beside the actions.
        let noted = [
            self.unchecked_note(collection, theme),
            self.origin_note(tab, collection, theme),
            self.changed_note(tab, collection, theme),
        ];
        let noted: Vec<AnyElement> = noted.into_iter().flatten().collect();
        let narrow = self.drawn_class() == LayoutClass::Compact;
        let noted = (narrow && !noted.is_empty()).then(|| {
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(theme.space.s)
                .children(noted)
        });
        let notes = checked.notes(edition);
        let notes = notes
            .iter()
            .map(|note| say(note, Type::Caption, theme.colors.text_secondary, theme));
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .px(theme.space.m)
            .py(theme.space.s)
            .children(noted)
            .children(parts)
            .children(drawn.said(At::Whole, |_| false))
            .children(notes);
        let refused = collection.builder.refused();
        let refused = (!refused.is_empty()).then(|| {
            let mut said = vec![tr!("What was pasted is not a query that can be read here.")];
            said.extend(refused.iter().map(Unread::said));
            let dismiss = Button::new("dismiss", tr!("Dismiss"))
                .height(Height::Compact)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(collection) = this.front.firestore.collection_mut(tab) {
                        collection.builder.dismiss_refused();
                    }
                    this.settle(window, cx);
                }))
                .into_any_element();
            let said = said.join("\n");
            div().flex_none().w_full().p(theme.space.s).child(banner(
                "not-pasted",
                Status::Danger,
                &said,
                vec![dismiss],
                theme,
            ))
        });
        let panel = div()
            .id("query-builder")
            .track_focus(&pane.builder)
            .semantics(Role::Form, tr!("Query"), States::default())
            .flex_none()
            .w_full()
            .max_h(relative(theme.widths.query.share))
            .flex()
            .flex_col()
            .bg(theme.colors.surface)
            .border_b(theme.hairline)
            .border_color(theme.colors.border)
            .child(
                self.query_bar(tab, collection, &checked, theme, cx)
                    .track_focus(&pane.written),
            )
            .children(refused)
            .children(self.is_web().then(|| self.takes_paste(tab, cx)))
            .child(
                ScrollArea::new(
                    "query-parts",
                    [tr!("Query").into(), tr!("Query, across").into()],
                    body,
                )
                .beside_bar(theme.space.m)
                .down_only(),
            );
        Some(panel.into_any_element())
    }

    /// Takes the text that a browser hands over while the builder has the focus outside a text.
    fn takes_paste(&self, tab: TabId, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        let takes = view.clone();
        paste::taker(
            move |window, cx| {
                let there = takes.upgrade();
                there.is_some_and(|it| it.read(cx).tab_with_focused_query(window, cx) == Some(tab))
            },
            move |text, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    if this.tab_with_focused_query(window, cx) == Some(tab) {
                        this.paste_query(tab, &text, window, cx);
                    }
                });
            },
        )
    }

    /// What was asked for, in one line over the documents.
    fn query_line(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = theme.colors;
        let shown = in_short(collection.query()?)?;
        let said = tr!("Query: {summary}", summary = shown);
        Some(
            strip("query-line", theme)
                .border_b(theme.hairline)
                .child(say(&said, Type::Caption, c.text, theme).flex_1().min_w_0())
                .children(self.changed_note(tab, collection, theme))
                .child(
                    Button::new("edit-query", tr!("Edit the query"))
                        .shown(tr!("Edit"))
                        .kind(Kind::Quiet)
                        .height(Height::Compact)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.unfold_query(tab, true, window, cx);
                        })),
                )
                .into_any_element(),
        )
    }

    fn changed_note(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
    ) -> Option<AnyElement> {
        let edition = self.front.firestore.edition_in(tab);
        (collection.is_read() && !collection.is_loading() && collection.is_changed(edition)).then(
            || {
                let said = if self.drawn_class() == LayoutClass::Compact {
                    tr!("Changed")
                } else {
                    tr!("Changed since the last run")
                };
                say(&said, Type::Caption, theme.colors.warning, theme).into_any_element()
            },
        )
    }

    /// That the emulator answers queries which a real database refuses without an index (FS-174,
    /// KC-523).
    fn unchecked_note(&self, collection: &Collection, theme: &Theme) -> Option<AnyElement> {
        let view = self
            .front
            .connections
            .known(&collection.spot().connection)?;
        is_emulator(view).then(|| {
            let said = tr!("The emulator does not check which indexes a query needs");
            say(&said, Type::Caption, theme.colors.text_secondary, theme).into_any_element()
        })
    }

    /// The line of the builder with what is done with the query as a whole.
    fn query_bar(
        &self,
        tab: TabId,
        collection: &Collection,
        checked: &Checked,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let compact = self.drawn_class() == LayoutClass::Compact;
        let clear = Button::new("clear-query", tr!("Clear"))
            .kind(Kind::Quiet)
            .height(Height::Compact);
        let clear = match nothing_to_clear(collection) {
            Some(reason) => clear.disabled(reason),
            None => clear.on_click(cx.listener(move |this, _, window, cx| {
                this.clear_query(tab, window, cx);
            })),
        };
        let there = checked.elsewhere.is_some().then(|| {
            Button::new("run-there", tr!("Run in its own tab"))
                .height(Height::Compact)
                .on_click(self.on(read(Reading::RunThere(tab)), cx))
        });
        let run = if collection.is_loading() {
            // It is the same control as the one below, so that the focus stays on it.
            Button::new("run", tr!("Stop"))
                .stops()
                .icon(Icon::X)
                .height(Height::Compact)
                .on_click(self.on(read(Reading::Stop(tab)), cx))
        } else {
            let run = Button::new("run", tr!("Run"))
                .kind(Kind::Primary)
                .height(Height::Compact);
            match checked.refusal() {
                Some(problem) => run.disabled(problem.message.clone()),
                None => run.on_click(self.on(read(Reading::Run(tab)), cx)),
            }
        };
        strip("query-bar", theme)
            .semantics(Role::Toolbar, tr!("Query actions"), States::default())
            .border_b(theme.hairline)
            .child(self.written_ways(tab, collection, cx))
            .child(
                // It gives way to the rest.
                div().flex_1().min_w_0().children(
                    (!compact)
                        .then(|| self.origin_note(tab, collection, theme))
                        .flatten(),
                ),
            )
            .children(
                (!compact)
                    .then(|| self.changed_note(tab, collection, theme))
                    .flatten(),
            )
            .child(self.menu_button(
                "query-menu",
                tr!("Actions for the query"),
                move |this| this.query_offers(tab),
                cx,
            ))
            // In a narrow window they are in the menu.
            .children((!compact).then_some(clear))
            .children((!compact).then(|| self.save_button(tab, collection, checked, cx)))
            .children(there)
            .children(
                (!compact)
                    .then(|| self.unchecked_note(collection, theme))
                    .flatten(),
            )
            .child(run)
    }

    /// The saved query that the written one came from, and whether it differs.
    fn origin_note(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
    ) -> Option<AnyElement> {
        let origin = collection.origin()?;
        let name = inert(&origin.name).0;
        let unsaved = collection.is_unsaved(self.front.firestore.edition_in(tab));
        let said = if unsaved {
            tr!("{name} · unsaved changes", name = name)
        } else {
            name
        };
        let note = say(&said, Type::Caption, theme.colors.text_secondary, theme);
        Some(note.truncate().into_any_element())
    }

    /// Why the written query cannot be saved now.
    fn not_saved(checked: &Checked) -> Option<String> {
        checked.refusal().map(|problem| problem.message.clone())
    }

    /// Saves the query under a name, or its changes under the name it has.
    fn save_button(
        &self,
        tab: TabId,
        collection: &Collection,
        checked: &Checked,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let edition = self.front.firestore.edition_in(tab);
        let has_name = collection.origin().is_some();
        let button = Button::new("save-query", tr!("Save"))
            .icon(Icon::Star)
            .height(Height::Compact);
        let button = if let Some(reason) = Self::not_saved(checked) {
            button.disabled(reason)
        } else if has_name && !collection.is_unsaved(edition) {
            button.disabled(tr!("Nothing changed since it was saved."))
        } else if has_name {
            button
                .tip(tr!("Saves the changes under the name it has"))
                .on_click(self.on(read(Reading::Library(LibraryDeed::SaveChanges(tab))), cx))
        } else {
            button
                .tip(tr!("Keeps the query under a name"))
                .on_click(self.on(
                    read(Reading::Library(LibraryDeed::Name(Naming::Written(tab)))),
                    cx,
                ))
        };
        button.into_any_element()
    }

    /// The query as its parts, as JSON, or what was run before.
    pub(in crate::app::firestore) fn written_ways(
        &self,
        tab: TabId,
        collection: &Collection,
        cx: &mut Context<Self>,
    ) -> Choice {
        let mode = collection.builder.mode();
        let edition = self.front.firestore.edition_in(tab);
        let held = collection.builder.held_in(edition);
        let way = |of: Mode, id: &'static str, name: String| {
            let item = Item::new(id, name);
            match &held {
                Some(reason) if of != mode => item.disabled(reason.clone()),
                _ => item,
            }
        };
        let ways = vec![
            way(Mode::Parts, "parts", tr!("Builder")),
            way(Mode::Json, "json", tr!("JSON")),
            Item::new("runs", tr!("History")),
        ];
        let chosen = if collection.looks.runs {
            2
        } else {
            usize::from(mode == Mode::Json)
        };
        Choice::segments("written-as", tr!("Show the query as"), ways, chosen)
            .compact()
            .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                let written = [Mode::Parts, Mode::Json].get(at).copied();
                if let (Some(mode), Some(collection)) =
                    (written, this.front.firestore.collection_mut(tab))
                    && collection.builder.mode() != mode
                {
                    collection.builder.set_mode(mode, edition);
                }
                this.perform(read(Reading::ShowRuns(tab, written.is_none())), window, cx);
            }))
    }

    /// What can be done with the query as a text.
    fn query_offers(&self, tab: TabId) -> Vec<Offer> {
        let mut offers = self.written_offers(tab);
        let saved = Deed::new(tr!("Saved queries"), Some(Icon::Folder), Vec::new())
            .inner(self.queries_file_offers(None));
        let at = offers
            .iter()
            .rposition(|offer| matches!(offer, Offer::Line));
        offers.insert(at.unwrap_or(offers.len()), saved.into());
        with_keys(offers, &[Does::Copy, Does::Paste], self.is_web())
    }

    /// The same without what is not about this query.
    pub(in crate::app) fn written_offers(&self, tab: TabId) -> Vec<Offer> {
        if self.front.firestore.collection(tab).is_none() {
            return Vec::new();
        }
        let edition = self.front.firestore.edition_in(tab);
        let collection = self.front.firestore.collection(tab);
        let copied = collection.and_then(|collection| collection.builder.copied(edition));
        let copy = match copied {
            Some(text) => copy_made(tr!("Copy the query as JSON"), Icon::Copy, move |_| {
                Some(text.clone())
            }),
            None => Deed::new(tr!("Copy the query as JSON"), Some(Icon::Copy), Vec::new())
                .unless(Some(tr!("Finish the parts that are marked first."))),
        };
        let copy = copy.doing(Does::Copy);
        let web = self.is_web();
        let paste = Deed::does(tr!("Paste a query"), None, move |this, window, cx| {
            if web {
                // A page reads the clipboard only when the user pastes with the keys.
                if let Some(pane) = this.pane(tab) {
                    window.focus(&pane.written.clone(), cx);
                }
                let keys = keys::shown(shortcuts::PASTE);
                let said = tr!("Press {keys} to paste the query here.", keys = keys);
                this.say_briefly(said, window, cx);
                return;
            }
            let text = clipboard::read(cx).unwrap_or_default();
            this.paste_query(tab, &text, window, cx);
        })
        .doing(Does::Paste);
        let checked = collection.map(|it| it.builder.checked(edition));
        let mut offers = vec![copy.into(), paste.into()];
        offers.extend(self.file_offers(tab));
        offers.push(Offer::Line);
        let reason = checked.and_then(|checked| Self::not_saved(&checked));
        if let Some(origin) = collection.and_then(Collection::origin) {
            let same = collection.is_some_and(|it| !it.is_unsaved(edition));
            offers.push(
                Deed::new(
                    tr!("Save the changes to {name}", name = inert(&origin.name).0),
                    Some(Icon::Star),
                    vec![read(Reading::Library(LibraryDeed::SaveChanges(tab)))],
                )
                .unless(reason.clone())
                .unless(same.then(|| tr!("Nothing changed since it was saved.")))
                .into(),
            );
        }
        offers.extend(self.save_now_offer(tab).map(Offer::from));
        offers.push(
            Deed::new(
                tr!("Save as a new query"),
                Some(Icon::Plus),
                vec![read(Reading::Library(LibraryDeed::Name(Naming::Written(
                    tab,
                ))))],
            )
            .unless(reason)
            .into(),
        );
        offers.push(Offer::Line);
        offers.extend(self.targets_offer(tab));
        if self.class_in(tab) == LayoutClass::Compact {
            let clear = Deed::does(tr!("Clear the query"), None, move |this, window, cx| {
                this.clear_query(tab, window, cx);
            });
            offers.push(clear.unless(collection.and_then(nothing_to_clear)).into());
        }
        offers
    }

    /// The query of `tab` to a file, and one from a file (FS-214).
    pub(in crate::app) fn file_offers(&self, tab: TabId) -> Vec<Offer> {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return Vec::new();
        };
        let edition = self.front.firestore.edition_in(tab);
        let whole = collection.builder.checked(edition).query.is_some();
        let no_files = self.front.files.is_none();
        let no_files = || no_files.then(|| tr!("Files cannot be chosen here."));
        vec![
            Deed::new(
                tr!("Save the query to a file…"),
                Some(Icon::FileText),
                vec![read(Reading::SaveFile(tab))],
            )
            .unless((!whole).then(|| tr!("Finish the parts that are marked first.")))
            .unless(no_files())
            .into(),
            Deed::new(
                tr!("Open a query from a file…"),
                None,
                vec![read(Reading::OpenFile)],
            )
            .unless(no_files())
            .into(),
        ]
    }

    /// Running the query that is written in `tab` on several targets (FS-211).
    pub(in crate::app) fn targets_offer(&self, tab: TabId) -> Option<Offer> {
        let collection = self.front.firestore.collection(tab)?;
        let edition = self.front.firestore.edition_in(tab);
        let ready = collection.builder.checked(edition).runnable().is_some();
        Some(
            Deed::new(
                tr!("Run on several targets…"),
                Some(Icon::Rows2),
                vec![read(Reading::ChooseTargets(tab))],
            )
            .unless((!ready).then(|| tr!("Finish the parts that are marked first.")))
            .into(),
        )
    }

    fn paste_query(&mut self, tab: TabId, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.paste_query(text);
        }
        self.settle(window, cx);
    }

    fn clear_query(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(collection) = self.front.firestore.collection_mut(tab) {
            collection.clear_query();
        }
        self.settle(window, cx);
        // What had the focus may be gone.
        if let Some(bar) = self.pane(tab).map(|pane| pane.written.clone()) {
            window.focus(&bar, cx);
        }
    }

    /// A part of the query with its name, beside it or in a narrow window above it.
    fn row(&self, name: &str, content: impl IntoElement, theme: &Theme) -> AnyElement {
        let stacked = self.drawn_class() == LayoutClass::Compact;
        div()
            .w_full()
            .flex()
            .map(|el| {
                if stacked {
                    el.flex_col().gap(theme.space.xxs)
                } else {
                    el.items_start().gap(theme.space.s)
                }
            })
            .child(
                div()
                    .flex_none()
                    .w(px(theme.widths.query.label))
                    .when(!stacked, |el| el.h(theme.control_compact))
                    .flex()
                    .items_center()
                    .child(say(name, Type::Caption, theme.colors.text_secondary, theme)),
            )
            .child(
                div()
                    .min_w_0()
                    .map(|el| if stacked { el.w_full() } else { el.flex_1() })
                    .child(content),
            )
            .into_any_element()
    }

    fn source_row(
        &self,
        drawn: &Drawn<'_>,
        collection: &Collection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (theme, tab) = (drawn.theme, drawn.tab);
        let all = drawn.form.all_named;
        let id = inert(collection.spot().id()).0;
        let toggle = Toggle::checkbox(
            "all-named",
            tr!("Every collection named {id}", id = id),
            all,
        )
        .on_change(cx.processor(move |this: &mut Self, on: bool, window, cx| {
            this.change_query(tab, |form| form.all_named = on, window, cx);
        }));
        let below = drawn
            .inputs
            .text(Text::Parent)
            .filter(|_| all)
            .map(|field| {
                div()
                    .flex()
                    .items_start()
                    .gap(theme.space.s)
                    .child(
                        div()
                            .h(theme.control_compact)
                            .flex()
                            .items_center()
                            .child(say(
                                &tr!("below"),
                                Type::Caption,
                                theme.colors.text_secondary,
                                theme,
                            )),
                    )
                    .child(div().w(px(theme.widths.query.path[1])).child(field))
            });
        let content = div()
            .flex()
            .flex_wrap()
            .items_center()
            .min_h(theme.control_compact)
            .gap(theme.space.m)
            .child(toggle)
            .children(below)
            .children(drawn.said(At::Source, |_| false));
        self.row(&tr!("From"), content, theme)
    }

    fn one_more(
        id: &'static str,
        label: String,
        theme: &Theme,
        add: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .h(theme.control_compact)
            .child(
                Button::new(id, label)
                    .icon(Icon::Plus)
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .on_click(cx.listener(move |this, _, window, cx| add(this, window, cx))),
            )
            .into_any_element()
    }

    fn conditions_of(
        &self,
        drawn: &Drawn<'_>,
        group: &Group,
        outermost: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (theme, which, id) = (drawn.theme, drawn.which, group.id);
        let c = theme.colors;
        let items = vec![
            Item::new("and", tr!("All of these")),
            Item::new("or", tr!("Any of these")),
        ];
        let joined = (!outermost || group.nodes.len() > 1).then(|| {
            let choice = Choice::segments(
                ("joined", id),
                tr!("The conditions match when"),
                items,
                usize::from(group.op == GroupOperator::Or),
            )
            .compact()
            .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                let op = if at == 0 {
                    GroupOperator::And
                } else {
                    GroupOperator::Or
                };
                this.change_query(which, |form| form.set_group(id, op), window, cx);
            }));
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(theme.space.xs)
                .child(choice)
                .child(div().flex_1())
                .when(!outermost, |el| el.children(self.ends(drawn, id, true, cx)))
        });
        let nodes = group.nodes.iter().map(|node| match node {
            Node::Condition(condition) => self.condition_row(drawn, condition, cx),
            Node::Group(inner) => self.conditions_of(drawn, inner, false, cx),
        });
        let nodes: Vec<AnyElement> = nodes.collect();
        let adds = div()
            .flex()
            .gap(theme.space.xs)
            .child(Self::one_more(
                "add-condition",
                tr!("Add condition"),
                theme,
                move |this, window, cx| {
                    this.change_parts(which, |form| form.add_condition(id), window, cx);
                },
                cx,
            ))
            .child(Self::one_more(
                "add-group",
                tr!("Add group"),
                theme,
                move |this, window, cx| {
                    this.change_parts(which, |form| form.add_group(id), window, cx);
                },
                cx,
            ));
        div()
            .id(("group", id))
            .semantics(
                Role::Group,
                if outermost {
                    tr!("Conditions")
                } else {
                    tr!("Group of conditions")
                },
                States::default(),
            )
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .when(!outermost, |el| {
                el.pl(theme.space.s)
                    .border_l(theme.mark)
                    .border_color(c.border_strong)
            })
            .children(joined)
            .children(nodes)
            .children(drawn.said(At::Group(id), |_| false))
            .child(adds)
            .into_any_element()
    }

    /// The buttons at the end of a condition or a group: moving it, and taking it out.
    fn ends(
        &self,
        drawn: &Drawn<'_>,
        id: PartId,
        group: bool,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        let which = drawn.which;
        let (menu, remove) = if group {
            (tr!("Move the group"), tr!("Remove the group"))
        } else {
            (tr!("Move the condition"), tr!("Remove the condition"))
        };
        [
            self.menu_button(
                ("move", id),
                menu,
                move |this| this.move_offers(which, id, group),
                cx,
            )
            .into_any_element(),
            Button::icon_only(("remove", id), Icon::X, remove)
                .repeats()
                .height(Height::Compact)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_parts(which, |form| form.remove(id), window, cx);
                }))
                .into_any_element(),
        ]
    }

    fn move_offers(&self, which: Which, id: PartId, group: bool) -> Vec<Offer> {
        let builder = self.written(which);
        let place = builder.and_then(|builder| builder.form().place_of(id));
        let Some(place) = place else {
            return Vec::new();
        };
        let deed = |label: String, icon, there: bool, how: fn(&mut Form, PartId)| {
            Deed::does(label, icon, move |this, window, cx| {
                this.change_parts(
                    which,
                    |form| {
                        how(form, id);
                        (!group).then_some(id)
                    },
                    window,
                    cx,
                );
            })
            .unless((!there).then(|| tr!("There is no such place.")))
        };
        let mut offers: Vec<Offer> = vec![
            deed(
                tr!("Move up"),
                Some(Icon::ArrowUp),
                place.at > 0,
                |form, id| {
                    form.shift(id, true);
                },
            )
            .into(),
            deed(
                tr!("Move down"),
                Some(Icon::ArrowDown),
                place.at.saturating_add(1) < place.of,
                |form, id| form.shift(id, false),
            )
            .into(),
            Offer::Line,
            deed(tr!("Put in a group"), None, true, |form, id| {
                form.wrap(id);
            })
            .into(),
            deed(
                tr!("Move into the group above"),
                None,
                place.after_group,
                Form::move_in,
            )
            .into(),
            deed(
                tr!("Move out of its group"),
                None,
                place.depth > 0,
                Form::move_out,
            )
            .into(),
        ];
        if group {
            offers.push(deed(tr!("Dissolve the group"), None, true, Form::unwrap_group).into());
        }
        offers.extend(self.asking_offers(which, id));
        offers
    }

    fn condition_row(
        &self,
        drawn: &Drawn<'_>,
        condition: &ConditionForm,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (theme, id) = (drawn.theme, condition.id);
        let sizes = theme.widths.query;
        let number = drawn
            .form
            .conditions()
            .iter()
            .position(|it| it.id == id)
            .unwrap_or(0)
            .saturating_add(1);
        let controls = drawn.inputs.conditions.get(&id);
        let list = condition.operator.takes_list();
        let asks = matches!(condition.compared, Compared::Asked { .. });
        let is_range = condition.operator == Operator::Between;
        let inner = controls.map(|controls| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_start()
                .gap(theme.space.xs)
                .child(
                    div()
                        .flex_grow_1()
                        .flex_basis(px(sizes.path[0]))
                        .min_w_0()
                        .max_w(px(sizes.path[1]))
                        .child(controls.field.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(sizes.operator))
                        .child(controls.operator.clone()),
                )
                .children(controls.asked.as_ref().map(|asked| {
                    div()
                        .flex_grow_1()
                        .flex_basis(px(sizes.path[1]))
                        .min_w_0()
                        .child(self.asked_controls(drawn, id, condition, asked, cx))
                }))
                .children(controls.value.clone().map(|value| {
                    div()
                        .flex_grow_1()
                        .flex_basis(px(sizes.path[1]))
                        // Each end of a range keeps its text beside its type.
                        .when(is_range, |el| {
                            el.flex_basis(px(sizes.path[0] + sizes.path[1]))
                        })
                        .min_w_0()
                        .when(!list, |el| el.max_w(px(sizes.value)))
                        .child(value)
                }))
                .children(controls.until.as_ref().map(|until| {
                    div()
                        .id(("until", id))
                        .semantics(Role::Group, tr!("Up to"), States::default())
                        .flex_grow_1()
                        // The word before it does not push its text under its type.
                        .flex_basis(px(sizes.path[0] + sizes.path[1]))
                        .min_w_0()
                        .max_w(px(sizes.value))
                        .flex()
                        .items_start()
                        .gap(theme.space.xs)
                        .child(
                            div()
                                .h(theme.control_compact)
                                .flex()
                                .items_center()
                                .child(say(
                                    &tr!("and"),
                                    Type::Caption,
                                    theme.colors.text_secondary,
                                    theme,
                                )),
                        )
                        .child(div().flex_1().min_w_0().child(until.value.clone()))
                }))
        });
        let own = condition.compared.draft();
        let builder = self.written(drawn.which);
        let edition = self.front.firestore.edition_in(drawn.tab);
        // The editor says at its place why a value cannot be read.
        let said_there = !condition.is_on_id()
            && builder.is_some_and(|it| {
                let until = is_range.then_some(&condition.until);
                let mut ends = own.into_iter().chain(until);
                ends.any(|own| own.value(it.this(), edition).is_err())
            });
        let said = drawn.said(At::Field(id), |_| false).into_iter().chain(
            drawn.said(At::Value(id), |problem| {
                said_there && problem.severity == Severity::Wrong
            }),
        );
        let said: Vec<AnyElement> = said.collect();
        div()
            .id(("condition", id))
            .semantics(
                Role::Group,
                tr!("Condition {number}", number = number.to_string()),
                States::default(),
            )
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xxs)
            .child(
                div()
                    .w_full()
                    .when(!list && !asks && !is_range, |el| {
                        // The buttons stay beside the value.
                        el.max_w(px(sizes.path[1] + sizes.operator + sizes.value))
                    })
                    .flex()
                    .items_start()
                    .gap(theme.space.xs)
                    .children(inner)
                    .children(self.ends(drawn, id, false, cx)),
            )
            .when(!said.is_empty(), |el| {
                el.child(div().flex().flex_wrap().gap(theme.space.s).children(said))
            })
            .relative()
            .child(whole())
            .into_any_element()
    }

    fn orders_row(&self, drawn: &Drawn<'_>, cx: &mut Context<Self>) -> AnyElement {
        let (theme, tab) = (drawn.theme, drawn.tab);
        let count = drawn.form.orders.len();
        let rows = drawn
            .form
            .orders
            .iter()
            .enumerate()
            .map(|(at, order)| self.order_row(drawn, order, at, count, cx));
        let rows: Vec<AnyElement> = rows.collect();
        let content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .children(rows)
            .child(div().flex().child(Self::one_more(
                "add-order",
                tr!("Add order"),
                theme,
                move |this, window, cx| {
                    this.change_parts(tab, |form| Some(form.add_order()), window, cx);
                },
                cx,
            )));
        self.row(&tr!("Order by"), content, theme)
    }

    fn order_row(
        &self,
        drawn: &Drawn<'_>,
        order: &OrderForm,
        at: usize,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (theme, tab, id) = (drawn.theme, drawn.tab, order.field.id);
        let sizes = theme.widths.query;
        let number = at.saturating_add(1).to_string();
        let ways = Choice::segments(
            ("direction", id),
            tr!("Direction"),
            vec![
                Item::new("ascending", tr!("Ascending")),
                Item::new("descending", tr!("Descending")),
            ],
            usize::from(order.direction == Direction::Descending),
        )
        .compact()
        .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
            let direction = if at == 0 {
                Direction::Ascending
            } else {
                Direction::Descending
            };
            this.change_query(tab, |form| form.set_direction(id, direction), window, cx);
        }));
        let shift = |name: &'static str, icon, label: String, there: bool, up: bool| {
            let button = Button::icon_only((name, id), icon, label).height(Height::Compact);
            if there {
                button.on_click(cx.listener(move |this, _, window, cx| {
                    this.change_query(tab, |form| form.shift_order(id, up), window, cx);
                }))
            } else {
                button.disabled(tr!("There is no such place."))
            }
        };
        let moves = (count > 1).then(|| {
            [
                shift("up", Icon::ArrowUp, tr!("Order earlier"), at > 0, true),
                shift(
                    "down",
                    Icon::ArrowDown,
                    tr!("Order later"),
                    at.saturating_add(1) < count,
                    false,
                ),
            ]
        });
        let field = drawn.inputs.paths.get(&id).map(|path| path.field.clone());
        div()
            .id(("order", id))
            .semantics(
                Role::Group,
                tr!("Order {number}", number = number),
                States::default(),
            )
            .w_full()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(theme.space.xs)
            .child(
                div()
                    .flex_1()
                    .min_w(px(sizes.path[0]))
                    .max_w(px(sizes.path[1]))
                    .children(field),
            )
            .child(ways)
            .children(moves.into_iter().flatten())
            .child(
                Button::icon_only(("remove", id), Icon::X, tr!("Remove the order"))
                    .repeats()
                    .height(Height::Compact)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change_parts(tab, |form| form.remove_field(id), window, cx);
                    })),
            )
            .children(drawn.said(At::Field(id), |_| false))
            .into_any_element()
    }

    /// Where the documents start and end: a value of each order, or of the first ones (FS-207).
    fn cursors_row(
        &self,
        drawn: &Drawn<'_>,
        collection: &Collection,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (theme, tab, form) = (drawn.theme, drawn.tab, drawn.form);
        let held = [&form.start_at, &form.end_at];
        if form.orders.is_empty() && !form.cursors_cut() && held.iter().all(|it| it.is_none()) {
            return None;
        }
        let add = |id: &'static str, end: bool, label: String, cx: &mut Context<Self>| {
            Self::one_more(
                id,
                label,
                theme,
                move |this, window, cx| this.add_cursor_value(tab, end, window, cx),
                cx,
            )
        };
        let (mut rows, mut more) = (Vec::new(), Vec::new());
        for (end, cursor) in [(false, &form.start_at), (true, &form.end_at)] {
            if let Some(cursor) = cursor {
                rows.push(self.cursor_row(drawn, collection, cursor, end, cx));
            } else if !form.orders.is_empty() {
                more.push(if end {
                    add("add-end", end, tr!("Add an end"), cx)
                } else {
                    add("add-start", end, tr!("Add a start"), cx)
                });
            }
        }
        let cut = form.cursors_cut().then(|| {
            let words = tr!("The order was changed: values of the start or the end were removed.");
            say(&words, Type::Caption, theme.colors.text_secondary, theme)
        });
        let content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .children(rows)
            .when(!more.is_empty(), |el| {
                el.child(div().flex().flex_wrap().gap(theme.space.s).children(more))
            })
            .children(cut);
        Some(self.row(&tr!("Range"), content, theme))
    }

    /// Adds a value for the next order, of the type that its field has in the loaded documents.
    fn add_cursor_value(
        &mut self,
        tab: TabId,
        end: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return;
        };
        let form = collection.builder.form();
        let cursor = if end { &form.end_at } else { &form.start_at };
        let held = cursor.as_ref().map_or(0, |cursor| cursor.values.len());
        let path = form
            .orders
            .get(held)
            .map(|it| it.field.text.trim().to_owned());
        let known = collection.known_fields();
        let known = known
            .iter()
            .find(|field| Some(&field.path) == path.as_ref());
        let kind = known.and_then(|field| field.kind);
        let this = collection.this().clone();
        let how = |form: &mut Form| form.add_cursor_value(end, kind, &this);
        self.change_parts(tab, how, window, cx);
    }

    fn cursor_row(
        &self,
        drawn: &Drawn<'_>,
        collection: &Collection,
        cursor: &CursorForm,
        end: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (theme, tab, form) = (drawn.theme, drawn.tab, drawn.form);
        let c = theme.colors;
        let sizes = theme.widths.query;
        let (id, title, before, after) = if end {
            ("end", tr!("End"), tr!("Ends before"), tr!("Ends at"))
        } else {
            ("start", tr!("Start"), tr!("Starts at"), tr!("Starts after"))
        };
        let ways = Choice::segments(
            (id, 0_u64),
            title.clone(),
            vec![Item::new("before", before), Item::new("after", after)],
            usize::from(!cursor.before),
        )
        .compact()
        .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
            this.change_query(tab, |form| form.set_before(end, at == 0), window, cx);
        }));
        let mut values = Vec::with_capacity(cursor.values.len());
        for (at, value) in cursor.values.iter().enumerate() {
            let order = form.orders.get(at).map(|order| order.field.text.trim());
            let of = order.filter(|text| !text.is_empty()).map_or_else(
                || tr!("Order {number}", number = at.saturating_add(1).to_string()),
                |text| inert(text).0,
            );
            let entered = drawn.inputs.cursors.get(&value.id);
            let shown = match (&value.compared, entered) {
                (Compared::Asked { name }, _) => {
                    let text = format!("${}", inert(name).0);
                    say(&text, Type::Body, c.text, theme).into_any_element()
                }
                (_, Some(entered)) => entered.value.clone().into_any_element(),
                _ => continue,
            };
            let builder = &collection.builder;
            let edition = self.front.firestore.edition_in(tab);
            let own = value.compared.draft();
            // The editor says at its place why a value cannot be read.
            let on_id = order.is_some_and(is_name);
            let said_there =
                !on_id && own.is_some_and(|own| own.value(builder.this(), edition).is_err());
            let said = drawn.said(At::Value(value.id), |problem| {
                said_there && problem.severity == Severity::Wrong
            });
            values.push(
                div()
                    .id(("cursor", value.id))
                    .semantics(Role::Group, of.clone(), States::default())
                    .flex_grow_1()
                    .flex_basis(px(sizes.path[1]))
                    .min_w_0()
                    .max_w(px(sizes.value))
                    .flex()
                    .flex_col()
                    .gap(theme.space.xxs)
                    .child(say(&of, Type::Caption, c.text_secondary, theme))
                    .child(shown)
                    .children(said),
            );
        }
        let one_more = (cursor.values.len() < form.orders.len()).then(|| {
            Self::one_more(
                if end { "more-end" } else { "more-start" },
                tr!("Value of the next order"),
                theme,
                move |this, window, cx| this.add_cursor_value(tab, end, window, cx),
                cx,
            )
        });
        let fewer = (cursor.values.len() > 1).then(|| {
            Button::icon_only(
                if end { "fewer-end" } else { "fewer-start" },
                Icon::Minus,
                tr!("Remove the last value"),
            )
            // The last one is another value each time.
            .about(u64::try_from(cursor.values.len()).unwrap_or(u64::MAX))
            .repeats()
            .height(Height::Compact)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change_parts(tab, |form| form.drop_cursor_value(end), window, cx);
            }))
        });
        let (remove, label) = if end {
            ("remove-end", tr!("Remove the end"))
        } else {
            ("remove-start", tr!("Remove the start"))
        };
        let remove = Button::icon_only(remove, Icon::X, label)
            .height(Height::Compact)
            .on_click(cx.listener(move |this, _, window, cx| {
                let how = |form: &mut Form| {
                    form.remove_cursor(end);
                    None
                };
                this.change_parts(tab, how, window, cx);
            }));
        div()
            .id(id)
            .semantics(Role::Group, title, States::default())
            .w_full()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(theme.space.xs)
            .child(ways)
            .children(values)
            .children(one_more)
            .children(fewer)
            .child(remove)
            .into_any_element()
    }

    fn limits_row(&self, drawn: &Drawn<'_>) -> AnyElement {
        let theme = drawn.theme;
        let number = |text| {
            div()
                .w(px(theme.widths.query.number))
                .children(drawn.inputs.text(text))
        };
        let skip = div()
            .h(theme.control_compact)
            .flex()
            .items_center()
            .child(say(
                &tr!("Skip"),
                Type::Caption,
                theme.colors.text_secondary,
                theme,
            ));
        let content = div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(theme.space.s)
            .child(number(Text::Limit))
            .child(skip)
            .child(number(Text::Offset))
            .children(drawn.said(At::Limit, |_| false))
            .children(drawn.said(At::Offset, |_| false))
            .into_any_element();
        self.row(&tr!("Limit"), content, theme)
    }

    fn fields_row(&self, drawn: &Drawn<'_>, cx: &mut Context<Self>) -> AnyElement {
        let (theme, tab) = (drawn.theme, drawn.tab);
        let rows = drawn.form.fields.iter().map(|field| {
            let id = field.id;
            let input = drawn.inputs.paths.get(&id).map(|path| path.field.clone());
            div()
                .id(("returned", id))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .child(div().w(px(theme.widths.query.path[0])).children(input))
                        .child(
                            Button::icon_only(
                                ("remove", id),
                                Icon::X,
                                tr!("Return this field no more"),
                            )
                            .repeats()
                            .height(Height::Compact)
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.change_parts(
                                        tab,
                                        |form| form.remove_field(id),
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        ),
                )
                .children(drawn.said(At::Field(id), |_| false))
        });
        let rows: Vec<_> = rows.collect();
        let none = rows.is_empty();
        let content = div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(theme.space.xs)
            .children(rows)
            .child(Self::one_more(
                "add-field",
                tr!("Add field"),
                theme,
                move |this, window, cx| {
                    this.change_parts(tab, |form| Some(form.add_field()), window, cx);
                },
                cx,
            ))
            .when(none, |el| {
                el.child(
                    div()
                        .h(theme.control_compact)
                        .flex()
                        .items_center()
                        .child(say(
                            &tr!("All fields"),
                            Type::Caption,
                            theme.colors.text_muted,
                            theme,
                        )),
                )
            });
        self.row(&tr!("Return"), content, theme)
    }
}

fn nothing_to_clear(collection: &Collection) -> Option<String> {
    let builder = &collection.builder;
    (builder.mode() == Mode::Parts && builder.form().is_plain()).then(|| tr!("The query is empty."))
}
