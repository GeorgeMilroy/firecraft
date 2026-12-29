//! The fields of a document while they are edited (FS-081 to FS-086, UX-112, UX-113): a row for
//! each value at any depth, or the whole as Typed JSON. What is typed is kept in the [`Shared`]
//! drafts and nowhere else, so that nothing is lost when the view goes.
//!
//! Only the rows in view are built, and with them the one that has the focus and its neighbours,
//! which Tab goes to next.

mod rows;
mod typed;

use std::collections::HashMap;

use firecraft_i18n::tr;
use firecraft_model::firestore::{Kind, Reference, Value, WriteRule, check_field_name};
use firecraft_model::must_escape;
use firecraft_ui_core::app::front::firestore::drafts::{Drafts, Form, Shared};
use firecraft_ui_core::data_views::editor_ops::{Changing, Op, record_path};
use firecraft_ui_core::data_views::editors::{
    Draft, Entry, Outcome, TypeChange, may_add, type_changes,
};
use firecraft_ui_core::data_views::glyphs::{DataIcon, type_name};
use firecraft_ui_core::data_views::json::{Markers, max_text_bytes, rule_text, value_text};
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::dates::size;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::tokens::data::CHECK_PAUSE;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, Role,
    ScrollHandle, SharedString, Subscription, Task, Window, div, px,
};

use self::rows::{Converted, Folds, Known, Row, Rows};
pub use self::typed::Showing;
use self::typed::Tools;
use super::Use;
use super::button::{Button, Height, Kind as Look};
use super::editor::{Allowed, Changed, EVERY, LONGEST, ValueEditor};
use super::field::{self, Breaks, TextField};
use super::inview::{self, Column, Piece};
use super::scroll::ScrollArea;
use super::select::{self, Chosen, Select};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines, spoken};
use crate::theme::Theme;

/// What the user did in the fields.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// What is typed is another thing now.
    Changed,
    /// Asks for the document that a reference names (FS-089).
    Follow(Reference),
    /// Asks whether to open this web address (SEC-032).
    OpenLink(String),
}

/// How much of a value is shown where it cannot be typed.
const SHOWN: usize = 400;

/// The controls of a row, kept from frame to frame.
struct Controls {
    /// The row as a whole.
    focus: FocusHandle,
    name: Option<Entity<TextField>>,
    kinds: Vec<Kind>,
    kind: Option<Entity<Select>>,
    value: Option<Entity<ValueEditor>>,
    /// Up, down and remove; for a change of type to cancel and to apply.
    buttons: [FocusHandle; 3],
    _events: Vec<Subscription>,
}

/// See the module documentation.
pub struct FieldsEditor {
    drafts: Shared,
    /// Why nothing can be typed now.
    closed: Option<SharedString>,
    folded: Folds,
    /// The rows as they were drawn last, none after another text or another shape.
    rows: Option<Rows>,
    known: Known,
    controls: HashMap<Row, Controls>,
    /// The state of the drafts that the controls were made for.
    shape: u64,
    /// How often they were made anew. A place can be that of another value each time.
    made: u64,
    form: Form,
    json: Entity<TextField>,
    tools: Tools,
    /// Why the other form was not taken.
    refused: Option<String>,
    /// The row the focus was moved to, which may not be drawn yet.
    wanted: Option<Row>,
    column: Entity<Column<Row>>,
    scroll: ScrollHandle,
    /// The check of a large text that waits until nothing more is typed.
    later: Option<Task<()>>,
    _json: Subscription,
}

impl EventEmitter<Event> for FieldsEditor {}

/// The rule that `name` breaks. Save looks at it before it looks for another field of that name.
fn broken_rule(name: &str) -> Option<String> {
    let rule = check_field_name(name).err()?;
    Some(rule_text(WriteRule::FieldName(rule)))
}

fn namesake_words() -> String {
    tr!("Another field has this name. Nothing is saved while both have it.")
}

/// The name and the draft at the index path `at`; the items of an array have no name.
fn find<'a>(entries: &'a [Entry], at: &[usize]) -> Option<(Option<&'a str>, &'a Draft)> {
    let (first, rest) = at.split_first()?;
    let entry = entries.get(*first)?;
    let mut found = (Some(entry.name.as_str()), &entry.draft);
    for index in rest {
        found = match found.1 {
            Draft::Map(children) => {
                let child = children.get(*index)?;
                (Some(child.name.as_str()), &child.draft)
            }
            Draft::Array(items) => (None, items.get(*index)?),
            _ => return None,
        };
    }
    Some(found)
}

/// The type of what holds the value at `at`: the document holds fields as a map does.
fn parent_kind(entries: &[Entry], at: &[usize]) -> Kind {
    let parent = at.split_last().map(|(_, parent)| parent);
    parent
        .and_then(|parent| find(entries, parent))
        .map_or(Kind::Map, |(_, draft)| draft.kind())
}

/// Why `text` is not put into a field of one line, where it would not be shown as it is.
pub(crate) fn not_for_a_field(text: &str) -> Option<String> {
    if text.chars().any(must_escape) {
        return Some(tr!(
            "It holds line breaks or characters that are not seen. Edit it as JSON, which writes \
             each of them out."
        ));
    }
    (text.chars().count() > LONGEST)
        .then(|| tr!("It is too long for a field of one line. Edit it as JSON."))
}

/// Of a name or a text among the fields: their JSON holds one with line breaks.
fn in_json() -> Breaks {
    Breaks::of_text(&tr!(
        "Edit it as JSON to write such a text, with \\n for the line break."
    ))
}

fn cut(text: String) -> String {
    let count = text.chars().count();
    if count <= SHOWN {
        return text;
    }
    let start: String = text.chars().take(SHOWN).collect();
    tr!(
        one: "{start}… and {count} more character",
        other: "{start}… and {count} more characters",
        count = count.saturating_sub(SHOWN),
        start = start
    )
}

