//! The controls a query is written with, which keep their text and the focus from frame to
//! frame. They are kept with the views of the tab, and [`AppView::sync_query`] brings them in
//! line with the query. What the user does in one changes the query, and nothing is sent.

use std::collections::HashMap;
use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::query::MAX_QUERY_BYTES;
use firecraft_model::firestore::{DatabaseName, Edition, Kind};
use firecraft_ui_core::app::front::firestore::collection::Collection;
use firecraft_ui_core::app::front::firestore::query::check::{At, KINDS, Severity};
use firecraft_ui_core::app::front::firestore::query::fields::{Known, completions};
use firecraft_ui_core::app::front::firestore::query::form::{
    ConditionForm, Form, Function, Operator, OrderForm, PartId, is_name,
};
use firecraft_ui_core::app::front::firestore::query::local::LocalFilter;
use firecraft_ui_core::app::front::firestore::query::{Builder, Mode};
use firecraft_ui_core::app::front::firestore::several::Several;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::editors::Draft;
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::json::Markers;
use firecraft_ui_core::dates::SystemTime;
use gpui::prelude::*;
use gpui::{Context, Entity, FocusHandle, Focusable as _, SharedString, Subscription, Window};

use super::super::super::AppView;
use super::super::panes::Pane;
use super::asked::Asked;
use crate::components::editor::{self, Allowed, ValueEditor};
use crate::components::field::{self, Breaks, TextField};
use crate::components::select::{self, Chosen, Select};
use crate::components::suggest::{self, Source, SuggestField, Suggestion};

/// What is written in a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Which {
    Query(TabId),
    /// The local filter, over what is loaded.
    Filter(TabId),
}

impl Which {
    pub(super) const fn tab(self) -> TabId {
        match self {
            Self::Query(tab) | Self::Filter(tab) => tab,
        }
    }
}

impl From<TabId> for Which {
    fn from(tab: TabId) -> Self {
        Self::Query(tab)
    }
}

/// The controls of a condition.
pub(super) struct Condition {
    pub field: Entity<SuggestField>,
    pub operator: Entity<Select>,
    pub value: Option<Entity<ValueEditor>>,
    /// The end of a range.
    pub until: Option<Valued>,
    /// In place of the value, how it is asked for when the query runs.
    pub asked: Option<Asked>,
    events: Vec<Subscription>,
}

/// A field path of an order, or of what is returned.
pub(super) struct Path {
    pub field: Entity<SuggestField>,
    _events: Subscription,
}

/// One value that is entered apart from others.
pub(super) struct Valued {
    pub value: Entity<ValueEditor>,
    _events: Subscription,
}

/// What is calculated: the choice of the function.
pub(super) struct Calculated {
    pub function: Entity<Select>,
    _events: Subscription,
}

/// The texts that stand once in a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Text {
    /// The document below which a collection group is read.
    Parent,
    Limit,
    Offset,
    /// What the local filter searches for.
    Search,
}

struct Typed {
    field: Entity<TextField>,
    _events: Subscription,
}

/// What the controls were last brought in line with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    written: u64,
    rows: u64,
    edition: Edition,
}

/// See the module documentation.
#[derive(Default)]
pub(in crate::app::firestore) struct Inputs {
    seen: Option<Seen>,
    pub(super) conditions: HashMap<PartId, Condition>,
    pub(super) paths: HashMap<PartId, Path>,
    pub(super) functions: HashMap<PartId, Calculated>,
    /// The values of the start and of the end.
    pub(super) cursors: HashMap<PartId, Valued>,
    texts: HashMap<Text, Typed>,
    json: Option<Typed>,
}

impl Inputs {
    pub(super) fn text(&self, text: Text) -> Option<Entity<TextField>> {
        self.texts.get(&text).map(|typed| typed.field.clone())
    }

    pub(super) fn json(&self) -> Option<Entity<TextField>> {
        self.json.as_ref().map(|typed| typed.field.clone())
    }

