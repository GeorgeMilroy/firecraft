//! Home, the first screen (UX-360 to UX-364): the saved connections in the user's groups, the
//! signed-in Google accounts with the projects they reach, and the emulators found on this
//! computer.

use firecraft_engine::StoreState;
use firecraft_engine::commands::projects::ProjectView;
use firecraft_engine::connections::google::{AccountView, ServiceName};
use firecraft_engine::connections::view::{ConnectionView, MethodName};
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;
use firecraft_ui_core::app::add::methods::{self, Availability, Method};
use firecraft_ui_core::app::emulators::{self, Ran, address_text, none_found, service_name};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::editing::{
    CredentialRemoval, Move, colour_name, colour_place, moved, with_colour,
};
use firecraft_ui_core::app::google::{
    Listing, Need, accessible_name, address, client_name, found, project_matches, project_name,
    project_title, state_line, state_of,
};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::overview::credential_label;
use firecraft_ui_core::app::page::web_limits;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::app::{capability, connections, front, vault};
use firecraft_ui_core::dates;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, KeyDownEvent, MouseButton, MouseDownEvent, Role, Stateful, Window,
    div, point, px, svg,
};

use super::adding::method_icon;
use super::offers::{Deed, Offer};
use super::parts::{
    banner, caption, card, empty, environment_tag, failure, heading, id_of, line, loading, plus,
    say, tile, tone, words,
};
use super::{AppView, rows};
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::asks_for_menu;
use crate::components::menu::Place;
use crate::components::tag::{Tag, Tone};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

/// What a button that begins with `method` on an empty Home says.
fn start_with(method: Method) -> String {
    match method {
        Method::GoogleAccount => tr!("Sign in with Google"),
        Method::ServiceAccountKey => tr!("Add a key file"),
        Method::Emulator => tr!("Emulators on this computer"),
        Method::Gcloud => tr!("Use the Google Cloud CLI"),
        Method::PastedToken => tr!("Paste an access token"),
    }
}

/// The dot in the color the user gave a connection.
pub(super) fn colour_dot(view: &ConnectionView, theme: &Theme) -> Option<Div> {
    let place = view.colour.and_then(colour_place)?;
    let (color, _) = Tone::Connection(place).colors(&theme.colors);
    Some(
        div()
            .flex_none()
            .size(px(theme.widths.dot[0]))
            .rounded_full()
            .bg(color),
    )
}

/// The dot of [`colour_dot`] where nothing else says it.
pub(super) fn colour_mark(view: &ConnectionView, theme: &Theme) -> Option<AnyElement> {
    let dot = colour_dot(view, theme)?;
    let name = tr!(
        "Colour {colour}",
        colour = colour_name(view.colour.unwrap_or_default())
    );
    Some(
        dot.id("colour")
            .semantics(Role::Image, spoken(&name), States::default())
            .into_any_element(),
    )
}

