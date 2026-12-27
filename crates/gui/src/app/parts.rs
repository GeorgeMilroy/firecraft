//! The small pieces the screens are made of. Text here comes from the translation layer or from
//! outside, and is drawn inert either way.

use gpui::accesskit::Live;
use gpui::prelude::*;
use gpui::{AnyElement, Div, ElementId, Pixels, Rgba, Role, SharedString, Stateful, div, px};

use firecraft_i18n::tr;
use firecraft_ui_core::app::shell::Region;
use firecraft_ui_core::app::view::ErrorReport;
use firecraft_ui_core::data_views::value;
use firecraft_ui_core::status::{Environment, Status};

use crate::components::form;
use crate::components::selectable::{CopyButton, Part, Selectable};
use crate::components::spinner::spinner;
use crate::components::tag::{Tag, Tone};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, capitals, inert_lines, spoken, spoken_lines};
use crate::theme::Theme;

/// A place `by` further on.
pub(super) fn plus(at: Pixels, by: Pixels) -> Pixels {
    px(f32::from(at) + f32::from(by))
}

/// A region of the window.
pub(super) fn region(id: &'static str, region: Region, role: Role) -> Stateful<Div> {
    div()
        .id(id)
        .semantics(role, region.name(), States::default())
}

/// The identity of something that stands for `text`, such as an ID, among others of its `kind`:
/// the text as it is, since two that are drawn alike may differ.
pub(super) fn id_of(kind: &'static str, text: &str) -> ElementId {
    ElementId::from((ElementId::from(kind), SharedString::from(text.to_owned())))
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

/// Text that says what became of something away from the focus: it is announced, as `spoken_as`,
/// when it appears and when it changes (UX-127).
pub(super) fn told(
    id: impl Into<ElementId>,
    text: &str,
    spoken_as: &str,
    (step, color): (Type, Rgba),
    theme: &Theme,
) -> Stateful<Div> {
    words(text, step, color, theme)
        .id(id)
        .semantics(Role::Status, spoken(spoken_as), polite())
}

/// The states of what is announced without interrupting (UX-127).
pub(super) fn polite() -> States {
    States {
        live: Some(Live::Polite),
        ..States::default()
    }
}

/// A long text of its own, called `name`, all of which can be selected.
pub(super) fn long(name: &str, text: &str, step: Type, color: Rgba) -> Selectable {
    let parts = Part::all_of(text, step, color);
    Selectable::new(id_of("text", name), name.to_owned(), parts)
}

/// The whole of an ID or a path, however long, on lines of its own.
pub(super) fn whole(path: &str, step: Type, color: Rgba) -> Selectable {
    whole_of([path], step, color)
}

/// The whole of each of `paths`, one below the other, which can be selected together. Whoever
/// makes a document chooses its ID: a line break in it is marked, as every other hidden character
/// is.
pub(super) fn whole_of<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    step: Type,
    color: Rgba,
) -> Selectable {
    let paths: Vec<String> = paths.into_iter().map(|path| value::inert(path).0).collect();
    let parts: Vec<Vec<Part>> = paths
        .iter()
        .map(|path| Part::all_of(path, step, color))
        .collect();
    let counts: Vec<usize> = parts.iter().map(Vec::len).collect();
    let id = id_of("paths", &paths.join("\n"));
    let parts = parts.into_iter().flatten().collect();
    Selectable::new(id, tr!("Path"), parts).arranged(move |blocks, theme| {
        let mut blocks = blocks.into_iter();
        let lines = paths.into_iter().zip(counts).map(|(path, count)| {
            div()
                .w_full()
                .min_w_0()
                .children(blocks.by_ref().take(count).collect::<Vec<_>>())
                .id(id_of("path", &path))
                .semantics(Role::Label, path, States::default())
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xxs)
            .children(lines.collect::<Vec<_>>())
            .into_any_element()
    })
}

/// The last part of a path, or an ID, as a title names it: marked in the same way, and only its
/// two ends when it is long.
pub(super) fn short(path: &str) -> String {
    short_name(path.rsplit('/').next().unwrap_or(path))
}

/// The name of a field as a title names it: like [`short`], but a slash in it is a part of it.
pub(super) fn short_name(name: &str) -> String {
    /// How many characters a title has room for, and how many of them are of the end.
    const MOST: usize = 60;
    const END: usize = 15;
    let name = value::inert(name).0;
    let length = name.chars().count();
    if length <= MOST {
        return name;
    }
    let start = name.chars().take(MOST.saturating_sub(END));
    let end = name.chars().skip(length.saturating_sub(END));
    start.chain(['…']).chain(end).collect()
}

pub(super) fn heading(text: &str, step: Type, theme: &Theme) -> Stateful<Div> {
    words(text, step, theme.colors.text, theme)
        .id(id_of("heading", text))
        .semantics(Role::Heading, spoken(text), States::default())
}

/// The heading over a group of rows, drawn small and in capitals.
pub(super) fn caption(text: &str, theme: &Theme) -> Stateful<Div> {
    words(&capitals(text), Type::Label, theme.colors.text_muted, theme)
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
        &text.replace('\n', " "),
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
    let parts: Vec<(&String, Type, Rgba)> = [
        (&report.category, Type::Button, c.text),
        (&report.message, Type::Small, c.text),
        (&report.next_step, Type::Small, c.text),
        (&report.detail, Type::MonoSmall, c.text_secondary),
    ]
    .into_iter()
    .filter(|(part, ..)| !part.is_empty())
    .collect();
    let all = |between: &str| {
        let said: Vec<&str> = parts.iter().map(|(part, ..)| part.as_str()).collect();
        said.join(between)
    };
    // Without a code there is nothing to report, and the message can be selected.
    // What is copied is the text as it is drawn, with its marks, and all of it.
    let copy = (!report.detail.is_empty()).then(|| {
        let told = spoken_lines(&all("\n"));
        CopyButton::new("copy-details", tr!("Copy details"), told.to_string())
    });
    let actions = actions
        .into_iter()
        .chain(copy.map(IntoElement::into_any_element))
        .collect();
    let drawn = parts
        .iter()
        .map(|(part, step, color)| Part::new(part, *step, *color))
        .collect();
    let body = div().w_full().child(
        Selectable::new("message", tr!("Error message"), drawn).arranged(|blocks, theme| {
            div()
                .flex()
                .flex_col()
                .gap(theme.space.xs)
                .children(blocks)
                .into_any_element()
        }),
    );
    notice(id.into(), Status::Danger, &all(" "), body, actions, theme)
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

/// Rows in one rounded group, with a fine line between them: settings, facts and services.
pub(super) fn rows_of(rows: impl IntoIterator<Item = AnyElement>, theme: &Theme) -> Div {
    let mut group = card(theme);
    for (at, row) in rows.into_iter().enumerate() {
        group = group.when(at > 0, |el| el.child(line(theme))).child(
            div()
                .w_full()
                .px(theme.space.m)
                .py(theme.space.s)
                .child(row),
        );
    }
    group
}

/// A group under its small label.
pub(super) fn titled(title: &str, group: Div, theme: &Theme) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space.s)
        .child(caption(title, theme))
        .child(group)
}

