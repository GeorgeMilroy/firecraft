//! What the tabs of Firestore share: the bar with Back, Forward and the path, the foot that says
//! what is loaded, and the states of a tab that is not read, is being read or was refused.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::halted::{Halted, Why};
use firecraft_ui_core::app::front::firestore::query::index::Index;
use firecraft_ui_core::app::front::firestore::remember::Returned;
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::front::firestore::{Reading, is_emulator, waiting};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::view::{ErrorReport, proxy_hint};
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, KeyDownEvent, Role, ScrollHandle, Stateful, Window, div, relative,
};

use super::super::AppView;
use super::super::areas::held;
use super::super::parts::{banner, empty, failure, heading, id_of, loading, say};
use super::path::is_roomy;
use crate::clipboard;
use crate::components::button::{Button, Height, Kind};
use crate::components::scroll::ScrollArea;
use crate::components::toast::clear_of_toasts;
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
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

/// A line under the data, at the foot of a tab: what stands in it is not covered by a toast.
pub(in crate::app) fn foot_strip(id: &'static str, theme: &Theme) -> Stateful<Div> {
    strip(id, theme)
        .border_t(theme.hairline)
        .child(clear_of_toasts())
}

/// The place in the middle of a tab, for what it says instead of data.
pub(in crate::app) fn middle(
    id: &'static str,
    content: impl IntoElement,
    theme: &Theme,
) -> AnyElement {
    middle_scrolled(id, content, None, theme)
}

