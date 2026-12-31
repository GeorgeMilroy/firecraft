//! The regions of the window (spec 006, sections 3 to 5): the top bar with the path, the sidebar,
//! the workspace with its tabs, and the status bar. Home has no sidebar.

use std::time::Duration;

use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::emulators::running_word;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::is_emulator;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::overview::tested_at;
use firecraft_ui_core::app::settings::Section;
use firecraft_ui_core::app::shell::{Destination, Region, overlays};
use firecraft_ui_core::app::stored;
use firecraft_ui_core::app::vault::state_words;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::tokens::breakpoint;
use gpui::prelude::*;
use gpui::{
    App, Canvas, Context, DispatchPhase, Div, ExternalPaths, MouseMoveEvent, PlatformInput, Role,
    SharedString, Stateful, Window, canvas, div, px,
};

use super::home::guarded;
use super::offers::{Deed, Offer};
use super::overview::is_offline;
use super::parts::{banner, id_of, region, say, tone, words};
use super::{AppView, areas};
use crate::components::button::{Button, Height, Kind};
use crate::components::menu;
use crate::components::scroll::ScrollArea;
use crate::components::tag::Tone;
use crate::components::toast::{Manner, ground_of_toasts};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

/// What the status bar says on an emulator connection.
fn rules_word() -> String {
    tr!("Security Rules are not applied")
}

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
        // Always drawn, also where nothing is to be scrolled: what is in it keeps its state, such
        // as where it is scrolled to, when the window gets narrower than that.
        let layout = ScrollArea::new(
            WINDOW,
            [tr!("Window").into(), tr!("Window, across").into()],
            layout.h(view.height),
        );
        div()
            .id("app")
            .size_full()
            .bg(c.canvas)
            .text_color(c.text)
            .group(WINDOW)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.take_drop(paths, window, cx);
            }))
            .map(|el| self.side_keys(el, cx))
            .child(wakes_the_pointer())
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
            .children(self.copying_panel(theme, window, cx))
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

    /// The browser tells whether it has a network, when that changes (PRD-017).
    pub fn set_offline(&mut self, offline: bool, cx: &mut Context<Self>) {
        self.front.set_browser_offline(offline);
        cx.notify();
    }

    /// How the connection answered last, in a word.
    fn reach(&self, view: &ConnectionView) -> (Tone, String) {
        if self.front.connections.unread(&view.id).is_some() {
            return (Tone::Warning, tr!("Cannot be read"));
        }
        if self.front.connections.get(&view.id).is_none() {
            // Nothing is known of it while the saved data is not open.
            return (Tone::Neutral, tr!("Not known now"));
        }
        if self.front.overview.running(&view.id) {
            return (Tone::Info, tr!("Testing"));
        }
        if let Some(said) = connections::said(view) {
            return (tone(said.status), said.state);
        }
        if self.front.is_browser_offline() && !is_emulator(view) {
            return (Tone::Warning, tr!("Offline"));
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

    fn status_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let compact = self.class == LayoutClass::Compact;
        let shown = self.front.shown();
        // The name is cut where the bar is narrow; the tag and the lock after it never are.
        let mut name = tr!("No connection");
        let mut signals = None;
        if self.front.shows_unknown() {
            name = tr!("Cannot be read");
            let (icon, status) = (Icon::TriangleAlert, Status::Warning);
            signals = Some((icon, status, tr!("Environment not known")));
        }
        let mut said = signals.as_ref().map_or_else(
            || name.clone(),
            |(.., tag)| tr!("{name} · {tag}", name = name.as_str(), tag = tag.as_str()),
        );
        let mut mark = if signals.is_some() {
            Tone::Warning
        } else {
            Tone::Neutral
        };
        let mixed = self.front.mixed_shown();
        if let Some(mixed) = &mixed {
            // How each is reached stands on its own overview.
            let environment = mixed.environment();
            name = mixed.count();
            if let Some(unread) = mixed.unread() {
                mark = Tone::Warning;
                name = tr!("{before} · {state}", before = name, state = unread);
            }
            said = mixed.name();
            let tag = if compact {
                environment.name()
            } else {
                tr!("{tag} among them", tag = environment.name())
            };
            signals = Some((environment.icon(), environment.status(), tag));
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
            signals = Some((environment.icon(), environment.status(), tag));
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
        right.extend(self.front.vault_state().map(|state| {
            let (word, name) = state_words(state);
            Button::new("vault-state", name)
                .shown(word)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(Action::OpenSettings(Some(Section::Data)), cx))
                .into_any_element()
        }));
        if shown.is_some() && !compact && self.passes_rules() {
            right.push(quiet(&rules_word()));
        }
        // Compact lists the others under one button (UX-005).
        if compact && !self.status_offers().is_empty() {
            right.push(
                Button::new("status-more", tr!("Status"))
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .on_menu(self.opens_menu(tr!("Status").into(), Self::status_offers, cx))
                    .into_any_element(),
            );
        }
        if let Some(view) = shown.filter(|_| !compact) {
            let meter = self.meter(view, mixed.as_ref(), cx);
            right.extend(meter.map(IntoElement::into_any_element));
        }
        // What is about one connection has no place for several.
        if let Some(view) = shown.filter(|_| !compact && mixed.is_none()) {
            // With the results, which are not said while it is not ready (UX-361).
            let last = view.last_test.as_ref();
            if let Some(last) = last.filter(|_| connections::said(view).is_none()) {
                right.push(quiet(&tested_at(last, self.front.formatting())));
            }
            let testing = (self.front.overview.running(&view.id))
                .then(|| tr!("The connection is being tested."));
            let test = Button::new("status-test", tr!("Test connection"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(Action::TestConnection(view.id.clone()), cx));
            if connections::usable(view) && self.front.connections.get(&view.id).is_some() {
                right.push(guarded(test, testing.as_deref()).into_any_element());
            }
        } else if shown.is_none()
            && !self.front.shows_unknown()
            && !compact
            && !self.front.connections.listed().is_empty()
        {
            right.push(quiet(&tr!(
                one: "{count} project",
                other: "{count} projects",
                count = self.front.connections.listed().len(),
            )));
        }
        let bar = region("status-bar", Region::StatusBar, Role::ContentInfo)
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
            .child(ground_of_toasts())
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
                    .children(signals.map(|(icon, status, text)| {
                        let (ink, _) = tone(status).colors(&c);
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(theme.space.xs)
                            .child(icon.draw(theme.icon_xs, ink))
                            .child(words(&text, Type::Caption, c.text_secondary, theme))
                    })),
            )
            .children(right);
        areas::held(Some(&self.areas.status), bar)
    }

    /// Whether everything in front is of emulators, which apply no Security Rules to what
    /// FireCraft asks (FS-172).
    fn passes_rules(&self) -> bool {
        match (self.front.mixed_shown(), self.front.shown()) {
            (Some(mixed), _) => {
                !mixed.has_unknown() && mixed.views().iter().all(|view| is_emulator(view))
            }
            (None, view) => view.is_some_and(is_emulator),
        }
    }

    /// What the status bar has no room for in Compact.
    fn status_offers(&self) -> Vec<Offer> {
        let mut offers = Vec::new();
        let Some(view) = self.front.shown() else {
            return offers;
        };
        if self.passes_rules() {
            // It says something, and does nothing.
            let why = tr!("Emulators apply no rules to the admin access that FireCraft uses.");
            offers.push(
                Deed::new(rules_word(), None, Vec::new())
                    .unless(Some(why))
                    .into(),
            );
        }
        let mixed = self.front.mixed_shown();
        offers.extend(self.meter_offers(view, mixed.as_ref()));
        let listed = self.front.connections.get(&view.id).is_some();
        if mixed.is_none() && listed && connections::usable(view) {
            let testing = (self.front.overview.running(&view.id))
                .then(|| tr!("The connection is being tested."));
            let test = Deed::new(
                tr!("Test connection"),
                Some(Icon::RefreshCw),
                vec![Action::TestConnection(view.id.clone())],
            );
            let last = view.last_test.as_ref();
            let last = last.map_or_else(
                || tr!("Not tested in this session."),
                |last| tested_at(last, self.front.formatting()),
            );
            let test = test.unless(testing);
            // The time goes with the results, which are not said while it is not ready (UX-361).
            let test = if connections::said(view).is_none() {
                test.note(last)
            } else {
                test
            };
            offers.push(test.into());
        }
        offers
    }

    /// The banner of the web app without a network: what still works, and what must not be done
    /// (PRD-017).
    fn offline_notice(&self, theme: &Theme) -> Option<Stateful<Div>> {
        self.front.is_browser_offline().then(|| {
            banner(
                "browser-offline",
                Status::Warning,
                &tr!(
                    "This browser is offline. What is saved here can still be seen and changed; \
                     whatever asks Google fails until the network is back. Do not reload this \
                     page: FireCraft cannot be loaded without a network."
                ),
                Vec::new(),
                theme,
            )
        })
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
        if let Some(pane) = self
            .usage
            .as_ref()
            .filter(|_| self.front.destination == Destination::Usage)
        {
            let notice = self.store_notice(theme, cx);
            return self
                .workspace_region(theme, cx)
                .children(notice.map(|notice| div().flex_none().p(theme.space.s).child(notice)))
                .child(self.usage_view(pane, theme, cx));
        }
        let (key, content) = match self.front.destination {
            Destination::Start if self.front.is_first_start() => {
                (SharedString::from("first"), self.first_start(theme, cx))
            }
            // Drawn above, the Activity view and the usage history as soon as their panes are there.
            Destination::Overview | Destination::Activity | Destination::Usage => {
                (SharedString::default(), div().into_any_element())
            }
            Destination::Start => (SharedString::default(), self.home(theme, window, cx)),
            Destination::Settings => (
                SharedString::from("settings"),
                self.settings(theme, window, cx),
            ),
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
        let settings = self.settings.as_ref().map(|page| page.scroll.clone());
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
            .when_some(settings, ScrollArea::handle)
            .beside_bar(side)
            .down_only(),
        )
    }

    /// What there is to say of the saved data, over whatever the workspace shows.
    fn store_notice(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let takes_over = self.front.takes_over();
        let notice = if takes_over {
            Some(stored::take_over_notice())
        } else {
            stored::notice(self.front.store_state(), self.front.platform)
        };
        notice.map(|notice| {
            let take_over = takes_over.then(|| {
                Button::new("take-over", tr!("Take over"))
                    .height(Height::Compact)
                    .on_click(self.on(Action::TakeStoreOver, cx))
                    .into_any_element()
            });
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
                take_over.into_iter().chain(retry).chain(data).collect(),
                theme,
            )
        })
    }

    /// The workspace with its tabs, without what the tab in front shows.
    fn workspace_region(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        // Under the drawer it cannot be used, nor read (UX-372).
        let states = States {
            hidden: self.side_covers(),
            ..States::default()
        };
        div()
            .id("workspace")
            .semantics(Role::Main, Region::Workspace.name(), states)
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
            .children(
                self.offline_notice(theme)
                    .map(|notice| div().flex_none().p(theme.space.s).child(notice)),
            )
            .children(self.app_outcomes(theme, cx))
            .children(self.session_notice(theme, cx).map(|notice| {
                div().flex_none().p(theme.space.s).child(notice)
            }))
    }
}

/// Lets a file be dropped whose drag began after a key was pressed. Nothing is under the pointer
/// for GPUI while a key was the last thing it heard, and it does not count the moves of a drag from
/// another program as the pointer's. Such a move is sent once more as one that it counts.
fn wakes_the_pointer() -> Canvas<()> {
    let on_move = |event: &MouseMoveEvent, phase, window: &mut Window, cx: &mut App| {
        let is_unheard = cx.has_active_drag() && window.last_input_was_keyboard();
        if phase == DispatchPhase::Capture && is_unheard {
            let event = PlatformInput::MouseMove(event.clone());
            window.defer(cx, move |window, cx| {
                window.dispatch_event(event, cx);
            });
        }
    };
    canvas(
        |_, _, _| (),
        move |_, (), window, _| window.on_mouse_event(on_move),
    )
}
