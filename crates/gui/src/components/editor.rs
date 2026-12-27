//! The editors of typed values (FS-081 to FS-085): one for each type that Firestore has, and
//! those of a list and of a map, which hold editors themselves. They know nothing of what the
//! value is for: they show a [`Draft`] and give it back changed.
//!
//! What is typed stays as it is typed, and the editor says under it why it is no value of its
//! type. It says nothing while nothing is typed: whoever owns the value knows whether it may be
//! missing.

use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::{DatabaseName, Edition, Kind, RangeRule};
use firecraft_model::typed_json::text::{
    format_bytes, format_bytes_hex, parse_bytes, parse_bytes_hex,
};
use firecraft_ui_core::app::data::failure;
use firecraft_ui_core::data_views::editors::{
    BytesForm, Draft, Entry, blank, may_add, retyped, text_error,
};
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::json::range_text;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Role, SharedString,
    Subscription, Task, Window, div, px,
};

use super::Use;
use super::button::{Button, Height, Kind as Look};
use super::choice::{Choice, Item};
use super::field::{self, Breaks, TextField};
use super::select::{self, Chosen, Select};
use super::toggle::Toggle;
use crate::files::{self, Bytes};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines};
use crate::theme::Theme;

/// The longest text that is put into a field of one line.
pub(super) const LONGEST: usize = 10_000;

/// The types that a value can be given, in the order they are offered.
pub(crate) const EVERY: [Kind; 11] = [
    Kind::String,
    Kind::Integer,
    Kind::Double,
    Kind::Boolean,
    Kind::Timestamp,
    Kind::Reference,
    Kind::GeoPoint,
    Kind::Bytes,
    Kind::Null,
    Kind::Array,
    Kind::Map,
];

/// The user changed the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Changed;

/// What a value may be here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub this: DatabaseName,
    pub edition: Edition,
    /// The types that can be chosen; with one or none, no choice is drawn.
    pub kinds: Vec<Kind>,
    /// The types that the values of a list can have, when fewer than an array takes.
    pub items: Option<Vec<Kind>>,
    /// How many arrays and maps the value is in.
    pub level: usize,
    /// What becomes of a pasted text with line breaks where a string or a name is typed.
    pub breaks: Breaks,
}

struct Child {
    id: u64,
    /// The name of a map's field.
    name: Option<Entity<TextField>>,
    value: Entity<ValueEditor>,
    _events: Vec<Subscription>,
}

/// The controls of one type.
enum Body {
    /// Nothing can be entered: a null, or a value that is only shown.
    Fixed,
    /// Bytes that are too long for a field of one line: how many they are.
    Many(usize),
    Truth,
    Text(Entity<TextField>),
    Reference {
        path: Entity<TextField>,
        database: Entity<TextField>,
    },
    Point([Entity<TextField>; 2]),
    Held(Vec<Child>),
}

/// See the module documentation.
pub struct ValueEditor {
    allowed: Allowed,
    draft: Draft,
    placeholder: Option<SharedString>,
    kind: Option<Entity<Select>>,
    body: Body,
    last: u64,
    add: FocusHandle,
    /// Whether bytes can be loaded from a file here.
    loads: bool,
    /// The file that is being chosen. Whatever takes the value's place lets go of it.
    loading: Option<Task<()>>,
    /// Why the last one was not loaded.
    refused: Option<String>,
    /// Of `true` and of `false`.
    truth: [FocusHandle; 2],
    events: Vec<Subscription>,
}

impl EventEmitter<Changed> for ValueEditor {}

/// The user pressed Enter in a field of the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entered;

impl EventEmitter<Entered> for ValueEditor {}

/// What an empty field of `kind` shows: an example, or that an empty text is one.
fn example(kind: Kind) -> SharedString {
    match kind {
        Kind::Integer => "42".into(),
        Kind::Double => "0.5".into(),
        Kind::Timestamp => tr!("2026-12-22T10:15:30Z").into(),
        Kind::Reference => "users/ada".into(),
        Kind::String => tr!("Empty text").into(),
        Kind::Bytes => tr!("No bytes").into(),
        _ => SharedString::default(),
    }
}

