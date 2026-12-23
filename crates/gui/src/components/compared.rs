//! The versions of one value, each around the first place where they differ, with what is left
//! out in words and buttons to see it (UX-114, FS-084). What is shown of them is
//! `firecraft_ui_core::data_views::compared`'s.

use firecraft_i18n::tr;
use firecraft_ui_core::data_views::compared::{Compared, Excerpt};
use gpui::prelude::*;
use gpui::{App, ClickEvent, Context, Div, Role, SharedString, Window, div};

use super::button::{Button, Height, Kind as Look};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines, inert_pieces};
use crate::theme::Theme;

fn aside(text: &str, theme: &Theme) -> Div {
    div()
        .w_full()
        .typeset(Type::Caption, theme)
        .text_color(theme.colors.text_secondary)
        .child(inert_lines(text))
}

/// What is shown of one version, and its type beside it.
pub(super) fn version(excerpt: &Excerpt, theme: &Theme) -> Div {
    let c = theme.colors;
    let text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .children(excerpt.left_before().map(|left| aside(&left, theme)))
        .map(|el| {
            if excerpt.empty {
                return el.child(aside(&tr!("an empty text"), theme));
            }
            el.children(inert_pieces(&excerpt.text).into_iter().map(|piece| {
                div()
                    .w_full()
                    .typeset(Type::MonoSmall, theme)
                    .text_color(c.text)
                    .child(piece)
            }))
        })
        .children(excerpt.left_after().map(|left| aside(&left, theme)));
    let kind = div()
        .flex_none()
        .typeset(Type::Caption, theme)
        .text_color(c.text_muted)
        .child(inert_lines(&excerpt.kind));
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_start()
        .gap(theme.space.s)
        .child(text)
        .child(kind)
}

/// What cannot be seen of how the versions differ, and the buttons that show more of them.
/// `more` shows more before, with `true`, or after.
pub(super) fn below<F>(
    compared: &Compared,
    names: &[SharedString],
    theme: &Theme,
    more: impl Fn(bool) -> F,
) -> Vec<Div>
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    let mut below: Vec<Div> = Vec::new();
    below.extend(compared.note(&names).map(|note| aside(&note, theme)));
    let (before, after) = compared.has_more();
    let button = |id: &'static str, label: String, back: bool| {
        Button::new(id, label)
            .kind(Look::Quiet)
            .height(Height::Compact)
            .on_click(more(back))
    };
    let buttons = [
        before.then(|| button("more-before", tr!("Show more before"), true)),
        after.then(|| button("more-after", tr!("Show more after"), false)),
    ];
    if before || after {
        below.push(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(theme.space.xs)
                .children(buttons.into_iter().flatten()),
        );
    }
    below
}

/// The versions of one value below one another, by their names.
pub struct Versions {
    names: Vec<SharedString>,
    compared: Compared,
}

impl Versions {
    /// `names` are those of the versions in `compared`.
    #[must_use]
    pub fn new(names: Vec<SharedString>, compared: Compared) -> Self {
        Self { names, compared }
    }
}

impl Render for Versions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let versions = self.names.iter().enumerate().map(|(at, name)| {
            let excerpt = self.compared.version(at);
            let said = excerpt.map_or_else(|| tr!("no such field"), Excerpt::said);
            let said = tr!("{version}: {value}", version = name.as_ref(), value = said);
            div()
                .id(("version", at))
                .semantics(Role::Label, said, States::default())
                .w_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .typeset(Type::Caption, &theme)
                        .text_color(theme.colors.text_muted)
                        .child(name.clone()),
                )
                .child(match excerpt {
                    Some(excerpt) => version(excerpt, &theme).w_full(),
                    None => aside(&tr!("no such field"), &theme),
                })
        });
        let versions: Vec<_> = versions.collect();
        let below = below(&self.compared, &self.names, &theme, |before| {
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.compared.show_more(before);
                cx.notify();
            })
        });
        div()
            .id("versions")
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .children(versions)
            .children(below)
    }
}
