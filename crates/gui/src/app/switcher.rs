//! The connection switcher (UX-003): every connection in the user's groups or by credential,
//! each with its environment, project, lock and state, with a search when they are many.

use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::settings::SwitcherGrouping;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections::{self, Lock};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::editing::with_colour;
use firecraft_ui_core::app::workspace::model::PaneId;
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::tokens::SEARCH_ABOVE;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Point, Role,
    ScrollHandle, Subscription, Window, anchored, canvas, deferred, div, point, px,
};

use super::AppView;
use super::home::colour_dot;
use super::parts::{caption, id_of, line, plus, say, tone, words};
use super::rows::{self, Rows};
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item};
use crate::components::field::{Breaks, TextField};
use crate::components::popup::{self, Opener, list_height, panel, walk};
use crate::components::scroll::ScrollArea;
use crate::icons::{Draw as _, Icon};
use crate::keys::{self, FocusNext, FocusPrevious};
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// The least width of the connection's name in the path, in heights of a tag.
const MIN_NAME: f32 = 4.0;

/// The switcher while it is open.
pub(super) struct Open {
    from: From,
    focus: FocusHandle,
    opener: Opener,
    search: Entity<TextField>,
    scroll: ScrollHandle,
    rows: Rows,
    _searched: Subscription,
}

/// Which button opened the switcher, under which it lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum From {
    Path,
    Strip,
}

/// Remembers where the button `from`, which this lies in, is drawn.
fn measure(from: From, cx: &mut Context<AppView>) -> impl IntoElement + use<> {
    let measured = cx.entity();
    canvas(
        |_, _, _| (),
        move |bounds, (), _, cx| {
            measured.update(cx, |this, _| {
                let [path, strip] = &mut this.switcher_at;
                *match from {
                    From::Path => path,
                    From::Strip => strip,
                } = bounds;
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The part of the path that names the connection shown, and goes to another: as `shown`, and in
/// full as `name`.
pub(super) fn button(
    this: &AppView,
    name: String,
    shown: String,
    cx: &mut Context<AppView>,
) -> AnyElement {
    div()
        .relative()
        // The group gives way first: which connection it is stays readable.
        .min_w(px(MIN_NAME * Theme::of(cx).widths.tag))
        .child(
            Button::new("switcher", name)
                .shown(shown)
                .trailing(Icon::ChevronDown)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .fits()
                .expanded(
                    this.switcher
                        .as_ref()
                        .is_some_and(|open| open.from == From::Path),
                )
                .focus(this.handles.switcher.clone())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_switcher(From::Path, window, cx);
                })),
        )
        .child(measure(From::Path, cx))
        .into_any_element()
}

/// The button after the last tab of `pane`, which opens another there (UX-020).
pub(super) fn plus_button(
    this: &AppView,
    pane: Option<PaneId>,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let keys = if this.is_web() {
        shortcuts::NEW_TAB_WEB
    } else {
        shortcuts::NEW_TAB
    };
    let front = pane.is_none_or(|pane| pane == this.front.workspace.focused_pane());
    div()
        .relative()
        .flex_none()
        .child(
            Button::icon_only("new-tab", Icon::Plus, tr!("New tab"))
                .height(Height::Compact)
                .shortcut(keys::shown(keys))
                .expanded(
                    this.switcher
                        .as_ref()
                        .is_some_and(|open| open.from == From::Strip),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.perform(Action::NewTab, window, cx);
                })),
        )
        .children(front.then(|| measure(From::Strip, cx)))
        .into_any_element()
}