/// The same, scrolled by `handle`.
pub(super) fn middle_scrolled(
    id: &'static str,
    content: impl IntoElement,
    handle: Option<ScrollHandle>,
    theme: &Theme,
) -> AnyElement {
    let area = ScrollArea::new(
        id,
        [tr!("Tab").into(), tr!("Tab, across").into()],
        div().w_full().p(theme.space.l).child(content),
    )
    .beside_bar(theme.space.l)
    .down_only();
    let area = match handle {
        Some(handle) => area.handle(handle),
        None => area,
    };
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(area)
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
        let mut body = if loaded {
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
        // What the connection needs before anything can be read stays in view, under the path.
        let view = self.front.connections.get(&spot.connection);
        let trouble = view.and_then(|view| self.trouble_banner(view, true, theme, cx));
        if let Some(trouble) = trouble {
            let trouble = div().flex_none().w_full().p(theme.space.s).child(trouble);
            body.insert(body.len().min(1), trouble.into_any_element());
        }
        let view = self.front.connections.known(&spot.connection);
        body.extend(self.waiting_line(tab, view.is_some_and(is_emulator), theme));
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
                let escape = event.keystroke.key == "escape";
                let plain = !event.keystroke.modifiers.modified();
                if escape
                    && (this.close_finding(window, cx)
                        || (plain && this.cancel_cell_over(tab, window, cx)))
                {
                    cx.stop_propagation();
                }
            }))
            .children(body)
            .into_any_element()
    }

    /// Why a request of `tab` waits before it is sent again, and for how long (ARC-052).
    pub(super) fn waiting_line(
        &self,
        tab: TabId,
        emulator: bool,
        theme: &Theme,
    ) -> Option<AnyElement> {
        let waiting = self.front.firestore.waiting(Some(tab))?;
        let said = waiting::said(&waiting, emulator);
        let line = strip("waiting", theme)
            .border_t(theme.hairline)
            .child(loading("waits", &said, theme).w_full());
        Some(line.into_any_element())
    }

    /// A tab that was restored, reopened or gone back to reads nothing before the user asks, and
    /// says what that would read (UX-024).
    fn not_loaded(
        &self,
        tab: TabId,
        spot: &Spot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let billed = !self
            .front
            .connections
            .known(&spot.connection)
            .is_some_and(is_emulator);
        let pages = self.front.page_size(tab);
        let mut what = vec![match spot.kind() {
            SpotKind::Database => tr!("Loading it lists the root collections of the database."),
            SpotKind::Collection => match self.front.firestore.runs_again(tab, spot) {
                Some(query) => tr!("Loading it runs its query again: {query}.", query = query),
                None => tr!(
                    one: "Loading it reads the first page of the collection: up to {count} document.",
                    other: "Loading it reads the first page of the collection: up to {count} documents.",
                    count = pages
                ),
            },
            SpotKind::Document => tr!("Loading it reads the document: one read."),
        }];
        if billed && spot.kind() == SpotKind::Collection {
            what.push(tr!("Each document counts as one read."));
        }
        let returned = self.front.firestore.returned(tab, spot);
        what.extend(returned.map(Returned::said));
        let unread = matches!(returned, Some(Returned::Unread(_)));
        let load = Button::new("load", tr!("Load")).icon(Icon::RefreshCw);
        // What the user has here is the query: that comes first while it may still be read.
        let load = if unread {
            load
        } else {
            load.kind(Kind::Primary)
        };
        let load = if returned == Some(Returned::Reading) {
            load.disabled(tr!("Wait until its query was read from this device."))
        } else {
            load.on_click(self.on(read(Reading::Load(tab)), cx))
        };
        let again = unread.then(|| {
            Button::new("query-again", tr!("Try again"))
                .kind(Kind::Primary)
                .on_click(self.on(read(Reading::ReadQueryAgain(tab)), cx))
        });
        let title = tr!("Not loaded");
        let text = what.join(" ");
        let content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.m)
            .children(self.other_databases(tab, spot, theme, cx))
            .child(empty(
                Icon::History,
                &title,
                &text,
                Some(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(theme.space.s)
                        .children(again)
                        .child(load)
                        .into_any_element(),
                ),
                theme,
            ));
        middle("not-loaded", content, theme)
    }

    /// The databases that the connection of `tab` is known to have, where that of the tab is not
    /// among them (UX-309, CON-111).
    fn other_databases(
        &self,
        tab: TabId,
        spot: &Spot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let known = self.front.other_databases(spot)?;
        let said = tr!(
            "This connection is not known to have the database {database}. You can load it all \
             the same, or show the path in another database:",
            database = spot.database.as_str()
        );
        let buttons = known.into_iter().map(|database| {
            let action = Action::SetDatabase(tab, database.clone());
            Button::new(id_of("use-database", &database), database)
                .icon(Icon::Database)
                .height(Height::Compact)
                .fits()
                .on_click(self.on(action, cx))
                .into_any_element()
        });
        Some(
            banner(
                "other-database",
                Status::Warning,
                &said,
                buttons.collect(),
                theme,
            )
            .into_any_element(),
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
                        .stops()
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
            let view = self.front.connections.known(&spot.connection);
            let said = if view.is_some_and(is_emulator) {
                if let Some(next) = halted.on_emulator() {
                    report.next_step = next;
                }
                tr!("The emulator answered: {answer}", answer = answer)
            } else {
                tr!("Google answered: {answer}", answer = answer)
            };
            report.detail = format!("{} {said}", report.detail).trim_start().to_owned();
        }
        let view = self.front.connections.known(&spot.connection);
        let code = report.source.map(|(_, code)| code.as_str());
        let hint = code.filter(|_| !view.is_some_and(is_emulator));
        if let Some(hint) = hint.and_then(proxy_hint) {
            report.detail = format!("{} {hint}", report.detail).trim_start().to_owned();
        }
        let link = halted.link.clone().map(|address| {
            let open = Button::new("open-link", tr!("Open the address in the answer…"))
                .icon(Icon::ExternalLink)
                .height(Height::Compact);
            let open = match address {
                Ok(address) => open.on_click(self.on(Action::OpenLink(address), cx)),
                Err(why) => open.disabled(why),
            };
            open.into_any_element()
        });
        let mut actions = vec![self.again(again, cx)];
        actions.extend(link);
        let refused = failure("not-read", &report, actions, theme);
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
                .beside_bar(theme.space.s)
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
        let compact = self.class_in(tab) == LayoutClass::Compact;
        // A narrow window has it in the menu.
        let clear =
            (is_roomy(self.class_in(tab)) && spot.kind() != SpotKind::Database).then(|| {
                let clear = Button::icon_only("clear-results", Icon::Eraser, tr!("Clear results"))
                    .kind(Kind::Quiet)
                    .height(Height::Compact);
                if loaded {
                    clear.on_click(self.on(read(Reading::Clear(tab)), cx))
                } else {
                    clear.disabled(tr!("Nothing is loaded."))
                }
            });
        let first = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.space.xs)
            .map(|el| if compact { el.w_full() } else { el.flex_1() });
        let back = step(
            "tab-back",
            Icon::ChevronLeft,
            tr!("Back"),
            Reading::Back(tab),
            back,
            tr!("The tab showed nothing before this."),
        );
        let forward = step(
            "tab-forward",
            Icon::ChevronRight,
            tr!("Forward"),
            Reading::Forward(tab),
            forward,
            tr!("There is nothing to go forward to."),
        );
        let path = self.path_bar(tab, spot, theme, cx);
        // A low window has one line for all of it.
        let (beside, controls) = if self.is_tight(tab) {
            (controls, Vec::new())
        } else {
            (Vec::new(), controls)
        };
        // Except in the widest windows the field of the path has the whole line while it is open.
        let typed = self.class_in(tab) != LayoutClass::Wide && self.is_path_edited(tab);
        let stacked = compact || typed;
        let first = if typed {
            first.children(path)
        } else {
            let menu = self.menu_button(
                "tab-actions",
                tr!("Actions for {name}", name = spot.id()),
                move |this| this.here_offers(tab),
                cx,
            );
            first
                .child(back)
                .child(forward)
                .child(refresh)
                .children(clear)
                .children(path)
                .children(beside)
                .child(menu)
        };
        let line = div()
            .flex()
            .gap(theme.space.s)
            .map(|el| {
                if stacked {
                    el.flex_col()
                } else {
                    el.items_center()
                }
            })
            .child(first)
            .children(self.path_refusal(tab, theme).filter(|_| stacked))
            // The path of a narrow window leaves out what is further up, the database among it.
            .when(compact && !self.is_low && spot.trail().len() > 2, |el| {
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
            });
        let bar = div()
            .id("tab-bar")
            .semantics(Role::Toolbar, tr!("Path and view"), States::default())
            .flex_none()
            .w_full()
            .p(theme.space.s)
            .bg(theme.colors.surface)
            .border_b(theme.hairline)
            .border_color(theme.colors.border)
            .child(line)
            .children(self.path_refusal(tab, theme).filter(|_| !stacked));
        let focus = (self.tab_in_front() == Some(tab)).then_some(&self.areas.toolbar);
        held(focus, bar).w_full().into_any_element()
    }
}
