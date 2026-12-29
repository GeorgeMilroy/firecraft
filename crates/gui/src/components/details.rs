//! The panel beside a table with the fields of one row: each with its type and its whole value,
//! and a filter over both. The view draws it beside the table, never over it, and drops it when
//! it is [`Dismissed`].
//!
//! Only the fields in view are built, and beside them those whose button Tab goes to next.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyView, App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, Role, ScrollHandle, SharedString, Stateful, Subscription, Window,
    div, px,
};

use super::Use;
use super::button::{Button, Height, Kind};
use super::choice::{Choice, Item};
use super::field::{self, Breaks, TextField};
use super::inview::{self, Column, Piece};
use super::scroll::ScrollArea;
use super::table::{frame_around, label_edge};
use super::tooltip::{Tip, attach};
use super::value::{Value, json};
use crate::icons::{DataIcon, Draw as _, Icon};
use crate::keys;
use crate::semantics::{Describe as _, States, in_one_line};
use crate::text::{Type, Typeset as _, capitals, inert, inert_lines};
use crate::theme::Theme;
use firecraft_i18n::tr;
use firecraft_ui_core::data_views::search::Found;
use firecraft_ui_core::data_views::value::approximately_label;
use firecraft_ui_core::shortcuts;

/// How many fields are measured for the height of all of them.
const PAGE: usize = 60;

/// How many lines the path of the row takes at most. It is said whole.
pub(crate) const PATH_LINES: usize = 3;

/// The user closed the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dismissed;

/// What the user asks to open from the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    /// The row itself, in a view of its own.
    Row,
    /// The row, to be edited.
    Edit,
    /// What the field at this place refers to.
    Field(usize),
    /// The same, in a tab of its own: a press with Ctrl (Command on macOS).
    Beside(usize),
    /// The same, to be shown over the view.
    Peek(usize),
    /// The section at this place among those offered.
    Section(usize),
    /// The JSON with the types of its values, or without them.
    Typed(bool),
    /// The JSON on the clipboard.
    Copy,
    /// The row, to be edited as Typed JSON.
    EditJson,
}

/// What the panel shows below its title in place of the fields.
#[derive(Clone, Default)]
pub enum Body {
    /// The fields, with the filter over them.
    #[default]
    Fields,
    /// The row as JSON, with its types or without them. A `large` one is drawn without colors and
    /// folding (UX-111).
    Json {
        text: AnyView,
        typed: bool,
        large: bool,
    },
    /// What is known of the row besides its fields.
    Facts(AnyView),
}

/// A field of the row.
#[derive(Clone, Debug)]
pub struct Field {
    name: SharedString,
    kind: SharedString,
    text: SharedString,
    /// The text is a label that stands for an empty value.
    is_label: bool,
    value: Option<Value>,
    link: Option<SharedString>,
    /// Why the link cannot be opened.
    closed: Option<SharedString>,
    /// What there is to say of the value besides its type.
    about: Option<SharedString>,
    /// It is not shown exactly, which `about` explains.
    approximate: bool,
}

/// The line that says that the value above or below it is not shown exactly (UX-066).
pub(crate) fn approximately(theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(theme.space.xs)
        .typeset(Type::Caption, theme)
        .text_color(theme.colors.text_secondary)
        .child(DataIcon::Approximate.draw(theme.icon_xs, theme.colors.warning))
        .child(approximately_label())
}

impl Field {
    /// A field with a value of one type, which `kind` names.
    #[must_use]
    pub fn new(
        name: impl Into<SharedString>,
        kind: impl Into<SharedString>,
        text: impl Into<SharedString>,
        value: Value,
    ) -> Self {
        Self {
            name: name.into(),
            kind: kind.into(),
            text: text.into(),
            is_label: false,
            value: Some(value),
            link: None,
            closed: None,
            about: None,
            approximate: false,
        }
    }

