//! What two versions of a record differ in, field by field (UX-114): each difference with its
//! mark, its path and the value on both sides, around the place where they differ. Next and Previous go from one to the next.

use std::ops::Range;

use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_ui_core::data_views::compared::{Compared, Excerpt};
use firecraft_ui_core::data_views::diff::{Change, ChangeKind, RecordDiff};
use firecraft_ui_core::data_views::diff_state::{Content, DiffState};
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::dates::number;
use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Context, Div, Rgba, Role, SharedString, Window, div};

use super::button::{Button, Height, Kind as Look};
use super::compared::{below, version};
use super::{inner_ring, reveal};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_pieces};
use crate::theme::Theme;

/// How many differences are drawn before the rest is asked for.
const AT_ONCE: usize = 100;
/// See the module documentation.
pub struct Differences {
    title: SharedString,
    /// What the two versions are called.
    names: [SharedString; 2],
    state: DiffState,
    this: DatabaseName,
    drawn: usize,
    /// The values of the differences that were drawn.
    compared: Vec<Compared>,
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
        let mut differences = Self {
            title: title.into(),
            names,
            state: DiffState::of(Content::Record(diff)),
            this,
            drawn: AT_ONCE,
            compared: Vec::new(),
        };
        differences.compare();
        differences
    }

    /// Compares the values of the differences that are drawn.
    fn compare(&mut self) {
        let changes = self.state.record().map(|diff| diff.changes.as_slice());
        let drawn = changes.unwrap_or_default().iter().take(self.drawn);
        let new = drawn.skip(self.compared.len()).map(|change| {
            Compared::new(&[change.before.as_ref(), change.after.as_ref()], &self.this)
        });
        let new: Vec<Compared> = new.collect();
        self.compared.extend(new);
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if forward {
            self.state.next();
        } else {
            self.state.previous();
        }
        self.drawn = self.drawn.max(self.state.current().saturating_add(1));
        self.compare();
        cx.notify();
    }

    fn side(which: usize, excerpt: &Excerpt, ink: Rgba, theme: &Theme) -> Div {
        let mark = if which == 0 {
            ChangeKind::Removed.mark()
        } else {
            ChangeKind::Added.mark()
        };
        div()
            .w_full()
            .flex()
            .items_start()
            .gap(theme.space.s)
            .child(
                div()
                    .flex_none()
                    .typeset(Type::Data, theme)
                    .text_color(ink)
                    .child(mark.to_string()),
            )
            .child(version(excerpt, theme))
    }

    fn row(&self, at: usize, change: &Change, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors;
        let ink = match change.kind {
            ChangeKind::Added => c.success,
            ChangeKind::Removed => c.danger,
            ChangeKind::Changed => c.warning,
        };
        let current = self.state.current() == at && self.state.count() > 1;
        let compared = self.compared.get(at);
        let sides = [0, 1].map(|which| (which, compared.and_then(|it| it.version(which))));
        let names: Vec<&str> = self.names.iter().map(AsRef::as_ref).collect();
        let read = sides.iter().filter_map(|(which, excerpt)| {
            Some(tr!(
                "{version}: {value}",
                version = *names.get(*which)?,
                value = (*excerpt)?.said()
            ))
        });
        let note = compared.and_then(|compared| compared.note(&names));
        let read: Vec<String> = read.chain(note).collect();
        let below = compared.map(|compared| {
            below(compared, &self.names, theme, |more| {
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(compared) = this.compared.get_mut(at) {
                        compared.show_more(more);
                        cx.notify();
                    }
                })
            })
        });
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
                    .typeset(Type::Data, theme)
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
                            .children(inert_pieces(&path)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .pl(theme.space.l)
                    .children(sides.into_iter().filter_map(|(which, excerpt)| {
                        let ink = if which == 0 { c.danger } else { c.success };
                        Some(Self::side(which, excerpt?, ink, theme))
                    }))
                    .children(below.unwrap_or_default()),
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
                number = number(self.state.current().saturating_add(1)),
                total = number(count)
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
            .map(|(at, change)| self.row(at, change, &theme, cx))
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
                    this.compare();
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
                            .children(inert_pieces(&self.title)),
                    )
                    .children(self.steps(&theme, cx)),
            )
            .children(rows)
            .children(more)
            .children(none)
    }
}