/// What a draft holds, to be read.
fn said(draft: &Draft, value: Option<&Value>, drafts: &Shared) -> String {
    let text = match draft {
        Draft::Null => type_name(Kind::Null),
        Draft::Boolean(truth) => truth.to_string(),
        Draft::String(text) if text.is_empty() => tr!("an empty text"),
        Draft::Bytes { text, .. } if text.is_empty() => tr!("no bytes"),
        Draft::Integer(text)
        | Draft::Double(text)
        | Draft::Timestamp(text)
        | Draft::String(text)
        | Draft::Bytes { text, .. } => text.clone(),
        Draft::Reference { path, .. } => path.clone(),
        Draft::GeoPoint {
            latitude,
            longitude,
        } => format!("{latitude}, {longitude}"),
        Draft::Array(_) | Draft::Map(_) | Draft::ReadOnly(_) => value
            .map(|value| value_text(value, drafts.borrow().this()))
            .unwrap_or_default(),
    };
    cut(text)
}

fn held(draft: &Draft) -> Option<String> {
    match draft {
        Draft::Map(children) => Some(tr!(
            one: "{count} field",
            other: "{count} fields",
            count = children.len()
        )),
        Draft::Array(items) => Some(tr!(
            one: "{count} value",
            other: "{count} values",
            count = items.len()
        )),
        _ => None,
    }
}

impl FieldsEditor {
    pub fn new(drafts: Shared, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (text, form, shape, this, most) = {
            let drafts = drafts.borrow();
            let text = drafts.text().to_owned();
            let most = max_text_bytes(drafts.edition());
            (
                text,
                drafts.form(),
                drafts.shape(),
                drafts.this().clone(),
                most,
            )
        };
        let json = cx.new(|cx| {
            TextField::new(tr!("Fields as Typed JSON"), Breaks::Kept, window, cx)
                .label_hidden()
                .code(Some(Markers::new(&this)), most)
                .text(text)
        });
        let typed = cx.subscribe(&json, move |this, json, event, cx| match event {
            field::Event::Changed => {
                let text = json.read(cx).value().to_owned();
                this.drafts.borrow_mut().set_text(text);
                if this.drafts.borrow().is_stale() {
                    this.judge_later(cx);
                } else {
                    this.judged(cx);
                }
            }
            field::Event::TooLong => json.update(cx, |json, cx| {
                let said = tr!(
                    "The text would be larger than {limit}, the most that is read for a document \
                     of this database, so nothing was changed.",
                    limit = size(most as u64)
                );
                json.set_error(Some(said.into()), cx);
            }),
            _ => {}
        });
        let tools = Tools::new(&this, &json, window, cx);
        let editor = Self {
            tools,
            drafts,
            closed: None,
            folded: Folds::default(),
            rows: None,
            known: Known::default(),
            controls: HashMap::new(),
            shape,
            made: 0,
            form,
            json,
            refused: None,
            wanted: None,
            column: cx.new(|_| Column::default()),
            scroll: ScrollHandle::new(),
            later: None,
            _json: typed,
        };
        editor.judge_json(cx);
        editor
    }

    /// What is typed was judged: that is shown, and what its values say.
    fn judged(&mut self, cx: &mut Context<Self>) {
        self.later = None;
        self.judge_json(cx);
        self.renew_hints(cx);
        cx.emit(Event::Changed);
        cx.notify();
    }

