//! The regions of the window (spec 006, sections 3 to 5): the top bar with the connection
//! switcher, the rail, the navigator, the workspace with its tabs, and the status bar.
//!
//! From the Expanded class up the navigator stands beside the workspace. In Medium it is a drawer
//! over it, and in Compact a page of its own, with the rail as a bar along the bottom.

use std::sync::{Arc, LazyLock};

use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::shell::{Destination, Region, Which, overlays};
use firecraft_ui_core::app::stored;
use firecraft_ui_core::app::workspace::model::{Tab, TabId};
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::tokens::breakpoint;
use firecraft_ui_core::tokens::shape::{HALF, SPLITTER_STEP, SPLITTER_STEP_LARGE};
use firecraft_ui_core::tokens::shell::SIDE_MAX_SHARE;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, DragMoveEvent, Empty, ExternalPaths, Image, ImageFormat,
    KeyDownEvent, Orientation, Role, SharedString, Stateful, Window, canvas, div, img, point, px,
};

use super::offers::{Deed, Offer};
use super::parts::{banner, empty, id_of, plus, tone, words};
use super::{AppView, switcher};
use crate::components::button::{Button, Height};
use crate::components::choice::{Choice, Item};
use crate::components::menu::{self, Place};
use crate::components::scroll::ScrollArea;
use crate::components::{inner_ring, is_ringed};
use crate::icons::{Draw as _, Icon};
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

/// The brand's icon, drawn alone because there is no room for the whole logo (`brand/README.md`).
static MARK: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../../../brand/icons/64.png").to_vec(),
    ))
});

