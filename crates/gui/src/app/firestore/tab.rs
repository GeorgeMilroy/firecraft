//! What the tabs of Firestore share: the bar with Back, Forward and the path, the foot that says
//! what is loaded, and the states of a tab that is not read, is being read or was refused.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::halted::{Halted, Why};
use firecraft_ui_core::app::front::firestore::query::index::Index;
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::front::firestore::{Reading, is_emulator};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::view::ErrorReport;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, KeyDownEvent, Role, Stateful, Window, div, relative};

use super::super::AppView;
use super::super::parts::{banner, empty, failure, heading, id_of, loading, say, words};
use crate::clipboard;
use crate::components::button::{Button, Height, Kind};
use crate::components::scroll::ScrollArea;
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

pub(in crate::app) fn read(reading: Reading) -> Action {
    Action::Firestore(reading)
}

/// A line under or over the data with what is known of it.
pub(in crate::app) fn strip(id: &'static str, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(theme.space.s)
        .px(theme.space.m)
        .py(theme.space.xs)
        .bg(theme.colors.surface)
        .border_color(theme.colors.border)
}

/// The place in the middle of a tab, for what it says instead of data.
pub(in crate::app) fn middle(
    id: &'static str,
    content: impl IntoElement,
    theme: &Theme,
) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            ScrollArea::new(
                id,
                [tr!("Tab").into(), tr!("Tab, across").into()],
                div().w_full().p(theme.space.l).child(content),
            )
            .down_only(),
        )
        .into_any_element()
}

impl AppView {
    /// What the tab in front shows of Firestore, over the whole workspace.
    pub(in crate::app) fn firestore_view(
        &self,
        tab: TabId,
        spot: &Spot,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loaded = self
            .front
            .workspace
            .tab(tab)
            .is_some_and(|tab| tab.loaded());
        let body = if loaded {
            match spot.kind() {
                SpotKind::Database => self.database_body(tab, spot, theme, window, cx),
                SpotKind::Collection => self.collection_body(tab, theme, window, cx),
                SpotKind::Document => self.document_body(tab, spot, theme, cx),
            }
        } else {
            vec![
                self.tab_bar(tab, spot, Vec::new(), theme, cx),
                self.not_loaded(tab, spot, theme, cx),
            ]
        };
        div()
            .id("firestore-tab")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(theme.colors.canvas)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let copies = if this.is_web() {
                    shortcuts::COPY_JSON_WEB
                } else {
                    shortcuts::COPY_JSON
                };
                if keys::is(copies, event) {
                    cx.stop_propagation();
                    this.copy_shown(tab, true, window, cx);
                }
                if event.keystroke.key == "escape" && this.close_finding(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .children(body)
            .into_any_element()
    }

    /// A tab that was reopened, or gone back to, reads nothing before the user asks (UX-024).
    fn not_loaded(
        &self,
        tab: TabId,
        spot: &Spot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let what = match spot.kind() {
            SpotKind::Database => tr!("Loading it lists the root collections of the database."),
            SpotKind::Collection => match self.front.firestore.runs_again(tab, spot) {
                Some(query) => tr!(
                    "Loading it runs its query again: {query}. Each document counts as one read.",
                    query = query
                ),
                None => tr!(
                    "Loading it reads the first page of the collection. Each document counts as \
                     one read."
                ),
            },
            SpotKind::Document => tr!("Loading it reads the document: one read."),
        };
        let load = Button::new("load", tr!("Load"))
            .kind(Kind::Primary)
            .icon(Icon::RefreshCw)
            .on_click(self.on(read(Reading::Load(tab)), cx))
            .into_any_element();
        middle(
            "not-loaded",
            empty(Icon::History, &tr!("Not loaded"), &what, Some(load), theme),
            theme,
        )
    }

    /// What stands where the data would, while nothing was read yet.
    pub(super) fn reading(
        &self,
        tab: TabId,
        text: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        middle(
            "reading",
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme.space.m)
                .child(loading("loading", text, theme))
                .child(
                    Button::new("stop", tr!("Stop"))
                        .height(Height::Compact)
                        .on_click(self.on(read(Reading::Stop(tab)), cx)),
                ),
            theme,
        )
    }

