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

/// A field of the row.
#[derive(Clone, Debug)]
pub struct Field {
    name: SharedString,
    kind: SharedString,
    text: SharedString,
    value: Option<Value>,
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
        }
    }

    fn holds(&self, wanted: &str) -> bool {
        [&self.name, &self.text]
            .iter()
            .any(|text| text.to_lowercase().contains(wanted))
    }

    fn draw(&self, at: usize, theme: &Theme) -> Stateful<Div> {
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
    }
}

/// See the module documentation.
pub struct Details {
    title: SharedString,
    fields: Vec<Field>,
    filter: Entity<TextField>,
    _filtered: Subscription,
}

impl EventEmitter<Dismissed> for Details {}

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
            filter,
            _filtered: filtered,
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
            .map(|(at, field)| field.draw(at, &theme))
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
                            .min_w_0()
                            .truncate()
                            .typeset(Type::Button, &theme)
                            .child(inert(&self.title)),
                    )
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
