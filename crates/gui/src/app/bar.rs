//! The bar along the top: the way back to Home, the path to what the workspace shows, whose parts
//! are small menus, and what may be done there. While a connection is shown the bar has a tint of
//! its environment, which the bar also says with a word and an icon (UX-123).

use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections::{Lock, Mixed};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::settings::Section;
use firecraft_ui_core::app::shell::{Destination, Region};
use firecraft_ui_core::app::{connections, emulators};
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::status::{Environment, Status};
use gpui::prelude::*;
use gpui::{Context, Div, Role, Stateful, div, px};

use super::home::colour_mark;
use super::offers::{Deed, Offer};
use super::parts::{region, tone, words};
use super::{AppView, switcher};
use crate::components::button::{Button, Height, Kind};
use crate::icons::{Draw as _, Icon};
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::{Bar, Theme};

/// The brand's mark in one color, which has a clear ground (`brand/README.md`). It is drawn in
/// the color of the text around it.
pub(super) const MARK: &[u8] = include_bytes!("../../../../brand/logos/mono-dark.svg");

/// What stands between two parts of the path.
fn slash(bar: Bar, theme: &Theme) -> Div {
    words("/", Type::Small, bar.muted, theme).flex_none()
}

pub(super) fn cannot_be_read() -> String {
    tr!("Cannot be read")
}