fn bytes_of(text: &str, form: BytesForm) -> Option<Vec<u8>> {
    match form {
        BytesForm::Base64 => parse_bytes(text),
        BytesForm::Hex => parse_bytes_hex(text),
    }
    .ok()
}

fn written(bytes: &[u8], form: BytesForm) -> String {
    match form {
        BytesForm::Base64 => format_bytes(bytes),
        BytesForm::Hex => format_bytes_hex(bytes),
    }
}

/// Whether two drafts are the same, or write the same bytes in two ways.
fn is_same(before: &Draft, now: &Draft) -> bool {
    let bytes = |draft: &Draft| match draft {
        Draft::Bytes { text, form } => bytes_of(text, *form),
        _ => None,
    };
    before == now || bytes(before).is_some_and(|before| bytes(now) == Some(before))
}

/// Whether bytes written as `text` are too long for a field of one line. They are not typed over
/// then, and can be replaced.
fn is_long(text: &str) -> bool {
    text.len() > LONGEST
}

impl ValueEditor {
    pub fn new(
        draft: Draft,
        allowed: Allowed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut editor = Self {
            allowed,
            draft: Draft::Null,
            placeholder: None,
            kind: None,
            body: Body::Fixed,
            last: 0,
            add: cx.focus_handle().tab_stop(true),
            loads: false,
            loading: None,
            refused: None,
            truth: [cx.focus_handle(), cx.focus_handle()],
            events: Vec::new(),
        };
        editor.build(draft, window, cx);
        editor
    }

    /// Offers to load bytes from a file, where files can be chosen (FS-081).
    #[must_use]
    pub const fn loads(mut self) -> Self {
        self.loads = true;
        self
    }

    /// Lets go of the file that is being chosen: nothing may be changed now.
    pub fn stop_loading(&mut self) {
        self.loading = None;
    }

    /// The value as it is typed.
    #[must_use]
    pub const fn draft(&self) -> &Draft {
        &self.draft
    }

    /// Shows `draft` as what `allowed` allows. Emits nothing.
    pub fn set(
        &mut self,
        draft: &Draft,
        allowed: Allowed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.draft != *draft || self.allowed != allowed {
            self.allowed = allowed;
            self.build(draft.clone(), window, cx);
        }
    }

    /// Shows `text` in the field while it is empty, in place of an example of the type.
    pub fn set_placeholder(&mut self, text: Option<SharedString>, cx: &mut Context<Self>) {
        if self.placeholder != text {
            self.placeholder = text;
            if let Body::Text(field) = &self.body {
                let shown = self
                    .placeholder
                    .clone()
                    .unwrap_or_else(|| example(self.draft.kind()));
                field.update(cx, |field, cx| field.set_placeholder(shown, cx));
            }
        }
    }

    fn text(
        &mut self,
        name: String,
        text: &str,
        example: SharedString,
        breaks: Breaks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        let field = cx.new(|cx| {
            TextField::new(name, breaks, window, cx)
                .label_hidden()
                .compact()
                .mono()
                .placeholder(example)
                .text(text)
        });
        let events = cx.subscribe_in(&field, window, |this, field, event, _, cx| match event {
            field::Event::Changed => this.gather(cx),
            field::Event::Submitted => cx.emit(Entered),
            field::Event::TooLong => field.update(cx, |field, cx| {
                field.set_error(Some(tr!("The text is too long for this field.").into()), cx);
            }),
            _ => {}
        });
        self.events.push(events);
        field
    }

