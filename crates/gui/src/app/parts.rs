//! The small pieces the screens are made of. Text here comes from the translation layer or from
//! outside, and is drawn inert either way.

use gpui::accesskit::Live;
use gpui::prelude::*;
use gpui::{AnyElement, Div, ElementId, Pixels, Rgba, Role, Stateful, div, px};

use firecraft_ui_core::app::view::ErrorReport;
use firecraft_ui_core::status::{Environment, Status};

use crate::components::spinner::spinner;
use crate::components::tag::{Tag, Tone};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines, spoken};
use crate::theme::Theme;

/// A place `by` further on.
pub(super) fn plus(at: Pixels, by: Pixels) -> Pixels {
    px(f32::from(at) + f32::from(by))
}

/// The identity of something that stands for `text`, such as an ID, among others of its `kind`.
pub(super) fn id_of(kind: &'static str, text: &str) -> ElementId {
    ElementId::from((ElementId::from(kind), spoken(text)))
}

pub(super) const fn tone(status: Status) -> Tone {
    match status {
        Status::Danger => Tone::Danger,
        Status::Warning => Tone::Warning,
        Status::Success => Tone::Success,
        Status::Info => Tone::Info,
    }
}

/// Text inside something that already says it to assistive technology.
pub(super) fn words(text: &str, step: Type, color: Rgba, theme: &Theme) -> Div {
    div()
        .min_w_0()
        .typeset(step, theme)
        .text_color(color)
        .child(inert_lines(text))
}

/// Text that stands for itself.
pub(super) fn say(text: &str, step: Type, color: Rgba, theme: &Theme) -> Stateful<Div> {
    words(text, step, color, theme)
        .id(id_of("said", text))
        .semantics(Role::Label, spoken(text), States::default())
}

pub(super) fn heading(text: &str, step: Type, theme: &Theme) -> Stateful<Div> {
    words(text, step, theme.colors.text, theme)
        .id(id_of("heading", text))
        .semantics(Role::Heading, spoken(text), States::default())
}

/// The heading over a group of rows.
pub(super) fn caption(text: &str, theme: &Theme) -> Stateful<Div> {
    words(text, Type::Button, theme.colors.text_secondary, theme)
        .id(id_of("caption", text))
        .semantics(Role::Heading, spoken(text), States::default())
}

pub(super) fn environment_tag(environment: Environment) -> Tag {
    Tag::new("environment", environment.name())
        .tone(tone(environment.status()))
        .icon(environment.icon())
}

/// The square with the mark of a project's environment, or of something else in a list.
pub(super) fn tile(icon: Icon, tone: Tone, theme: &Theme) -> Div {
    let (mark, ground) = tone.colors(&theme.colors);
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(theme.widths.tile))
        .rounded(theme.radius_control)
        .bg(ground)
        // The neutral ground is that of a row under the pointer: the edge keeps the tile's shape.
        .when(tone == Tone::Neutral, |el| {
            el.border(theme.hairline).border_color(theme.colors.border)
        })
        .child(icon.draw(theme.icon_m, mark))
}

/// The quiet surface rows lie on.
pub(super) fn card(theme: &Theme) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(theme.radius_card)
        .border(theme.hairline)
        .border_color(theme.colors.border)
        .bg(theme.colors.surface)
}

pub(super) fn line(theme: &Theme) -> Div {
    div()
        .flex_none()
        .w_full()
        .h(theme.hairline)
        .bg(theme.colors.border)
}

/// A notice across a view that stays while it holds, with what can be done about it.
pub(super) fn banner(
    id: impl Into<ElementId>,
    status: Status,
    text: &str,
    actions: Vec<AnyElement>,
    theme: &Theme,
) -> Stateful<Div> {
    notice(
        id.into(),
        status,
        text,
        words(text, Type::Small, theme.colors.text, theme),
        actions,
        theme,
    )
}