impl AppView {
    pub(super) fn home(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocked = self.front.blocked();
        let add = self
            .add_button("add-project", blocked.clone(), cx)
            .focus(self.handles.add.clone());
        let compact = self.class == LayoutClass::Compact;
        let listed =
            !self.front.connections.listed().is_empty() || !self.front.accounts.listed().is_empty();
        let search = || {
            div()
                .map(|el| {
                    if compact {
                        el.w_full()
                    } else {
                        el.w(px(theme.widths.filter))
                    }
                })
                .child(self.search.clone())
        };
        let mut page = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.l)
            .children(self.web_limits(theme))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme.space.m)
                    .child(heading(&tr!("Projects"), Type::Title, theme).flex_1())
                    .when(listed && !compact, |el| el.child(search()))
                    .child(add),
            )
            .when(listed && compact, |el| el.child(search()))
            .children(self.web_notices(theme))
            .children(self.outcomes(theme, cx));
        page = match self.front.connections.load() {
            None => page.children(self.not_open(theme)),
            Some(Load::Loading) => {
                page.child(loading("reading", &tr!("Reading your projects"), theme))
            }
            Some(Load::Failed(report)) => page.child(failure("unread", report, Vec::new(), theme)),
            Some(Load::Ready(listed)) => {
                let unreadable = (listed.unreadable > 0).then(|| {
                    banner(
                        "unreadable",
                        Status::Warning,
                        &tr!(
                            one: "{count} saved connection cannot be read, so it is not listed.",
                            other: "{count} saved connections cannot be read, so they are not listed.",
                            count = listed.unreadable,
                        ),
                        Vec::new(),
                        theme,
                    )
                });
                page.children(unreadable)
                    .child(self.listed(&listed.connections, blocked.as_deref(), theme, window, cx))
                    .children(self.found_emulators(blocked.as_deref(), theme, cx))
            }
        };
        page.into_any_element()
    }

    fn add_button(&self, id: &'static str, blocked: Option<String>, cx: &Context<Self>) -> Button {
        let button = Button::new(id, tr!("Add project"))
            .icon(Icon::Plus)
            .kind(Kind::Primary)
            .on_click(self.on(Action::AddConnection, cx));
        match blocked {
            Some(reason) => button.disabled(reason),
            None => button,
        }
    }

    /// Where production credentials are safer than in a browser (SEC-074). It stands above what
    /// adds one.
    pub(super) fn safer(&self, theme: &Theme) -> Option<AnyElement> {
        (self.front.platform == PlatformKind::Web).then(|| {
            let text = capability::safer_choice();
            banner("safer", Status::Info, &text, Vec::new(), theme).into_any_element()
        })
    }

    /// The same in one notice with that assistive technology cannot read the web version (UX-132),
    /// for the start screens. Two notices would fill half of a phone.
    pub(super) fn web_limits(&self, theme: &Theme) -> Option<AnyElement> {
        (self.front.platform == PlatformKind::Web).then(|| {
            let text = web_limits();
            banner("web-limits", Status::Info, &text, Vec::new(), theme).into_any_element()
        })
    }

    pub(super) fn web_notices(&self, theme: &Theme) -> Vec<AnyElement> {
        if self.front.platform != PlatformKind::Web {
            return Vec::new();
        }
        let session = (*self.front.store_state() == StoreState::Absent)
            .then(|| {
                if self.front.is_going_without() {
                    return Some(vault::going_without());
                }
                capability::session_only_notice(&self.front.capabilities, self.front.not_canonical)
            })
            .flatten()
            .map(|notice| ("session", Status::Warning, notice));
        let kept = self
            .front
            .persist
            .answer()
            .map(|answer| ("persistent", Status::Info, answer));
        session
            .into_iter()
            .chain(kept)
            .map(|(id, status, text)| {
                banner(id, status, &text, Vec::new(), theme).into_any_element()
            })
            .collect()
    }

    /// How what the user asked for last ended.
    pub(super) fn outcomes(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut said = Vec::new();
        let ended = (self.front.home.outcomes.iter()).chain(&self.front.editing.outcomes);
        for (at, outcome) in ended.enumerate() {
            let id = ("outcome", at);
            said.push(match outcome {
                front::home::Outcome::Done(text) => {
                    banner(id, Status::Success, text, Vec::new(), theme).into_any_element()
                }
                front::home::Outcome::Failed(report) => {
                    failure(id, report, Vec::new(), theme).into_any_element()
                }
            });
        }
        for (at, outcome) in self.front.accounts.outcomes.iter().enumerate() {
            let id = ("account-outcome", at);
            said.push(match outcome {
                front::accounts::Outcome::Said(status, text) => {
                    banner(id, *status, text, Vec::new(), theme).into_any_element()
                }
                front::accounts::Outcome::Failed(report) => {
                    failure(id, report, Vec::new(), theme).into_any_element()
                }
                front::accounts::Outcome::Unconfirmed { address, page } => {
                    let text = tr!(
                        "{address} is signed out of FireCraft, but Google did not confirm that its \
                         access ended. Remove FireCraft's access by hand on this page of your \
                         Google Account:",
                        address = address.as_str()
                    );
                    let page = vec![self.page(page, theme, cx)];
                    banner(id, Status::Warning, &text, page, theme).into_any_element()
                }
                front::accounts::Outcome::Unfinished { report, page } => {
                    let page = page.iter().map(|page| self.page(page, theme, cx)).collect();
                    failure(id, report, page, theme).into_any_element()
                }
                front::accounts::Outcome::Declined { page } => {
                    let text = tr!(
                        "The sign-in was closed without an answer, so nothing was kept. The access \
                         you granted stays listed in your Google Account until you remove it there:"
                    );
                    let page = vec![self.page(page, theme, cx)];
                    banner(id, Status::Info, &text, page, theme).into_any_element()
                }
            });
        }
        said
    }

    fn not_open(&self, theme: &Theme) -> Option<AnyElement> {
        let (title, text) = match self.front.store_state() {
            StoreState::Absent => (
                tr!("No projects yet"),
                match self.front.platform {
                    PlatformKind::Web => tr!(
                        "FireCraft keeps nothing in this browser, so it has no saved project to \
                         list."
                    ),
                    PlatformKind::Desktop => tr!(
                        "This copy of FireCraft keeps no saved data, so it has no saved project to \
                         list."
                    ),
                },
            ),
            StoreState::Closed | StoreState::Opening => {
                return self.opening_shown.then(|| {
                    loading("opening", &tr!("Opening your saved data"), theme).into_any_element()
                });
            }
            _ => (
                tr!("Your projects cannot be listed"),
                tr!("Your saved data is not open; the notice above says why and what to do."),
            ),
        };
        Some(empty(Icon::Database, &title, &text, None, theme).into_any_element())
    }

    fn listed(
        &self,
        listed: &[ConnectionView],
        blocked: Option<&str>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let page = div().w_full().flex().flex_col().gap(theme.space.l);
        if listed.is_empty() && self.front.accounts.listed().is_empty() {
            return page.child(self.start(theme, window, cx));
        }
        let whole = connections::whole_list_state(listed).map(|said| {
            banner(
                "whole-list",
                said.status,
                &tr!(
                    "{state}. {next_step}",
                    state = said.state,
                    next_step = said.next_step
                ),
                Vec::new(),
                theme,
            )
        });
        let search = self.search.read(cx).value().to_owned();
        let page = page.children(whole);
        let shown: Vec<&ConnectionView> = listed
            .iter()
            .filter(|view| connections::matches(view, &search))
            .collect();
        let accounts: Vec<AccountView> = self
            .front
            .accounts
            .found(&search)
            .into_iter()
            .cloned()
            .collect();
        if shown.is_empty() && accounts.is_empty() {
            return page.child(empty(
                Icon::Search,
                &tr!("No project matches"),
                &tr!(
                    "Nothing matches “{search}” in a name, a project ID, a tag or an account.",
                    search = search.trim()
                ),
                None,
                theme,
            ));
        }
        page.children(connections::sections(&shown).into_iter().enumerate().map(
            |(at, (group, members))| {
                let members: Vec<&ConnectionView> = members
                    .into_iter()
                    .filter_map(|at| shown.get(at).copied())
                    .collect();
                self.group(at, group, &members, theme, window, cx)
            },
        ))
        .when(!accounts.is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.s)
                    .child(caption(&tr!("Google accounts"), theme))
                    .children(
                        accounts.iter().map(|account| {
                            self.account(account, &search, blocked, theme, window, cx)
                        }),
                    ),
            )
        })
    }

    /// What a device with nothing saved begins with: the ways to connect that it has, the ones
    /// most people need first.
    fn start(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let mut ways = card(theme);
        let mut quieter = div().w_full().flex().flex_wrap().justify_center();
        let has = |method: &Method| {
            methods::availability(*method, self.front.platform, &self.front.capabilities)
                == Availability::Available
        };
        let first = [
            Method::GoogleAccount,
            Method::ServiceAccountKey,
            Method::Emulator,
        ];
        for (at, method) in first.into_iter().filter(has).enumerate() {
            let label = start_with(method);
            ways = ways.when(at > 0, |el| el.child(line(theme))).child(
                div().w_full().p(theme.space.xs).child(
                    rows::row(
                        id_of("start", &label),
                        &label,
                        &self.rows,
                        theme,
                        window,
                        cx,
                    )
                    .gap(theme.space.m)
                    .px(theme.space.s)
                    .min_h(theme.control_large)
                    .child(method_icon(method).draw(theme.icon_m, c.text_secondary))
                    .child(words(&label, Type::Button, c.text, theme).flex_1())
                    .child(Icon::ChevronRight.draw(theme.icon_s, c.text_muted))
                    .on_click(self.on(Action::AddWith(method), cx)),
                ),
            );
        }
        for method in [Method::Gcloud, Method::PastedToken]
            .into_iter()
            .filter(has)
        {
            let label = start_with(method);
            quieter = quieter.child(
                Button::new(id_of("start", &label), label)
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .on_click(self.on(Action::AddWith(method), cx)),
            );
        }
        div().w_full().flex().justify_center().child(
            div()
                .w_full()
                .max_w(px(theme.widths.start))
                .flex()
                .flex_col()
                .items_center()
                .gap(theme.space.m)
                .py(theme.space.xxxl)
                .child(
                    svg()
                        .data(super::bar::MARK)
                        .size(px(theme.widths.start_mark))
                        .text_color(c.text),
                )
                .child(heading(&tr!("No projects yet"), Type::Display, theme).text_center())
                .child(
                    say(
                        &tr!(
                            "Connect to a Firebase project or to the emulators on this machine to \
                             browse and edit its data."
                        ),
                        Type::Small,
                        c.text_secondary,
                        theme,
                    )
                    .text_center()
                    .pb(theme.space.m),
                )
                .child(ways)
                .child(quieter),
        )
    }

    fn group(
        &self,
        at: usize,
        group: Option<String>,
        members: &[&ConnectionView],
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut list = card(theme);
        for (place, view) in members.iter().enumerate() {
            if place > 0 {
                list = list.child(line(theme));
            }
            list = list.child(self.connection(view, theme, window, cx));
        }
        div()
            .id(("group", at))
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .children(group.map(|group| {
                let named = group.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(theme.space.xs)
                    .child(caption(&group, theme))
                    .child(self.menu_button(
                        "group-actions",
                        tr!("Actions for the group {group}", group = group.as_str()),
                        move |this| this.group_offers(&named),
                        cx,
                    ))
            }))
            .child(list)
    }

    fn group_offers(&self, group: &str) -> Vec<Offer> {
        let blocked = self.front.blocked();
        vec![
            Deed::new(
                tr!("Rename group"),
                Some(Icon::Pencil),
                vec![Action::RenameGroup(group.to_owned())],
            )
            .unless(blocked.clone())
            .into(),
            Deed::new(
                tr!("Remove group"),
                Some(Icon::Trash),
                vec![Action::RemoveGroup(group.to_owned())],
            )
            .unless(blocked)
            .into(),
        ]
    }

    /// One saved connection: a row that opens it, and beside it the button of its menu.
    fn connection(
        &self,
        view: &ConnectionView,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = theme.colors;
        let compact = self.class == LayoutClass::Compact;
        let environment = connections::environment(view);
        let name = with_colour(connections::accessible_name(view), view.colour);
        let principal = connections::principal(view);
        let used = view
            .last_used
            .map(|at| tr!("Used {when}", when = dates::ago(at, self.front.now())));
        // From Expanded up each fact has a column of its own.
        let columns = matches!(self.class, LayoutClass::Expanded | LayoutClass::Wide);
        let [project_column, used_column, tag_column] = theme.widths.project;
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.s)
            .child(words(&view.name, Type::Button, c.text, theme).truncate())
            .when(view.read_only, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.space.xs)
                        .child(Icon::Lock.draw(theme.icon_xs, c.text_secondary))
                        .child(words(
                            &tr!("Read-only"),
                            Type::Caption,
                            c.text_secondary,
                            theme,
                        )),
                )
            })
            .children(
                emulators::not_encrypted(view)
                    .then(|| Tag::new("unencrypted", tr!("Not encrypted")).tone(Tone::Warning)),
            );
        let project = words(&view.project_id, Type::MonoSmall, c.text_secondary, theme).truncate();
        let account = words(&principal, Type::Caption, c.text_muted, theme).truncate();
        let when = used
            .as_ref()
            .map(|used| words(used, Type::Caption, c.text_muted, theme));
        // The colour is beside the tag and never replaces it (CON-112).
        let tag = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space.s)
            .child(environment_tag(environment))
            .children(colour_dot(view, theme));
        let line = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space.m)
            .when(!compact, |el| el.min_h(theme.control_compact));
        let facts = if columns {
            line.child(title.flex_1().min_w_0())
                .child(project.flex_none().w(px(project_column)))
                .child(account.flex_1())
                .child(div().flex_none().w(px(used_column)).children(when))
                .child(div().flex_none().w(px(tag_column)).flex().child(tag))
        } else if compact {
            line.flex_col()
                .items_start()
                .gap(theme.space.xxs)
                .child(title.min_h(theme.control_compact))
                .child(project.max_w_full())
                .child(account.max_w_full())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(theme.space.s)
                        .child(tag)
                        .children(when),
                )
        } else {
            let names = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(title)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.space.m)
                        // The project is what the row is for: the account gives way first.
                        .child(project.flex_none().max_w_full())
                        .child(account),
                );
            line.child(names).children(when).child(tag)
        };
        let trouble = self.trouble(view);
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(facts)
            .children((trouble.iter()).map(|line| {
                let shown = line.state.as_ref().map_or_else(
                    || line.text.clone(),
                    |state| tr!("{state}: {next_step}", state = state, next_step = line.text),
                );
                status_line(line.status, &shown, theme).pt(theme.space.xs)
            }));
        // The row is one control, so what stands in it and not in its name is read as its
        // description: first what to do, then the account and the last use. The state is in the
        // name.
        let facts = match used {
            Some(used) => tr!("{account}, {used}", account = principal, used = used),
            None => principal,
        };
        let mut said: Vec<String> = trouble.into_iter().map(|line| line.text).collect();
        said.push(facts);
        let mark = div()
            .flex_none()
            .flex()
            .items_center()
            .h(theme.control_compact)
            .child(
                environment
                    .icon()
                    .draw(theme.icon_m, tone(environment.status()).colors(&c).0),
            );
        let (open, menu) = (view.id.clone(), view.id.clone());
        let keys = view.id.clone();
        let menu_title = tr!("Actions for {name}", name = view.name.as_str());
        let (by_pointer, by_keys) = (menu_title.clone(), menu_title.clone());
        let row = rows::row(
            id_of("connection", &view.id),
            &name,
            &self.rows,
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_w_0()
        .items_start()
        .gap(theme.space.m)
        .px(theme.space.s)
        .py(theme.space.xs)
        .described(said.join(" "))
        .child(mark)
        .child(body)
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let offers = this.connection_offers(&menu);
                this.open_menu(
                    by_pointer.clone(),
                    offers,
                    Place::At(event.position),
                    window,
                    cx,
                );
            }),
        )
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            this.connection_keys(&keys, &by_keys, event, window, cx);
        }))
        .on_click(self.on(Action::OpenConnection(open), cx));
        let id = view.id.clone();
        div()
            .w_full()
            .flex()
            .items_start()
            .gap(theme.space.xs)
            .px(theme.space.xs)
            .py(theme.space.xxs)
            .child(row)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .py(theme.space.xs)
                    .child(self.menu_button(
                        id_of("connection-menu", &view.id),
                        menu_title,
                        move |this| this.connection_offers(&id),
                        cx,
                    )),
            )
    }

    /// What keeps a connection from being used, and what it says of its project and account.
    fn trouble(&self, view: &ConnectionView) -> Vec<Line> {
        let mut lines = Vec::new();
        if let Some(said) = connections::said(view) {
            lines.push(Line {
                status: said.status,
                state: Some(said.state),
                text: said.next_step,
            });
            lines.extend(
                connections::state_clock_times(view, self.front.formatting())
                    .map(|times| Line::of(Status::Info, times)),
            );
        }
        if view.project_gone {
            lines.push(Line::of(
                Status::Warning,
                tr!("Not in the last project list."),
            ));
        }
        if view.principal.is_none()
            && let Some(offered) = view
                .gcloud
                .as_ref()
                .and_then(|gcloud| gcloud.offered_principal.as_ref())
        {
            lines.push(Line::of(
                Status::Info,
                tr!(
                    "The Google Cloud CLI now names {address}: open the connection to use it as \
                     its account.",
                    address = offered.shown.as_str()
                ),
            ));
        }
        lines
    }

    fn connection_keys(
        &mut self,
        id: &str,
        title: &str,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = event.keystroke.modifiers;
        let change = match event.keystroke.key.as_str() {
            "up" if held.alt => Some(Move::Up),
            "down" if held.alt => Some(Move::Down),
            _ => None,
        };
        if let Some(change) = change {
            cx.stop_propagation();
            if self.front.blocked().is_none() {
                self.perform(Action::Move(id.to_owned(), change), window, cx);
            }
        } else if asks_for_menu(event) {
            cx.stop_propagation();
            let offers = self.connection_offers(id);
            let row = self.rows.at.get();
            let place = point(plus(row.left(), Theme::of(cx).space.m), row.bottom());
            self.open_menu(title.to_owned(), offers, Place::At(place), window, cx);
        }
    }

    pub(super) fn connection_offers(&self, id: &str) -> Vec<Offer> {
        let listed = self.front.connections.listed();
        let Some(view) = self.front.connections.get(id) else {
            return Vec::new();
        };
        let blocked = self.front.blocked();
        let id = || id.to_owned();
        let untestable = (!connections::usable(view))
            .then(|| tr!("It cannot be tested until its state allows: see the entry."));
        let mut offers: Vec<Offer> = vec![
            Deed::new(
                tr!("Open"),
                Some(Icon::ChevronRight),
                vec![Action::OpenConnection(id())],
            )
            .into(),
            Deed::new(
                tr!("Test connection"),
                Some(Icon::RefreshCw),
                vec![Action::OpenConnection(id()), Action::TestConnection(id())],
            )
            .unless(untestable)
            .into(),
        ];
        if view.method != MethodName::Emulator {
            offers.push(
                Deed::new(
                    tr!("Add another project"),
                    Some(Icon::Plus),
                    vec![Action::AddProjectWith(id())],
                )
                .unless(blocked.clone())
                .into(),
            );
            offers.push(
                Deed::new(
                    credential_label(view),
                    Some(Icon::Pencil),
                    vec![Action::GiveCredential(id())],
                )
                .unless(blocked.clone())
                .into(),
            );
        }
        let movable = |change: Move, label: String, icon: Icon, reason: String| {
            let stuck = moved(listed, &view.id, &change).is_none();
            Deed::new(
                label,
                Some(icon),
                vec![Action::Move(view.id.clone(), change)],
            )
            .unless(blocked.clone())
            .unless(stuck.then_some(reason))
            .into()
        };
        offers.extend([
            Deed::new(
                tr!("Duplicate"),
                Some(Icon::Copy),
                vec![Action::DuplicateConnection(id())],
            )
            .unless(blocked.clone())
            .into(),
            Offer::Line,
            Deed::new(
                tr!("Settings"),
                Some(Icon::Settings),
                vec![Action::ConnectionSettings(id())],
            )
            .unless(blocked.clone())
            .into(),
            movable(
                Move::Up,
                tr!("Move up"),
                Icon::ChevronUp,
                tr!("It is first in its place."),
            ),
            movable(
                Move::Down,
                tr!("Move down"),
                Icon::ChevronDown,
                tr!("It is last in its place."),
            ),
            Deed::new(
                tr!("Move to group…"),
                Some(Icon::Folder),
                vec![Action::MoveToGroup(id())],
            )
            .unless(blocked.clone())
            .into(),
        ]);
        if view.group.is_some() {
            offers.push(
                Deed::new(
                    tr!("Remove from group"),
                    Some(Icon::X),
                    vec![Action::Move(id(), Move::Out)],
                )
                .unless(blocked.clone())
                .into(),
            );
        }
        offers.push(Offer::Line);
        if let Some(removal) = CredentialRemoval::of(view) {
            offers.push(
                Deed::new(
                    removal.action(),
                    Some(Icon::Trash),
                    vec![Action::RemoveCredential(id())],
                )
                .danger()
                .unless(blocked.clone())
                .into(),
            );
        }
        offers.push(
            Deed::new(
                tr!("Remove"),
                Some(Icon::Trash),
                vec![Action::RemoveConnection(id())],
            )
            .danger()
            .unless(blocked)
            .into(),
        );
        offers
    }
}

