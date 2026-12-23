//! What two versions of a record differ in, field by field (UX-114): each difference with its
//! mark, its path and the value on both sides. Next and Previous go from one to the next.

use std::ops::Range;

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Value};
use firecraft_ui_core::data_views::diff::{Change, ChangeKind, RecordDiff};
use firecraft_ui_core::data_views::diff_state::{Content, DiffState};
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::json::value_text;
use firecraft_ui_core::data_views::value::inert;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Rgba, Role, SharedString, Window, div};

use super::button::{Button, Height, Kind as Look};
use super::{inner_ring, reveal};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines};
use crate::theme::Theme;

/// How many differences are drawn before the rest is asked for.
const AT_ONCE: usize = 100;
/// How much of a value is shown.
const SHOWN: usize = 600;

/// See the module documentation.
pub struct Differences {
    title: SharedString,
    /// What the two versions are called.
    names: [SharedString; 2],
    state: DiffState,
    this: DatabaseName,
    drawn: usize,
}

/// `value` with its type, as it is written: a whole double keeps its point.
fn written(value: &Value, this: &DatabaseName) -> String {
    let text = match value {
        Value::String(text) if text.is_empty() => tr!("an empty text"),
        Value::String(text) => text.clone(),
        other => value_text(other, this),
    };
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

impl Differences {
    /// `names` are those of the first and of the second version.
    #[must_use]
    pub fn new(
        title: impl Into<SharedString>,
        names: [SharedString; 2],
        diff: RecordDiff,
        this: DatabaseName,
    ) -> Self {
        Self {
            title: title.into(),
            names,
            state: DiffState::of(Content::Record(diff)),
            this,
            drawn: AT_ONCE,
        }
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if forward {
            self.state.next();
        } else {
            self.state.previous();
        }
        self.drawn = self.drawn.max(self.state.current().saturating_add(1));
        cx.notify();
    }

    fn side(&self, which: usize, value: Option<&Value>, ink: Rgba, theme: &Theme) -> Div {
        let c = theme.colors;
        let mark = if which == 0 {
            ChangeKind::Removed.mark()
        } else {
            ChangeKind::Added.mark()
        };
        let value = value.map(|value| {
            let kind = div()
                .flex_none()
                .typeset(Type::Caption, theme)
                .text_color(c.text_muted)
                .child(type_name(value.kind()));
            let text = div()
                .flex_1()
                .min_w_0()
                .typeset(Type::MonoSmall, theme)
                .text_color(c.text)
                .child(inert_lines(&written(value, &self.this)));
            [text, kind]
        });
        div()
            .w_full()
            .flex()
            .items_start()
            .gap(theme.space.s)
            .child(
                div()
                    .flex_none()
                    .typeset(Type::MonoSmall, theme)
                    .text_color(ink)
                    .child(mark.to_string()),
            )
            .children(value.into_iter().flatten())
    }

    fn row(&self, at: usize, change: &Change, theme: &Theme) -> AnyElement {
        let c = theme.colors;
        let ink = match change.kind {
            ChangeKind::Added => c.success,
            ChangeKind::Removed => c.danger,
            ChangeKind::Changed => c.warning,
        };
        let current = self.state.current() == at && self.state.count() > 1;
        let sides = [(0, change.before.as_ref()), (1, change.after.as_ref())];
        let read: Vec<String> = sides
            .iter()
            .filter_map(|(which, value)| {
                let name = self.names.get(*which)?;
                let value = (*value)?;
                Some(tr!(
                    "{version}: {value}, {kind}",
                    version = name.as_ref(),
                    value = written(value, &self.this),
                    kind = type_name(value.kind())
                ))
            })
            .collect();
        let path = inert(&change.path.text()).0;
        div()
            .id(("difference", at))
            .semantics(
                Role::ListItem,
                self.state.said(at).unwrap_or_default(),
                States::default(),
            )
            .described(read.join(". "))
            .aria_position_in_set(at.saturating_add(1))
            .aria_size_of_set(self.state.count())
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xxs)
            .px(theme.space.s)
            .py(theme.space.xs)
            .border_b(theme.hairline)
            .border_color(c.border)
            .when(current, |el| el.bg(c.hover))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(theme.space.s)
                    .typeset(Type::Mono, theme)
                    .child(
                        div()
                            .flex_none()
                            .text_color(ink)
                            .child(change.kind.mark().to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(c.text)
                            .child(inert_lines(&path)),
                    ),
            )
            .child(
                div().w_full().flex().flex_col().pl(theme.space.l).children(
                    sides
                        .into_iter()
                        .filter(|(_, value)| value.is_some())
                        .map(|(which, value)| {
                            let ink = if which == 0 { c.danger } else { c.success };
                            self.side(which, value, ink, theme)
                        }),
                ),
            )
            .when(current && self.state.reveal, |el| {
                el.child(inner_ring(theme, theme.radius_control))
                    .child(reveal::mark())
            })
            .into_any_element()
    }

    fn steps(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.state.count();
        (count > 1).then(|| {
            let at = tr!(
                "{number} of {total}",
                number = self.state.current().saturating_add(1).to_string(),
                total = count.to_string()
            );
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(theme.space.xs)
                .child(
                    div()
                        .typeset(Type::Caption, theme)
                        .text_color(theme.colors.text_secondary)
                        .child(at),
                )
                .child(
                    Button::icon_only("previous", Icon::ChevronUp, tr!("Previous difference"))
                        .height(Height::Compact)
                        .on_click(cx.listener(|this, _, _, cx| this.step(false, cx))),
                )
                .child(
                    Button::icon_only("next", Icon::ChevronDown, tr!("Next difference"))
                        .height(Height::Compact)
                        .on_click(cx.listener(|this, _, _, cx| this.step(true, cx))),
                )
        })
    }

    fn range(&self) -> Range<usize> {
        0..self.drawn.min(self.state.count())
    }
}

impl Render for Differences {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let range = self.range();
        let changes = self.state.record().map(|diff| diff.changes.as_slice());
        let rows: Vec<AnyElement> = changes
            .and_then(|changes| changes.get(range))
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(at, change)| self.row(at, change, &theme))
            .collect();
        self.state.reveal = false;
        let left = self.state.count().saturating_sub(self.drawn);
        let more = (left > 0).then(|| {
            div().p(theme.space.s).child(
                Button::new(
                    "more",
                    tr!(one: "Show {count} more", other: "Show {count} more", count = left),
                )
                .kind(Look::Quiet)
                .height(Height::Compact)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.drawn = this.drawn.saturating_add(AT_ONCE);
                    cx.notify();
                })),
            )
        });
        let none = (self.state.count() == 0).then(|| {
            div()
                .p(theme.space.s)
                .typeset(Type::Small, &theme)
                .text_color(c.text_secondary)
                .child(tr!("No field differs."))
        });
        div()
            .id("differences")
            .semantics(Role::List, self.title.clone(), States::default())
            .w_full()
            .flex()
            .flex_col()
            .rounded(theme.radius_control)
            .border(theme.hairline)
            .border_color(c.border)
            .bg(c.surface)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme.space.s)
                    .px(theme.space.s)
                    .py(theme.space.xs)
                    .border_b(theme.hairline)
                    .border_color(c.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .typeset(Type::Button, &theme)
                            .text_color(c.text)
                            .child(inert_lines(&self.title)),
                    )
                    .children(self.steps(&theme, cx)),
            )
            .children(rows)
            .children(more)
            .children(none)
    }
}