    /// Where the focus goes for the part `id`.
    fn focus(&self, id: PartId, cx: &Context<AppView>) -> Option<FocusHandle> {
        let condition = self.conditions.get(&id).map(|it| &it.field);
        let field = condition.or_else(|| self.paths.get(&id).map(|it| &it.field));
        let function = self.functions.get(&id).map(|it| &it.function);
        field
            .map(|field| field.focus_handle(cx))
            .or_else(|| function.map(|function| function.focus_handle(cx)))
            .or_else(|| Some(self.cursors.get(&id)?.value.focus_handle(cx)))
    }
}

/// What completes a field path among `known`.
pub(in crate::app::firestore) fn source(known: Rc<Vec<Known>>) -> Source {
    Rc::new(move |typed| {
        completions(&known, typed)
            .into_iter()
            .map(|field| Suggestion {
                text: field.path.into(),
                detail: field.kind.map(type_name).unwrap_or_default().into(),
            })
            .collect()
    })
}

/// Of a text that is compared with: only the JSON of a query holds one with line breaks.
pub(in crate::app::firestore) fn in_the_query() -> Breaks {
    Breaks::of_text(&tr!(
        "Write the query as JSON to compare with such a text, with \\n for the line break."
    ))
}

/// What the value of `condition` may be.
fn allowed(condition: &ConditionForm, this: &DatabaseName, edition: Edition) -> Allowed {
    let on_id = condition.is_on_id();
    let kinds = if condition.operator.takes_list() {
        vec![Kind::Array]
    } else if on_id || condition.operator == Operator::StartsWith {
        vec![Kind::String]
    } else {
        KINDS.to_vec()
    };
    Allowed {
        this: this.clone(),
        edition,
        kinds,
        items: on_id.then(|| vec![Kind::String]),
        level: 0,
        breaks: if on_id {
            Breaks::of_path()
        } else {
            in_the_query()
        },
    }
}

/// What the value of an order may be that a cursor holds.
fn allowed_at(order: Option<&OrderForm>, this: &DatabaseName, edition: Edition) -> Allowed {
    let on_id = order.is_some_and(|order| is_name(&order.field.text));
    Allowed {
        this: this.clone(),
        edition,
        kinds: if on_id {
            vec![Kind::String]
        } else {
            KINDS.to_vec()
        },
        items: None,
        level: 0,
        breaks: if on_id {
            Breaks::of_path()
        } else {
            in_the_query()
        },
    }
}

/// What an empty field for the document's ID shows.
fn example_of_id(form: &Form) -> SharedString {
    if form.all_named {
        tr!("Path of a document").into()
    } else {
        tr!("ID of a document").into()
    }
}

/// Brings `kept` in line with `draft`, or makes the editor whose changes `takes` writes down.
fn show_value(
    kept: Option<Valued>,
    draft: &Draft,
    allowed: Allowed,
    takes: impl Fn(&mut AppView, Draft, &mut Window, &mut Context<AppView>) + 'static,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Valued {
    if let Some(kept) = kept {
        kept.value
            .update(cx, |value, cx| value.set(draft, allowed, window, cx));
        return kept;
    }
    let value = cx.new(|cx| ValueEditor::new(draft.clone(), allowed, window, cx));
    let events = cx.subscribe_in(
        &value,
        window,
        move |this, value, _: &editor::Changed, window, cx| {
            let draft = value.read(cx).draft().clone();
            takes(this, draft, window, cx);
        },
    );
    Valued {
        value,
        _events: events,
    }
}

/// What is written over: the rows of a collection, or those of a result of several targets.
#[derive(Clone, Copy)]
pub(super) enum Over<'a> {
    Collection(&'a Collection),
    Several(&'a Several, &'a LocalFilter),
}