    fn child(
        &mut self,
        name: Option<&str>,
        draft: Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Child {
        self.last = self.last.saturating_add(1);
        let parent = self.draft.kind();
        let level = self.allowed.level.saturating_add(1);
        let allowed = Allowed {
            kinds: self.kinds_in(parent),
            items: None,
            level,
            ..self.allowed.clone()
        };
        let value = cx.new(|cx| Self::new(draft, allowed, window, cx));
        let mut events = vec![cx.subscribe(&value, |this, _, _: &Changed, cx| this.gather(cx))];
        let name = name.map(|name| {
            let breaks = self.allowed.breaks.clone();
            let field = cx.new(|cx| {
                TextField::new(tr!("Name"), breaks, window, cx)
                    .label_hidden()
                    .compact()
                    .mono()
                    .placeholder(tr!("Name"))
                    .text(name)
            });
            events.push(cx.subscribe(&field, |this, _, event, cx| {
                if *event == field::Event::Changed {
                    this.gather(cx);
                }
            }));
            field
        });
        Child {
            id: self.last,
            name,
            value,
            _events: events,
        }
    }

    /// The types a value directly in one of `parent` can have.
    fn kinds_in(&self, parent: Kind) -> Vec<Kind> {
        let from = self.allowed.items.as_deref().unwrap_or(&EVERY);
        let (level, edition) = (self.allowed.level.saturating_add(1), self.allowed.edition);
        from.iter()
            .copied()
            .filter(|kind| may_add(parent, level, *kind, edition).is_ok())
            .collect()
    }

    /// Whether the type of the value can be chosen.
    fn chooses(&self) -> bool {
        self.allowed.kinds.len() > 1 && self.allowed.kinds.contains(&self.draft.kind())
    }

    fn build(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.events.clear();
        self.loading = None;
        self.refused = None;
        self.draft = draft;
        let kind = self.draft.kind();
        self.kind = self.chooses().then(|| {
            let options = self.allowed.kinds.iter();
            let options = options
                .map(|kind| select::Choice::new(type_name(*kind)))
                .collect();
            let chosen = self.allowed.kinds.iter().position(|one| *one == kind);
            let select = cx.new(|cx| {
                Select::new(tr!("Type"), options, chosen, cx)
                    .label_hidden()
                    .compact()
            });
            let events =
                cx.subscribe_in(&select, window, |this, _, chosen: &Chosen, window, cx| {
                    this.choose(chosen.0, window, cx);
                });
            self.events.push(events);
            select
        });
        let placeholder = self.placeholder.clone().unwrap_or_else(|| example(kind));
        self.body = match self.draft.clone() {
            Draft::Null | Draft::ReadOnly(_) => Body::Fixed,
            Draft::Boolean(_) => Body::Truth,
            Draft::Bytes { text, form } if is_long(&text) => {
                Body::Many(bytes_of(&text, form).map_or(0, |bytes| bytes.len()))
            }
            Draft::Integer(text)
            | Draft::Double(text)
            | Draft::Timestamp(text)
            | Draft::String(text)
            | Draft::Bytes { text, .. } => {
                let breaks = if kind == Kind::String {
                    self.allowed.breaks.clone()
                } else {
                    Breaks::AtEnd
                };
                Body::Text(self.text(tr!("Value"), &text, placeholder, breaks, window, cx))
            }
            Draft::Reference { path, database, .. } => Body::Reference {
                path: self.text(
                    tr!("Path"),
                    &path,
                    placeholder,
                    Breaks::of_path(),
                    window,
                    cx,
                ),
                database: self.text(
                    tr!("Database"),
                    &database,
                    tr!("Database ID").into(),
                    Breaks::of_path(),
                    window,
                    cx,
                ),
            },
            Draft::GeoPoint {
                latitude,
                longitude,
            } => Body::Point([
                self.text(
                    tr!("Latitude"),
                    &latitude,
                    tr!("Latitude").into(),
                    Breaks::AtEnd,
                    window,
                    cx,
                ),
                self.text(
                    tr!("Longitude"),
                    &longitude,
                    tr!("Longitude").into(),
                    Breaks::AtEnd,
                    window,
                    cx,
                ),
            ]),
            Draft::Array(items) => Body::Held(
                items
                    .into_iter()
                    .map(|item| self.child(None, item, window, cx))
                    .collect(),
            ),
            Draft::Map(entries) => Body::Held(
                entries
                    .into_iter()
                    .map(|entry| self.child(Some(&entry.name), entry.draft, window, cx))
                    .collect(),
            ),
        };
        self.judge(cx);
        cx.notify();
    }

    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (this, edition) = (&self.allowed.this, self.allowed.edition);
        let draft = self
            .allowed
            .kinds
            .get(at)
            .and_then(|kind| retyped(&self.draft, *kind, this, edition));
        if let Some(draft) = draft {
            let select = self.kind.clone();
            self.build(draft, window, cx);
            // The list that was used stays, and the focus with it.
            if select.is_some() {
                let events = select.as_ref().map(|select| {
                    cx.subscribe_in(select, window, |this, _, chosen: &Chosen, window, cx| {
                        this.choose(chosen.0, window, cx);
                    })
                });
                self.events.extend(events);
                self.kind = select;
            }
            cx.emit(Changed);
        }
    }