/// A sentence with the mark of its status before it.
pub(super) fn status_line(status: Status, text: &str, theme: &Theme) -> Div {
    let (mark, _) = tone(status).colors(&theme.colors);
    div()
        .flex()
        .items_start()
        .gap(theme.space.s)
        .child(
            div()
                .flex_none()
                .pt(theme.space.xxs)
                .child(status.icon().draw(theme.icon_xs, mark)),
        )
        .child(words(text, Type::Small, theme.colors.text, theme).flex_1())
}

/// A line below a row, with the state that it is drawn after.
struct Line {
    status: Status,
    state: Option<String>,
    text: String,
}

impl Line {
    const fn of(status: Status, text: String) -> Self {
        Self {
            status,
            state: None,
            text,
        }
    }
}

/// The Google accounts.
impl AppView {
    fn account(
        &self,
        account: &AccountView,
        search: &str,
        blocked: Option<&str>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let compact = self.class == LayoutClass::Compact;
        let state = state_of(account);
        let listing = self.front.accounts.listing(&account.id);
        let id = account.id.clone();
        let menu_id = id.clone();
        let row = rows::row(
            "account-row".into(),
            &accessible_name(account),
            &self.rows,
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_w_0()
        .items_start()
        .gap(theme.space.m)
        .px(theme.space.s)
        .py(theme.space.xs)
        .when_some(state.as_ref(), |el, (_, text, _)| {
            el.described(text.clone())
        })
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .h(theme.control_compact)
                .child(Icon::User.draw(theme.icon_m, c.text_secondary)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme.space.xxs)
                .child(words(&address(account), Type::Button, c.text, theme).truncate())
                .child(words(
                    &tr!(
                        "Google account · client {client}",
                        client = client_name(account)
                    ),
                    Type::Caption,
                    c.text_muted,
                    theme,
                ))
                .children(state.as_ref().map(|(status, why, need)| {
                    status_line(*status, &state_line(why, need), theme).pt(theme.space.xs)
                })),
        )
        .on_click(self.on(Action::ListProjects(id.clone()), cx));
        let busy = matches!(listing, Some(Listing::Running(_)));
        let listed = matches!(listing, Some(Listing::Listed(_)));
        let mut actions = Vec::new();
        if let Some((_, _, need)) = &state {
            actions.push(guarded(
                Button::new("need", need_label(need))
                    .height(Height::Compact)
                    .on_click(self.on(need_action(&id, need), cx)),
                blocked,
            ));
        }
        if !busy {
            actions.push(
                Button::new("projects", show_label(listed))
                    .icon(show_icon(listed))
                    .height(Height::Compact)
                    .on_click(self.on(Action::ListProjects(id.clone()), cx)),
            );
        }
        actions.push(guarded(
            Button::new("sign-out", tr!("Sign out"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(Action::SignOut(id), cx)),
            blocked,
        ));
        let projects = listing
            .map(|listing| self.listing(account, listing, search, blocked, theme, window, cx));
        card(theme)
            .id(id_of("account", &account.id))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(theme.space.xs)
                    .p(theme.space.xs)
                    .child(row)
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(theme.space.s)
                            .py(theme.space.xs)
                            .map(|el| {
                                if compact {
                                    el.child(self.menu_button(
                                        "account-menu",
                                        tr!("Actions for {address}", address = address(account)),
                                        move |this| this.account_offers(&menu_id),
                                        cx,
                                    ))
                                } else {
                                    el.pr(theme.space.s).children(actions)
                                }
                            }),
                    ),
            )
            .children(projects.map(|projects| {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.s)
                    .child(line(theme))
                    .child(div().px(theme.space.xs).pb(theme.space.s).child(projects))
            }))
    }

    fn account_offers(&self, id: &str) -> Vec<Offer> {
        let Some(account) = self.front.accounts.account(id) else {
            return Vec::new();
        };
        let blocked = self.front.blocked();
        let listed = matches!(self.front.accounts.listing(id), Some(Listing::Listed(_)));
        let mut offers = Vec::new();
        if let Some((_, _, need)) = state_of(account) {
            offers.push(
                Deed::new(need_label(&need), None, vec![need_action(id, &need)])
                    .unless(blocked.clone())
                    .into(),
            );
        }
        offers.extend([
            Deed::new(
                show_label(listed),
                Some(show_icon(listed)),
                vec![Action::ListProjects(id.to_owned())],
            )
            .into(),
            Offer::Line,
            Deed::new(
                tr!("Sign out"),
                Some(Icon::X),
                vec![Action::SignOut(id.to_owned())],
            )
            .danger()
            .unless(blocked)
            .into(),
        ]);
        offers
    }

    #[expect(clippy::too_many_arguments, reason = "what a listing is drawn from")]
    fn listing(
        &self,
        account: &AccountView,
        listing: &Listing,
        search: &str,
        blocked: Option<&str>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = theme.colors;
        let id = account.id.clone();
        let part = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.s);
        // What is no row lines up with what the rows hold.
        let inset = || div().w_full().px(theme.space.s);
        let typed = guarded(
            Button::new("type-project", tr!("Type a project ID"))
                .icon(Icon::Pencil)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(Action::AddFromAccount(id.clone(), None), cx)),
            blocked,
        );
        let output = match listing {
            Listing::Running(_) => {
                return part
                    .px(theme.space.m)
                    .child(loading(
                        "listing",
                        &tr!("Listing the account's projects"),
                        theme,
                    ))
                    .child(
                        Button::new("cancel-listing", tr!("Cancel the listing"))
                            .stops()
                            .height(Height::Compact)
                            .on_click(self.on(Action::CancelProjectList(id), cx)),
                    );
            }
            Listing::Cancelled => {
                return part.px(theme.space.m).pt(theme.space.xs).child(say(
                    &tr!("The listing was cancelled."),
                    Type::Small,
                    c.text_secondary,
                    theme,
                ));
            }
            Listing::Failed(report) => {
                return part
                    .px(theme.space.m)
                    .child(failure("listing", report, Vec::new(), theme))
                    .child(typed);
            }
            Listing::Listed(output) => output,
        };
        if output.scope_not_granted {
            let grant = guarded(
                Button::new("grant", tr!("Grant access"))
                    .height(Height::Compact)
                    .on_click(self.on(Action::GrantAccess(id, ServiceName::Projects), cx)),
                blocked,
            );
            return part.px(theme.space.m).child(banner(
                "not-granted",
                Status::Warning,
                &tr!(
                    "The account did not grant the listing of its Firebase projects, so \
                     nothing was asked of Google. Grant it, or type a project ID."
                ),
                vec![grant.into_any_element(), typed.into_any_element()],
                theme,
            ));
        }
        if let Some(refused) = &output.refused {
            let what = match (&refused.permission, &refused.api) {
                (Some(permission), _) => tr!(
                    "Google refused to list the projects: the permission {permission} is \
                     missing.",
                    permission = permission.shown.as_str()
                ),
                (None, Some(api)) => tr!(
                    "Google refused to list the projects: the API {api} is not enabled \
                     in the project it counted the request against.",
                    api = api.shown.as_str()
                ),
                (None, None) => tr!(
                    "Google refused to list the projects (code {code}).",
                    code = refused.code
                ),
            };
            return part.px(theme.space.m).child(banner(
                "refused",
                Status::Danger,
                &tr!("{what} You can still type a project ID.", what = what),
                vec![typed.into_any_element()],
                theme,
            ));
        }
        let incomplete = (!output.complete).then(|| {
            banner(
                "incomplete",
                Status::Warning,
                &tr!(
                    "The listing stopped after {pages} pages, so it is incomplete. Type \
                     a project ID if yours is not here.",
                    pages = output.pages.to_string()
                ),
                Vec::new(),
                theme,
            )
        });
        let whole = found(&address(account), search);
        let shown: Vec<&ProjectView> = output
            .projects
            .iter()
            .filter(|project| !project.added && (whole || project_matches(project, search)))
            .collect();
        let none = shown.is_empty().then(|| {
            say(
                &if output.projects.is_empty() {
                    tr!("This account reaches no Firebase project.")
                } else {
                    tr!("Every project of this account that matches is on Home already.")
                },
                Type::Small,
                c.text_secondary,
                theme,
            )
            .pt(theme.space.xs)
        });
        part.children(incomplete.map(|said| inset().child(said)))
            .children(none.map(|said| inset().child(said)))
            .child(
                div().w_full().flex().flex_col().children(
                    shown.into_iter().map(|project| {
                        self.listed_project(&account.id, project, theme, window, cx)
                    }),
                ),
            )
            .child(inset().child(typed))
    }

    fn listed_project(
        &self,
        account: &str,
        project: &ProjectView,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let id = project.project_id.details.clone();
        rows::row(
            id_of("project", &format!("{account} {id}")),
            &project_name(project),
            &self.rows,
            theme,
            window,
            cx,
        )
        .gap(theme.space.m)
        .px(theme.space.s)
        .min_h(theme.row)
        .py(theme.space.xs)
        // As wide as the icon of the account, so that the names line up.
        .child(
            div()
                .w(theme.icon_m)
                .flex_none()
                .flex()
                .justify_center()
                .child(Icon::Plus.draw(theme.icon_s, c.accent)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(words(&project_title(project), Type::Button, c.text, theme).truncate())
                .child(
                    words(
                        &project.project_id.shown,
                        Type::MonoSmall,
                        c.text_secondary,
                        theme,
                    )
                    .truncate(),
                ),
        )
        .child(words(&tr!("Not added"), Type::Caption, c.text_muted, theme).flex_none())
        .on_click(self.on(Action::AddFromAccount(account.to_owned(), Some(id)), cx))
    }
}