impl AppView {
    /// Lists the connections where the user asked for a tab and there is none to open it for.
    pub(super) fn open_connections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = if self.front.workspace.is_empty() {
            From::Path
        } else {
            From::Strip
        };
        self.open_switcher(from, window, cx);
    }

    fn open_switcher(&mut self, from: From, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        let search = cx.new(|cx| {
            TextField::new(tr!("Search connections"), Breaks::AtEnd, window, cx)
                .label_hidden()
                .placeholder(tr!("Search connections"))
                .search()
        });
        let searched = cx.observe(&search, |_, _, cx| cx.notify());
        let opener = Opener::remember(window, cx);
        if self.front.connections.listed().len() > SEARCH_ABOVE {
            let field = search.read(cx).focus_handle(cx);
            window.focus(&field, cx);
        } else {
            window.focus(&focus, cx);
        }
        self.switcher = Some(Open {
            from,
            focus,
            opener,
            search,
            scroll: ScrollHandle::new(),
            rows: Rows::default(),
            _searched: searched,
        });
        cx.notify();
    }

    fn close_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut open) = self.switcher.take() {
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    pub(super) fn switcher_panel(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.switcher.as_ref()?;
        let c = theme.colors;
        let listed = self.front.connections.listed();
        let many = listed.len() > SEARCH_ABOVE;
        let search = open.search.read(cx).value().to_owned();
        let shown: Vec<&ConnectionView> = listed
            .iter()
            .filter(|view| !many || connections::matches(view, &search))
            .collect();
        let grouping = self.front.preferences().switcher_grouping;
        let sections = match grouping {
            SwitcherGrouping::Groups => connections::sections(&shown),
            SwitcherGrouping::Credential => {
                connections::by_credential(&shown, |view| self.front.client_of(view))
            }
        };
        open.rows.clear();
        let mut list = div()
            .w_full()
            .flex()
            .flex_col()
            .px(theme.space.xs)
            .pb(theme.space.xs);
        if shown.is_empty() {
            list = list.child(
                say(
                    &tr!("No connection matches."),
                    Type::Small,
                    c.text_secondary,
                    theme,
                )
                .p(theme.space.s),
            );
        }
        for (at, (group, members)) in sections.into_iter().enumerate() {
            // What is in no group must not read as part of the group before it.
            if group.is_none() && at > 0 {
                list = list.child(div().p(theme.space.s).child(line(theme)));
            }
            if let Some(group) = &group {
                list = list.child(
                    caption(group, theme)
                        .px(theme.space.s)
                        .pt(theme.space.m)
                        .pb(theme.space.xs),
                );
            }
            for view in members.into_iter().filter_map(|at| shown.get(at).copied()) {
                list = list.child(self.switcher_row(view, &open.rows, theme, window, cx));
            }
        }
        let whole = connections::whole_list_state(listed).map(|said| {
            div()
                .px(theme.space.m)
                .child(say(
                    &tr!(
                        "{state}. {next_step}",
                        state = said.state,
                        next_step = said.next_step
                    ),
                    Type::Small,
                    c.text,
                    theme,
                ))
                .into_any_element()
        });
        let by = Choice::segments(
            "group-by",
            tr!("Group by"),
            vec![
                Item::new("groups", tr!("Your groups")),
                Item::new("credential", tr!("Credential")),
            ],
            usize::from(grouping == SwitcherGrouping::Credential),
        )
        .on_choose(cx.processor(|this: &mut Self, at: usize, window, cx| {
            let grouping = if at == 0 {
                SwitcherGrouping::Groups
            } else {
                SwitcherGrouping::Credential
            };
            this.perform(Action::GroupSwitcher(grouping), window, cx);
        }));
        let room = f32::from(window.viewport_size().width) - 2.0 * f32::from(theme.space.s);
        let (next, previous) = (open.focus.clone(), open.focus.clone());
        let body = panel(theme)
            .id("switcher-panel")
            .semantics(
                Role::Dialog,
                tr!("Connections"),
                States {
                    modal: true,
                    ..States::default()
                },
            )
            .track_focus(&open.focus)
            .occlude()
            .w(px(theme.widths.switcher.min(room)))
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .pt(theme.space.m)
            .on_action(move |_: &FocusNext, window, cx| walk(&next, true, window, cx))
            .on_action(move |_: &FocusPrevious, window, cx| walk(&previous, false, window, cx))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        this.close_switcher(window, cx);
                    }
                    // From the panel or its search, down goes to the list.
                    "down" => {
                        let first = this.switcher.as_ref().and_then(|open| open.rows.first());
                        if let Some(first) = first {
                            cx.stop_propagation();
                            window.focus(&first, cx);
                        }
                    }
                    _ => {}
                }
            }))
            .children(whole)
            .child(div().px(theme.space.m).child(by))
            .when(many, |el| {
                el.child(div().px(theme.space.m).child(open.search.clone()))
            })
            .child(line(theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .max_h(list_height(theme, window))
                    .child(
                        ScrollArea::new(
                            "switcher-scroll",
                            [tr!("Connections").into(), tr!("Connections, across").into()],
                            list,
                        )
                        .handle(open.scroll.clone())
                        .down_only(),
                    ),
            );
        let [path, strip] = self.switcher_at;
        let opener = match open.from {
            From::Path => path,
            From::Strip => strip,
        };
        let under = point(opener.left(), plus(opener.bottom(), theme.space.xs));
        Some(
            deferred(
                div()
                    .child(
                        anchored().position(Point::default()).child(
                            div()
                                .id("outside-switcher")
                                .size(crate::theme::OUTSIDE)
                                .occlude()
                                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_switcher(window, cx);
                                })),
                        ),
                    )
                    .child(
                        anchored()
                            .snap_to_window_with_margin(theme.space.s)
                            .position(under)
                            .child(body),
                    ),
            )
            .with_priority(popup::MENU)
            .into_any_element(),
        )
    }

    fn switcher_row(
        &self,
        view: &ConnectionView,
        list: &Rows,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let environment = connections::environment(view);
        let (mark, _) = tone(environment.status()).colors(&c);
        let here = self
            .front
            .active()
            .is_some_and(|active| active.id == view.id);
        let mut name = connections::short_name(view);
        let said = connections::said(view);
        if let Some(said) = &said {
            name = tr!(
                "{before} · {state}",
                before = name,
                state = said.state.as_str()
            );
        }
        let name = with_colour(name, view.colour);
        let id = view.id.clone();
        let detail = match &said {
            Some(said) => tr!(
                "{before} · {state}",
                before = view.project_id.as_str(),
                state = said.state.as_str()
            ),
            None => view.project_id.clone(),
        };
        rows::row(id_of("switch-to", &view.id), &name, list, theme, window, cx)
            .gap(theme.space.m)
            .px(theme.space.s)
            .py(theme.space.s)
            .aria_selected(here)
            .child(environment.icon().draw(theme.icon_s, mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.space.s)
                            .child(words(&view.name, Type::Button, c.text, theme).truncate())
                            .children(colour_dot(view, theme))
                            .when(connections::lock(view) != Lock::None, |el| {
                                el.child(Icon::Lock.draw(theme.icon_xs, c.text_secondary))
                            }),
                    )
                    .child(words(&detail, Type::MonoSmall, c.text_secondary, theme).truncate()),
            )
            .child(words(&environment.name(), Type::Caption, c.text_secondary, theme).flex_none())
            .when(here, |el| {
                el.child(Icon::Check.draw(theme.icon_s, c.accent))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_switcher(window, cx);
                this.perform(Action::OpenConnection(id.clone()), window, cx);
            }))
            .into_any_element()
    }
}
