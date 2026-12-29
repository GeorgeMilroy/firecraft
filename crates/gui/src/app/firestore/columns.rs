//! The columns of a table: the chooser, what a header's menu offers for its column, and the
//! layout that both change (UX-101, UX-205). The layout is kept by
//! `firecraft_ui_core::app::front::firestore::columns`.

use firecraft_i18n::tr;
use firecraft_model::firestore::FieldPath;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::{Column, Laid};
use firecraft_ui_core::app::front::firestore::columns::Arrange;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::data_views::rows::path_error;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::tokens::data::{COLUMNS_LISTED, COLUMNS_SEARCHED};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, Focusable as _, KeyDownEvent, Point, Role,
    ScrollHandle, Subscription, Window, anchored, deferred, div, px,
};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::super::parts::{caption, id_of, say};
use super::panes::Way;
use crate::components::button::{Button, Height, Kind};
use crate::components::field::{self, Breaks, TextField};
use crate::components::popup::{self, Opener, list_height, panel, walk};
use crate::components::scroll::ScrollArea;
use crate::components::tag::Tone;
use crate::components::toast::Toast;
use crate::components::toggle::Toggle;
use crate::icons::{DataIcon, Draw as _, Icon};
use crate::keys::{FocusNext, FocusPrevious};
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// The column chooser while it is open.
pub(in crate::app) struct Open {
    tab: TabId,
    /// The collection whose columns they are, in that tab.
    of: Option<Spot>,
    /// The panel as a whole, inside of which the focus stays.
    place: FocusHandle,
    opener: Opener,
    /// Finds columns by their names, where there are many.
    search: Option<Entity<TextField>>,
    /// The path of a field that is to have a column (UX-200).
    path: Entity<TextField>,
    scroll: ScrollHandle,
    _events: Vec<Subscription>,
}

/// What [`AppView::sheet`] is of.
pub(super) struct Sheet<'a> {
    /// Of the dialog, and of what lies around it.
    pub ids: [&'static str; 2],
    pub title: &'a str,
    pub place: &'a FocusHandle,
    pub shut: fn(&mut AppView, &mut Window, &mut Context<AppView>),
}

impl AppView {
    /// The column named `name` in the table of `tab`.
    pub(super) fn column_key(&self, tab: TabId, name: &str) -> Option<ColumnKey> {
        let laid = self.front.firestore.laid_in_use(tab)?;
        let mut columns = laid.columns().iter();
        let column = columns.find(|column| column.name() == name)?;
        Some(column.key.clone())
    }

    /// Does `how` to the column named `name`.
    pub(super) fn arrange(
        &mut self,
        tab: TabId,
        name: &str,
        how: impl FnOnce(ColumnKey) -> Arrange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.column_key(tab, name) {
            let action = Action::Firestore(Reading::Arrange(tab, self.arranged_in(tab), how(key)));
            self.perform(action, window, cx);
        }
    }

    /// Says something that is over once it is read.
    pub(in crate::app) fn say_briefly(
        &self,
        text: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let toast = Toast::new(Tone::Info, text);
        let toasts = &self.held.toasts;
        toasts.update(cx, |toasts, cx| toasts.show(toast, window, cx));
    }

    /// What a copy of whole rows leaves out; none while no column is hidden.
    pub(super) fn hidden_from_copy(&self, tab: TabId) -> Option<String> {
        let hidden = self.front.firestore.laid_in_use(tab)?.hidden_columns();
        (hidden > 0).then(|| {
            tr!(
                one: "The copy is without the {count} column that is hidden.",
                other: "The copy is without the {count} columns that are hidden.",
                count = hidden
            )
        })
    }

    // ----- the header's menu --------------------------------------------------------------------