/// What is dragged when the navigator's edge is.
struct Edge;

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn region(id: &'static str, region: Region, role: Role) -> Stateful<Div> {
    div()
        .id(id)
        .semantics(role, region.name(), States::default())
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
        let compact = self.class == LayoutClass::Compact;
        let side = self.front.sides.get(self.class).navigator;
        let view = window.viewport_size();
        // Narrower than the narrowest layout, the window scrolls sideways over it (UX-042).
        let least = px(breakpoint::NARROWEST * theme.scale);
        let width = view.width.max(least);
        let beside = side.open && !overlays(self.class);
        let page = side.open && compact;
        let middle = div()
            .id("middle")
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .when(!compact, |el| el.child(self.rail(theme, cx)))
            .when(beside, |el| {
                el.child(self.navigator(theme, px(self.side_width(theme, window)), window, cx))
                    .child(self.splitter(theme, window, cx))
            })
            .map(|el| {
                if page {
                    el.child(self.navigator(theme, width, window, cx))
                } else {
                    el.child(self.workspace(theme, window, cx))
                }
            })
            .when(side.open && self.class == LayoutClass::Medium, |el| {
                el.child(self.drawer(theme, window, cx))
            });
        let layout = div()
            .w(width)
            .h_full()
            .flex()
            .flex_col()
            .child(self.top_bar(theme, cx))
            .child(middle)
            .when(compact, |el| el.child(self.rail(theme, cx)))
            .child(self.status_bar(theme));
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
            .children(self.dialog_layer(theme, window, cx))
    }

    fn top_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = theme.colors;
        let open = self.front.sides.get(self.class).navigator.open;
        let compact = self.class == LayoutClass::Compact;
        let none = self.front.connections.listed().is_empty();
        let toggle = Button::icon_only(
            "navigator-toggle",
            Icon::ListTree,
            if open {
                tr!("Hide navigator")
            } else {
                tr!("Show navigator")
            },
        )
        .shortcut(keys::shown(shortcuts::TOGGLE_NAVIGATOR))
        .focus(self.handles.toggle.clone())
        .on_click(cx.listener(|this, _, window, cx| this.toggle_navigator(window, cx)));
        let name = tr!("FireCraft");
        let brand = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space.s)
            .px(theme.space.s)
            .child(img(MARK.clone()).flex_none().size(px(theme.widths.brand)))
            .child(
                words(&name, Type::Heading, c.text, theme)
                    .id("product")
                    .semantics(Role::Label, spoken(&name), States::default()),
            );
        region("top-bar", Region::TopBar, Role::Banner)
            .flex_none()
            .h(px(theme.shell.top_bar))
            .flex()
            .items_center()
            .gap(theme.space.s)
            .px(theme.space.s)
            .bg(c.surface)
            .border_b(theme.hairline)
            .border_color(c.border)
            .child(toggle)
            .when(!compact || none, |el| el.child(brand))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .children(self.switcher_button(theme, cx)),
            )
            // The command palette's place, once there is one.
            .child(
                Button::icon_only("menu", Icon::Menu, tr!("Menu")).on_click(self.opens_menu(
                    tr!("Menu").into(),
                    Self::menu_offers,
                    cx,
                )),
            )
    }

    fn menu_offers(&self) -> Vec<Offer> {
        let web = self.front.platform == firecraft_ports::PlatformKind::Web;
        let keys_of = |shortcut| (!web).then(|| keys::shown(shortcut));
        let closed: Vec<Offer> = self
            .front
            .workspace
            .closed()
            .iter()
            .enumerate()
            .map(|(place, closed)| {
                Deed::new(
                    closed.shown_title.clone(),
                    None,
                    vec![Action::ReopenTab(place)],
                )
                .into()
            })
            .collect();
        let none = closed
            .is_empty()
            .then(|| tr!("No tab was closed in this session."));
        vec![
            Deed::new(tr!("Home"), Some(Icon::House), vec![Action::GoHome]).into(),
            Deed::new(
                tr!("Find emulators"),
                Some(Icon::Search),
                vec![Action::GoHome, Action::FindEmulators],
            )
            .into(),
            Deed::new(tr!("Recently closed"), Some(Icon::History), Vec::new())
                .inner(closed)
                .unless(none)
                .into(),
            Offer::Line,
            Deed::new(tr!("Larger interface"), None, vec![Action::ZoomIn])
                .shortcut(keys_of(shortcuts::ZOOM_IN))
                .into(),
            Deed::new(tr!("Smaller interface"), None, vec![Action::ZoomOut])
                .shortcut(keys_of(shortcuts::ZOOM_OUT))
                .into(),
            Deed::new(
                tr!("Default interface scale"),
                None,
                vec![Action::ZoomReset],
            )
            .shortcut(keys_of(shortcuts::ZOOM_RESET))
            .into(),
        ]
    }

    /// The places of the application: down the left edge, or along the bottom in Compact.
    fn rail(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = theme.colors;
        let compact = self.class == LayoutClass::Compact;
        let at = self.front.destination;
        let place = |id: &'static str, here: bool, button: Button| {
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .map(|el| if compact { el.h_full() } else { el.w_full() })
                .child(button.height(Height::Large).place(here))
                .when(here, |el| {
                    el.child(div().absolute().rounded_full().bg(c.accent).map(|el| {
                        if compact {
                            el.top_0()
                                .left(theme.space.s)
                                .right(theme.space.s)
                                .h(theme.mark)
                        } else {
                            el.left_0()
                                .top(theme.space.s)
                                .bottom(theme.space.s)
                                .w(theme.mark)
                        }
                    }))
                })
        };
        region("rail", Region::Rail, Role::Navigation)
            .flex_none()
            .flex()
            .bg(c.surface)
            .border_color(c.border)
            .map(|el| {
                if compact {
                    el.h(px(theme.shell.bottom_bar))
                        .w_full()
                        .justify_center()
                        .gap(theme.space.xl)
                        .border_t(theme.hairline)
                } else {
                    el.w(px(theme.shell.rail))
                        .h_full()
                        .flex_col()
                        .py(theme.space.s)
                        .gap(theme.space.xs)
                        .border_r(theme.hairline)
                }
            })
            .child(place(
                "home",
                at == Destination::Start,
                Button::icon_only("go", Icon::House, tr!("Home"))
                    .focus(self.handles.home.clone())
                    .on_click(self.on(Action::GoHome, cx)),
            ))
            .children(self.front.active().map(|view| {
                place(
                    "active",
                    at == Destination::Overview,
                    Button::icon_only(
                        "go",
                        connections::environment(view).icon(),
                        tr!(
                            "Overview of {connection}",
                            connection = connections::short_name(view)
                        ),
                    )
                    .on_click(self.on(Action::OpenConnection(view.id.clone()), cx)),
                )
            }))
    }

    fn status_bar(&self, theme: &Theme) -> Stateful<Div> {
        let c = theme.colors;
        let mut said = self.front.status();
        if self.opening_shown {
            said = tr!("{connection} · Opening your saved data", connection = said);
        }
        region("status-bar", Region::StatusBar, Role::ContentInfo)
            .flex_none()
            .h(px(theme.shell.status_bar))
            .flex()
            .items_center()
            .gap(theme.space.s)
            .px(theme.space.m)
            .bg(c.surface)
            .border_t(theme.hairline)
            .border_color(c.border)
            .children(self.front.active().map(|view| {
                let environment = connections::environment(view);
                let (mark, _) = tone(environment.status()).colors(&c);
                environment.icon().draw(theme.icon_xs, mark)
            }))
            .child(
                words(&said, Type::Caption, c.text_secondary, theme)
                    .id("status")
                    .truncate()
                    .semantics(Role::Status, spoken(&said), States::default()),
            )
    }

    /// Opens or closes the navigator, and moves the focus to where the user goes on.
    pub(super) fn toggle_navigator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.handles.side.contains_focused(window, cx);
        self.perform(Action::ToggleNavigator, window, cx);
        let open = self.front.sides.get(self.class).navigator.open;
        if open && overlays(self.class) {
            window.focus(&self.handles.close_side, cx);
        } else if held && !open {
            window.focus(&self.handles.toggle, cx);
        }
    }

    /// How wide the navigator is drawn: as the user left it, within what the window allows.
    fn side_width(&self, theme: &Theme, window: &Window) -> f32 {
        let wanted = self.front.sides.get(self.class).navigator.width * theme.scale;
        let least = theme.shell.side_min;
        wanted.clamp(least, Self::widest_side(theme, window))
    }

    fn widest_side(theme: &Theme, window: &Window) -> f32 {
        (f32::from(window.viewport_size().width) * SIDE_MAX_SHARE).max(theme.shell.side_min)
    }

    fn set_side_width(&mut self, width: f32, window: &Window, cx: &mut Context<Self>) {
        let theme = Theme::of(cx);
        let width = width.clamp(theme.shell.side_min, Self::widest_side(&theme, window));
        self.front
            .set_side_width(self.class, Which::Navigator, width / theme.scale);
        cx.notify();
    }

    /// The edge between the navigator and the workspace, moved by dragging and with the keys.
    fn splitter(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = theme.colors;
        let now = self.side_width(theme, window);
        let [least, most] = [theme.shell.side_min, Self::widest_side(theme, window)];
        let left = theme.shell.rail;
        let focus = self.handles.splitter.clone().tab_stop(true);
        let ringed = is_ringed(&focus, crate::components::Look::Live, window);
        let step = SPLITTER_STEP * theme.scale;
        let large = SPLITTER_STEP_LARGE * theme.scale;
        div()
            .id("navigator-width")
            .semantics(Role::Splitter, tr!("Navigator width"), States::default())
            .aria_orientation(Orientation::Vertical)
            .aria_numeric_value(f64::from(now))
            .aria_min_numeric_value(f64::from(least))
            .aria_max_numeric_value(f64::from(most))
            .track_focus(&focus)
            .relative()
            .flex_none()
            .h_full()
            .w(px(theme.shell.splitter))
            .ml(px(-theme.shell.splitter * HALF))
            .mr(px(-theme.shell.splitter * HALF))
            .cursor_col_resize()
            .group("edge")
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(theme.shell.splitter * HALF))
                    .w(theme.hairline)
                    .bg(c.border)
                    .group_hover("edge", move |style| style.bg(c.accent)),
            )
            .on_drag(Edge, |_, _, _, cx| cx.new(|_| Edge))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Edge>, window, cx| {
                    this.set_side_width(f32::from(event.event.position.x) - left, window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let by = if event.keystroke.modifiers.shift {
                    large
                } else {
                    step
                };
                let width = match event.keystroke.key.as_str() {
                    "left" => now - by,
                    "right" => now + by,
                    "home" => least,
                    "end" => most,
                    _ => return,
                };
                cx.stop_propagation();
                this.set_side_width(width, window, cx);
            }))
            .when(ringed, |el| el.child(inner_ring(theme, theme.radius_row)))
    }

    fn navigator(
        &self,
        theme: &Theme,
        width: gpui::Pixels,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let page = self.class == LayoutClass::Compact;
        let close = |button: Button| {
            button
                .focus(self.handles.close_side.clone())
                .on_click(cx.listener(|this, _, window, cx| this.toggle_navigator(window, cx)))
        };
        let explanation = match (
            self.front.active(),
            self.front.connections.listed().is_empty(),
        ) {
            (Some(view), _) => tr!(
                "Browsing the collections, users, files and data of {name} comes in a later \
                 version of FireCraft.",
                name = view.name.as_str()
            ),
            (None, false) => tr!(
                "Open a project from Home: its collections, users, files and data will be \
                 browsed here."
            ),
            (None, true) => tr!(
                "The collections, users, files and data of a connection appear here once you \
                 add one."
            ),
        };
        region("navigator", Region::Navigator, Role::Navigation)
            .track_focus(&self.handles.side)
            .flex_none()
            .w(width)
            .h_full()
            .flex()
            .flex_col()
            .bg(c.surface)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme.space.s)
                    .px(theme.space.m)
                    .py(theme.space.s)
                    .when(page, |el| {
                        el.child(close(
                            Button::new("back", tr!("Back"))
                                .icon(Icon::ChevronLeft)
                                .kind(crate::components::button::Kind::Quiet),
                        ))
                    })
                    .child(
                        super::parts::heading(&Region::Navigator.name(), Type::Heading, theme)
                            .flex_1(),
                    )
                    .when(self.class == LayoutClass::Medium, |el| {
                        el.child(close(Button::icon_only(
                            "close",
                            Icon::X,
                            tr!("Close navigator"),
                        )))
                    }),
            )
            .child(
                ScrollArea::new(
                    "navigator-scroll",
                    [tr!("Navigator").into(), tr!("Navigator, across").into()],
                    empty(
                        Icon::Folder,
                        &tr!("Nothing to browse yet"),
                        &explanation,
                        None,
                        theme,
                    ),
                )
                .down_only(),
            )
    }

    /// The navigator over the workspace, with what is outside it closing it.
    fn drawer(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let focus = self.handles.side.clone();
        let back = focus.clone();
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .left(px(theme.shell.rail))
            .flex()
            .occlude()
            .bg(c.backdrop)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.toggle_navigator(window, cx);
                }
            }))
            .on_action(move |_: &keys::FocusNext, window, cx| {
                crate::components::popup::walk(&focus, true, window, cx);
            })
            .on_action(move |_: &keys::FocusPrevious, window, cx| {
                crate::components::popup::walk(&back, false, window, cx);
            })
            .child(
                self.navigator(theme, px(self.side_width(theme, window)), window, cx)
                    .shadow(theme.dialog_shadow()),
            )
            .child(
                div()
                    .id("outside-navigator")
                    .flex_1()
                    .h_full()
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_navigator(window, cx))),
            )
    }

    fn workspace(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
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
            Destination::Start | Destination::Settings => {
                (SharedString::default(), self.home(theme, window, cx))
            }
        };
        let compact = self.class == LayoutClass::Compact;
        let side = if compact {
            theme.space.l
        } else {
            theme.space.xl
        };
        let notice = stored::notice(self.front.store_state()).map(|notice| {
            let retry = notice.retry.then(|| {
                Button::new("retry", tr!("Try again"))
                    .icon(Icon::RefreshCw)
                    .height(Height::Compact)
                    .on_click(self.on(Action::TryStoreAgain, cx))
                    .into_any_element()
            });
            banner(
                "stored",
                notice.status,
                &notice.message,
                retry.into_iter().collect(),
                theme,
            )
        });
        region("workspace", Region::Workspace, Role::Main)
            .track_focus(&self.handles.workspace)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            // Panes will divide what lies below the strip.
            .children(self.tab_strip(theme, cx))
            .child(
                ScrollArea::new(
                    id_of("workspace-scroll", &key),
                    [tr!("Workspace").into(), tr!("Workspace, across").into()],
                    div().w_full().flex().justify_center().child(
                        div()
                            .w_full()
                            .max_w(px(theme.widths.list))
                            .flex()
                            .flex_col()
                            .gap(theme.space.l)
                            .px(side)
                            .py(if compact {
                                theme.space.l
                            } else {
                                theme.space.xxl
                            })
                            .children(notice)
                            .child(content),
                    ),
                )
                .down_only(),
            )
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
                    let name = connections::short_name(view);
                    item = item
                        .icon(environment.icon())
                        .tone(tone(environment.status()))
                        .detail(if tab.pinned() {
                            tr!("{name} · pinned", name = name)
                        } else {
                            name
                        });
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
                .bg(theme.colors.surface)
                .child(strip)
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

    fn tab_offers(&self, tab: TabId) -> Vec<Offer> {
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

    /// The button that shows the connection in use and opens the switcher.
    fn switcher_button(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        switcher::button(self, theme, cx)
    }
}
