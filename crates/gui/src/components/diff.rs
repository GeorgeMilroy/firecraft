//! What two versions of a record differ in, field by field (UX-114): each difference with its
//! mark, its path and the value on both sides, around the place where they differ; or, where both
//! versions are known whole, line by line. The two stand side by side or one below the other, as
//! the user chooses for as long as the program runs. Next and Previous go from one to the next.

mod lines;

use std::ops::Range;

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Map};
use firecraft_ui_core::data_views::by_line::ByLine;
use firecraft_ui_core::data_views::compared::{Compared, Excerpt};
use firecraft_ui_core::data_views::diff::{Change, ChangeKind, RecordDiff};
use firecraft_ui_core::data_views::diff_state::{Content, DiffLayout, DiffState};
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::dates::number;
use firecraft_ui_core::tokens::data::DIFF_SIDE_BY_SIDE_MIN;
use gpui::accesskit::Live;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Global, Rgba, Role, SharedString, Window, div,
};

use super::button::{Button, Height, Kind as Look};
use super::choice::{Choice, Item};
use super::compared::{below, version};
use super::{inner_ring, reveal};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines, inert_pieces};
use crate::theme::Theme;

/// How many differences are drawn before the rest is asked for.
const AT_ONCE: usize = 100;
/// How many lines are.
const LINES_AT_ONCE: usize = 400;

/// How the versions are set out in every comparison: one below the other until the user chooses.
struct Chosen(DiffLayout);

impl Global for Chosen {}

fn chosen(cx: &App) -> DiffLayout {
    cx.try_global::<Chosen>()
        .map_or(DiffLayout::Inline, |chosen| chosen.0)
}