fn notice(
    id: ElementId,
    status: Status,
    name: &str,
    body: Div,
    actions: Vec<AnyElement>,
    theme: &Theme,
) -> Stateful<Div> {
    let (mark, ground) = tone(status).colors(&theme.colors);
    let urgent = status == Status::Danger;
    div()
        .id(id)
        .semantics(
            if urgent { Role::Alert } else { Role::Status },
            spoken(name),
            States {
                live: Some(if urgent {
                    Live::Assertive
                } else {
                    Live::Polite
                }),
                ..States::default()
            },
        )
        .w_full()
        .flex()
        .items_start()
        .gap(theme.space.m)
        .p(theme.space.m)
        .rounded(theme.radius_control)
        .bg(ground)
        .child(
            div()
                .flex_none()
                .pt(theme.space.xxs)
                .child(status.icon().draw(theme.icon_s, mark)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .child(body)
                .when(!actions.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(theme.space.s)
                            .children(actions),
                    )
                }),
        )
}

/// What failed, why, and what to do next.
pub(super) fn failure(
    id: impl Into<ElementId>,
    report: &ErrorReport,
    actions: Vec<AnyElement>,
    theme: &Theme,
) -> Stateful<Div> {
    let c = theme.colors;
    let said = [
        &report.category,
        &report.message,
        &report.next_step,
        &report.detail,
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .cloned()
    .collect::<Vec<_>>()
    .join(" ");
    let body = div()
        .flex()
        .flex_col()
        .gap(theme.space.xs)
        .when(!report.category.is_empty(), |el| {
            el.child(words(&report.category, Type::Button, c.text, theme))
        })
        .child(words(&report.message, Type::Small, c.text, theme))
        .when(!report.next_step.is_empty(), |el| {
            el.child(words(&report.next_step, Type::Small, c.text, theme))
        })
        .when(!report.detail.is_empty(), |el| {
            el.child(words(
                &report.detail,
                Type::MonoSmall,
                c.text_secondary,
                theme,
            ))
        });
    notice(id.into(), Status::Danger, &said, body, actions, theme)
}

pub(super) fn loading(id: impl Into<ElementId>, text: &str, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .semantics(
            Role::Status,
            spoken(text),
            States {
                busy: true,
                live: Some(Live::Polite),
                ..States::default()
            },
        )
        .flex()
        .items_center()
        .gap(theme.space.m)
        .py(theme.space.s)
        .child(spinner(
            "turning",
            theme.icon_s,
            theme.colors.accent.into(),
            theme,
        ))
        .child(words(text, Type::Small, theme.colors.text_secondary, theme))
}

/// A place with nothing in it: what belongs there and how it gets there.
pub(super) fn empty(
    icon: Icon,
    title: &str,
    text: &str,
    action: Option<AnyElement>,
    theme: &Theme,
) -> Div {
    let c = theme.colors;
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(theme.space.s)
        .px(theme.space.l)
        .py(theme.space.xxl)
        .child(tile(icon, Tone::Neutral, theme).mb(theme.space.s))
        .child(heading(title, Type::Heading, theme).text_center())
        .child(
            say(text, Type::Small, c.text_secondary, theme)
                .max_w(px(theme.widths.dialog))
                .text_center(),
        )
        .children(action.map(|action| div().pt(theme.space.m).child(action)))
}

/// Facts as names and values, side by side where there is room.
pub(super) fn facts(rows: &[(String, String, Type)], stacked: bool, theme: &Theme) -> Div {
    let c = theme.colors;
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space.s)
        .children(rows.iter().map(|(name, value, step)| {
            div()
                .id(id_of("fact", name))
                .semantics(
                    Role::Label,
                    spoken(&format!("{name}: {value}")),
                    States::default(),
                )
                .flex()
                .items_start()
                .map(|el| {
                    if stacked {
                        el.flex_col().gap(theme.space.xxs)
                    } else {
                        el.gap(theme.space.l)
                    }
                })
                .child(
                    words(name, Type::Small, c.text_secondary, theme)
                        .flex_none()
                        .when(!stacked, |el| el.w(px(theme.widths.key_column))),
                )
                .child(words(value, *step, c.text, theme).flex_1())
        }))
}
