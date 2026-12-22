//! The panel beside a table with the fields of one row: each with its type and its whole value,
//! and a filter over both. The view draws it beside the table, never over it, and drops it when
//! it is [`Dismissed`].

use gpui::prelude::*;
use gpui::{
    App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Role,
    SharedString, Stateful, Subscription, Window, div,
};

use super::button::{Button, Height};
use super::field::{self, TextField};
use super::scroll::ScrollArea;
use super::value::{Value, json};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, capitals, inert, inert_lines};
use crate::theme::Theme;
use firecraft_i18n::tr;

/// The user closed the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dismissed;

/// What the user asks to open from the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    /// The row itself, in a view of its own.
    Row,
    /// What the field at this place refers to.
    Field(usize),
}

/// A field of the row.
#[derive(Clone, Debug)]
pub struct Field {
    name: SharedString,
    kind: SharedString,
    text: SharedString,
    value: Option<Value>,
    link: Option<SharedString>,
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
            value: Some(value),
            link: None,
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
            value: None,
            link: None,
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

    fn draw(&self, at: usize, theme: &Theme, cx: &Context<Details>) -> Stateful<Div> {
        let c = theme.colors;
        div()
            .id(("field", at))
            .semantics(Role::Label, self.name.clone(), States::default())
            .described(self.kind.clone())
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
                div()
                    .w_full()
                    .typeset(Type::MonoSmall, theme)
                    .text_color(self.value.map_or(c.text, |value| value.ink(&c)))
                    .when(self.value == Some(Value::Null), Styled::italic)
                    .map(|el| match self.value {
                        Some(_) => el.child(inert_lines(&self.text)),
                        None => el.child(json(&self.text, theme)),
                    }),
            )
            .children(self.link.clone().map(|link| {
                div().flex().child(
                    Button::new("open-field", link)
                        .shown(tr!("Open"))
                        .icon(Icon::ExternalLink)
                        .height(Height::Compact)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Opened::Field(at)))),
                )
            }))
    }
}

/// See the module documentation.
pub struct Details {
    title: SharedString,
    fields: Vec<Field>,
    /// The name of the button that opens the row itself.
    open: Option<SharedString>,
    filter: Entity<TextField>,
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
            TextField::new(name.clone(), window, cx)
                .search()
                .label_hidden()
                .placeholder(name)
        });
        let filtered = cx.subscribe(&filter, |_, _, event, cx| {
            if *event == field::Event::Changed {
                cx.notify();
            }
        });
        Self {
            title: title.into(),
            fields,
            open: None,
            filter,
            _filtered: filtered,
        }
    }

    /// Offers to open the row itself, with a button of this name.
    #[must_use]
    pub fn opens(self, name: impl Into<SharedString>) -> Self {
        Self {
            open: Some(name.into()),
            ..self
        }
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
        cx.notify();
    }
}

impl Focusable for Details {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let wanted = self.filter.read(cx).value().trim().to_lowercase();
        let fields: Vec<_> = self
            .fields
            .iter()
            .enumerate()
            .filter(|(_, field)| field.holds(&wanted))
            .map(|(at, field)| field.draw(at, &theme, cx))
            .collect();
        let none = fields.is_empty();
        div()
            .id("details")
            .semantics(Role::Complementary, self.title.clone(), States::default())
            .size_full()
            .flex()
            .flex_col()
            .bg(c.surface)
            .text_color(c.text)
            .child(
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
                    .children(self.open.clone().map(|open| {
                        Button::icon_only("open-row", Icon::ExternalLink, open)
                            .height(Height::Compact)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Opened::Row)))
                    }))
                    .child(
                        Button::icon_only("close", Icon::X, tr!("Close the details"))
                            .height(Height::Compact)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Dismissed))),
                    ),
            )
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
                            .w_full()
                            .flex()
                            .flex_col()
                            .children(fields)
                            .when(none, |el| {
                                el.child(
                                    div()
                                        .p(theme.space.m)
                                        .typeset(Type::Small, &theme)
                                        .text_color(c.text_muted)
                                        .child(tr!("No field matches.")),
                                )
                            }),
                    )
                    .down_only(),
                ),
            )
    }
}