fn ink_of(kind: ChangeKind, theme: &Theme) -> Rgba {
    let c = theme.colors;
    match kind {
        ChangeKind::Added => c.success_text,
        ChangeKind::Removed => c.danger,
        ChangeKind::Changed => c.warning,
    }
}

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
    /// Both versions, where they are known whole; none for one that does not exist.
    whole: Option<[Option<Map>; 2]>,
    /// The comparison line by line, once it was asked for, and whether it is shown.
    lines: Option<ByLine>,
    by_line: bool,
    drawn_lines: usize,
    /// Another comparison beside it holds the choice of how the versions stand.
    follows: bool,
    /// The user went from one difference to another, so that each further one is announced.
    stepped: bool,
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
            whole: None,
            lines: None,
            by_line: false,
            drawn_lines: LINES_AT_ONCE,
            follows: false,
            stepped: false,
        };
        differences.compare();
        differences
    }

    /// Both versions whole, so that they can be compared line by line too.
    #[must_use]
    pub fn whole(mut self, before: Option<Map>, after: Option<Map>) -> Self {
        self.whole = Some([before, after]);
        self
    }

    /// Whether it offers no choice of its own, since another one beside it does.
    #[must_use]
    pub fn follows(mut self, follows: bool) -> Self {
        self.follows = follows;
        self
    }

    fn show_lines(&mut self, by_line: bool, cx: &mut Context<Self>) {
        self.by_line = by_line;
        if by_line
            && self.lines.is_none()
            && let Some([before, after]) = &self.whole
        {
            self.lines = Some(ByLine::of(before.as_ref(), after.as_ref(), &self.this));
        }
        cx.notify();
    }

    /// What is compared now: the lines, or the fields.
    fn shown(&self) -> &DiffState {
        match &self.lines {
            Some(lines) if self.by_line => lines.state(),
            _ => &self.state,
        }
    }

    /// Compares the values of the differences that are drawn.
    fn compare(&mut self) {
        let changes = self.state.record().map(|diff| &diff.changes);
        let new = changes.map(|changes| changes.between(self.compared.len(), self.drawn));
        let new = new.into_iter().flatten().map(|change| {
            Compared::new(&[change.before.as_ref(), change.after.as_ref()], &self.this)
        });
        let new: Vec<Compared> = new.collect();
        self.compared.extend(new);
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.stepped = true;
        let step = |state: &mut DiffState| {
            if forward {
                state.next();
            } else {
                state.previous();
            }
        };
        if let Some(lines) = self.lines.as_mut().filter(|_| self.by_line) {
            step(lines.state_mut());
            // With what stands around it.
            let to = lines.current().map_or(0, |(from, _)| from);
            self.drawn_lines = self.drawn_lines.max(to.saturating_add(AT_ONCE));
            cx.notify();
            return;
        }
        step(&mut self.state);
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

    fn row(
        &self,
        at: usize,
        change: &Change,
        layout: DiffLayout,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let ink = ink_of(change.kind, theme);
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
                    .map(|el| {
                        let sides = sides.into_iter().map(|(which, excerpt)| {
                            let ink = if which == 0 { c.danger } else { c.success_text };
                            excerpt.map(|excerpt| Self::side(which, excerpt, ink, theme))
                        });
                        if layout == DiffLayout::Inline {
                            return el.children(sides.flatten());
                        }
                        // One that is not there leaves its half empty.
                        let halves = sides.map(|side| div().flex_1().min_w_0().children(side));
                        el.child(div().w_full().flex().gap(theme.space.m).children(halves))
                    })
                    .children(below.unwrap_or_default()),
            )
            .when(current && self.state.reveal, |el| {
                el.child(inner_ring(theme, theme.radius_control))
                    .child(reveal::mark())
            })
            .into_any_element()
    }

    fn steps(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.shown().count();
        // Many comparisons may open together: none is announced before the user steps through it.
        let (role, live) = if self.stepped {
            (Role::Status, Some(Live::Polite))
        } else {
            (Role::Label, None)
        };
        (count > 1).then(|| {
            let current = self.shown().current();
            let spoken = tr!(
                "Difference {number} of {total}: {change}",
                number = number(current.saturating_add(1)),
                total = number(count),
                change = self.shown().said(current).unwrap_or_default()
            );
            let at = tr!(
                "{number} of {total}",
                number = number(self.shown().current().saturating_add(1)),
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
                        .child(at)
                        .id("step")
                        .semantics(
                            role,
                            spoken,
                            States {
                                live,
                                ..States::default()
                            },
                        ),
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

    /// What is compared, and how it is set out where there is room for both.
    fn choices(&self, roomy: bool, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.state.count() == 0 || self.follows {
            return None;
        }
        let of = self.whole.is_some().then(|| {
            let items = vec![
                Item::new("fields", tr!("By field")),
                Item::new("lines", tr!("By line")),
            ];
            Choice::segments(
                "compare-by",
                tr!("Compare"),
                items,
                usize::from(self.by_line),
            )
            .on_choose(cx.processor(|this: &mut Self, at: usize, _, cx| {
                this.show_lines(at == 1, cx);
            }))
        });
        let beside = roomy.then(|| {
            let items = vec![
                Item::new("inline", tr!("One below the other")),
                Item::new("beside", tr!("Side by side")),
            ];
            let at = usize::from(chosen(cx) == DiffLayout::SideBySide);
            Choice::segments("versions-stand", tr!("The versions stand"), items, at).on_choose(
                |at, _, cx| {
                    cx.set_global(Chosen(if at == 1 {
                        DiffLayout::SideBySide
                    } else {
                        DiffLayout::Inline
                    }));
                    cx.refresh_windows();
                },
            )
        });
        (of.is_some() || beside.is_some()).then(|| {
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(theme.space.s)
                .p(theme.space.xs)
                .border_b(theme.hairline)
                .border_color(theme.colors.border)
                .children(of)
                .children(beside)
        })
    }

    /// What the two sides are called, over them.
    fn names(&self, theme: &Theme) -> Div {
        div()
            .w_full()
            .flex()
            .gap(theme.space.m)
            .px(theme.space.s)
            .py(theme.space.xxs)
            .border_b(theme.hairline)
            .border_color(theme.colors.border)
            .typeset(Type::Caption, theme)
            .text_color(theme.colors.text_secondary)
            .children(
                self.names
                    .iter()
                    .map(|name| div().flex_1().min_w_0().child(inert_lines(name))),
            )
    }

    /// Which of the two does not exist, where the other one does.
    fn which_is_absent(&self) -> Option<usize> {
        let diff = self.state.record()?;
        match (diff.before_exists, diff.after_exists) {
            (false, true) => Some(0),
            (true, false) => Some(1),
            _ => None,
        }
    }

    fn absent(&self, theme: &Theme) -> Option<impl IntoElement + use<>> {
        let version = self.names.get(self.which_is_absent()?)?;
        let said = tr!(
            "{version}: there is no document.",
            version = version.as_ref()
        );
        Some(
            div()
                .w_full()
                .px(theme.space.s)
                .py(theme.space.xs)
                .border_b(theme.hairline)
                .border_color(theme.colors.border)
                .typeset(Type::Small, theme)
                .text_color(theme.colors.text_secondary)
                .child(inert_lines(&said))
                .id("absent")
                .semantics(Role::Label, said, States::default()),
        )
    }

    fn range(&self) -> Range<usize> {
        0..self.drawn.min(self.state.count())
    }
}

impl Render for Differences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let least = DIFF_SIDE_BY_SIDE_MIN * theme.scale;
        let roomy = f32::from(window.viewport_size().width) >= least;
        let layout = if roomy {
            chosen(cx)
        } else {
            DiffLayout::Inline
        };
        let by_line = self.by_line && self.lines.is_some();
        let range = if by_line { 0..0 } else { self.range() };
        let changes = self.state.record().map(|diff| &diff.changes);
        let rows: Vec<AnyElement> = changes
            .map(|changes| changes.between(range.start, range.end))
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(at, change)| self.row(at, change, layout, &theme, cx))
            .collect();
        self.state.reveal = false;
        let mut left = self.state.count().saturating_sub(self.drawn);
        let mut lines = Vec::new();
        if let Some(compared) = self.lines.as_mut().filter(|_| by_line) {
            compared.set_layout(layout);
            lines = lines::draw(compared, self.drawn_lines, &theme);
            compared.state_mut().reveal = false;
            left = compared.pieces().len().saturating_sub(self.drawn_lines);
        }
        let more = (left > 0).then(|| {
            div().p(theme.space.s).child(
                Button::new(
                    "more",
                    tr!(one: "Show {count} more", other: "Show {count} more", count = left),
                )
                .kind(Look::Quiet)
                .height(Height::Compact)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if by_line {
                        this.drawn_lines = this.drawn_lines.saturating_add(LINES_AT_ONCE);
                    } else {
                        this.drawn = this.drawn.saturating_add(AT_ONCE);
                        this.compare();
                    }
                    cx.notify();
                })),
            )
        });
        // A document without fields that comes or goes is a difference all the same.
        let alike = self.state.count() == 0 && self.which_is_absent().is_none();
        let none = alike.then(|| {
            div()
                .p(theme.space.s)
                .typeset(Type::Small, &theme)
                .text_color(c.text_secondary)
                .child(tr!("No field differs."))
                .id("none")
                .semantics(
                    Role::Status,
                    tr!("No field differs."),
                    States {
                        live: Some(Live::Polite),
                        ..States::default()
                    },
                )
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
            .children(self.choices(roomy, &theme, cx))
            .children(self.absent(&theme))
            .children((layout == DiffLayout::SideBySide).then(|| self.names(&theme)))
            .children(rows)
            .children(lines)
            .children(more)
            .children(none)
    }
}