    /// A field that holds others, with its value as JSON.
    #[must_use]
    pub fn json(
        name: impl Into<SharedString>,
        kind: impl Into<SharedString>,
        text: impl Into<SharedString>,
    ) -> Self {
        Self {
            name: name.into(),
            kind: kind.into(),
            text: text.into(),
            is_label: false,
            value: None,
            link: None,
            closed: None,
            about: None,
            approximate: false,
        }
    }

    /// The text is a label that stands for an empty value, and has the edge of one in a table.
    #[must_use]
    pub fn label(self) -> Self {
        Self {
            is_label: true,
            ..self
        }
    }

    /// Says `about` of the value: the same time in another zone, for example. It can have several
    /// lines, and holds nothing of the user's.
    #[must_use]
    pub fn about(self, about: impl Into<SharedString>) -> Self {
        Self {
            about: Some(about.into()),
            ..self
        }
    }

    /// Is marked as not shown exactly, for the reasons in `about` (UX-066).
    #[must_use]
    pub fn approximate(self, about: impl Into<SharedString>) -> Self {
        Self {
            approximate: true,
            ..self.about(about)
        }
    }

    /// Its button cannot be pressed, for this `reason`.
    #[must_use]
    pub fn unless(self, reason: impl Into<SharedString>) -> Self {
        Self {
            closed: Some(reason.into()),
            ..self
        }
    }

    /// Refers to something that a button named `name` opens.
    #[must_use]
    pub fn opens(self, name: impl Into<SharedString>) -> Self {
        Self {
            link: Some(name.into()),
            ..self
        }
    }

    fn holds(&self, wanted: &str) -> bool {
        [&self.name, &self.text]
            .iter()
            .any(|text| text.to_lowercase().contains(wanted))
    }

    /// `found` says whether its name, and its value, holds a match of Find.
    fn draw(
        &self,
        at: usize,
        found: [Found; 2],
        link: Option<FocusHandle>,
        theme: &Theme,
        cx: &Context<Details>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let mut said = self.kind.to_string();
        if let Some(about) = &self.about {
            said = in_one_line(&format!("{said}\n{about}"));
        }
        if found.contains(&Found::Current) {
            said = tr!("Current match. {about}", about = said.as_str());
        }
        let tip = self.about.clone().map(Tip::new);
        div()
            .id(("field", at))
            .relative()
            .semantics(Role::Label, self.name.clone(), States::default())
            .described(said)
            .valued(self.text.clone())
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .px(theme.space.m)
            .py(theme.space.s)
            .border_b(theme.hairline)
            .border_color(c.border)
            .child(
                div()
                    .relative()
                    .children(frame_around(found[0], theme))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme.space.s)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .typeset(Type::Button, theme)
                            .child(inert(&self.name)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .typeset(Type::Label, theme)
                            .text_color(c.text_muted)
                            .child(inert(&capitals(&self.kind))),
                    ),
            )
            .child(
                attach(div().id("value").relative(), tip, false, theme)
                    .children(frame_around(found[1], theme))
                    .w_full()
                    .typeset(Type::Data, theme)
                    .text_color(self.value.map_or(c.text, |value| value.ink(&c)))
                    .when(self.value == Some(Value::Null), Styled::italic)
                    .map(|el| match self.value {
                        Some(_) if self.is_label => el.child(label_edge(inert(&self.text), theme)),
                        Some(_) => el.child(div().relative().child(inert_lines(&self.text))),
                        None => el.child(div().relative().child(json(&self.text, theme))),
                    }),
            )
            .children(self.approximate.then(|| approximately(theme)))
            .children(self.link.clone().zip(link).map(|(link, focus)| {
                let peeks = cx.listener(move |_, event: &KeyDownEvent, window, cx| {
                    if keys::is(shortcuts::PEEK, event) {
                        cx.stop_propagation();
                        window.prevent_default();
                        cx.emit(Opened::Peek(at));
                    }
                });
                // Before the button itself takes the key as a press.
                div().flex().capture_key_down(peeks).child(
                    Button::new("open-field", link)
                        .shown(tr!("Open"))
                        .icon(Icon::ExternalLink)
                        .height(Height::Compact)
                        .focus(focus)
                        .usable(self.closed.clone().map_or(Use::Ready, Use::Disabled))
                        .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                            let held = event.modifiers();
                            cx.emit(if held.alt {
                                Opened::Peek(at)
                            } else if keys::command(held) {
                                Opened::Beside(at)
                            } else {
                                Opened::Field(at)
                            });
                        })),
                )
            }))
    }
}