    /// A large text is judged when nothing more is typed for a moment, or sooner when something
    /// depends on it.
    fn judge_later(&mut self, cx: &mut Context<Self>) {
        self.later = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHECK_PAUSE).await;
            // The editor may be gone by then, and what was typed is judged when it is asked for.
            let _ = this.update(cx, Self::judged);
        }));
        cx.emit(Event::Changed);
        cx.notify();
    }

    /// Brings the controls in line with the drafts when those were changed elsewhere, and lets
    /// nothing be typed while there is a reason.
    pub fn sync(&mut self, closed: Option<String>, show: &Showing, cx: &mut Context<Self>) {
        self.show_as(show, cx);
        // Something depended on what is typed, so that it was judged: what is wrong is said now.
        if self.later.is_some() && !self.drafts.borrow().is_stale() {
            self.judged(cx);
        }
        let closed = closed.map(SharedString::from);
        if self.closed != closed {
            let usable = closed.clone().map_or(Use::Ready, Use::Disabled);
            self.json.update(cx, |json, cx| json.set_usable(usable, cx));
            // A file that is still being chosen may not change what is being saved.
            for value in self.controls.values().filter_map(|it| it.value.as_ref()) {
                value.update(cx, |value, _| value.stop_loading());
            }
            self.closed = closed;
            cx.notify();
        }
        let (shape, form) = {
            let drafts = self.drafts.borrow();
            (drafts.shape(), drafts.form())
        };
        if (self.shape, self.form) != (shape, form) {
            self.rebuild(cx);
        }
    }

    /// Goes over to the other form with what is typed, and moves the focus into it. What cannot
    /// be read back stays as it is, and is said.
    pub fn switch(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        let switched = self.drafts.borrow_mut().switch(form);
        match switched {
            Ok(()) => {
                self.folded.clear();
                self.rebuild(cx);
                self.begin(window, cx);
            }
            Err(said) => {
                self.refused = Some(tr!(
                    "Correct this first, so that nothing of it is lost: {reason}",
                    reason = said
                ));
                // The text was judged for it, and says where it is wrong.
                self.judged(cx);
                return;
            }
        }
        cx.emit(Event::Changed);
        cx.notify();
    }

    /// Moves the focus to where the typing begins.
    pub fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form == Form::Json {
            self.json.focus_handle(cx).focus(window, cx);
            return;
        }
        let empty = self.drafts.borrow().entries().is_empty();
        let row = if empty {
            Row::Add(Vec::new())
        } else {
            Row::Value(vec![0])
        };
        self.go_to(row, window, cx);
    }

    /// Moves it to the field that the names `path` lead to, unfolded, or to where typing begins
    /// when it is not among the fields. With `kind`, the types it can have are listed.
    pub fn begin_at(
        &mut self,
        path: &[String],
        kind: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.drafts.borrow().at(path);
        let Some((at, _)) = found.filter(|_| self.form == Form::Fields) else {
            self.begin(window, cx);
            return;
        };
        for above in 1..at.len() {
            self.folded.unfold(at.get(..above).unwrap_or_default());
        }
        let row = Row::Value(at);
        self.go_to(row.clone(), window, cx);
        let Some(controls) = self.controls.get(&row) else {
            return;
        };
        if kind && let Some(kind) = controls.kind.clone() {
            // The row stays where it is wanted, and the focus is in the list over it.
            kind.update(cx, |kind, cx| kind.open(window, cx));
        } else if let Some(value) = &controls.value {
            window.focus(&value.focus_handle(cx), cx);
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let (shape, form, text) = {
            let drafts = self.drafts.borrow();
            (drafts.shape(), drafts.form(), drafts.text().to_owned())
        };
        self.shape = shape;
        self.form = form;
        self.refused = None;
        self.later = None;
        self.controls.clear();
        self.rows = None;
        self.made = self.made.wrapping_add(1);
        self.column.update(cx, |column, _| column.forget());
        if form == Form::Json && self.json.read(cx).value() != text {
            self.json.update(cx, |json, cx| json.set(text, cx));
            // Another text is read from its beginning.
            self.scroll.set_offset(gpui::Point::default());
            self.renew_hints(cx);
        }
        self.judge_json(cx);
        cx.notify();
    }

    fn judge_json(&self, cx: &mut Context<Self>) {
        if self.form != Form::Json {
            return;
        }
        let verdict = self.drafts.borrow().verdict();
        let fault = verdict.fault.as_ref();
        self.json.update(cx, |json, cx| {
            json.set_wrong(fault.and_then(|fault| fault.offset), cx);
            json.set_error(fault.map(|fault| fault.said.clone().into()), cx);
        });
    }

    /// Changes the values as a whole, and goes on at `then`.
    fn act(&mut self, op: Op, then: Row, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed.is_some() {
            return;
        }
        self.drafts.borrow_mut().change(op);
        self.rebuild(cx);
        self.go_to(then, window, cx);
        cx.emit(Event::Changed);
    }

    fn go_to(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        self.control(&row, window, cx);
        if let Some(focus) = self.first_of(&row, cx) {
            window.focus(&focus, cx);
        }
        self.wanted = Some(row);
        cx.notify();
    }

    /// The control of a row that is used first.
    fn first_of(&self, row: &Row, cx: &App) -> Option<FocusHandle> {
        let controls = self.controls.get(row)?;
        if let Some(name) = &controls.name {
            return Some(name.focus_handle(cx));
        }
        if let (Row::Value(at), Some(value)) = (row, &controls.value) {
            let drafts = self.drafts.borrow();
            let typed = find(drafts.entries(), at)
                .is_some_and(|(_, draft)| !matches!(draft, Draft::Boolean(_) | Draft::Null));
            if typed {
                return Some(value.focus_handle(cx));
            }
        }
        if let Some(kind) = &controls.kind {
            return Some(kind.focus_handle(cx));
        }
        match row {
            Row::Change(_) => controls.buttons.first().cloned(),
            _ => controls.buttons.last().cloned(),
        }
    }

    // ----- the controls of a row -----------------------------------------------------------------

    /// The types that a value directly in the container at `at` can have, with why not.
    fn addable(&self, at: &[usize]) -> Vec<(Kind, Option<String>)> {
        let drafts = self.drafts.borrow();
        let parent = find(drafts.entries(), at).map_or(Kind::Map, |(_, draft)| draft.kind());
        EVERY
            .into_iter()
            .map(|kind| {
                let refused = may_add(parent, at.len(), kind, drafts.edition()).err();
                (kind, refused)
            })
            .collect()
    }

    /// The types that the value at `at` can be changed to, the one it has first, and how each is
    /// offered.
    fn changes(&self, at: &[usize]) -> (Vec<Kind>, Vec<select::Choice>) {
        let drafts = self.drafts.borrow();
        let Some((_, draft)) = find(drafts.entries(), at) else {
            return Default::default();
        };
        let now = draft.kind();
        let mut kinds = vec![now];
        let mut options = vec![select::Choice::new(type_name(now))];
        let parent = parent_kind(drafts.entries(), at);
        let level = at.len().saturating_sub(1);
        let others: Vec<Kind> = EVERY.into_iter().filter(|kind| *kind != now).collect();
        let Ok(value) = draft.value(drafts.this(), drafts.edition()) else {
            for kind in others {
                kinds.push(kind);
                let reason = tr!("Correct the value first.");
                options.push(select::Choice::new(type_name(kind)).disabled(reason));
            }
            return (kinds, options);
        };
        for TypeChange { kind, outcome } in type_changes(&value, &others, drafts.this()) {
            let refused = match outcome {
                Outcome::Refused(reason) => Some(reason),
                _ => may_add(parent, level, kind, drafts.edition()).err(),
            };
            let option = select::Choice::new(type_name(kind));
            kinds.push(kind);
            options.push(match refused {
                Some(reason) => option.disabled(reason),
                None => option,
            });
        }
        (kinds, options)
    }

    /// Offers the changes of type anew, since the value is another one.
    fn offer_changes(&mut self, at: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let (kinds, options) = self.changes(at);
        if let Some(controls) = self.controls.get_mut(&Row::Value(at.to_vec())) {
            controls.kinds = kinds;
            if let Some(kind) = &controls.kind {
                kind.update(cx, |kind, cx| kind.set(options, Some(0), window, cx));
            }
        }
    }

    /// Makes the controls of `row` unless it has them.
    fn control(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        if self.controls.contains_key(row) {
            return;
        }
        let mut events = Vec::new();
        let mut controls = Controls {
            focus: cx.focus_handle(),
            name: None,
            kinds: Vec::new(),
            kind: None,
            value: None,
            buttons: [(); 3].map(|()| cx.focus_handle().tab_stop(true)),
            _events: Vec::new(),
        };
        match row {
            Row::Change(_) => {}
            Row::Add(at) => {
                let offers = self.addable(at);
                controls.kinds = offers.iter().map(|(kind, _)| *kind).collect();
                let options = offers.into_iter().map(|(kind, refused)| {
                    let option = select::Choice::new(type_name(kind));
                    match refused {
                        Some(reason) => option.disabled(reason),
                        None => option,
                    }
                });
                let options = options.collect();
                let label = self.adds(at);
                let select = cx.new(|cx| {
                    Select::new(label.clone(), options, None, cx)
                        .label_hidden()
                        .compact()
                        .placeholder(if at.is_empty() {
                            tr!("Add a field…")
                        } else {
                            tr!("Add…")
                        })
                });
                let at = at.clone();
                events.push(cx.subscribe_in(
                    &select,
                    window,
                    move |this, _, chosen: &Chosen, window, cx| {
                        this.add(&at, chosen.0, window, cx);
                    },
                ));
                controls.kind = Some(select);
            }
            Row::Value(at) => self.control_value(at, &mut controls, &mut events, window, cx),
        }
        controls._events = events;
        self.controls.insert(row.clone(), controls);
    }

    fn control_value(
        &self,
        at: &[usize],
        controls: &mut Controls,
        events: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self.label(at);
        let drafts = self.drafts.borrow();
        let Some((name, draft)) = find(drafts.entries(), at) else {
            return;
        };
        let fixed = self.known.is_fixed(&drafts, at, draft);
        if let Some(name) = name
            && !fixed
            && not_for_a_field(name).is_none()
        {
            let field = cx.new(|cx| {
                TextField::new(
                    tr!("Name of {field}", field = label.as_str()),
                    in_json(),
                    window,
                    cx,
                )
                .label_hidden()
                .compact()
                .mono()
                .placeholder(tr!("Name"))
                .text(name)
                // The row says it below, with what can be done about it.
                .error_apart()
            });
            let wrong = self.wrong_name(&drafts, at, name);
            field.update(cx, |field, cx| field.set_error(wrong.map(Into::into), cx));
            let place = at.to_vec();
            events.push(cx.subscribe(&field, move |this, field, event, cx| {
                if *event == field::Event::Changed {
                    let name = field.read(cx).value().to_owned();
                    this.drafts.borrow_mut().set_name(&place, name);
                    this.rename(cx);
                    this.mark_names(cx);
                    this.typed(cx);
                }
            }));
            controls.name = Some(field);
        }
        if fixed {
            return;
        }
        let shown = match draft {
            Draft::String(text) => not_for_a_field(text).is_none(),
            Draft::Reference { path, database, .. } => {
                not_for_a_field(path).is_none() && not_for_a_field(database).is_none()
            }
            Draft::Null | Draft::Array(_) | Draft::Map(_) | Draft::ReadOnly(_) => false,
            _ => true,
        };
        if shown {
            let allowed = Allowed {
                this: drafts.this().clone(),
                edition: drafts.edition(),
                kinds: Vec::new(),
                items: None,
                level: at.len().saturating_sub(1),
                breaks: in_json(),
            };
            let draft = draft.clone();
            let value = cx.new(|cx| ValueEditor::new(draft, allowed, window, cx).loads());
            let place = at.to_vec();
            events.push(cx.subscribe_in(
                &value,
                window,
                move |this, value, _: &Changed, window, cx| {
                    let draft = value.read(cx).draft().clone();
                    this.drafts.borrow_mut().set_draft(&place, draft);
                    this.offer_changes(&place, window, cx);
                    this.typed(cx);
                },
            ));
            controls.value = Some(value);
        }
        drop(drafts);
        let (kinds, options) = self.changes(at);
        let select = cx.new(|cx| {
            Select::new(
                tr!("Type of {field}", field = label.as_str()),
                options,
                Some(0),
                cx,
            )
            .label_hidden()
            .compact()
        });
        let place = at.to_vec();
        events.push(cx.subscribe_in(
            &select,
            window,
            move |this, _, chosen: &Chosen, window, cx| {
                this.choose(&place, chosen.0, window, cx);
            },
        ));
        controls.kinds = kinds;
        controls.kind = Some(select);
    }

    /// Something was typed. The controls hold it already.
    fn typed(&mut self, cx: &mut Context<Self>) {
        self.shape = self.drafts.borrow().shape();
        self.refused = None;
        cx.emit(Event::Changed);
        cx.notify();
    }

    /// Gives the controls the names that the fields have now, those of fields below them too.
    fn rename(&self, cx: &mut Context<Self>) {
        for (row, controls) in &self.controls {
            let (name, kind) = match row {
                Row::Value(at) => {
                    let label = self.label(at);
                    (
                        Some(tr!("Name of {field}", field = label.as_str())),
                        tr!("Type of {field}", field = label.as_str()),
                    )
                }
                Row::Add(at) => (None, self.adds(at)),
                Row::Change(_) => continue,
            };
            if let Some((field, name)) = controls.name.as_ref().zip(name) {
                field.update(cx, |field, cx| field.set_label(name, cx));
            }
            if let Some(select) = &controls.kind {
                select.update(cx, |select, cx| select.set_label(kind, cx));
            }
        }
    }

    /// Why the field at `at` cannot be called `name`.
    fn wrong_name(&self, drafts: &Drafts, at: &[usize], name: &str) -> Option<String> {
        broken_rule(name).or_else(|| self.known.has_namesake(drafts, at).then(namesake_words))
    }

    /// Marks the names that cannot be saved. One that is typed may be that of another field, or may
    /// have been.
    fn mark_names(&self, cx: &mut Context<Self>) {
        let drafts = self.drafts.borrow();
        for (row, controls) in &self.controls {
            if let (Row::Value(at), Some(field)) = (row, &controls.name) {
                let named = find(drafts.entries(), at).and_then(|(name, _)| name);
                let wrong = named.and_then(|name| self.wrong_name(&drafts, at, name));
                field.update(cx, |field, cx| field.set_error(wrong.map(Into::into), cx));
            }
        }
    }

    // ----- what is done to them -----------------------------------------------------------------

    fn add(&mut self, at: &[usize], chosen: usize, window: &mut Window, cx: &mut Context<Self>) {
        let row = Row::Add(at.to_vec());
        let kind = self
            .controls
            .get(&row)
            .and_then(|controls| controls.kinds.get(chosen).copied());
        let count = {
            let drafts = self.drafts.borrow();
            match find(drafts.entries(), at) {
                Some((_, Draft::Map(children))) => children.len(),
                Some((_, Draft::Array(items))) => items.len(),
                _ if at.is_empty() => drafts.entries().len(),
                _ => return,
            }
        };
        if let Some(kind) = kind {
            let mut new = at.to_vec();
            new.push(count);
            self.act(Op::Add(at.to_vec(), kind), Row::Value(new), window, cx);
        }
    }

    fn choose(&mut self, at: &[usize], chosen: usize, window: &mut Window, cx: &mut Context<Self>) {
        let row = Row::Value(at.to_vec());
        let kind = self
            .controls
            .get(&row)
            .and_then(|controls| controls.kinds.get(chosen).copied());
        if chosen == 0 {
            self.look_at(None, row, window, cx);
        } else if kind.is_some() {
            let changing = Changing {
                at: at.to_vec(),
                kind,
                loss_confirmed: false,
            };
            self.look_at(Some(changing), Row::Change(at.to_vec()), window, cx);
        }
    }

    fn look_at(
        &mut self,
        changing: Option<Changing>,
        then: Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.act(Op::Changing(changing), then, window, cx);
    }

    /// The change of type that is looked at, with what the value becomes.
    fn converted(&self, at: &[usize]) -> Option<(Kind, Draft, Value, bool)> {
        let drafts = self.drafts.borrow();
        let kind = drafts
            .changing()
            .filter(|changing| changing.at == at)?
            .kind?;
        let (_, draft) = find(drafts.entries(), at)?;
        let value = draft.value(drafts.this(), drafts.edition()).ok()?;
        let change = type_changes(&value, &[kind], drafts.this())
            .into_iter()
            .next()?;
        let (value, loses) = match change.outcome {
            Outcome::Exact(value) => (value, false),
            Outcome::Lossy(value) => (value, true),
            Outcome::Refused(_) => return None,
        };
        Some((kind, Draft::of(&value, drafts.this()), value, loses))
    }

    /// The same as it is shown.
    fn in_words(&self, at: &[usize]) -> Option<Converted> {
        let (kind, draft, value, loses) = self.converted(at)?;
        let drafts = self.drafts.borrow();
        let (_, old) = find(drafts.entries(), at)?;
        let was = old.value(drafts.this(), drafts.edition()).ok();
        Some(Converted {
            kind,
            was: said(old, was.as_ref(), &self.drafts),
            becomes: said(&draft, Some(&value), &self.drafts),
            loses,
        })
    }

    fn convert(&mut self, at: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, draft, ..)) = self.converted(at) {
            self.folded.forget_below(at);
            let op = Op::Replace(at.to_vec(), draft);
            self.act(op, Row::Value(at.to_vec()), window, cx);
        }
    }

    fn remove(&mut self, at: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let Some((last, parent)) = at.split_last() else {
            return;
        };
        self.folded.forget_below(parent);
        let next = {
            let drafts = self.drafts.borrow();
            let mut after = parent.to_vec();
            after.push(last.saturating_add(1));
            if find(drafts.entries(), &after).is_some() {
                Row::Value(at.to_vec())
            } else if let Some(before) = last.checked_sub(1) {
                let mut place = parent.to_vec();
                place.push(before);
                Row::Value(place)
            } else {
                Row::Add(parent.to_vec())
            }
        };
        self.act(Op::Remove(at.to_vec()), next, window, cx);
    }

    fn shift(&mut self, at: &[usize], up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((last, parent)) = at.split_last() else {
            return;
        };
        let to = if up {
            last.checked_sub(1)
        } else {
            last.checked_add(1)
        };
        let Some(to) = to else { return };
        self.folded.forget_below(parent);
        let mut place = parent.to_vec();
        place.push(to);
        let row = Row::Value(place);
        self.act(Op::Move(at.to_vec(), up), row.clone(), window, cx);
        // The same button moves it on.
        let button = self
            .controls
            .get(&row)
            .and_then(|controls| controls.buttons.get(usize::from(!up)));
        if let Some(button) = button {
            window.focus(button, cx);
        }
    }

    fn insert(&mut self, at: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let kind = {
            let drafts = self.drafts.borrow();
            find(drafts.entries(), at).map(|(_, draft)| draft.kind())
        };
        // Like the one it goes before: a list is mostly of one type.
        let kind = kind.filter(|kind| *kind != Kind::Vector);
        if let Some((_, parent)) = at.split_last() {
            self.folded.forget_below(parent);
        }
        let op = Op::Insert(at.to_vec(), kind.unwrap_or(Kind::String));
        self.act(op, Row::Value(at.to_vec()), window, cx);
    }

    fn replace_namesake(&mut self, at: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let Some((last, parent)) = at.split_last() else {
            return;
        };
        // The other one may be before it, and its place then goes.
        let before = {
            let drafts = self.drafts.borrow();
            let name = find(drafts.entries(), at).and_then(|(name, _)| name);
            (0..*last).any(|index| {
                let mut place = parent.to_vec();
                place.push(index);
                find(drafts.entries(), &place).and_then(|(name, _)| name) == name
            })
        };
        self.folded.forget_below(parent);
        let mut place = parent.to_vec();
        place.push(last.saturating_sub(usize::from(before)));
        let op = Op::ReplaceNamesake(at.to_vec());
        self.act(op, Row::Value(place), window, cx);
    }

    fn fold(&mut self, at: &[usize], cx: &mut Context<Self>) {
        self.folded.turn(at);
        cx.notify();
    }

    // ----- drawing ------------------------------------------------------------------------------

    /// What the value at `at` is called.
    fn label(&self, at: &[usize]) -> String {
        let drafts = self.drafts.borrow();
        let unnamed = find(drafts.entries(), at).is_some_and(|(name, _)| name == Some(""));
        if unnamed {
            return tr!("the new field");
        }
        inert(&record_path(drafts.entries(), at).text()).0
    }

    /// What the control that adds to the container at `at` is called.
    fn adds(&self, at: &[usize]) -> String {
        if at.is_empty() {
            return tr!("Add a field of this type");
        }
        let array = {
            let drafts = self.drafts.borrow();
            matches!(find(drafts.entries(), at), Some((_, Draft::Array(_))))
        };
        let label = self.label(at);
        if array {
            tr!("Add a value of this type to {field}", field = label)
        } else {
            tr!("Add a field of this type to {field}", field = label)
        }
    }

    fn quiet(text: &str, theme: &Theme) -> Div {
        div()
            .min_w_0()
            .typeset(Type::Caption, theme)
            .text_color(theme.colors.text_secondary)
            .child(inert_lines(text))
    }

    /// Something about a value that keeps it from being saved, or from being typed.
    fn note(
        id: &'static str,
        status: Status,
        text: &str,
        action: Option<Button>,
        theme: &Theme,
    ) -> AnyElement {
        let c = theme.colors;
        let ink = if status == Status::Danger {
            c.danger
        } else {
            c.text_secondary
        };
        div()
            .id(id)
            .semantics(Role::Label, spoken(text), States::default())
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.s)
            .child(
                div()
                    .min_w_0()
                    .typeset(Type::Caption, theme)
                    .text_color(ink)
                    .child(inert_lines(text)),
            )
            .children(action.map(|action| action.height(Height::Compact)))
            .into_any_element()
    }

    fn as_json(cx: &mut Context<Self>) -> Button {
        Button::new("as-json", tr!("Edit as JSON"))
            .icon(Icon::Braces)
            .on_click(cx.listener(|this, _, window, cx| this.switch(Form::Json, window, cx)))
    }

    fn indent(at: &[usize], theme: &Theme) -> gpui::Pixels {
        let level = at.len().saturating_sub(1).min(8);
        let level = u8::try_from(level).unwrap_or(0);
        px(f32::from(level) * theme.shell.indent)
    }

    fn draw_row(
        &mut self,
        row: &Row,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        self.control(row, window, cx);
        match row {
            Row::Value(at) => self.draw_value(at, theme, cx),
            Row::Change(at) => self.draw_change(at, theme, cx),
            Row::Add(at) => self.draw_add(at, theme),
        }
    }

    fn line(
        &self,
        row: &Row,
        name: String,
        at: &[usize],
        theme: &Theme,
    ) -> Option<gpui::Stateful<Div>> {
        let focus = &self.controls.get(row)?.focus;
        let key = format!("{row:?}").to_lowercase().replace(' ', "");
        Some(
            div()
                .id(SharedString::from(key))
                .track_focus(focus)
                .semantics(Role::Group, name, States::default())
                .relative()
                .w_full()
                .pl(px(
                    f32::from(theme.space.s) + f32::from(Self::indent(at, theme))
                ))
                // The bar of the editor lies there once the fields are higher than it. The room is
                // always free, so that no button moves when the bar comes.
                .pr(px(theme.widths.scroll_bar[0]))
                .py(theme.space.xs),
        )
    }

    fn draw_add(&self, at: &[usize], theme: &Theme) -> Option<gpui::Stateful<Div>> {
        let row = Row::Add(at.to_vec());
        let select = self.controls.get(&row)?.kind.clone()?;
        let mut below = at.to_vec();
        below.push(0);
        let line = self.line(&row, self.adds(at), &below, theme)?;
        Some(
            line.flex()
                .items_center()
                .gap(theme.space.xs)
                .child(Icon::Plus.draw(theme.icon_s, theme.colors.text_muted))
                .child(
                    div()
                        .min_w_0()
                        .w(px(theme.widths.query.operator))
                        .child(select),
                ),
        )
    }

    fn draw_change(
        &self,
        at: &[usize],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let c = theme.colors;
        let row = Row::Change(at.to_vec());
        let controls = self.controls.get(&row)?;
        let Converted {
            kind,
            was,
            becomes,
            loses,
        } = {
            let drafts = self.drafts.borrow();
            self.known.converted(&drafts, at, || self.in_words(at))?
        };
        let title = tr!(
            "Change {field} to {kind}",
            field = self.label(at),
            kind = type_name(kind)
        );
        let fact = |id: &'static str, name: String, text: &str| {
            div()
                .id(id)
                .semantics(Role::Label, name.clone(), States::default())
                .valued(text.to_owned())
                .w_full()
                .flex()
                .items_start()
                .gap(theme.space.s)
                .child(
                    Self::quiet(&name, theme)
                        .flex_none()
                        .w(px(theme.widths.query.label)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .typeset(Type::MonoSmall, theme)
                        .text_color(c.text)
                        .child(inert_lines(text)),
                )
        };
        let [cancel, apply, _] = &controls.buttons;
        let (undo, make) = (at.to_vec(), at.to_vec());
        let confirm = if loses {
            Button::new("apply", tr!("Change it and lose that")).kind(Look::Danger)
        } else {
            Button::new("apply", tr!("Change the type")).kind(Look::Primary)
        };
        let loss = loses.then(|| {
            let said = if kind == Kind::Null {
                tr!("The value is lost: null holds nothing.")
            } else {
                tr!("The new value is not the same: part of the old one is lost.")
            };
            Self::note("loss", Status::Danger, &said, None, theme)
        });
        let line = self.line(&row, title.clone(), at, theme)?;
        Some(
            line.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.xs)
                    .p(theme.space.s)
                    .rounded(theme.radius_control)
                    .border(theme.hairline)
                    .border_color(c.border)
                    .bg(c.surface)
                    .child(
                        div()
                            .typeset(Type::Button, theme)
                            .text_color(c.text)
                            .child(inert_lines(&title)),
                    )
                    .child(fact("now", tr!("Now"), &was))
                    .child(fact("becomes", tr!("Becomes"), &becomes))
                    .children(loss)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(theme.space.s)
                            .child(
                                Button::new("keep", tr!("Keep the type"))
                                    .about(self.made)
                                    .height(Height::Compact)
                                    .focus(cancel.clone())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let row = Row::Value(undo.clone());
                                        this.look_at(None, row, window, cx);
                                    })),
                            )
                            .child(
                                confirm
                                    .about(self.made)
                                    .height(Height::Compact)
                                    .focus(apply.clone())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.convert(&make, window, cx);
                                    })),
                            ),
                    ),
            ),
        )
    }

    /// The buttons at the end of the row of a value.
    fn ends(
        &self,
        at: &[usize],
        label: &str,
        controls: &Controls,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let [up, down, remove] = &controls.buttons;
        let place = {
            let drafts = self.drafts.borrow();
            let parent = at.split_last().map(|(last, parent)| (*last, parent));
            parent.and_then(|(last, parent)| match find(drafts.entries(), parent) {
                Some((_, Draft::Array(items))) => Some((last, items.len())),
                _ => None,
            })
        };
        let mut row = div().flex_none().flex().items_center();
        if let Some((last, count)) = place {
            let (above, below, before) = (at.to_vec(), at.to_vec(), at.to_vec());
            let raise =
                Button::icon_only("up", Icon::ArrowUp, tr!("Move {field} up", field = label))
                    .about(self.made)
                    .height(Height::Compact)
                    .focus(up.clone());
            let lower = Button::icon_only(
                "down",
                Icon::ArrowDown,
                tr!("Move {field} down", field = label),
            )
            .about(self.made)
            .height(Height::Compact)
            .focus(down.clone());
            row = row
                .child(if last == 0 {
                    raise.disabled(tr!("It is the first."))
                } else {
                    raise.on_click(cx.listener(move |this, _, window, cx| {
                        this.shift(&above, true, window, cx);
                    }))
                })
                .child(if last.saturating_add(1) >= count {
                    lower.disabled(tr!("It is the last."))
                } else {
                    lower.on_click(cx.listener(move |this, _, window, cx| {
                        this.shift(&below, false, window, cx);
                    }))
                })
                .child(
                    Button::icon_only(
                        "insert",
                        Icon::Plus,
                        tr!("Insert a value before {field}", field = label),
                    )
                    .about(self.made)
                    .height(Height::Compact)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.insert(&before, window, cx);
                    })),
                );
        }
        let gone = at.to_vec();
        row.gap(theme.space.xxs).child(
            Button::icon_only("remove", Icon::X, tr!("Remove {field}", field = label))
                .about(self.made)
                .height(Height::Compact)
                .focus(remove.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.remove(&gone, window, cx);
                })),
        )
    }

    fn draw_value(
        &self,
        at: &[usize],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let c = theme.colors;
        let row = Row::Value(at.to_vec());
        let controls = self.controls.get(&row)?;
        let label = self.label(at);
        let open = self.closed.is_none();
        let drafts = self.drafts.borrow();
        let (name, draft) = find(drafts.entries(), at)?;
        let kind = draft.kind();
        let fixed = self.known.is_fixed(&drafts, at, draft);
        let holds = held(draft);
        let whole = matches!(draft, Draft::ReadOnly(_));
        // Of what may hold very much no value is made to draw it.
        let value = (holds.is_none() && !whole)
            .then(|| draft.value(drafts.this(), drafts.edition()).ok())
            .flatten();
        let verdict = drafts.seen();

        let mut notes = Vec::new();
        if open {
            if let Some(said) = name.and_then(broken_rule) {
                notes.push(Self::note("name", Status::Danger, &said, None, theme));
            } else if self.known.has_namesake(&drafts, at) {
                let place = at.to_vec();
                let action = Button::new("replace", tr!("Replace the other one"))
                    .about(self.made)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.replace_namesake(&place, window, cx);
                    }));
                notes.push(Self::note(
                    "namesake",
                    Status::Danger,
                    &namesake_words(),
                    Some(action),
                    theme,
                ));
            } else if let Some(fault) = &verdict.fault
                && fault.at.as_ref() == Some(&record_path(drafts.entries(), at))
                && self.known.is_readable(&drafts, at, draft)
            {
                notes.push(Self::note(
                    "fault",
                    Status::Danger,
                    &fault.said,
                    None,
                    theme,
                ));
            }
            if whole {
                let said =
                    tr!("FireCraft does not edit a value of this type. It stays exactly as it is.");
                notes.push(Self::note("fixed", Status::Info, &said, None, theme));
            } else if !fixed {
                let unfit = name.and_then(not_for_a_field).or_else(|| match draft {
                    Draft::String(text) => not_for_a_field(text),
                    Draft::Reference { path, .. } => not_for_a_field(path),
                    _ => None,
                });
                if let Some(said) = unfit
                    && (controls.value.is_none() || controls.name.is_none())
                {
                    let action = Self::as_json(cx);
                    notes.push(Self::note(
                        "unfit",
                        Status::Info,
                        &said,
                        Some(action),
                        theme,
                    ));
                }
            }
        }

        let twist = holds.is_some().then(|| {
            let folded = self.folded.contains(at);
            let place = at.to_vec();
            let (icon, name) = if folded {
                (
                    Icon::ChevronRight,
                    tr!("Unfold {field}", field = label.as_str()),
                )
            } else {
                (
                    Icon::ChevronDown,
                    tr!("Fold {field}", field = label.as_str()),
                )
            };
            Button::icon_only("fold", icon, name)
                .about(self.made)
                .height(Height::Compact)
                .expanded(!folded)
                .on_click(cx.listener(move |this, _, _, cx| this.fold(&place, cx)))
        });
        let mark = div()
            .flex_none()
            .w(theme.control_compact)
            .h(theme.control_compact)
            .flex()
            .items_center()
            .justify_center()
            .map(|el| match twist {
                Some(twist) => el.child(twist),
                None => el.child(DataIcon::of(kind).draw(theme.icon_s, c.text_muted)),
            });
        let still = |text: &str| {
            div()
                .min_h(theme.control_compact)
                .flex()
                .items_center()
                .typeset(Type::MonoSmall, theme)
                .text_color(c.text)
                .child(div().min_w_0().child(inert_lines(text)))
        };
        let [narrow, widest] = theme.widths.query.path;
        // The room of the bar is taken from the fields, not from what fits beside each other.
        let narrow = narrow - (theme.widths.scroll_bar[0] - f32::from(theme.space.s));
        let named = div()
            .flex_grow_1()
            .flex_basis(px(narrow))
            .min_w_0()
            .max_w(px(widest))
            .map(|el| match (&controls.name, name) {
                (Some(field), _) if open => el.child(field.clone()),
                (_, Some(name)) => el.child(still(name)),
                (_, None) => {
                    let number = at.last().map(ToString::to_string).unwrap_or_default();
                    el.child(still(&format!("[{number}]")))
                }
            });
        let typed =
            div()
                .flex_none()
                .w(px(theme.widths.query.kind))
                .map(|el| match &controls.kind {
                    Some(kind) if open => el.child(kind.clone()),
                    _ => {
                        el.child(Self::quiet(&type_name(kind), theme).min_h(theme.control_compact))
                    }
                });
        let shown = match (&controls.value, &holds) {
            (Some(value), _) if open => value.clone().into_any_element(),
            (_, Some(holds)) => Self::quiet(holds, theme)
                .min_h(theme.control_compact)
                .flex()
                .items_center()
                .into_any_element(),
            _ if kind == Kind::Null && open => div().into_any_element(),
            _ => {
                let text = match draft {
                    Draft::ReadOnly(value) => self
                        .known
                        .said(&drafts, at, || said(draft, Some(value), &self.drafts)),
                    _ => said(draft, value.as_ref(), &self.drafts),
                };
                still(&text).into_any_element()
            }
        };
        let refers = match draft {
            Draft::ReadOnly(value) => Some(value),
            _ => value.as_ref(),
        };
        let follow = match refers {
            Some(Value::Reference(reference)) => {
                let same = reference.database.project() == drafts.this().project();
                let button = Button::icon_only(
                    "follow",
                    Icon::ExternalLink,
                    tr!("Open what {field} refers to", field = label.as_str()),
                )
                .about(self.made)
                .height(Height::Compact);
                let reference = reference.clone();
                Some(if same {
                    button.on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(Event::Follow(reference.clone()));
                    }))
                } else {
                    button.disabled(tr!("It is in another project than this connection."))
                })
            }
            _ => None,
        };
        drop(drafts);
        let ends = open.then(|| self.ends(at, &label, controls, theme, cx));
        let line = self.line(&row, label.clone(), at, theme)?;
        let line = line.described(match &holds {
            Some(holds) => format!("{}, {holds}", type_name(kind)),
            None => type_name(kind),
        });
        Some(
            line.child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(theme.space.xs)
                    .child(mark)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .gap(theme.space.xs)
                            .child(named)
                            .child(typed)
                            .child(
                                div()
                                    .flex_grow_1()
                                    .flex_basis(px(narrow))
                                    .min_w_0()
                                    .flex()
                                    .gap(theme.space.xs)
                                    .child(div().flex_1().min_w_0().child(shown))
                                    .children(follow),
                            )
                            .children(notes),
                    )
                    .children(ends),
            ),
        )
    }

    /// The rows in view, with room for the others.
    fn drawn(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut before = self.rows.take();
        let mut built = before.iter().flat_map(|rows| {
            let built = rows.built.iter();
            built.filter_map(|at| rows.get(*at))
        });
        // Only what was drawn can hold the focus.
        let held = built
            .find(|row| {
                let controls = self.controls.get(row);
                controls.is_some_and(|it| it.focus.contains_focused(window, cx))
            })
            .cloned();
        if held.is_some() {
            self.wanted.clone_from(&held);
        }
        let column = self.column.read(cx);
        if let Some(rows) = &mut before {
            rows.measure(|row| column.height(row));
        }
        let mut rows = {
            let drafts = self.drafts.borrow();
            let closed = self.closed.is_some();
            before
                .filter(|rows| rows.are_of(&drafts, &self.folded, closed))
                .unwrap_or_else(|| {
                    Rows::new(&drafts, &self.folded, closed, |row| column.height(row))
                })
        };
        let last = rows.len().saturating_sub(1);
        let mut always = vec![0, last];
        if let Some(at) = self.wanted.as_ref().and_then(|row| rows.place_of(row)) {
            always.extend([at.saturating_sub(1), at, at.saturating_add(1).min(last)]);
        }
        let assumed = f32::from(theme.control_compact) + 2.0 * f32::from(theme.space.xs);
        // With the room that `render` leaves above and below the rows.
        let total = rows.heights.total(assumed) + 2.0 * f32::from(theme.space.xs);
        let view = column.view(&self.scroll, window, total);
        let pieces = rows.heights.pieces(assumed, view, &always);
        let mut drawn = Vec::new();
        for (piece, high) in pieces {
            match piece {
                Piece::Room(room) => drawn.push(inview::room(room).into_any_element()),
                Piece::Item(at) => {
                    let Some(row) = rows.get(at).cloned() else {
                        continue;
                    };
                    if let Some(line) = self.draw_row(&row, theme, window, cx) {
                        rows.built.push(at);
                        let gauge = inview::gauge(&self.column, &self.scroll, row, high);
                        drawn.push(line.child(gauge).into_any_element());
                    }
                }
            }
        }
        self.rows = Some(rows);
        drawn
    }
}