impl AppView {
    pub(super) fn top_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = theme.colors;
        let shown = self.front.shown();
        let mixed = self.front.mixed_shown();
        let of_one = shown.map(connections::environment);
        let environment = mixed.as_ref().map(Mixed::environment).or(of_one);
        let bar = c.bar(environment);
        let open = self.front.sides.get(self.class).navigator.open;
        let toggle = shown.map(|_| {
            Button::icon_only(
                "navigator-toggle",
                Icon::ListTree,
                if open {
                    tr!("Hide navigator")
                } else {
                    tr!("Show navigator")
                },
            )
            .height(Height::Compact)
            .shortcut(keys::shown(shortcuts::TOGGLE_NAVIGATOR))
            .focus(self.handles.toggle.clone())
            .on_click(cx.listener(|this, _, window, cx| this.toggle_navigator(window, cx)))
        });
        let home = Button::picture_only("home", MARK, tr!("Home"))
            .height(Height::Compact)
            .place(shown.is_none() && !self.front.shows_unknown())
            .focus(self.handles.home.clone())
            .on_click(self.on(Action::GoHome, cx));
        let middle = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.space.xs);
        let middle = match (shown, &mixed) {
            // Which they are stands with the targets, and none is named in the place of all.
            (Some(_), Some(mixed)) => middle
                .child(switcher::button(self, mixed.name(), mixed.count(), cx))
                .child(self.access(
                    Some(mixed.environment()),
                    mixed.lock().ok_or_else(|| mixed.unread()),
                    mixed.is_open(),
                    theme,
                )),
            (Some(view), None) => {
                middle
                    .children(self.path(view, bar, theme, cx))
                    .child(self.access(
                        Some(connections::environment(view)),
                        self.lock_shown(view),
                        emulators::not_encrypted(view),
                        theme,
                    ))
            }
            (None, _) if self.front.shows_unknown() => {
                let name = super::firestore::several::unread_connection();
                middle
                    .child(switcher::button(self, name.clone(), name, cx))
                    .child(self.access(None, Err(Some(cannot_be_read())), false, theme))
            }
            (None, _) => {
                let name = tr!("FireCraft");
                middle.child(
                    words(&name, Type::Heading, c.text, theme)
                        .id("product")
                        .semantics(Role::Label, spoken(&name), States::default()),
                )
            }
        };
        region("top-bar", Region::TopBar, Role::Banner)
            .flex_none()
            .h(px(theme.shell.top_bar))
            .flex()
            .items_center()
            .gap(theme.space.xs)
            .px(theme.space.s)
            .bg(bar.ground)
            .border_b(theme.hairline)
            .border_color(c.border)
            .children(toggle)
            .child(home)
            .child(middle)
            .children((self.class != LayoutClass::Compact).then(|| {
                Button::icon_only("activity", Icon::FileText, tr!("Activity"))
                    .height(Height::Compact)
                    .place(self.front.destination == Destination::Activity)
                    .on_click(self.on(Action::OpenActivity, cx))
            }))
            .child(self.palette_button(bar, cx))
            .child(
                Button::icon_only("menu", Icon::Menu, tr!("Menu"))
                    .height(Height::Compact)
                    .on_click(self.opens_menu(tr!("Menu").into(), Self::menu_offers, cx)),
            )
    }

    /// The group, the connection and the database of what the workspace shows.
    fn path(
        &self,
        view: &ConnectionView,
        bar: Bar,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let compact = self.class == LayoutClass::Compact;
        let mut path = Vec::new();
        if let Some(group) = view.group.as_ref().filter(|_| !compact) {
            let title = tr!("Projects by group");
            path.push(
                Button::new("group", group.clone())
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .trailing(Icon::ChevronDown)
                    .fits()
                    .tip(title.clone())
                    .on_click(self.opens_menu(title.into(), Self::groups_offers, cx))
                    .into_any_element(),
            );
            path.push(slash(bar, theme).into_any_element());
        }
        path.extend(colour_mark(view, theme));
        path.push(switcher::button(
            self,
            connections::short_name(view),
            view.name.clone(),
            cx,
        ));
        if !compact {
            path.push(slash(bar, theme).into_any_element());
            if self.has_databases() {
                path.push(super::firestore::picker::button(self, view, cx));
                return path;
            }
            let database = tr!(
                "Database {database}",
                database = view.default_database.as_str()
            );
            path.push(
                words(
                    &view.default_database,
                    Type::MonoSmall,
                    theme.colors.text_secondary,
                    theme,
                )
                .id("database")
                .semantics(Role::Label, spoken(&database), States::default())
                .truncate()
                .px(theme.space.s)
                .into_any_element(),
            );
        }
        path
    }

    /// The groups, each with its connections.
    fn groups_offers(&self) -> Vec<Offer> {
        let listed: Vec<&ConnectionView> = self.front.connections.listed().iter().collect();
        connections::sections(&listed)
            .into_iter()
            .map(|(group, members)| {
                let inner = members
                    .into_iter()
                    .filter_map(|at| listed.get(at))
                    .map(|view| {
                        Deed::new(
                            connections::short_name(view),
                            Some(connections::environment(view).icon()),
                            vec![Action::OpenConnection(view.id.clone())],
                        )
                        .into()
                    })
                    .collect();
                let name = group.unwrap_or_else(|| tr!("In no group"));
                Deed::new(name, Some(Icon::Folder), Vec::new())
                    .inner(inner)
                    .into()
            })
            .collect()
    }

    /// The lock of `view`. While it is not listed nothing is known of what may be changed: that it
    /// cannot be read, or nothing while the saved data is not open.
    fn lock_shown(&self, view: &ConnectionView) -> Result<Lock, Option<String>> {
        let connections = &self.front.connections;
        if connections.get(&view.id).is_some() {
            Ok(connections::lock_in(view, &self.front.database_shown(view)))
        } else {
            Err(connections.unread(&view.id).map(|_| cannot_be_read()))
        }
    }

    /// Which environment this is, none where that is not known, and whether anything can be changed
    /// there: the `lock`, or what is said in its place where that is not known.
    fn access(
        &self,
        environment: Option<Environment>,
        lock: Result<Lock, Option<String>>,
        open: bool,
        theme: &Theme,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let compact = self.class == LayoutClass::Compact;
        let status = environment.map_or(Status::Warning, Environment::status);
        let (mark, _) = tone(status).colors(&c);
        let sign = environment.map_or(Icon::TriangleAlert, Environment::icon);
        let named = environment.map_or_else(|| tr!("Environment not known"), Environment::name);
        let is_free = lock == Ok(Lock::None);
        let access = match lock {
            Err(said) => said.map(|said| (Icon::TriangleAlert, said)),
            Ok(Lock::Connection) => Some((Icon::Lock, tr!("Read-only"))),
            Ok(Lock::Database) => Some((Icon::Lock, tr!("Database read-only"))),
            Ok(Lock::None) => Some((Icon::Pencil, tr!("Read and write"))),
        };
        let open = open.then(|| tr!("Not encrypted"));
        let mut said = access.as_ref().map_or_else(
            || named.clone(),
            |(_, access)| {
                tr!(
                    "{environment} · {access}",
                    environment = named.as_str(),
                    access = access.as_str()
                )
            },
        );
        if let Some(open) = &open {
            said = tr!("{before} · {state}", before = said, state = open.as_str());
        }
        let part = |icon: Icon, color: gpui::Rgba, word: &str, worded: bool| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(theme.space.xs)
                .child(icon.draw(theme.icon_xs, color))
                .when(worded, |el| {
                    el.child(words(word, Type::Caption, c.text, theme))
                })
        };
        // In Compact the word of the environment stays and that of the access goes: the lock is
        // drawn, and the status bar says it in words.
        div()
            .id("access")
            .semantics(Role::Label, spoken(&said), States::default())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space.s)
            .h(px(theme.widths.tag))
            .ml(theme.space.xs)
            .px(theme.space.s)
            .rounded(theme.radius_row)
            .border(theme.hairline)
            .border_color(c.border)
            .bg(c.surface)
            .child(part(sign, mark, &named, true))
            // Where not even the environment is known, that says enough.
            .children(
                access
                    .filter(|_| environment.is_some() && (!compact || !is_free))
                    .map(|(icon, access)| part(icon, c.text_muted, &access, !compact)),
            )
            .children(open.as_deref().map(|open| {
                let (mark, _) = tone(Status::Warning).colors(&c);
                part(Status::Warning.icon(), mark, open, !compact)
            }))
    }

    fn menu_offers(&self) -> Vec<Offer> {
        let mut offers = self.place_offers();
        offers.push(Offer::Line);
        offers.extend(self.utility_offers());
        offers
    }

    /// Where the application can go, and what it can look for.
    pub(super) fn place_offers(&self) -> Vec<Offer> {
        let closed = self.closed_offers();
        let none = closed
            .is_empty()
            .then(|| tr!("No tab was closed in this session."));
        vec![
            Deed::new(tr!("Home"), Some(Icon::House), vec![Action::GoHome]).into(),
            Deed::new(
                tr!("Activity"),
                Some(Icon::FileText),
                vec![Action::OpenActivity],
            )
            .into(),
            Deed::new(
                tr!("Usage history"),
                Some(Icon::Hash),
                vec![Action::OpenUsage],
            )
            .into(),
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
        ]
    }

    /// How large everything is, and what is known of the application itself.
    pub(super) fn utility_offers(&self) -> Vec<Offer> {
        let keys_of = |shortcut| (!self.is_web()).then(|| keys::shown(shortcut));
        vec![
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
            Offer::Line,
            Deed::new(
                tr!("Settings"),
                Some(Icon::Settings),
                vec![Action::OpenSettings(None)],
            )
            .shortcut(Some(keys::shown(shortcuts::SETTINGS)))
            .into(),
            Deed::new(
                tr!("Keyboard shortcuts"),
                None,
                vec![Action::OpenSettings(Some(Section::Behavior))],
            )
            .shortcut(Some(keys::shown(shortcuts::HELP)))
            .into(),
            Deed::new(
                tr!("About FireCraft"),
                Some(Icon::Info),
                vec![Action::OpenSettings(Some(Section::About))],
            )
            .into(),
        ]
    }
}