/// Says whether the name and the value of a field hold a match of Find.
pub type Finds = Rc<dyn Fn(usize) -> [Found; 2]>;

/// See the module documentation.
pub struct Details {
    /// The panel as a whole.
    place: FocusHandle,
    title: SharedString,
    /// Where the row is, when it can be of more than one place.
    path: Option<SharedString>,
    /// Not all of its fields were asked for, which the title says itself.
    in_part: bool,
    fields: Vec<Field>,
    /// The name of the button that opens the row itself.
    open: Option<SharedString>,
    /// What is around it names it and closes it.
    bare: bool,
    /// The names of the sections to choose from, and the chosen one.
    sections: Option<(Vec<Item>, usize)>,
    body: Body,
    /// What the user has to know of the row.
    warning: Option<SharedString>,
    /// The button that edits the row, and whether it can be edited now.
    edit: Option<(FocusHandle, Use)>,
    filter: Entity<TextField>,
    /// The fields that fit the filter, in their order.
    fits: Vec<usize>,
    /// The focus of the buttons that were built last.
    links: HashMap<usize, FocusHandle>,
    column: Entity<Column<usize>>,
    scroll: ScrollHandle,
    /// Counts the changes of the fields that are shown.
    version: u64,
    /// What Find found in the name and the value of a field, by its place among those shown.
    found: Option<Finds>,
    _filtered: Subscription,
}

impl EventEmitter<Dismissed> for Details {}
impl EventEmitter<Opened> for Details {}