/// `button`, disabled when there is a reason.
pub(super) fn guarded(button: Button, reason: Option<&str>) -> Button {
    match reason {
        Some(reason) => button.disabled(reason.to_owned()),
        None => button,
    }
}

const fn show_icon(listed: bool) -> Icon {
    if listed {
        Icon::RefreshCw
    } else {
        Icon::Folder
    }
}

fn show_label(listed: bool) -> String {
    if listed {
        tr!("Refresh the project list")
    } else {
        tr!("Show projects")
    }
}

fn need_label(need: &Need) -> String {
    match need {
        Need::SignInAgain => tr!("Sign in again"),
        Need::SupplyClient => tr!("Supply the client"),
        Need::Grant(_) => tr!("Grant access"),
    }
}

fn need_action(account: &str, need: &Need) -> Action {
    let account = account.to_owned();
    match need {
        Need::SignInAgain => Action::SignInAgain(account),
        Need::SupplyClient => Action::SupplyClient(account),
        Need::Grant(service) => Action::GrantAccess(account, *service),
    }
}

/// The emulators found on this computer.
impl AppView {
    pub(super) fn found_emulators(
        &self,
        blocked: Option<&str>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let c = theme.colors;
        let found = self.front.connections.found();
        let discovery = &self.front.emulators.discovery;
        if found.is_empty() && !discovery.asked() {
            return None;
        }
        let small = |text: &str| say(text, Type::Small, c.text_secondary, theme);
        let mut part = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .child(caption(&tr!("Emulators found on this computer"), theme))
            .child(small(&tr!(
                "Nothing is added until you choose Add. FireCraft does not keep looking for them."
            )));
        part = part.child(self.discovery_controls(theme, cx));
        if found.is_empty() {
            if matches!(discovery.last(), Some(Ran::Found(_))) {
                let (title, next) = none_found();
                part = part.child(empty(Icon::Search, &title, &next, None, theme));
            }
            return Some(part);
        }
        let mut list = card(theme);
        for (at, emulator) in found.iter().enumerate() {
            let service = service_name(emulator.service);
            let address = address_text(&emulator.address);
            let project = emulator.project.as_ref().map_or_else(
                || tr!("The project it runs for is not named."),
                |project| {
                    tr!(
                        "Runs for the project {project}.",
                        project = project.shown.as_str()
                    )
                },
            );
            let names: Vec<String> = emulator
                .connections
                .iter()
                .filter_map(|id| self.front.connections.get(id))
                .map(|view| view.name.clone())
                .collect();
            let add = guarded(
                Button::new(
                    "add",
                    tr!(
                        "Add {service} at {address}",
                        service = service.as_str(),
                        address = address.as_str()
                    ),
                )
                .icon(Icon::Plus)
                .height(Height::Compact)
                .on_click(self.on(Action::AddFoundEmulator(at), cx)),
                blocked,
            );
            list = list.when(at > 0, |el| el.child(line(theme))).child(
                div()
                    .id(("found", at))
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.m)
                    .p(theme.space.m)
                    .child(tile(Icon::Laptop, Tone::Success, theme))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(theme.widths.field))
                            .flex()
                            .flex_col()
                            .child(say(&service, Type::Button, c.text, theme))
                            .child(say(&address, Type::MonoSmall, c.text_secondary, theme))
                            .child(small(&project))
                            .when(!names.is_empty(), |el| {
                                el.child(small(&tr!(
                                    "Already reached by {names}.",
                                    names = connections::some_of(&names)
                                )))
                            }),
                    )
                    .child(add),
            );
        }
        Some(part.child(list))
    }

    pub(super) fn discovery_controls(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let discovery = &self.front.emulators.discovery;
        let part = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.s);
        if discovery.is_running() {
            return part
                .child(loading(
                    "looking",
                    &tr!("Looking for emulators on this computer"),
                    theme,
                ))
                .child(
                    // It has the ID of the one that begins it, so that the focus goes from one to
                    // the other.
                    Button::new("find-emulators", tr!("Stop looking"))
                        .stops()
                        .height(Height::Compact)
                        .on_click(self.on(Action::StopFindingEmulators, cx)),
                );
        }
        let label = if discovery.last().is_some() {
            tr!("Find emulators again")
        } else {
            tr!("Find emulators")
        };
        let part = part.child(
            Button::new("find-emulators", label)
                .icon(Icon::RefreshCw)
                .height(Height::Compact)
                .on_click(self.on(Action::FindEmulators, cx)),
        );
        match discovery.last() {
            None => part,
            Some(Ran::Cancelled) => part.child(say(
                &tr!("Looking for emulators was stopped. What was found before is still listed."),
                Type::Small,
                c.text_secondary,
                theme,
            )),
            Some(Ran::Failed(report)) => {
                part.child(failure("discovery", report, Vec::new(), theme))
            }
            Some(Ran::Found(output)) => part.children(
                emulators::summary(output)
                    .iter()
                    .map(|line| say(line, Type::Small, c.text_secondary, theme)),
            ),
        }
    }
}