/// `control` with its name, which it says itself too: beside it, or above it when `stacked`.
pub(super) fn labelled(name: &str, control: impl IntoElement, stacked: bool, theme: &Theme) -> Div {
    let row = div().w_full().flex();
    if stacked {
        row.flex_col()
            .items_start()
            .gap(theme.space.xs)
            .child(words(name, Type::Button, theme.colors.text, theme))
            .child(control)
    } else {
        row.items_start()
            .gap(theme.space.m)
            .child(form::beside(name, theme))
            .child(div().flex_1().min_w_0().flex().child(control))
    }
}

/// Facts in a group, each a name and its value, side by side where there is room. The values can
/// be selected.
pub(super) fn facts(rows: &[(String, String, Type)], stacked: bool, theme: &Theme) -> Div {
    let names: Vec<String> = rows.iter().map(|(name, ..)| name.clone()).collect();
    let id = id_of("facts", &names.join("/"));
    let parts = rows
        .iter()
        .map(|(name, value, step)| Part::new(value, *step, theme.colors.text).named(name))
        .collect();
    let said: Vec<SharedString> = rows
        .iter()
        .map(|(name, value, _)| spoken(&format!("{name}: {value}")))
        .collect();
    let arrange = move |values: Vec<AnyElement>, theme: &Theme| {
        let rows = names.iter().zip(said).zip(values);
        let rows = rows.map(|((name, said), value)| fact(name, said, value, stacked, theme));
        rows_of(rows, theme).into_any_element()
    };
    let group = Selectable::new(id, tr!("Details"), parts).arranged(arrange);
    div().w_full().child(group)
}

fn fact(
    name: &str,
    said: SharedString,
    value: AnyElement,
    stacked: bool,
    theme: &Theme,
) -> AnyElement {
    div()
        .id(id_of("fact", name))
        .semantics(Role::Label, said, States::default())
        .w_full()
        .flex()
        .map(|el| {
            if stacked {
                el.flex_col().items_start().gap(theme.space.xxs)
            } else {
                el.items_center().gap(theme.space.m)
            }
        })
        .child(
            words(name, Type::Small, theme.colors.text_secondary, theme)
                .flex_none()
                .when(!stacked, |el| el.w(px(theme.widths.label))),
        )
        .child(
            div()
                .min_w_0()
                .max_w_full()
                .when(!stacked, Styled::flex_1)
                .child(value),
        )
        .into_any_element()
}