impl Details {
    /// `title` says which row it is, such as "Row 9 of 50".
    pub fn new(
        title: impl Into<SharedString>,
        fields: Vec<Field>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| {
            let name = tr!("Filter fields and values");
            TextField::new(name.clone(), Breaks::AtEnd, window, cx)
                .search()
                .label_hidden()
                .placeholder(name)
        });
        let filtered = cx.subscribe(&filter, |this, _, event, cx| {
            if *event == field::Event::Changed {
                this.sift(cx);
                cx.notify();
            }
        });
        Self {
            place: cx.focus_handle(),
            title: title.into(),
            in_part: false,
            path: None,
            fits: (0..fields.len()).collect(),
            fields,
            open: None,
            bare: false,
            sections: None,
            body: Body::Fields,
            warning: None,
            edit: None,
            filter,
            links: HashMap::new(),
            column: cx.new(|_| Column::default()),
            scroll: ScrollHandle::new(),
            version: 0,
            found: None,
            _filtered: filtered,
        }
    }

    /// Whether something in the panel has the focus.
    #[must_use]
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.place.contains_focused(window, cx)
    }

    /// Counts the changes of what [`Self::texts`] gives.
    #[must_use]
    pub const fn version(&self) -> u64 {
        self.version
    }

    /// The names and the values of the fields that are shown.
    #[must_use]
    pub fn texts(&self) -> Vec<[SharedString; 2]> {
        let fields = self.fits.iter().filter_map(|at| self.fields.get(*at));
        fields
            .map(|field| [field.name.clone(), field.text.clone()])
            .collect()
    }

    /// Frames what Find found, or nothing any more.
    pub fn set_found(&mut self, found: Option<Finds>, cx: &mut Context<Self>) {
        self.found = found;
        cx.notify();
    }

    /// Brings the field at `place` among those shown into view.
    pub fn go_to(&mut self, place: usize, cx: &mut Context<Self>) {
        let assumed = Self::assumed(&Theme::of(cx));
        let column = self.column.read(cx);
        let high = |at: &usize| column.height(at).unwrap_or(assumed);
        let before: f32 = self.fits.iter().take(place).map(high).sum();
        let own = self.fits.get(place).map_or(assumed, high);
        let now = self.scroll.offset();
        let (from, view) = (
            -f32::from(now.y),
            f32::from(self.scroll.bounds().size.height),
        );
        if before < from || before + own > from + view {
            let most = f32::from(self.scroll.max_offset().y);
            self.scroll
                .set_offset(gpui::point(now.x, px(-before.min(most))));
        }
        cx.notify();
    }

    /// The height of a field whose value takes one line: its name, the value and the room around
    /// them.
    fn assumed(theme: &Theme) -> f32 {
        let line = |step: Type| f32::from(step.size(theme)) * theme.line_height;
        line(Type::Button)
            + line(Type::Data)
            + f32::from(theme.space.xs)
            + 2.0 * f32::from(theme.space.s)
            + f32::from(theme.hairline)
    }

    fn sift(&mut self, cx: &App) {
        self.version = self.version.wrapping_add(1);
        let wanted = self.filter.read(cx).value().trim().to_lowercase();
        let fields = self.fields.iter().enumerate();
        self.fits = fields
            .filter(|(_, field)| wanted.is_empty() || field.holds(&wanted))
            .map(|(at, _)| at)
            .collect();
    }

    /// The places among the fitting fields that are built though they are not in `view`: the
    /// field whose button has the focus, and those whose buttons Tab goes to from there, from
    /// what is in view and from outside.
    fn reached(&self, seen: &[usize], window: &Window) -> Vec<usize> {
        let is_link = |place: &usize| {
            let field = self.fits.get(*place).and_then(|at| self.fields.get(*at));
            field.is_some_and(|field| field.link.is_some())
        };
        let before = |place: usize| (0..place).rev().find(is_link);
        let after = |place: usize| (place.saturating_add(1)..self.fits.len()).find(is_link);
        let held = self
            .links
            .iter()
            .find(|(_, focus)| focus.is_focused(window));
        let held = held.and_then(|(at, _)| self.fits.iter().position(|it| it == at));
        let ends = [
            (0..self.fits.len()).find(is_link),
            (0..self.fits.len()).rev().find(is_link),
            held,
        ];
        let next = [seen.first(), held.as_ref()].map(|place| before(*place?));
        let previous = [seen.last(), held.as_ref()].map(|place| after(*place?));
        ends.into_iter()
            .chain(next)
            .chain(previous)
            .flatten()
            .collect()
    }

    /// The fields in view, with room for the others.
    fn drawn(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let column = self.column.read(cx);
        let assumed = Self::assumed(theme);
        let high = |place: usize| {
            let at = self.fits.get(place);
            at.and_then(|at| column.height(at)).unwrap_or(assumed)
        };
        let count = self.fits.len();
        let total = (0..count).map(high).sum();
        let view = column.view(&self.scroll, window, total);
        let seen: Vec<usize> = inview::pieces(count, high, view, &[])
            .into_iter()
            .filter_map(|piece| match piece {
                Piece::Item(place) => Some(place),
                Piece::Room(_) => None,
            })
            .collect();
        let always = self.reached(&seen, window);
        let pieces: Vec<(Piece, f32)> = inview::pieces(count, high, view, &always)
            .into_iter()
            .map(|piece| match piece {
                Piece::Item(place) => (piece, high(place)),
                Piece::Room(room) => (piece, room),
            })
            .collect();
        let mut links = HashMap::new();
        let drawn = pieces
            .into_iter()
            .filter_map(|(piece, high)| {
                let place = match piece {
                    Piece::Room(room) => return Some(inview::room(room).into_any_element()),
                    Piece::Item(place) => place,
                };
                let at = *self.fits.get(place)?;
                let field = self.fields.get(at)?;
                let link = field.link.is_some().then(|| {
                    let kept = self.links.get(&at).cloned();
                    kept.unwrap_or_else(|| cx.focus_handle()).tab_stop(true)
                });
                if let Some(link) = &link {
                    links.insert(at, link.clone());
                }
                let found = self
                    .found
                    .as_ref()
                    .map_or_else(Default::default, |found| found(place));
                Some(
                    field
                        .draw(at, found, link, theme, cx)
                        .aria_position_in_set(place.saturating_add(1))
                        .aria_size_of_set(count)
                        .child(inview::gauge(&self.column, &self.scroll, at, high))
                        .into_any_element(),
                )
            })
            .collect();
        self.links = links;
        drawn
    }

    /// Offers to open the row itself, with a button of this name.
    #[must_use]
    pub fn opens(self, name: impl Into<SharedString>) -> Self {
        Self {
            open: Some(name.into()),
            ..self
        }
    }

    /// Says below the title that the row is at `path`, which then names the panel, with the same
    /// mark as the title where the row is shown `in_part`.
    pub fn set_path(&mut self, path: Option<String>, in_part: bool, cx: &mut Context<Self>) {
        let path = path.map(SharedString::from);
        if (&self.path, self.in_part) != (&path, in_part) {
            self.path = path;
            self.in_part = in_part;
            cx.notify();
        }
    }

    /// Why no field is shown. The filter is not named for a row that has nothing to filter, and one
    /// that was read in part can have other fields.
    fn none_said(&self) -> String {
        if !self.fields.is_empty() {
            tr!("No field matches.")
        } else if self.in_part {
            tr!("The document has none of the fields that were asked for.")
        } else {
            tr!("The document exists and holds no field.")
        }
    }

    /// What the panel is called.
    fn name(&self) -> SharedString {
        match &self.path {
            Some(path) if self.in_part => tr!("{id} (partial)", id = path.as_ref()).into(),
            Some(path) => path.clone(),
            None => self.title.clone(),
        }
    }

    /// Without its own title and buttons, inside something that has them.
    #[must_use]
    pub fn bare(self) -> Self {
        Self { bare: true, ..self }
    }

    /// The height that all of it takes when every line fits its width.
    #[must_use]
    pub fn tall(&self, theme: &Theme) -> f32 {
        let line = f32::from(Type::Data.size(theme)) * theme.line_height;
        let more = |field: &Field| field.text.lines().skip(1).count();
        let link = f32::from(theme.control) + f32::from(theme.space.xs);
        let high = |field: &Field| {
            let link = if field.link.is_some() { link } else { 0.0 };
            #[allow(
                clippy::cast_precision_loss,
                reason = "a count of lines, of which few fit"
            )]
            let more = more(field) as f32;
            more.mul_add(line, Self::assumed(theme) + link)
        };
        let filter = f32::from(theme.control) + 2.0 * f32::from(theme.space.s);
        // No window has room for more of them.
        let fields: f32 = self.fields.iter().take(PAGE).map(high).sum();
        fields + filter + 3.0 * f32::from(theme.hairline)
    }

    /// Offers to edit the row with a button that takes `focus`, while `usable` lets it.
    pub fn set_edit(&mut self, focus: &FocusHandle, usable: Use, cx: &mut Context<Self>) {
        let edit = Some((focus.clone(), usable));
        if self.edit != edit {
            self.edit = edit;
            cx.notify();
        }
    }

    /// Offers `items` as the sections of the panel, of which the one at `chosen` is `body`.
    pub fn set_sections(
        &mut self,
        items: Vec<Item>,
        chosen: usize,
        body: Body,
        cx: &mut Context<Self>,
    ) {
        self.sections = Some((items, chosen));
        self.body = body;
        cx.notify();
    }

    /// Says `warning` over what is shown, or nothing any more.
    pub fn set_warning(&mut self, warning: Option<String>, cx: &mut Context<Self>) {
        let warning = warning.map(SharedString::from);
        if self.warning != warning {
            self.warning = warning;
            cx.notify();
        }
    }

    /// Whether the fields are shown, which Find searches here.
    #[must_use]
    pub const fn shows_fields(&self) -> bool {
        matches!(self.body, Body::Fields)
    }

    /// The choice between the sections.
    fn choice(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (items, chosen) = self.sections.clone()?;
        let choose = cx.listener(|_, at: &usize, _, cx| cx.emit(Opened::Section(*at)));
        let choice = Choice::segments("details-section", tr!("Show"), items, chosen)
            .compact()
            .on_choose(move |at, window, cx| choose(&at, window, cx));
        let row = div()
            .flex_none()
            .w_full()
            .px(theme.space.s)
            .pt(theme.space.s);
        Some(row.child(choice))
    }

    /// The line over the JSON: which JSON it is, copying it, and editing it.
    fn json_line(&self, typed: bool, large: bool, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let choose = cx.listener(|_, at: &usize, _, cx| cx.emit(Opened::Typed(*at == 0)));
        let forms = vec![
            Item::new("typed", tr!("Typed")),
            Item::new("plain", tr!("Plain")),
        ];
        let forms = Choice::segments("details-json", tr!("JSON as"), forms, usize::from(!typed))
            .compact()
            .on_choose(move |at, window, cx| choose(&at, window, cx));
        let copy = Button::new("details-copy", tr!("Copy all"))
            .icon(Icon::Copy)
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Opened::Copy)));
        let edit = self.edit.as_ref().map(|(_, usable)| {
            Button::new("details-edit-json", tr!("Edit as Typed JSON"))
                .icon(Icon::Pencil)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .usable(usable.clone())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Opened::EditJson)))
        });
        let lossy = (!typed).then(|| {
            let said = tr!("Plain JSON loses the types of values.");
            ("details-plain", said, theme.colors.text_secondary)
        });
        let large = large.then(|| {
            let said = tr!("The text is above 1 MiB, so it is drawn without colors and folding.");
            ("details-large", said, theme.colors.warning)
        });
        let line = div().flex_none().w_full().flex().flex_wrap().items_center();
        line.gap(theme.space.xs)
            .p(theme.space.s)
            .border_b(theme.hairline)
            .border_color(theme.colors.border)
            .child(forms)
            .child(copy)
            .children(edit)
            .children(large.into_iter().chain(lossy).map(|(id, said, ink)| {
                div()
                    .id(id)
                    .semantics(Role::Label, said.clone(), States::default())
                    .typeset(Type::Caption, theme)
                    .text_color(ink)
                    .child(said)
            }))
    }

    /// Shows the same row again, whose fields may have changed. What is in view and what has the
    /// focus stay.
    pub fn renew(&mut self, fields: Vec<Field>, cx: &mut Context<Self>) {
        let names = fields.iter().enumerate();
        let now: HashMap<&SharedString, usize> = names.map(|(at, it)| (&it.name, at)).collect();
        let place = |at: &usize| now.get(&self.fields.get(*at)?.name).copied();
        let links = std::mem::take(&mut self.links).into_iter();
        self.links = links
            .filter_map(|(at, focus)| Some((place(&at)?, focus)))
            .collect();
        self.column.update(cx, |column, _| column.rename(place));
        self.fields = fields;
        self.sift(cx);
        cx.notify();
    }

    /// Shows another row. The filter stays.
    pub fn set(
        &mut self,
        title: impl Into<SharedString>,
        fields: Vec<Field>,
        cx: &mut Context<Self>,
    ) {
        self.title = title.into();
        self.fields = fields;
        self.sift(cx);
        self.links.clear();
        self.column.update(cx, |column, _| column.forget());
        self.scroll.set_offset(gpui::Point::default());
        cx.notify();
    }
}