impl Focusable for FieldsEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let first = (self.form == Form::Fields)
            .then(|| self.first_of(&Row::Value(vec![0]), cx))
            .flatten();
        first.unwrap_or_else(|| self.json.focus_handle(cx))
    }
}

impl Render for FieldsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let refused = self.refused.clone().map(|said| {
            div().flex_none().p(theme.space.s).child(Self::note(
                "refused",
                Status::Danger,
                &said,
                None,
                &theme,
            ))
        });
        let body = if self.form == Form::Json {
            div()
                .w_full()
                .p(theme.space.s)
                .child(self.json.clone())
                .into_any_element()
        } else {
            let rows = self.drawn(&theme, window, cx);
            div()
                .relative()
                .w_full()
                .flex()
                .flex_col()
                .py(theme.space.xs)
                .child(inview::start(&self.column, &self.scroll))
                .children(rows)
                .into_any_element()
        };
        let tools = (self.form == Form::Json).then(|| self.draw_tools(&theme, window, cx));
        div()
            .id("fields-editor")
            .semantics(Role::Form, tr!("Fields being edited"), States::default())
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme.colors.canvas)
            .children(refused)
            .children(tools)
            .child(
                ScrollArea::new(
                    "edited-fields",
                    [tr!("Fields").into(), tr!("Fields, across").into()],
                    body,
                )
                .handle(self.scroll.clone())
                .down_only(),
            )
    }
}