    /// Takes in what the controls hold.
    fn gather(&mut self, cx: &mut Context<Self>) {
        let read = |field: &Entity<TextField>| field.read(cx).value().to_owned();
        match (&mut self.draft, &self.body) {
            (
                Draft::Integer(held)
                | Draft::Double(held)
                | Draft::Timestamp(held)
                | Draft::String(held)
                | Draft::Bytes { text: held, .. },
                Body::Text(field),
            ) => *held = read(field),
            (
                Draft::Reference { path, database, .. },
                Body::Reference {
                    path: typed,
                    database: named,
                },
            ) => {
                *path = read(typed);
                *database = read(named);
            }
            (
                Draft::GeoPoint {
                    latitude,
                    longitude,
                },
                Body::Point([north, east]),
            ) => {
                *latitude = read(north);
                *longitude = read(east);
            }
            (Draft::Array(items), Body::Held(children)) => {
                *items = children
                    .iter()
                    .map(|child| child.value.read(cx).draft.clone())
                    .collect();
            }
            (Draft::Map(entries), Body::Held(children)) => {
                *entries = children
                    .iter()
                    .map(|child| Entry {
                        name: child.name.as_ref().map(read).unwrap_or_default(),
                        draft: child.value.read(cx).draft.clone(),
                    })
                    .collect();
            }
            _ => {}
        }
        self.refused = None;
        self.judge(cx);
        cx.emit(Changed);
        cx.notify();
    }