    /// A read that brought nothing: what is missing, why, and trying again.
    pub(super) fn halted(
        &self,
        halted: &Halted,
        spot: &Spot,
        again: Reading,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut report = halted.report.clone();
        if halted.why != Why::Refused {
            let said = format!("{} {}", report.message, report.next_step);
            let again = self.again(again, cx);
            return banner("not-read", Status::Info, said.trim(), vec![again], theme);
        }
        if let Some(answer) = &halted.said {
            let view = self.front.connections.get(&spot.connection);
            let said = if view.is_some_and(is_emulator) {
                tr!("The emulator answered: {answer}", answer = answer)
            } else {
                tr!("Google answered: {answer}", answer = answer)
            };
            report.detail = format!("{} {said}", report.detail).trim_start().to_owned();
        }
        let refused = self.refused_with(&report, again, theme, cx);
        match &halted.index {
            None => refused,
            Some(index) => div()
                .id("refused-query")
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .child(refused)
                .child(Self::index_needed(index, theme, cx)),
        }
    }

    /// The index that a refused query may need, as it follows from the query (FS-051).
    fn index_needed(index: &Index, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors;
        let text = index.text();
        let fields = index.fields.iter().enumerate().map(|(at, (field, mode))| {
            div()
                .id(("index-field", at))
                .flex()
                .items_center()
                .gap(theme.space.xs)
                .child(say(field, Type::Mono, c.text, theme))
                .child(say(mode, Type::Caption, c.text_secondary, theme))
        });
        let about = tr!(
            "FireCraft derived this list from the query. On a Standard database, a query that \
             lacks a composite index is refused with a message that holds a link to create it."
        );
        let name = tr!("Index this query may need");
        let copy = Button::new("copy-index", tr!("Copy the list"))
            .icon(Icon::Copy)
            .height(Height::Compact)
            .on_click(cx.listener(move |_, _, _, cx| {
                clipboard::write(text.clone(), cx).detach();
            }));
        div()
            .id("index-needed")
            .semantics(Role::Group, name.clone(), States::default())
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .px(theme.space.m)
            .py(theme.space.s)
            .rounded(theme.radius_control)
            .border(theme.hairline)
            .border_color(c.border)
            .bg(c.surface)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(theme.space.s)
                    .child(heading(&name, Type::Button, theme))
                    .child(copy),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.m)
                    .child(say(&index.place, Type::Small, c.text, theme))
                    .children(fields),
            )
            .child(say(&about, Type::Caption, c.text_secondary, theme))
            .into_any_element()
    }

    /// A read that brought nothing, over what was there before, of which enough stays in view.
    /// `hide` takes it away, when it can be.
    pub(super) fn halted_over(
        &self,
        (id, hide): (&'static str, Option<AnyElement>),
        halted: &Halted,
        spot: &Spot,
        again: Reading,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let said = div()
            .w_full()
            .flex()
            .items_start()
            .gap(theme.space.s)
            .p(theme.space.s)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.halted(halted, spot, again, theme, cx)),
            )
            .children(hide);
        let place = div().id(id).flex_none().w_full();
        if halted.index.is_none() {
            return place.child(said).into_any_element();
        }
        place
            .max_h(relative(theme.widths.query.refusal))
            .flex()
            .flex_col()
            .child(
                ScrollArea::new(
                    id,
                    [tr!("Refusal").into(), tr!("Refusal, across").into()],
                    said,
                )
                .down_only(),
            )
            .into_any_element()
    }

    fn again(&self, again: Reading, cx: &mut Context<Self>) -> AnyElement {
        Button::new("try-again", tr!("Try again"))
            .icon(Icon::RefreshCw)
            .height(Height::Compact)
            .on_click(self.on(read(again), cx))
            .into_any_element()
    }

    pub(super) fn refused_with(
        &self,
        report: &ErrorReport,
        again: Reading,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let again = self.again(again, cx);
        failure("not-read", report, vec![again], theme)
    }

    /// The bar over the data: Back, Forward and Refresh, the path, whose parts lead up, and the
    /// controls of the view, below them in a narrow window.
    pub(super) fn tab_bar(
        &self,
        tab: TabId,
        spot: &Spot,
        controls: Vec<AnyElement>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.front.workspace.tab(tab);
        let (back, forward) = (
            state.is_some_and(|tab| tab.can_go_back()),
            state.is_some_and(|tab| tab.can_go_forward()),
        );
        let loaded = state.is_some_and(|tab| tab.loaded());
        let step = |id: &'static str, icon, name: String, reading, there: bool, why: String| {
            let button = Button::icon_only(id, icon, name)
                .kind(Kind::Quiet)
                .height(Height::Compact);
            if there {
                button.on_click(self.on(read(reading), cx))
            } else {
                button.disabled(why)
            }
        };
        let refresh = Button::icon_only("refresh", Icon::RefreshCw, tr!("Refresh"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .shortcut(keys::shown(if self.is_web() {
                shortcuts::REFRESH_WEB
            } else {
                shortcuts::REFRESH
            }));
        let refresh = if loaded {
            refresh.on_click(self.on(read(Reading::Refresh(tab)), cx))
        } else {
            refresh.disabled(tr!("It is not loaded yet."))
        };
        let compact = self.class == LayoutClass::Compact;
        let first = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.space.xs)
            .map(|el| if compact { el.w_full() } else { el.flex_1() })
            .child(step(
                "tab-back",
                Icon::ChevronLeft,
                tr!("Back"),
                Reading::Back(tab),
                back,
                tr!("The tab showed nothing before this."),
            ))
            .child(step(
                "tab-forward",
                Icon::ChevronRight,
                tr!("Forward"),
                Reading::Forward(tab),
                forward,
                tr!("There is nothing to go forward to."),
            ))
            .child(refresh)
            .child(self.trail(spot, theme, cx))
            .child(self.menu_button(
                "tab-actions",
                tr!("Actions for {name}", name = spot.id()),
                move |this| this.here_offers(tab),
                cx,
            ));
        div()
            .id("tab-bar")
            .semantics(Role::Toolbar, tr!("Path and view"), States::default())
            .flex_none()
            .w_full()
            .flex()
            .gap(theme.space.s)
            .p(theme.space.s)
            .bg(theme.colors.surface)
            .border_b(theme.hairline)
            .border_color(theme.colors.border)
            .map(|el| {
                if compact {
                    el.flex_col()
                } else {
                    el.items_center()
                }
            })
            .child(first)
            // The path of a narrow window leaves out what is further up, the database among it.
            .when(compact && spot.trail().len() > 2, |el| {
                let text = tr!("In the database {database}", database = spot.database.as_str());
                el.child(
                    say(&text, Type::Caption, theme.colors.text_secondary, theme)
                        .px(theme.space.s),
                )
            })
            .when(!controls.is_empty(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(theme.space.s)
                        .children(controls),
                )
            })
            .into_any_element()
    }

    /// The path from the database to `spot`, whose parts open what they name.
    fn trail(&self, spot: &Spot, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let mut parts = spot.trail();
        let last = parts.pop();
        let slash = || words("/", Type::Small, c.text_muted, theme).flex_none();
        let mut line = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.space.xxs)
            .overflow_hidden();
        // A narrow window has room for the one above; Back and the sidebar lead further up.
        let skipped = if self.class == LayoutClass::Compact {
            parts.len().saturating_sub(1)
        } else {
            0
        };
        for part in parts.into_iter().skip(skipped) {
            let name = tr!("{kind} {id}", kind = part.kind().name(), id = part.id());
            line = line
                .child(
                    div().min_w_0().child(
                        Button::new(id_of("part", part.path().unwrap_or_default()), name)
                            .shown(part.id().to_owned())
                            .kind(Kind::Quiet)
                            .height(Height::Compact)
                            .fits()
                            .on_click(self.on(read(Reading::Open(part.clone())), cx)),
                    ),
                )
                .child(slash());
        }
        line.children(last.map(|last| {
            div()
                .id("place")
                .semantics(Role::Heading, spoken(last.id()), States::default())
                .min_w_0()
                .truncate()
                .px(theme.space.xs)
                .child(words(last.id(), Type::Mono, c.text, theme).truncate())
        }))
    }
}