impl Over<'_> {
    pub(super) const fn filter(&self) -> &LocalFilter {
        match self {
            Self::Collection(collection) => collection.filter(),
            Self::Several(_, filter) => filter,
        }
    }

    const fn revision(&self) -> u64 {
        match self {
            Self::Collection(collection) => collection.revision(),
            Self::Several(several, _) => several.revision(),
        }
    }

    fn known_fields(&self) -> Rc<Vec<Known>> {
        match self {
            Self::Collection(collection) => collection.known_fields(),
            Self::Several(several, _) => Rc::new(several.known_fields()),
        }
    }

    pub(super) fn filtered(&self) -> Option<String> {
        match self {
            Self::Collection(collection) => collection.filtered(),
            Self::Several(several, _) => several.filtered(),
        }
    }

    pub(super) fn unread_beside(&self) -> Option<String> {
        match self {
            Self::Collection(collection) => collection.unread_beside(),
            Self::Several(several, _) => several.unread_beside(),
        }
    }

    pub(super) fn filter_misses(&self) -> Vec<String> {
        match self {
            Self::Collection(collection) => collection.filter_misses(),
            Self::Several(several, _) => several.filter_misses(),
        }
    }
}

impl AppView {
    /// What the rows of `tab` are of; none for a result before it was asked for.
    pub(super) fn over(&self, tab: TabId) -> Option<Over<'_>> {
        let state = &self.front.firestore;
        if let Some(several) = state.several(tab) {
            return Some(Over::Several(several, several.filter()?));
        }
        state.collection(tab).map(Over::Collection)
    }

    /// The controls of the filter in `tab`, and where the focus goes when one of them is gone.
    pub(super) fn filter_inputs(&self, tab: TabId) -> Option<(Option<&Inputs>, &FocusHandle)> {
        if let Some(kept) = self.result_filter(tab) {
            return Some(kept);
        }
        let pane = self.pane(tab)?;
        Some((pane.filter.as_ref(), &pane.filtered))
    }

    /// What is written at `which`.
    pub(super) fn written(&self, which: Which) -> Option<&Builder> {
        if let (Which::Filter(_), Some(several)) =
            (which, self.front.firestore.several(which.tab()))
        {
            return several.filter().map(LocalFilter::conditions);
        }
        let collection = self.front.firestore.collection(which.tab())?;
        Some(match which {
            Which::Query(_) => &collection.builder,
            Which::Filter(_) => collection.filter().conditions(),
        })
    }

    /// Changes the query that is written, or the conditions of the local filter, and brings the
    /// view in line with it.
    pub(super) fn change_query<T>(
        &mut self,
        which: impl Into<Which>,
        how: impl FnOnce(&mut Form) -> T,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<T> {
        match which.into() {
            Which::Query(tab) => {
                let collection = self.front.firestore.collection_mut(tab);
                let changed = collection.map(|collection| collection.builder.change(how));
                self.settle(window, cx);
                changed
            }
            Which::Filter(tab) => self.change_filter(
                tab,
                |filter| filter.conditions_mut().change(how),
                window,
                cx,
            ),
        }
    }

    pub(in crate::app::firestore) fn change_filter<T>(
        &mut self,
        tab: TabId,
        how: impl FnOnce(&mut LocalFilter) -> T,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<T> {
        let is_open = |this: &Self| {
            let collection = this.front.firestore.collection(tab);
            collection.is_some_and(|it| it.filter().open)
        };
        let was_open = is_open(self);
        let changed = self.set_filter(tab, how);
        let opens = !was_open && is_open(self);
        if opens
            && self.is_tight(tab)
            && let Some(collection) = self.front.firestore.collection_mut(tab)
        {
            // There is no room for both.
            collection.builder.open = false;
        }
        self.settle(window, cx);
        changed
    }

    pub(super) fn fold_filter(&mut self, tab: TabId) {
        self.set_filter(tab, |filter| filter.open = false);
    }

    fn set_filter<T>(&mut self, tab: TabId, how: impl FnOnce(&mut LocalFilter) -> T) -> Option<T> {
        let (settings, system) = self.front.display();
        let display = (settings, SystemTime::new(system.port()));
        let edition = self.front.firestore.edition_in(tab);
        let state = &mut self.front.firestore;
        if let Some(several) = state.several_mut(tab) {
            return several.change_filter(how, display, edition);
        }
        let collection = state.collection_mut(tab)?;
        Some(collection.change_filter(how, display, edition))
    }

    /// Changes the query by adding or taking away a part, and goes on at the part that `how`
    /// gives, or stays where the focus is.
    pub(super) fn change_parts(
        &mut self,
        which: impl Into<Which>,
        how: impl FnOnce(&mut Form) -> Option<PartId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let which = which.into();
        let next = self.change_query(which, how, window, cx).flatten();
        let kept = match which {
            Which::Query(tab) => self.pane(tab).map(|it| (it.query.as_ref(), &it.written)),
            Which::Filter(tab) => self.filter_inputs(tab),
        };
        let Some((inputs, bar)) = kept else {
            return;
        };
        let part = next.and_then(|id| inputs?.focus(id, cx));
        window.focus(&part.unwrap_or_else(|| bar.clone()), cx);
    }

    /// Brings the controls in line with the query that is written, while it is unfolded.
    pub(in crate::app::firestore) fn sync_query(
        &self,
        tab: TabId,
        pane: &mut Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return;
        };
        for (which, builder, open, inputs) in [
            (
                Which::Query(tab),
                &collection.builder,
                collection.builder.open,
                &mut pane.query,
            ),
            (
                Which::Filter(tab),
                collection.filter().conditions(),
                collection.filter().open,
                &mut pane.filter,
            ),
        ] {
            if open {
                let inputs = inputs.get_or_insert_default();
                let over = Over::Collection(collection);
                self.sync_written(which, builder, over, inputs, window, cx);
            } else {
                *inputs = None;
            }
        }
    }

    /// Brings the controls of the filter over the result in `tab` in line with it, while it is
    /// unfolded.
    pub(in crate::app::firestore) fn sync_result_filter(
        &self,
        tab: TabId,
        inputs: &mut Option<Inputs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let over = self.over(tab).filter(|over| over.filter().open);
        let Some(over) = over else {
            *inputs = None;
            return;
        };
        let inputs = inputs.get_or_insert_default();
        let builder = over.filter().conditions();
        self.sync_written(Which::Filter(tab), builder, over, inputs, window, cx);
    }

    fn sync_written(
        &self,
        which: Which,
        builder: &Builder,
        over: Over<'_>,
        inputs: &mut Inputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = which.tab();
        let edition = self.front.firestore.edition_in(tab);
        let seen = Seen {
            written: builder.revision(),
            rows: over.revision(),
            edition,
        };
        if inputs.seen == Some(seen) {
            return;
        }
        inputs.seen = Some(seen);
        if builder.mode() == Mode::Json {
            Self::sync_json(tab, builder, edition, inputs, window, cx);
            return;
        }
        inputs.json = None;
        let form = builder.form();
        let source = source(over.known_fields());
        let checked = builder.checked(edition);
        // What is missing is said beside the part, not as a mistake.
        let wrong = |at: At| {
            checked
                .at(at)
                .find(|problem| problem.severity == Severity::Wrong)
                .map(|problem| SharedString::from(problem.message.clone()))
        };

        let conditions = form.conditions();
        inputs
            .conditions
            .retain(|id, _| conditions.iter().any(|condition| condition.id == *id));
        for condition in conditions {
            let id = condition.id;
            let controls = inputs
                .conditions
                .entry(id)
                .or_insert_with(|| Self::condition(which, condition, source.clone(), window, cx));
            show_path(
                &controls.field,
                &condition.field,
                &source,
                wrong(At::Field(id)),
                cx,
            );
            let at = Operator::ALL
                .iter()
                .position(|operator| *operator == condition.operator);
            if controls.operator.read(cx).chosen() != at {
                controls.operator.update(cx, |select, cx| {
                    select.set(operators(), at, window, cx);
                });
            }
            self.sync_asked(which, form, condition, controls, window, cx);
            if !condition.operator.takes_value() || controls.asked.is_some() {
                controls.value = None;
                controls.until = None;
                controls.events.truncate(2);
                continue;
            }
            let example = condition.is_on_id().then(|| example_of_id(form));
            let is_range = condition.operator == Operator::Between;
            controls.until = is_range.then(|| {
                let allowed = allowed(condition, builder.this(), edition);
                let takes = move |this: &mut Self,
                                  draft: Draft,
                                  window: &mut Window,
                                  cx: &mut Context<Self>| {
                    this.change_query(which, |form| form.set_until(id, draft), window, cx);
                };
                let kept = controls.until.take();
                let until = show_value(kept, &condition.until, allowed, takes, window, cx);
                let example = example.clone();
                until
                    .value
                    .update(cx, |value, cx| value.set_placeholder(example, cx));
                until
            });
            let Some(draft) = condition.compared.draft() else {
                continue;
            };
            let allowed = allowed(condition, builder.this(), edition);
            let value = if let Some(value) = &controls.value {
                value.update(cx, |value, cx| value.set(draft, allowed, window, cx));
                value.clone()
            } else {
                let value = cx.new(|cx| ValueEditor::new(draft.clone(), allowed, window, cx));
                controls.events.truncate(2);
                controls.events.push(cx.subscribe_in(
                    &value,
                    window,
                    move |this, value, _: &editor::Changed, window, cx| {
                        let draft = value.read(cx).draft().clone();
                        this.change_query(which, |form| form.set_draft(id, draft), window, cx);
                    },
                ));
                controls.value = Some(value.clone());
                value
            };
            value.update(cx, |value, cx| value.set_placeholder(example, cx));
        }

        let orders = form.orders.iter().map(|it| (&it.field, tr!("Order by")));
        let fields = form.fields.iter().map(|it| (it, tr!("Field to return")));
        let calculated = form.aggregations.iter();
        let calculated = calculated
            .filter(|it| it.function != Function::Count)
            .map(|it| (&it.field, tr!("Field to calculate")));
        let paths: Vec<_> = orders.chain(fields).chain(calculated).collect();
        inputs
            .paths
            .retain(|id, _| paths.iter().any(|(path, _)| path.id == *id));
        for (path, name) in paths {
            let id = path.id;
            let kept = inputs.paths.entry(id).or_insert_with(|| {
                let field = path_field(name, &path.text, source.clone(), window, cx);
                let events =
                    cx.subscribe_in(&field, window, move |this, field, event, window, cx| {
                        if *event == suggest::Event::Changed {
                            let text = typed_in(field, cx);
                            this.change_query(tab, |form| form.set_text(id, &text), window, cx);
                        }
                    });
                Path {
                    field,
                    _events: events,
                }
            });
            show_path(&kept.field, &path.text, &source, wrong(At::Field(id)), cx);
        }

        let cursors = [&form.start_at, &form.end_at].into_iter().flatten();
        let held: Vec<_> = cursors
            .flat_map(|cursor| cursor.values.iter().enumerate())
            .collect();
        inputs
            .cursors
            .retain(|id, _| held.iter().any(|(_, value)| value.id == *id));
        for (at, held) in held {
            let (id, order) = (held.id, form.orders.get(at));
            let Some(draft) = held.compared.draft() else {
                inputs.cursors.remove(&id);
                continue;
            };
            let allowed = allowed_at(order, builder.this(), edition);
            let takes = move |this: &mut Self,
                              draft: Draft,
                              window: &mut Window,
                              cx: &mut Context<Self>| {
                this.change_query(tab, |form| form.set_cursor_draft(id, draft), window, cx);
            };
            let kept = inputs.cursors.remove(&id);
            let valued = show_value(kept, draft, allowed, takes, window, cx);
            let on_id = order.is_some_and(|order| is_name(&order.field.text));
            let example = on_id.then(|| example_of_id(form));
            valued
                .value
                .update(cx, |value, cx| value.set_placeholder(example, cx));
            inputs.cursors.insert(id, valued);
        }

        inputs
            .functions
            .retain(|id, _| form.aggregations.iter().any(|it| it.field.id == *id));
        for aggregation in &form.aggregations {
            let id = aggregation.field.id;
            let at = Function::ALL
                .iter()
                .position(|function| *function == aggregation.function);
            let kept = inputs.functions.entry(id).or_insert_with(|| {
                let function = cx.new(|cx| {
                    Select::new(tr!("Calculate"), functions(), at, cx)
                        .label_hidden()
                        .compact()
                });
                let events = cx.subscribe_in(
                    &function,
                    window,
                    move |this, _, chosen: &Chosen, window, cx| {
                        if let Some(function) = Function::ALL.get(chosen.0) {
                            this.change_query(
                                tab,
                                |form| form.set_function(id, *function),
                                window,
                                cx,
                            );
                        }
                    },
                );
                Calculated {
                    function,
                    _events: events,
                }
            });
            if kept.function.read(cx).chosen() != at {
                kept.function.update(cx, |select, cx| {
                    select.set(functions(), at, window, cx);
                });
            }
        }

        let texts = match which {
            Which::Query(_) => vec![
                (Text::Parent, form.parent.as_str(), At::Source),
                (Text::Limit, &form.limit, At::Limit),
                (Text::Offset, &form.offset, At::Offset),
            ],
            // Nothing can be wrong with it.
            Which::Filter(_) => vec![(Text::Search, over.filter().text(), At::Whole)],
        };
        for (text, value, at) in texts {
            let typed = inputs
                .texts
                .entry(text)
                .or_insert_with(|| Self::typed(tab, text, value, window, cx));
            typed.field.update(cx, |field, cx| {
                if field.value() != value {
                    field.set(value, cx);
                }
                field.set_error(wrong(at), cx);
            });
        }
    }

    /// Of a query that is written as JSON there is the text alone.
    fn sync_json(
        tab: TabId,
        builder: &Builder,
        edition: Edition,
        inputs: &mut Inputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        inputs.conditions.clear();
        inputs.paths.clear();
        inputs.functions.clear();
        inputs.cursors.clear();
        inputs.texts.clear();
        let typed =
            inputs.json.get_or_insert_with(|| {
                let field = cx.new(|cx| {
                    TextField::new(tr!("Query as JSON"), Breaks::Kept, window, cx)
                        .label_hidden()
                        .code(Some(Markers::new(builder.this())), MAX_QUERY_BYTES)
                        .text(builder.text())
                });
                let events =
                    cx.subscribe_in(&field, window, move |this, field, event, window, cx| {
                        match event {
                            field::Event::Changed => {
                                let text = field.read(cx).value().to_owned();
                                if let Some(collection) = this.front.firestore.collection_mut(tab) {
                                    collection.builder.set_text(&text);
                                }
                                this.settle(window, cx);
                            }
                            field::Event::TooLong => field.update(cx, |field, cx| {
                                let said = tr!("A query is at most 1 MiB of JSON.");
                                field.set_error(Some(said.into()), cx);
                            }),
                            _ => {}
                        }
                    });
                Typed {
                    field,
                    _events: events,
                }
            });
        let checked = builder.checked(edition);
        let wrong = checked
            .problems
            .iter()
            .find(|problem| matches!(problem.at, At::Text(_)));
        let at = wrong.and_then(|problem| match problem.at {
            At::Text(at) => at,
            _ => None,
        });
        typed.field.update(cx, |field, cx| {
            if field.value() != builder.text() {
                field.set(builder.text(), cx);
            }
            field.set_wrong(at, cx);
            field.set_error(wrong.map(|problem| problem.message.clone().into()), cx);
        });
    }

    fn typed(
        tab: TabId,
        text: Text,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Typed {
        let (name, example) = match text {
            Text::Parent => (tr!("Below the document"), tr!("The whole database")),
            Text::Limit => (tr!("Limit"), tr!("None")),
            Text::Offset => (tr!("Skip"), tr!("None")),
            Text::Search => (tr!("Search the loaded rows"), tr!("Search the loaded rows")),
        };
        let breaks = match text {
            Text::Parent => Breaks::of_path(),
            Text::Limit | Text::Offset | Text::Search => Breaks::AtEnd,
        };
        let field = cx.new(|cx| {
            TextField::new(name, breaks, window, cx)
                .label_hidden()
                .compact()
                .mono()
                .placeholder(example)
                .error_apart()
                .text(value)
        });
        let events = cx.subscribe_in(&field, window, move |this, field, event, window, cx| {
            if *event == field::Event::Changed {
                let value = field.read(cx).value().to_owned();
                if text == Text::Search {
                    this.change_filter(tab, |filter| filter.set_text(&value), window, cx);
                    return;
                }
                this.change_query(
                    tab,
                    |form| match text {
                        Text::Parent => form.parent = value,
                        Text::Limit => form.limit = value,
                        Text::Offset => form.offset = value,
                        Text::Search => {}
                    },
                    window,
                    cx,
                );
            }
        });
        Typed {
            field,
            _events: events,
        }
    }

    fn condition(
        which: Which,
        condition: &ConditionForm,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Condition {
        let id = condition.id;
        let field = path_field(tr!("Field"), &condition.field, source, window, cx);
        let chosen = Operator::ALL
            .iter()
            .position(|operator| *operator == condition.operator);
        let operator = cx.new(|cx| {
            Select::new(tr!("Operator"), operators(), chosen, cx)
                .label_hidden()
                .compact()
                .mono()
        });
        let typed = cx.subscribe_in(&field, window, move |this, field, event, window, cx| {
            let text = typed_in(field, cx);
            match event {
                suggest::Event::Changed => {
                    this.change_query(which, |form| form.set_field(id, &text), window, cx);
                }
                suggest::Event::Taken => this.take_kind(which, id, &text, window, cx),
                _ => {}
            }
        });
        let chosen = cx.subscribe_in(
            &operator,
            window,
            move |this, _, chosen: &Chosen, window, cx| {
                if let Some(operator) = Operator::ALL.get(chosen.0) {
                    this.change_query(which, |form| form.set_operator(id, *operator), window, cx);
                }
            },
        );
        Condition {
            field,
            operator,
            value: None,
            until: None,
            asked: None,
            events: vec![typed, chosen],
        }
    }

    /// The value of a condition on a field that was chosen from the loaded ones takes the type
    /// of its values, while nothing is entered.
    fn take_kind(
        &mut self,
        which: Which,
        id: PartId,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.over(which.tab()).and_then(|over| {
            let known = over.known_fields();
            let kind = known.iter().find(|field| field.path == path)?.kind?;
            Some((kind, self.written(which)?.this().clone()))
        });
        if let Some((kind, this)) = found {
            self.change_query(which, |form| form.suggest_kind(id, kind, &this), window, cx);
        }
    }
}

fn operators() -> Vec<select::Choice> {
    let all = Operator::ALL.iter();
    all.map(|operator| select::Choice::new(operator.label()))
        .collect()
}

fn functions() -> Vec<select::Choice> {
    let all = Function::ALL.iter();
    all.map(|function| select::Choice::new(function.label()))
        .collect()
}

fn typed_in(field: &Entity<SuggestField>, cx: &Context<AppView>) -> String {
    field.read(cx).field().read(cx).value().to_owned()
}

fn path_field(
    name: String,
    text: &str,
    source: Source,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Entity<SuggestField> {
    let field = cx.new(|cx| {
        TextField::new(name, Breaks::of_path(), window, cx)
            .label_hidden()
            .compact()
            .mono()
            .placeholder(tr!("Field"))
            .error_apart()
            .text(text)
    });
    cx.new(|cx| SuggestField::new(field, tr!("Fields of the loaded documents"), source, cx))
}

fn show_path(
    path: &Entity<SuggestField>,
    text: &str,
    source: &Source,
    wrong: Option<SharedString>,
    cx: &mut Context<AppView>,
) {
    path.update(cx, |path, cx| {
        path.set_source(source.clone());
        path.field().clone().update(cx, |field, cx| {
            if field.value() != text {
                field.set(text, cx);
            }
            field.set_error(wrong, cx);
        });
    });
}