    /// Says at a field why what is typed there is no value of the type.
    fn judge(&self, cx: &mut Context<Self>) {
        let fault = self
            .draft
            .value(&self.allowed.this, self.allowed.edition)
            .err();
        let own = fault.as_ref().filter(|fault| fault.path.0.is_empty());
        let mut say = |field: &Entity<TextField>, error: Option<String>| {
            field.update(cx, |field, cx| {
                let error = error.filter(|_| !field.is_blank());
                field.set_error(error.map(SharedString::from), cx);
            });
        };
        let message = own.map(|fault| fault.message.clone());
        match &self.body {
            Body::Text(field) => say(field, message),
            Body::Reference { path, .. } => say(path, message),
            Body::Point([north, east]) => {
                use firecraft_model::typed_json::text::parse_double;
                if let Draft::GeoPoint {
                    latitude,
                    longitude,
                } = &self.draft
                {
                    let wrong = |text: &str| parse_double(text).err().map(text_error);
                    let (first, second) = (wrong(latitude), wrong(longitude));
                    let whole = message.filter(|_| first.is_none() && second.is_none());
                    say(north, first.or(whole));
                    say(east, second);
                }
            }
            Body::Held(children) => {
                // A name is wrong at its own field, a value in its own editor.
                let at = fault.as_ref().and_then(|fault| {
                    let [firecraft_ui_core::data_views::diff::Step::Field(name)] =
                        fault.path.0.as_slice()
                    else {
                        return None;
                    };
                    Some((name.clone(), fault.message.clone()))
                });
                for child in children {
                    let Some(field) = &child.name else { continue };
                    let own = child.value.read(cx).draft.clone();
                    let sound = own.value(&self.allowed.this, self.allowed.edition).is_ok();
                    let said = at
                        .as_ref()
                        .filter(|(name, _)| sound && field.read(cx).value() == name)
                        .map(|(_, message)| SharedString::from(message.clone()));
                    field.update(cx, |field, cx| field.set_error(said, cx));
                }
            }
            Body::Fixed | Body::Truth | Body::Many(_) => {}
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Body::Held(children) = &self.body else {
            return;
        };
        // Like the one before it: a list is mostly of one type.
        let last = children
            .last()
            .map(|child| child.value.read(cx).draft.kind());
        let allowed = self.kinds_in(self.draft.kind());
        let kind = last
            .filter(|kind| allowed.contains(kind))
            .or_else(|| allowed.first().copied())
            .unwrap_or(Kind::String);
        let draft = blank(kind, &self.allowed.this).unwrap_or(Draft::Null);
        let name = matches!(self.draft, Draft::Map(_)).then_some("");
        let child = self.child(name, draft, window, cx);
        let focus = match &child.name {
            Some(name) => name.focus_handle(cx),
            None => child.value.focus_handle(cx),
        };
        if let Body::Held(children) = &mut self.body {
            children.push(child);
        }
        window.focus(&focus, cx);
        self.gather(cx);
    }

    fn remove(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Body::Held(children) = &mut self.body else {
            return;
        };
        let Some(at) = children.iter().position(|child| child.id == id) else {
            return;
        };
        children.remove(at);
        let next = children.get(at).or_else(|| children.last());
        let focus = next.map_or_else(
            || self.add.clone(),
            |child| match &child.name {
                Some(name) => name.focus_handle(cx),
                None => child.value.focus_handle(cx),
            },
        );
        window.focus(&focus, cx);
        self.gather(cx);
    }

    fn set_form(&mut self, form: BytesForm, cx: &mut Context<Self>) {
        let (Draft::Bytes { text, form: held }, Body::Text(field)) = (&mut self.draft, &self.body)
        else {
            return;
        };
        let bytes = bytes_of(text, *held);
        *held = form;
        if let Some(bytes) = bytes {
            *text = written(&bytes, form);
            let text = text.clone();
            field.update(cx, |field, cx| field.set(text, cx));
        }
        self.judge(cx);
        cx.emit(Changed);
        cx.notify();
    }

    /// Asks for a file, and puts its bytes in place of those that are here: not in place of what
    /// was typed while the file was being chosen.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let limit = self.allowed.edition.max_value_bytes();
        let most = usize::try_from(limit).unwrap_or(usize::MAX);
        let Some(chosen) = files::read(most, cx) else {
            return;
        };
        let before = self.draft.clone();
        self.loading = Some(cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            // The value may be gone with what showed it.
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = None;
                if matches!(chosen, Ok(Some(_))) && !is_same(&before, &this.draft) {
                    this.refused = Some(tr!(
                        "The bytes were changed while the file was being chosen, so it was not \
                         loaded. Choose Load from a file again to replace them."
                    ));
                    cx.notify();
                    return;
                }
                this.loaded(chosen, window, cx);
            });
        }));
    }

    fn loaded(
        &mut self,
        chosen: Result<Option<Bytes>, Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Draft::Bytes { form, .. } = &self.draft else {
            return;
        };
        let form = *form;
        self.refused = None;
        match chosen {
            // A cancel in the picker changes nothing and says nothing.
            Ok(None) => {}
            Ok(Some(Bytes::Fit(bytes))) => {
                let text = written(&bytes, form);
                self.build(Draft::Bytes { text, form }, window, cx);
                window.focus(&self.focus_handle(cx), cx);
                cx.emit(Changed);
            }
            Ok(Some(Bytes::Large)) => {
                let limit = self.allowed.edition.max_value_bytes();
                let why = range_text(RangeRule::BytesSize { limit });
                self.refused = Some(tr!(
                    "The file is too large, and nothing was changed. {reason}",
                    reason = why
                ));
            }
            Err(error) => {
                let report = failure(&error);
                self.refused = Some(tr!(
                    "{what} {next} Code {code}",
                    what = report.message,
                    next = report.next_step,
                    code = report.detail
                ));
            }
        }
        cx.notify();
    }

    /// Lets go of bytes that are too long to be typed over.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = blank(Kind::Bytes, &self.allowed.this) {
            self.build(draft, window, cx);
            window.focus(&self.focus_handle(cx), cx);
            cx.emit(Changed);
        }
    }

    fn file_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        (self.loads && files::can_be_chosen(cx)).then(|| {
            let button = Button::new("load", tr!("Load from a file…"))
                .icon(Icon::FileText)
                .height(Height::Compact)
                .focus(self.add.clone());
            if self.loading.is_some() {
                button.usable(Use::Busy)
            } else {
                button.on_click(cx.listener(|this, _, window, cx| this.load(window, cx)))
            }
        })
    }

    fn set_truth(&mut self, truth: bool, cx: &mut Context<Self>) {
        self.draft = Draft::Boolean(truth);
        cx.emit(Changed);
        cx.notify();
    }

    fn set_other(&mut self, other: bool, cx: &mut Context<Self>) {
        if let Draft::Reference { other_database, .. } = &mut self.draft {
            *other_database = other;
        }
        self.judge(cx);
        cx.emit(Changed);
        cx.notify();
    }

    fn held(&self, children: &[Child], theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors;
        let map = matches!(self.draft, Draft::Map(_));
        let rows = children.iter().enumerate().map(|(at, child)| {
            let number = at.saturating_add(1).to_string();
            let id = child.id;
            let name = if map {
                tr!("Field {number}", number = number.as_str())
            } else {
                tr!("Value {number}", number = number.as_str())
            };
            // A name and its value stand below each other where they do not fit beside.
            let both = px(theme.widths.query.kind + theme.widths.query.path[0]);
            let mark = (!map).then(|| {
                div()
                    .flex_none()
                    .min_w(theme.space.l)
                    .h(theme.control_compact)
                    .flex()
                    .items_center()
                    .justify_end()
                    .typeset(Type::Caption, theme)
                    .text_color(c.text_muted)
                    .child(number.clone())
            });
            let named = child.name.clone().map(|name| {
                div()
                    .flex_grow_1()
                    .flex_basis(px(theme.widths.query.path[0]))
                    .min_w_0()
                    .max_w(px(theme.widths.query.path[1]))
                    .child(name)
            });
            div()
                .id(("held", id))
                .semantics(Role::Group, name, States::default())
                .w_full()
                .flex()
                .items_start()
                .gap(theme.space.xs)
                .children(mark)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(theme.space.xs)
                        .children(named)
                        .child(
                            div()
                                .flex_grow_1()
                                .flex_basis(both)
                                .min_w_0()
                                .child(child.value.clone()),
                        ),
                )
                .child(
                    Button::icon_only("remove", Icon::X, tr!("Remove {number}", number = number))
                        .height(Height::Compact)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.remove(id, window, cx);
                        })),
                )
        });
        let label = if map {
            tr!("Add a field")
        } else {
            tr!("Add a value")
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.xs)
            .when(self.kind.is_some(), |el| {
                el.pl(theme.space.s)
                    .border_l(theme.mark)
                    .border_color(c.border)
            })
            .children(rows)
            .child(
                Button::new("add", label)
                    .icon(Icon::Plus)
                    .kind(Look::Quiet)
                    .height(Height::Compact)
                    .focus(self.add.clone())
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
            )
            .into_any_element()
    }

    fn note(text: &str, theme: &Theme) -> AnyElement {
        div()
            .min_h(theme.control_compact)
            .flex()
            .items_center()
            .typeset(Type::Caption, theme)
            .text_color(theme.colors.text_muted)
            .child(inert_lines(text))
            .into_any_element()
    }

    /// Why a file was not loaded.
    fn refusal(&self, theme: &Theme) -> Option<AnyElement> {
        let said = self.refused.as_ref()?;
        let line = div()
            .id("not-loaded")
            .semantics(Role::Alert, said.clone(), States::default())
            .typeset(Type::Caption, theme)
            .text_color(theme.colors.danger)
            .child(inert_lines(said));
        Some(line.into_any_element())
    }

    /// The controls beside the type, and those that need the whole width below it.
    fn parts(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Option<AnyElement>) {
        let row = || div().w_full().flex().flex_wrap().gap(theme.space.xs);
        let least = px(theme.widths.query.path[0]);
        let wide = |field: &Entity<TextField>| {
            div()
                .flex_grow_1()
                .flex_basis(least)
                .min_w_0()
                .child(field.clone())
        };
        match (&self.body, &self.draft) {
            (Body::Truth, Draft::Boolean(truth)) => {
                let items = vec![Item::new("true", "true"), Item::new("false", "false")];
                let choice = Choice::segments("truth", tr!("Value"), items, usize::from(!*truth))
                    .compact()
                    .focused_by(self.truth.to_vec())
                    .on_choose(cx.processor(|this: &mut Self, at: usize, _, cx| {
                        this.set_truth(at == 0, cx);
                    }));
                (Some(div().flex().child(choice).into_any_element()), None)
            }
            (Body::Text(field), Draft::Bytes { form, .. }) => {
                let items = vec![
                    Item::new("base64", tr!("Base64")),
                    Item::new("hex", tr!("Hex")),
                ];
                let choice = Choice::segments(
                    "form",
                    tr!("Bytes as"),
                    items,
                    usize::from(*form == BytesForm::Hex),
                )
                .compact()
                .on_choose(cx.processor(|this: &mut Self, at: usize, _, cx| {
                    let form = if at == 0 {
                        BytesForm::Base64
                    } else {
                        BytesForm::Hex
                    };
                    this.set_form(form, cx);
                }));
                let row = row()
                    .child(wide(field))
                    .child(choice)
                    .children(self.file_button(cx));
                (Some(row.into_any_element()), self.refusal(theme))
            }
            (Body::Many(count), _) => {
                let said = tr!(
                    one: "{count} byte, too long to be typed here",
                    other: "{count} bytes, too long to be typed here",
                    count = *count
                );
                let clear = Button::new("clear", tr!("Remove the bytes"))
                    .height(Height::Compact)
                    .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx)));
                let load = self.file_button(cx);
                let clear = if load.is_none() {
                    clear.focus(self.add.clone())
                } else {
                    clear
                };
                let row = row()
                    .child(
                        div()
                            .flex_grow_1()
                            .flex_basis(least)
                            .min_w_0()
                            .child(Self::note(&said, theme)),
                    )
                    .children(load)
                    .child(clear);
                (Some(row.into_any_element()), self.refusal(theme))
            }
            (Body::Text(field), _) => (Some(field.clone().into_any_element()), None),
            (
                Body::Reference { path, database },
                Draft::Reference {
                    other_database,
                    project,
                    ..
                },
            ) => {
                let other = *other_database;
                let below = match project {
                    Some(project) => Self::note(
                        &tr!("In the project {project}", project = project.as_str()),
                        theme,
                    ),
                    None => row()
                        .items_center()
                        .child(
                            Toggle::checkbox("other", tr!("In another database"), other).on_change(
                                cx.processor(|this: &mut Self, on: bool, _, cx| {
                                    this.set_other(on, cx);
                                }),
                            ),
                        )
                        .when(other, |el| el.child(wide(database)))
                        .into_any_element(),
                };
                (Some(path.clone().into_any_element()), Some(below))
            }
            (Body::Point(fields), _) => (
                Some(
                    row()
                        .children(fields.each_ref().map(wide))
                        .into_any_element(),
                ),
                None,
            ),
            (Body::Held(children), _) => (None, Some(self.held(children, theme, cx))),
            (_, Draft::ReadOnly(value)) => {
                let kind = type_name(value.kind());
                let text = tr!("{kind}: it is kept as it is", kind = kind);
                (Some(Self::note(&text, theme)), None)
            }
            _ => (None, None),
        }
    }
}