    /// What the menu of a header offers for the condition on its column, in the table of a
    /// collection, and for the place of the column.
    pub(super) fn layout_offers(&self, tab: TabId, column: &str) -> Vec<Offer> {
        let laid = self.front.firestore.laid_in_use(tab);
        let Some((laid, key)) = laid.zip(self.column_key(tab, column)) else {
            return Vec::new();
        };
        let of = self.arranged_in(tab);
        let key = &key;
        let does = |label: String, icon, how: Arrange| {
            let reading = Reading::Arrange(tab, of.clone(), how);
            Deed::new(label, icon, vec![Action::Firestore(reading)])
        };
        let step = |left: bool| {
            let beside = laid.neighbour(key, left);
            let (label, icon) = if left {
                (tr!("Move left"), Icon::ChevronLeft)
            } else {
                (tr!("Move right"), Icon::ChevronRight)
            };
            let why = || {
                if laid.is_pinned(key) {
                    tr!("No pinned column is on that side.")
                } else {
                    tr!("No column that is not pinned is on that side.")
                }
            };
            does(label, Some(icon), Arrange::Step(key.clone(), left))
                .unless(beside.is_none().then(why))
        };
        let pinned = laid.is_pinned(key);
        let pin = if pinned {
            tr!("Unpin")
        } else {
            tr!("Pin to the left edge")
        };
        let maps = Self::map_offers(laid, key).into_iter();
        let maps = maps.map(|(label, how)| does(label, Some(Icon::Braces), how));
        let maps: Vec<Offer> = maps.map(Offer::from).collect();
        let is_id = *key == ColumnKey::Id;
        let hide = does(
            tr!("Hide the column"),
            Some(Icon::EyeOff),
            Arrange::Hide(key.clone(), true),
        )
        .unless(is_id.then(|| tr!("It tells the documents apart, so it stays.")));
        let mut offers = self.filter_offer(tab, key);
        offers.extend([
            step(true).into(),
            step(false).into(),
            does(pin, Some(Icon::Pin), Arrange::Pin(key.clone(), !pinned)).into(),
        ]);
        if laid.width_of(key).is_some() {
            let fit = Arrange::Width(key.clone(), None);
            offers.push(does(tr!("Automatic width"), None, fit).into());
        }
        offers.push(hide.into());
        if laid.is_added(key) {
            let remove = Arrange::Remove(key.clone());
            let remove = does(tr!("Remove the column"), Some(Icon::X), remove);
            offers.push(remove.unless(laid.why_not_removed(key)).into());
        }
        if !maps.is_empty() {
            offers.push(Offer::Line);
            offers.extend(maps);
        }
        offers.push(Offer::Line);
        offers.push(self.chooser_offer(tab, false));
        offers
    }