impl Focusable for Details {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let at_end = inview::is_at_end(&self.scroll);
        let fields = self.drawn(&theme, window, cx);
        let none = self.fits.is_empty();
        let panel = div()
            .id("details")
            .track_focus(&self.place)
            .semantics(Role::Complementary, self.name(), States::default())
            .size_full()
            .flex()
            .flex_col()
            .bg(c.surface)
            .text_color(c.text)
            .children((!self.bare).then(|| {
                div()
                    .flex_none()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(theme.space.m)
                    .pr(theme.space.s)
                    .pt(theme.space.s)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .typeset(Type::Button, &theme)
                            .child(inert(&self.title)),
                    )
                    .children(self.edit.clone().map(|(focus, usable)| {
                        Button::new("edit-row", tr!("Edit"))
                            .icon(Icon::Pencil)
                            .kind(Kind::Quiet)
                            .height(Height::Compact)
                            .focus(focus)
                            .usable(usable)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Opened::Edit)))
                    }))
                    .children(self.open.clone().map(|open| {
                        Button::icon_only("open-row", Icon::ExternalLink, open)
                            .height(Height::Compact)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Opened::Row)))
                    }))
                    .child(
                        Button::icon_only("close", Icon::X, tr!("Close the details"))
                            .height(Height::Compact)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Dismissed))),
                    )
            }))
            .children(self.path.clone().map(|path| {
                div()
                    .id("details-path")
                    .semantics(Role::Label, path.clone(), States::default())
                    .flex_none()
                    .w_full()
                    .px(theme.space.m)
                    .typeset(Type::MonoSmall, &theme)
                    .text_color(c.text_secondary)
                    // The ID, at its end, is the title.
                    .line_clamp(PATH_LINES)
                    .text_ellipsis()
                    .child(inert(&path))
            }))
            .children(self.choice(&theme, cx))
            .children(self.warning.clone().map(|warning| {
                div()
                    .id("details-warning")
                    .semantics(Role::Label, warning.clone(), States::default())
                    .flex_none()
                    .w_full()
                    .px(theme.space.m)
                    .pt(theme.space.s)
                    .typeset(Type::Small, &theme)
                    .text_color(c.warning)
                    .child(warning)
            }));
        let whole = match &self.body {
            Body::Fields => None,
            Body::Json { text, typed, large } => {
                let line = self.json_line(*typed, *large, &theme, cx);
                let text = text.clone();
                Some(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .child(line)
                        .child(div().flex_1().min_h_0().w_full().child(text)),
                )
            }
            Body::Facts(facts) => Some(div().size_full().child(facts.clone())),
        };
        if let Some(whole) = whole {
            return panel.child(div().flex_1().min_h_0().w_full().child(whole));
        }
        panel
            .child(
                div()
                    .flex_none()
                    .p(theme.space.s)
                    .border_b(theme.hairline)
                    .border_color(c.border)
                    .child(self.filter.clone()),
            )
            .child(
                div().flex_1().min_h_0().flex().flex_col().child(
                    ScrollArea::new(
                        "fields",
                        [tr!("Details").into(), tr!("Details, across").into()],
                        div()
                            .relative()
                            .w_full()
                            .flex()
                            .flex_col()
                            .child(inview::start(&self.column, &self.scroll))
                            .children(fields)
                            .when(at_end, |el| el.child(inview::stay_at_end(&self.scroll)))
                            .when(none, |el| {
                                let said = self.none_said();
                                el.child(
                                    div()
                                        .id("no-fields")
                                        .semantics(Role::Label, said.clone(), States::default())
                                        .p(theme.space.m)
                                        .typeset(Type::Small, &theme)
                                        .text_color(c.text_muted)
                                        .child(said),
                                )
                            }),
                    )
                    .handle(self.scroll.clone())
                    .down_only(),
                ),
            )
    }
}
