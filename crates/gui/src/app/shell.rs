//! The regions of the window (spec 006, sections 3 to 5): the top bar with the path, the sidebar,
//! the workspace with its tabs, and the status bar. Home has no sidebar.

use std::time::Duration;

use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::emulators::running_word;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::overview::tested_at;
use firecraft_ui_core::app::settings::Section;
use firecraft_ui_core::app::shell::{Destination, Region, overlays};
use firecraft_ui_core::app::stored;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::tokens::breakpoint;
use gpui::prelude::*;
use gpui::{Context, Div, ExternalPaths, Role, SharedString, Stateful, Window, div, px};

use super::AppView;
use super::home::guarded;
use super::overview::is_offline;
use super::parts::{banner, id_of, region, say, tone, words};
use crate::components::button::{Button, Height, Kind};
use crate::components::menu;
use crate::components::scroll::ScrollArea;
use crate::components::tag::Tone;
use crate::components::toast::Manner;
use crate::icons::{Draw as _, Icon};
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
            .children(self.preview_panel(theme, window, cx))
            .children(self.views_panel(theme, window, cx))
            .children(self.expanded_panel(theme, window, cx))
            .children(self.peek_layer(theme, window, cx))
            .children(self.palette_panel(theme, window, cx))
            .children(self.dialog_layer(theme, window, cx))
            .child(self.held.toasts.clone())
    }

    /// Gives the toasts the manner the settings and the window ask for (UX-353).
    pub(super) fn sync_toasts(&self, cx: &mut Context<Self>) {
        let preferences = self.front.preferences();
        let manner = Manner {
            corner: preferences.toast_position,
            narrow: self.class == LayoutClass::Compact,
            stays: Duration::from_secs(preferences.toast_seconds.into()),
            successes: preferences.success_toasts,
        };
        let toasts = &self.held.toasts;
        toasts.update(cx, |toasts, cx| toasts.set_manner(manner, cx));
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
        let mixed = self.front.mixed_shown();
        if let Some(mixed) = &mixed {
            // How each is reached stands on its own overview.
            let environment = mixed.environment();
            name = mixed.count();
            said = mixed.name();
            let tag = if compact {
                environment.name()
            } else {
                tr!("{tag} among them", tag = environment.name())
            };
            signals = Some((environment, tag));
        } else if let Some(view) = shown {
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
            let meter = match &mixed {
                Some(mixed) => self.meter_of_result(mixed, cx),
                None => self.meter(view, cx),
            };
            right.extend(meter.map(IntoElement::into_any_element));
        }
        // What is about one connection has no place for several.
        if let Some(view) = shown.filter(|_| !compact && mixed.is_none()) {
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
        } else if shown.is_none() && !compact && !self.front.connections.listed().is_empty() {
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
        if self.front.destination == Destination::Overview {
            let notice = self.store_notice(theme, cx);
            return self
                .workspace_region(theme, cx)
                .children(notice.map(|notice| div().flex_none().p(theme.space.s).child(notice)))
                .child(self.panes(theme, window, cx));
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
            Destination::Start if self.front.is_first_start() => {
                (SharedString::from("first"), self.first_start(theme, cx))
            }
            // Drawn above, the Activity view as soon as its pane is there.
            Destination::Overview | Destination::Activity => {
                (SharedString::default(), div().into_any_element())
            }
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
            // Over the tabs it is drawn with the panes.
            .when(self.front.destination != Destination::Overview, |el| {
                el.children(self.tab_strip(None, theme, cx))
            })
            .children(self.app_outcomes(theme, cx))
            .children(self.session_notice(theme, cx).map(|notice| {
                div().flex_none().p(theme.space.s).child(notice)
            }))
    }
}