    /// Adds a condition on the column `key` to the query of a collection, between two lines.
    fn filter_offer(&self, tab: TabId, key: &ColumnKey) -> Vec<Offer> {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return Vec::new();
        };
        // The query is of the documents of the tab.
        if self.arranged_in(tab).as_ref() != Some(collection.spot()) {
            return vec![Offer::Line];
        }
        let edition = self.front.firestore.edition_in(tab);
        let filtered = key.clone();
        let filter = Deed::does(
            tr!("Filter by this column"),
            Some(Icon::Search),
            move |this, window, cx| {
                let edition = this.front.firestore.edition_in(tab);
                if let Some(collection) = this.front.firestore.collection_mut(tab) {
                    // Refused only as the menu said already.
                    let _ = collection.filter_by(&filtered, edition);
                }
                this.settle(window, cx);
            },
        )
        .note(tr!(
            "Adds a condition to the query. It counts once you run the query."
        ))
        .unless(collection.why_not_filtered(key, edition));
        vec![Offer::Line, filter.into(), Offer::Line]
    }

    /// How the maps of the column `key`, or of the one around it, can be shown (UX-106).
    fn map_offers(laid: Laid<'_>, key: &ColumnKey) -> Vec<(String, Arrange)> {
        let mut offers = Vec::new();
        if laid.is_split(key) {
            let how = Arrange::Split(key.clone(), false);
            offers.push((tr!("Show its maps in one cell"), how));
        } else if laid.why_not_split(key).is_none() {
            let how = Arrange::Split(key.clone(), true);
            offers.push((tr!("Split into a column for each field"), how));
        }
        if let Some(around) = laid.split_around(key) {
            let label = tr!("Show {column} as one column", column = around.format());
            let how = Arrange::Split(ColumnKey::Field(around), false);
            offers.push((label, how));
        }
        if !offers.is_empty() && laid.is_any_split() {
            offers.push((tr!("Show every map as one column"), Arrange::UnsplitAll));
        }
        offers
    }

    // ----- the chooser --------------------------------------------------------------------------

    /// The collection of the panel in use, whose columns are chosen, where it is not the one of
    /// `tab`.
    fn columns_of(&self, tab: TabId) -> Option<String> {
        self.arranged_in(tab)?;
        self.collection_in_use(tab)?.1
    }

    /// Without a column there is nothing to choose: `unread` when no document was read.
    pub(super) fn chooser_offer(&self, tab: TabId, unread: bool) -> Offer {
        Deed::does(
            match self.columns_of(tab) {
                Some(name) => tr!("Columns of {collection}…", collection = name),
                None => tr!("Columns…"),
            },
            Some(Icon::Columns2),
            |this, window, cx| {
                this.open_chooser(window, cx);
            },
        )
        .unless(unread.then(|| tr!("No document is loaded.")))
        .into()
    }

    /// What the chooser is called, which is of the panel in use.
    fn chooser_name(&self, tab: TabId) -> String {
        match self.columns_of(tab) {
            Some(name) => tr!("Columns of {collection}", collection = name),
            None => tr!("Columns"),
        }
    }

    /// Opens the chooser for the columns `laid`: none where the panel in use shows no table.
    pub(super) fn columns_button(
        &self,
        tab: TabId,
        laid: Option<Laid<'_>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = Button::new("columns", self.chooser_name(tab))
            .shown(tr!("Columns"))
            .icon(Icon::Columns2)
            .height(Height::Compact)
            .expanded(self.chooser.is_some());
        let Some(laid) = laid else {
            let (listed, empty) = match self.current_way(tab) {
                Some(Way::Panel(level)) => {
                    (self.listed_in(tab, level), self.why_no_table(tab, level))
                }
                _ => (None, None),
            };
            return button
                .disabled(match empty {
                    Some(why) => why,
                    None if listed.is_some() => {
                        tr!("View the panel as a table to choose its columns.")
                    }
                    None => tr!("Only a panel of documents has columns."),
                })
                .into_any_element();
        };
        if laid.columns().is_empty() {
            return button
                .disabled(tr!("No document is loaded."))
                .into_any_element();
        }
        button
            .tip(tr!("Shows, hides and orders the columns"))
            .on_click(cx.listener(|this, _, window, cx| this.open_chooser(window, cx)))
            .into_any_element()
    }

    /// The tab in front with the columns of its table, when it has one.
    pub(super) fn table_in_front(&self) -> Option<(TabId, Laid<'_>)> {
        let tab = self.tab_in_front()?;
        Some((tab, self.front.firestore.laid(tab)?))
    }

    /// The collection whose table is in use in `tab`: that of the tab, or of the panel in use while
    /// it shows its documents as a table. None in another view.
    pub(super) fn arranged_in(&self, tab: TabId) -> Option<Spot> {
        self.table_place(tab, self.current_way(tab)?)
    }

    /// The same with its columns, in the tab in front, for the column chooser.
    fn chosen_from(&self) -> Option<(TabId, Option<Spot>, Laid<'_>)> {
        let tab = self.tab_in_front()?;
        let of = self.arranged_in(tab);
        if of.is_none() && self.front.firestore.collection(tab).is_some() {
            return None;
        }
        Some((tab, of, self.front.firestore.laid_in_use(tab)?))
    }

    /// Where a change of the layout is kept.
    pub(super) fn layout_note(laid: Laid<'_>) -> String {
        match laid.saved_view() {
            Some(name) => tr!(
                "Kept in this tab, which shows the saved view {name}.",
                name = inert(name).0
            ),
            None if laid.is_of_several() => {
                tr!("Kept in this tab: its targets are of several collection paths.")
            }
            None => tr!("Remembered for this collection path, in every database."),
        }
    }

    fn open_chooser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, of, laid)) = self.chosen_from() else {
            return;
        };
        let count = laid.columns().len();
        if self.is_covered() {
            return;
        }
        let opener = Opener::remember(window, cx);
        let place = cx.focus_handle();
        let search = (count > COLUMNS_SEARCHED).then(|| {
            cx.new(|cx| {
                TextField::new(tr!("Find a column"), Breaks::AtEnd, window, cx)
                    .placeholder(tr!("Name of a field"))
                    .label_hidden()
                    .search()
                    .compact()
            })
        });
        let path = cx.new(|cx| {
            TextField::new(tr!("Add a column"), Breaks::of_path(), window, cx)
                .placeholder(tr!("Such as address.city"))
                .mono()
                .compact()
        });
        let mut events = Vec::from_iter(search.as_ref().map(|search| {
            cx.subscribe(search, |_, _, event, cx| {
                if matches!(event, field::Event::Changed) {
                    cx.notify();
                }
            })
        }));
        events.push(
            cx.subscribe_in(&path, window, |this, path, event, window, cx| match event {
                field::Event::Changed => path.update(cx, |path, cx| path.set_error(None, cx)),
                field::Event::Submitted => this.add_column(window, cx),
                _ => {}
            }),
        );
        let focus = search
            .as_ref()
            .map_or_else(|| place.clone(), |search| search.focus_handle(cx));
        window.focus(&focus, cx);
        self.chooser = Some(Open {
            tab,
            of,
            place,
            opener,
            search,
            path,
            scroll: ScrollHandle::new(),
            _events: events,
        });
        cx.notify();
    }

    /// Has a column there for the path that was typed, or says at the field why not.
    fn add_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.chooser.as_ref();
        let Some((tab, of, field)) = open.map(|it| (it.tab, it.of.clone(), it.path.clone())) else {
            return;
        };
        let Some(laid) = self.front.firestore.laid_in_use(tab) else {
            return;
        };
        let read = FieldPath::parse(field.read(cx).value().trim());
        let read = read.map_err(|error| path_error(error.rule, error.at));
        let refused = |path: FieldPath| match laid.why_not_added(&path) {
            Some(why) => Err(why),
            None => Ok(path),
        };
        match read.and_then(refused) {
            Err(why) => field.update(cx, |field, cx| {
                field.set_error(Some(why.into()), cx);
                field.focus(window, cx);
            }),
            Ok(path) => {
                let added = tr!("The column {column} is there now.", column = path.format());
                let how = Reading::Arrange(tab, of, Arrange::Add(ColumnKey::Field(path)));
                self.perform(Action::Firestore(how), window, cx);
                field.update(cx, |field, cx| {
                    field.take(cx);
                    field.focus(window, cx);
                });
                self.say_briefly(added, window, cx);
            }
        }
    }

    fn close_chooser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut open) = self.chooser.take() {
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    /// Closes the chooser when its table is not in front any more.
    pub(in crate::app) fn sync_chooser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.chooser else {
            return;
        };
        let front = self.chosen_from();
        let front = front.filter(|(tab, of, _)| *tab == open.tab && *of == open.of);
        let shown = front.is_some_and(|(_, of, laid)| of.is_some() || !laid.columns().is_empty());
        if !shown {
            self.close_chooser(window, cx);
        }
    }

    /// One column with what can be done to it.
    fn chooser_row(
        &self,
        open: &Open,
        laid: Laid<'_>,
        column: &Column,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let key = &column.key;
        let name = laid.label(column);
        let id = |what: &'static str| id_of(what, &column.name());
        let (tab, of) = (open.tab, open.of.clone());
        let arrange = |how: Arrange| Action::Firestore(Reading::Arrange(tab, of.clone(), how));
        let hidden = laid.is_hidden(key);
        let shows = Toggle::checkbox(id("column-shown"), name.clone(), !hidden);
        let shows = if *key == ColumnKey::Id {
            shows.disabled(tr!("It tells the documents apart, so it stays."))
        } else {
            let (key, of) = (key.clone(), of.clone());
            shows.on_change(cx.processor(move |this: &mut Self, on: bool, window, cx| {
                let how = Reading::Arrange(tab, of.clone(), Arrange::Hide(key.clone(), !on));
                this.perform(Action::Firestore(how), window, cx);
            }))
        };
        let pinned = laid.is_pinned(key);
        let small = |id, icon, name: String| {
            Button::icon_only(id, icon, name)
                .kind(Kind::Quiet)
                .height(Height::Compact)
        };
        let pin = small(
            id("column-pinned"),
            Icon::Pin,
            tr!("Pin {column}", column = name.as_str()),
        )
        .pressed(pinned)
        .on_click(self.on(arrange(Arrange::Pin(key.clone(), !pinned)), cx));
        let step = |left: bool, cx: &Context<Self>| {
            let (what, icon, name) = if left {
                let name = tr!("Move {column} left", column = name.as_str());
                ("column-left", Icon::ChevronUp, name)
            } else {
                let name = tr!("Move {column} right", column = name.as_str());
                ("column-right", Icon::ChevronDown, name)
            };
            let button = small(id(what), icon, name);
            if laid.neighbour(key, left).is_none() {
                return button.disabled(if hidden {
                    tr!("The column is hidden.")
                } else if !laid.is_shown(key) {
                    tr!("The columns of its fields stand in its place.")
                } else {
                    tr!("It is the last one on that side.")
                });
            }
            button.on_click(self.on(arrange(Arrange::Step(key.clone(), left)), cx))
        };
        let split = laid.is_split(key);
        let parts = (split || laid.why_not_split(key).is_none()).then(|| {
            small(
                id("column-split"),
                Icon::Braces,
                tr!("Split {column} into its fields", column = name.as_str()),
            )
            .pressed(split)
            .on_click(self.on(arrange(Arrange::Split(key.clone(), !split)), cx))
        });
        let remove = laid.is_added(key).then(|| {
            let label = tr!("Remove {column}", column = name.as_str());
            let button = small(id("column-removed"), Icon::X, label);
            match laid.why_not_removed(key) {
                Some(why) => button.disabled(why),
                None => button
                    .repeats()
                    .on_click(self.on(arrange(Arrange::Remove(key.clone())), cx)),
            }
        });
        let kind = column.kind.filter(|_| *key != ColumnKey::Id);
        div()
            .id(id("column"))
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space.xs)
            .px(theme.space.m)
            .child(div().flex_1().min_w_0().overflow_hidden().child(shows))
            .children(kind.map(|kind| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme.space.xs)
                    .child(DataIcon::of(kind).draw(theme.icon_xs, c.text_muted))
                    .child(say(
                        &type_name(kind),
                        Type::Caption,
                        c.text_secondary,
                        theme,
                    ))
            }))
            .children(remove)
            .children(parts)
            .child(pin)
            .child(step(true, cx))
            .child(step(false, cx))
            .into_any_element()
    }

    pub(in crate::app) fn chooser_panel(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.chooser.as_ref()?;
        let laid = self.front.firestore.laid_in_use(open.tab)?;
        let c = theme.colors;
        let title = self.chooser_name(open.tab);
        let sought = open.search.as_ref().map(|it| it.read(cx).value().trim());
        let sought = sought.unwrap_or_default().to_lowercase();
        let all = laid.all_columns();
        let found: Vec<&Column> = all
            .into_iter()
            .filter(|column| {
                let label = laid.label(column);
                sought.is_empty() || label.to_lowercase().contains(&sought)
            })
            .collect();
        let more = found.len().saturating_sub(COLUMNS_LISTED);
        let mut list = div().w_full().flex().flex_col();
        for column in found.iter().take(COLUMNS_LISTED) {
            list = list.child(self.chooser_row(open, laid, column, theme, cx));
        }
        let note = if found.is_empty() {
            Some(tr!("No column has this name."))
        } else {
            (more > 0).then(|| {
                tr!(
                    one: "{count} more column. Type its name to find it.",
                    other: "{count} more columns. Type a name to find one.",
                    count = more
                )
            })
        };
        let close = Button::icon_only("close-columns", Icon::X, tr!("Close"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.close_chooser(window, cx)));
        let (tab, of) = (open.tab, open.of.clone());
        let reset = Button::new("reset-columns", tr!("Reset columns"))
            .kind(Kind::Quiet)
            .height(Height::Compact);
        let reset = if laid.is_arranged() {
            reset.on_click(cx.listener(move |this, _, window, cx| {
                let how = Reading::Arrange(tab, of.clone(), Arrange::Reset);
                this.perform(Action::Firestore(how), window, cx);
            }))
        } else {
            reset.disabled(tr!("Nothing was changed."))
        };
        let add = Button::new("add-column", tr!("Add"))
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.add_column(window, cx)));
        let across = tr!("{list}, across", list = title.as_str());
        let head = Sheet {
            ids: ["columns-panel", "outside-columns"],
            title: &title,
            place: &open.place,
            shut: Self::close_chooser,
        };
        let note_at = Self::layout_note(laid);
        let content =
            div()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .children(
                    open.search
                        .clone()
                        .map(|search| div().px(theme.space.m).child(search)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .max_h(list_height(theme, window))
                        .child(
                            ScrollArea::new(
                                "columns-scroll",
                                [title.clone().into(), across.into()],
                                list,
                            )
                            .handle(open.scroll.clone())
                            .beside_bar(theme.space.m)
                            .down_only(),
                        ),
                )
                .children(note.map(|note| {
                    say(&note, Type::Caption, c.text_secondary, theme).px(theme.space.m)
                }))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap(theme.space.s)
                        .px(theme.space.m)
                        .child(div().flex_1().min_w_0().child(open.path.clone()))
                        .child(add),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(theme.space.xs)
                        .px(theme.space.m)
                        .child(say(&note_at, Type::Caption, c.text_secondary, theme))
                        .child(reset),
                );
        Some(self.sheet(&head, close, content, theme, window, cx))
    }

    /// A dialog over the tab, near the top of the window: `close` beside its title, and its
    /// `content`. The focus stays inside; Escape and a press beside it shut it.
    pub(super) fn sheet(
        &self,
        of: &Sheet<'_>,
        close: Button,
        content: Div,
        theme: &Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let size = window.viewport_size();
        let shut = of.shut;
        let (next, previous) = (of.place.clone(), of.place.clone());
        let room = f32::from(size.width) - 2.0 * f32::from(theme.space.s);
        let [id, outside] = of.ids;
        let body = panel(theme)
            .id(id)
            .semantics(
                Role::Dialog,
                of.title.to_owned(),
                States {
                    modal: true,
                    ..States::default()
                },
            )
            .track_focus(of.place)
            .occlude()
            .w(px(theme.widths.switcher.min(room)))
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .py(theme.space.s)
            .text_color(c.text)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(move |_: &FocusNext, window, cx| walk(&next, true, window, cx))
            .on_action(move |_: &FocusPrevious, window, cx| walk(&previous, false, window, cx))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    shut(this, window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(theme.space.m)
                    .pr(theme.space.s)
                    .child(caption(of.title, theme))
                    .child(close),
            )
            .child(content);
        let layer = div()
            .id(outside)
            .w(size.width)
            .h(size.height)
            .occlude()
            .bg(c.backdrop)
            .flex()
            .justify_center()
            .items_start()
            .p(theme.space.s)
            .when(
                self.class != firecraft_ui_core::app::layout::LayoutClass::Compact,
                |el| el.pt(theme.space.xxxl),
            )
            .on_any_mouse_down(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                shut(this, window, cx);
            }))
            .child(body);
        deferred(anchored().position(Point::default()).child(layer))
            .with_priority(popup::DIALOG)
            .into_any_element()
    }
}