impl Focusable for ValueEditor {
    /// The control that a value is entered with first.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.body {
            Body::Text(field) | Body::Reference { path: field, .. } | Body::Point([field, _]) => {
                field.focus_handle(cx)
            }
            Body::Held(children) => children.first().map_or_else(
                || self.add.clone(),
                |child| match &child.name {
                    Some(name) => name.focus_handle(cx),
                    None => child.value.focus_handle(cx),
                },
            ),
            Body::Fixed | Body::Truth | Body::Many(_) => match (&self.kind, &self.draft) {
                (Some(kind), _) => kind.focus_handle(cx),
                (None, Draft::Boolean(truth)) => {
                    let [yes, no] = &self.truth;
                    if *truth { yes.clone() } else { no.clone() }
                }
                (None, _) => self.add.clone(),
            },
        }
    }
}

impl Render for ValueEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let (beside, below) = self.parts(&theme, cx);
        let kind = self
            .kind
            .clone()
            .map(|kind| div().flex_none().w(px(theme.widths.query.kind)).child(kind));
        let row = (kind.is_some() || beside.is_some()).then(|| {
            div()
                .w_full()
                .flex()
                .items_start()
                .flex_wrap()
                .gap(theme.space.xs)
                .children(kind)
                .children(beside.map(|beside| {
                    div()
                        .flex_grow_1()
                        .flex_basis(px(theme.widths.query.path[0]))
                        .min_w_0()
                        .child(beside)
                }))
        });
        div()
            .id("value-editor")
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .children(row)
            .children(below)
    }
}
