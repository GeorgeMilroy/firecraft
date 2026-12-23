//! The regions of the window (spec 006, sections 3 to 5): the top bar with the path, the sidebar,
//! the workspace with its tabs, and the status bar. Home has no sidebar.

use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::emulators::running_word;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::overview::tested_at;
use firecraft_ui_core::app::settings::Section;
use firecraft_ui_core::app::shell::{Destination, Region, overlays};
use firecraft_ui_core::app::stored;
use firecraft_ui_core::app::workspace::model::{Tab, TabId};
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::tokens::breakpoint;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, ExternalPaths, Role, SharedString, Stateful, Window, canvas, div,
    point, px,
};

use super::firestore::navigator;
use super::home::guarded;
use super::offers::{Deed, Offer};
use super::overview::is_offline;
use super::parts::{banner, id_of, plus, region, say, tone, words};
use super::{AppView, switcher};
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item};
use crate::components::menu::{self, Place};
use crate::components::scroll::ScrollArea;
use crate::components::tag::Tone;
use crate::icons::{Draw as _, Icon};
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

/// The group of everything in the window.
const WINDOW: &str = "window";

impl AppView {
    /// The whole window.
    pub(super) fn shell(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        if let Some(lock) = &self.lock {
            // A locked tab shows nothing else (SEC-129), but for the question before erasing.
            return div()
                .id("app")
                .size_full()
                .bg(c.canvas)
                .text_color(c.text)
                .child(self.unlock_screen(lock, theme, cx))
                .children(self.dialog_layer(theme, window, cx));
        }
        let compact = self.class == LayoutClass::Compact;
        let side = self.front.sides.get(self.class).navigator;
        let view = window.viewport_size();
        // Narrower than the narrowest layout, the window scrolls sideways over it (UX-042).
        let least = px(breakpoint::NARROWEST * theme.scale);
        let width = view.width.max(least);
        let shown = self.front.shown().filter(|_| side.open);
        let beside = shown.filter(|_| !overlays(self.class));
        let page = shown.filter(|_| compact);
        let over = shown.filter(|_| self.class == LayoutClass::Medium);
        let middle = div()
            .id("middle")
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .when_some(beside, |el, view| {
                let width = px(self.side_width(theme, window));
                el.child(self.navigator(view, theme, width, cx))
                    .child(self.splitter(theme, window, cx))
            })
            .map(|el| match page {
                Some(view) => el.child(self.navigator(view, theme, width, cx)),
                None => el.child(self.workspace(theme, window, cx)),
            })
            .when_some(over, |el, view| {
                el.child(self.drawer(view, theme, window, cx))
            });
        let layout = div()
            .w(width)
            .h_full()
            .flex()
            .flex_col()
            .child(self.top_bar(theme, cx))
            .child(middle)
            .child(self.status_bar(theme, cx));
        let layout = if view.width < least {
            ScrollArea::new(
                WINDOW,
                [tr!("Window").into(), tr!("Window, across").into()],
                layout.h(view.height),
            )
            .into_any_element()
        } else {
            layout.into_any_element()
        };
        div()
            .id("app")
            .size_full()
            .bg(c.canvas)
            .text_color(c.text)
            .group(WINDOW)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.take_drop(paths, window, cx);
            }))
            .child(layout)
            // An edge that shows, while a file is dragged over the window, that it takes one.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .border(theme.ring)
                    .border_color(c.clear)
                    .group_drag_over::<ExternalPaths>(WINDOW, move |style| {
                        style.border_color(c.accent)
                    }),
            )
            .children(
                self.menu
                    .as_ref()
                    .map(|open| menu::overlay(&open.menu, open.place, cx)),
            )
            .children(self.switcher_panel(theme, window, cx))
            .children(self.picker_panel(theme, window, cx))
            .children(self.going_panel(theme, window, cx))
            .children(self.chooser_panel(theme, window, cx))
            .children(self.expanded_panel(theme, window, cx))
            .children(self.palette_panel(theme, window, cx))
            .children(self.dialog_layer(theme, window, cx))
            .child(self.held.toasts.clone())
    }

    /// How the connection answered last, in a word.
    fn reach(&self, view: &ConnectionView) -> (Tone, String) {
        if self.front.overview.running(&view.id) {
            return (Tone::Info, tr!("Testing"));
        }
        if let Some(said) = connections::said(view) {
            return (tone(said.status), said.state);
        }
        // An emulator connection is as well as the first of its emulators that does not run.
        let running = view.emulators.iter().map(|one| running_word(one.running));
        let worst = running.reduce(|worst, next| {
            if worst.0 == Status::Success {
                next
            } else {
                worst
            }
        });
        if let Some((status, word)) = worst {
            return (tone(status), word);
        }
        match &view.last_test {
            None => (Tone::Neutral, tr!("Not tested")),
            Some(last) if is_offline(last) => (Tone::Warning, tr!("Offline")),
            Some(_) => (Tone::Success, tr!("Online")),
        }
    }

    fn status_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = theme.colors;
        let compact = self.class == LayoutClass::Compact;
        let shown = self.front.shown();
        // The name is cut where the bar is narrow; the tag and the lock after it never are.
        let mut name = tr!("No connection");
        let mut signals = None;
        let mut said = name.clone();
        let mut mark = Tone::Neutral;
        if let Some(view) = shown {
            let (tone, state) = self.reach(view);
            mark = tone;
            name = tr!(
                "{state} · {connection}",
                state = state.as_str(),
                connection = view.name.as_str()
            );
            let environment = connections::environment(view);
            let database = self.front.database_shown(view);
            let tag = connections::guarded_in(environment.name(), view, &database);
            signals = Some((environment, tag));
            said = tr!(
                "{state} · {connection}",
                state = state,
                connection = connections::guarded_in(
                    tr!(
                        "{name} · {tag}",
                        name = view.name.as_str(),
                        tag = environment.name()
                    ),
                    view,
                    &database
                )
            );
        }
        if self.opening_shown {
            name = tr!("{connection} · Opening your saved data", connection = name);
            said = tr!("{connection} · Opening your saved data", connection = said);
        }
        let quiet = |text: &str| {
            say(text, Type::Caption, c.text_muted, theme)
                .flex_none()
                .into_any_element()
        };
        let mut right = Vec::new();
        // While more is kept in the log, that is always in view (SEC-041).
        if self.front.is_verbose() {
            right.push(quiet(
                &firecraft_ui_core::app::diagnostics::verbose_indicator(),
            ));
        }
        if let Some(view) = shown {
            right.extend(self.meter(view, cx).map(IntoElement::into_any_element));
        }
        if let Some(view) = shown.filter(|_| !compact) {
            if let Some(last) = &view.last_test {
                right.push(quiet(&tested_at(last, self.front.formatting())));
            }
            let testing = (self.front.overview.running(&view.id))
                .then(|| tr!("The connection is being tested."));
            let test = Button::new("status-test", tr!("Test connection"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(Action::TestConnection(view.id.clone()), cx));
            if connections::usable(view) {
                right.push(guarded(test, testing.as_deref()).into_any_element());
            }
        } else if !compact && !self.front.connections.listed().is_empty() {
            right.push(quiet(&tr!(
                one: "{count} project",
                other: "{count} projects",
                count = self.front.connections.listed().len(),
            )));
        }
        region("status-bar", Region::StatusBar, Role::ContentInfo)
            .flex_none()
            .min_h(px(theme.shell.status_bar))
            .flex()
            .items_center()
            .gap(theme.space.s)
            .pl(theme.space.m)
            .pr(if shown.is_some() {
                theme.space.xs
            } else {
                theme.space.m
            })
            .bg(c.surface)
            .border_t(theme.hairline)
            .border_color(c.border)
            .child(
                div()
                    .flex_none()
                    .size(px(theme.widths.dot[0]))
                    .rounded_full()
                    .bg(mark.colors(&c).0),
            )
            .child(
                div()
                    .id("status")
                    .semantics(Role::Status, spoken(&said), States::default())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(theme.space.s)
                    .child(
                        words(&name, Type::Caption, c.text_secondary, theme)
                            .min_w_0()
                            .truncate(),
                    )
                    .children(signals.map(|(environment, text)| {
                        let (ink, _) = tone(environment.status()).colors(&c);
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(theme.space.xs)
                            .child(environment.icon().draw(theme.icon_xs, ink))
                            .child(words(&text, Type::Caption, c.text_secondary, theme))
                    })),
            )
            .children(right)
    }

    fn workspace(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let data = self
            .front
            .firestore_tab()
            .filter(|_| self.front.destination == Destination::Overview);
        if let Some((tab, spot)) = data {
            let notice = self.store_notice(theme, cx);
            return self
                .workspace_region(theme, cx)
                .children(notice.map(|notice| div().flex_none().p(theme.space.s).child(notice)))
                .child(self.firestore_view(tab, &spot, theme, window, cx));
        }
        if let Some(pane) = self
            .activity
            .as_ref()
            .filter(|_| self.front.destination == Destination::Activity)
        {
            let notice = self.store_notice(theme, cx);
            return self
                .workspace_region(theme, cx)
                .children(notice.map(|notice| div().flex_none().p(theme.space.s).child(notice)))
                .child(self.activity_view(pane, theme, cx));
        }
        let (key, content) = match self.front.destination {
            Destination::Overview => {
                let id = self
                    .front
                    .workspace
                    .focused_tab()
                    .map(|tab| tab.visit().place.connection.clone())
                    .unwrap_or_default();
                let content = self.overview(&id, theme, window, cx);
                (SharedString::from(id), content)
            }
            Destination::Start if self.front.is_first_start() => {
                (SharedString::from("first"), self.first_start(theme, cx))
            }
            // Drawn above, over the whole workspace, as soon as its pane is there.
            Destination::Activity => (SharedString::from("activity"), div().into_any_element()),
            Destination::Start => (SharedString::default(), self.home(theme, window, cx)),
            Destination::Settings => {
                // Each section begins at its top.
                let place = (self.settings.as_ref())
                    .map(|page| page.section.title())
                    .unwrap_or_default();
                (SharedString::from(place), self.settings(theme, window, cx))
            }
        };
        let compact = self.class == LayoutClass::Compact;
        let side = if compact {
            theme.space.m
        } else {
            theme.space.xl
        };
        // Home is a list, which uses the width there is. Text and forms are read in a column.
        let widest = (self.front.destination != Destination::Start).then(|| px(theme.widths.list));
        let notice = self.store_notice(theme, cx);
        let revoke = self.revoke_notice(theme, cx);
        self.workspace_region(theme, cx).child(
            ScrollArea::new(
                id_of("workspace-scroll", &key),
                [tr!("Workspace").into(), tr!("Workspace, across").into()],
                div().w_full().flex().justify_center().child(
                    div()
                        .w_full()
                        .when_some(widest, gpui::Styled::max_w)
                        .flex()
                        .flex_col()
                        .gap(theme.space.l)
                        .px(side)
                        .py(side)
                        .children(notice)
                        .children(revoke)
                        .child(content),
                ),
            )
            .down_only(),
        )
    }

    /// What there is to say of the saved data, over whatever the workspace shows.
    fn store_notice(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        stored::notice(self.front.store_state()).map(|notice| {
            let retry = notice.retry.then(|| {
                Button::new("retry", tr!("Try again"))
                    .icon(Icon::RefreshCw)
                    .height(Height::Compact)
                    .on_click(self.on(Action::TryStoreAgain, cx))
                    .into_any_element()
            });
            let here = (self.settings.as_ref()).is_some_and(|page| page.section == Section::Data);
            let data = (!here).then(|| {
                Button::new("open-data", tr!("Open Settings, Data"))
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .on_click(self.on(Action::OpenSettings(Some(Section::Data)), cx))
                    .into_any_element()
            });
            banner(
                "stored",
                notice.status,
                &notice.message,
                retry.into_iter().chain(data).collect(),
                theme,
            )
        })
    }

    /// The workspace with its tabs, without what the tab in front shows.
    fn workspace_region(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        region("workspace", Region::Workspace, Role::Main)
            .track_focus(&self.handles.workspace)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            // Panes will divide what lies below the strip.
            .children(self.tab_strip(theme, cx))
            .children(self.app_outcomes(theme, cx))
    }

    fn tab_strip(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let workspace = &self.front.workspace;
        let tabs: Vec<TabId> = workspace.tabs().iter().map(|tab| tab.id()).collect();
        if tabs.is_empty() {
            return None;
        }
        let items: Vec<Item> = workspace
            .tabs()
            .iter()
            .map(|tab| {
                let view = self.front.connections.get(&tab.visit().place.connection);
                let mut item = Item::new(format!("{:?}", tab.id()), self.front.tab_title(tab.id()))
                    .pinned(tab.pinned());
                if let Some(view) = view {
                    let environment = connections::environment(view);
                    let mut name = connections::short_name(view);
                    // The tab of a place is known by its type; the overview by its environment.
                    let spot = Spot::of(&tab.visit().place);
                    if let Some(spot) = &spot {
                        name = tr!("{kind} · {name}", kind = spot.kind().name(), name = name);
                    }
                    let icon = spot.map_or_else(
                        || environment.icon(),
                        |spot| navigator::icon_of(spot.kind()),
                    );
                    let mut detail = if tab.pinned() {
                        tr!("{name} · pinned", name = name)
                    } else {
                        name
                    };
                    if tab.unsaved() {
                        detail = tr!("{name} · unsaved changes", name = detail);
                    }
                    item = item
                        .icon(icon)
                        .tone(tone(environment.status()))
                        .detail(detail)
                        .marked(tab.unsaved());
                }
                item
            })
            .collect();
        let chosen = (self.front.destination == Destination::Overview)
            .then(|| workspace.focused_tab().map(Tab::id))
            .flatten()
            .and_then(|shown| tabs.iter().position(|tab| *tab == shown));
        let (choose, close, menu) = (tabs.clone(), tabs.clone(), tabs);
        let measured = cx.entity();
        let strip = Choice::tabs("tabs", tr!("Tabs"), items, chosen.unwrap_or(usize::MAX))
            .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                if let Some(tab) = choose.get(at) {
                    this.perform(Action::ShowTab(*tab), window, cx);
                }
            }))
            .on_close(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                if let Some(tab) = close.get(at) {
                    this.perform(Action::CloseTab(*tab), window, cx);
                }
            }))
            .on_menu({
                let view = cx.entity().downgrade();
                move |at, place, window, cx| {
                    let Some(tab) = menu.get(at).copied() else {
                        return;
                    };
                    let _ = view.update(cx, |this, cx| {
                        let place = place.unwrap_or_else(|| {
                            point(
                                plus(this.strip.left(), Theme::of(cx).space.m),
                                this.strip.bottom(),
                            )
                        });
                        let title = this.front.tab_title(tab);
                        let offers = this.tab_offers(tab);
                        this.open_menu(
                            tr!("Actions for the tab {title}", title = title),
                            offers,
                            Place::At(place),
                            window,
                            cx,
                        );
                    });
                }
            });
        Some(
            div()
                .relative()
                .flex_none()
                .w_full()
                .flex()
                .items_center()
                .gap(theme.space.xs)
                .px(theme.space.xs)
                .bg(theme.colors.surface)
                .border_b(theme.hairline)
                .border_color(theme.colors.border)
                .child(strip)
                .child(switcher::plus_button(self, cx))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), _, cx| {
                            measured.update(cx, |this, _| this.strip = bounds);
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
                .into_any_element(),
        )
    }

    pub(super) fn tab_offers(&self, tab: TabId) -> Vec<Offer> {
        let workspace = &self.front.workspace;
        let web = self.front.platform == firecraft_ports::PlatformKind::Web;
        let pinned = workspace.tab(tab).is_some_and(|tab| tab.pinned());
        let nowhere = |left: bool| {
            (!workspace.can_move(tab, left)).then(|| tr!("There is no place to move it to."))
        };
        let alone = |tabs: Vec<TabId>| {
            tabs.is_empty()
                .then(|| tr!("There is no unpinned tab to close."))
        };
        let pin = if pinned {
            Deed::new(
                tr!("Unpin tab"),
                Some(Icon::Pin),
                vec![Action::UnpinTab(tab)],
            )
        } else {
            Deed::new(tr!("Pin tab"), Some(Icon::Pin), vec![Action::PinTab(tab)])
        };
        vec![
            pin.into(),
            Deed::new(
                tr!("Move tab left"),
                Some(Icon::ChevronLeft),
                vec![Action::MoveTabLeft(tab)],
            )
            .unless(nowhere(true))
            .into(),
            Deed::new(
                tr!("Move tab right"),
                Some(Icon::ChevronRight),
                vec![Action::MoveTabRight(tab)],
            )
            .unless(nowhere(false))
            .into(),
            Offer::Line,
            Deed::new(tr!("Close tab"), Some(Icon::X), vec![Action::CloseTab(tab)])
                .shortcut(Some(keys::shown(if web {
                    shortcuts::CLOSE_TAB_WEB
                } else {
                    shortcuts::CLOSE_TAB
                })))
                .into(),
            Deed::new(
                tr!("Close other tabs"),
                None,
                vec![Action::CloseOtherTabs(tab)],
            )
            .unless(alone(workspace.others(tab)))
            .into(),
            Deed::new(
                tr!("Close tabs to the right"),
                None,
                vec![Action::CloseTabsToTheRight(tab)],
            )
            .unless(alone(workspace.to_the_right(tab)))
            .into(),
        ]
    }
}
