//! The command palette (UX-025, UX-316): one field that finds what the application can do now, the
//! open tabs, the connections, the databases and collections seen before, the queries that are kept
//! and the settings. What it does is what the menus offer, so that the two never differ.

use std::collections::HashSet;
use std::rc::Rc;

use firecraft_engine::commands::saved_queries::{DatabaseView, ScopeView};
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::library::{LibraryDeed, no_place};
use firecraft_ui_core::app::front::firestore::spot::SpotKind;
use firecraft_ui_core::app::front::palette::{Entry, Group};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::settings::{Section, Setting};
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::{dates, shortcuts, wire};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable as _, Point, SharedString, Subscription,
    Window, anchored, deferred, div,
};

use super::AppView;
use super::bar::cannot_be_read;
use super::firestore::navigator::{icon_of, icon_of_place};
use super::firestore::several::unread_connection;
use super::offers::{Act, Deed, Offer, about, alone};
use super::parts::short;
use crate::components::button::{Button, Height, Kind};
use crate::components::palette::{self, Event, Palette, Scope};
use crate::components::popup::{self, Opener, walk};
use crate::icons::Icon;
use crate::keys::{self, FocusNext, FocusPrevious};
use crate::theme::{Bar, Theme};

/// What choosing an entry does.
type Does = (Vec<Action>, Option<Act>);

/// The palette while it is open.
pub(super) struct Open {
    palette: Entity<Palette>,
    /// The panel as a whole, inside of which the focus stays.
    place: FocusHandle,
    opener: Opener,
    /// What had the focus before.
    came_from: Option<CameFrom>,
    _events: Subscription,
}

/// Something in a list with a menu of its own, which had the focus when the palette opened.
enum CameFrom {
    /// An item of the navigator.
    Item(SharedString),
    /// A run in the history of a tab.
    Run(u64),
}

/// Collects the entries. Each has an identity of its own that stays the same.
struct Collected {
    entries: Vec<Entry<Does>>,
    ids: HashSet<String>,
}

impl Collected {
    fn add(&mut self, mut entry: Entry<Does>) {
        let first = entry.id.clone();
        let mut again = 1_usize;
        while !self.ids.insert(entry.id.clone()) {
            again = again.saturating_add(1);
            entry.id = format!("{first}/{again}");
        }
        self.entries.push(entry);
    }

    /// The entries of a menu, which are about `detail`.
    fn offers(&mut self, group: Group, kind: &str, detail: &str, offers: Vec<Offer>) {
        // Two menus may offer the same: it stands here once.
        let mut titles = HashSet::new();
        for one in alone(offers, None) {
            if !titles.insert(one.label.clone()) {
                continue;
            }
            self.add(Entry {
                id: format!("{kind}/{}", one.label),
                group,
                title: one.label,
                detail: detail.to_owned(),
                icon: one.icon.unwrap_or(match group {
                    Group::Utilities => Icon::Settings,
                    _ => Icon::ChevronRight,
                }),
                shortcut: one.shortcut,
                act: one.does,
            });
        }
    }

    fn go(&mut self, id: String, title: String, detail: String, icon: Icon, action: Action) {
        self.add(Entry {
            id,
            group: Group::GoTo,
            title,
            detail,
            icon,
            shortcut: None,
            act: (vec![action], None),
        });
    }
}

fn components(found: Vec<(Group, Vec<Entry<Does>>)>) -> Vec<palette::Group> {
    found
        .into_iter()
        .map(|(group, entries)| palette::Group {
            label: group.title().into(),
            entries: entries
                .into_iter()
                .map(|entry| {
                    let shown =
                        palette::Entry::new(entry.id, entry.title, entry.icon).detail(entry.detail);
                    match entry.shortcut {
                        Some(keys) => shown.shortcut(keys),
                        None => shown,
                    }
                })
                .collect(),
        })
        .collect()
}

impl AppView {
    /// The button that opens the palette, with its name where there is room.
    pub(super) fn palette_button(&self, bar: Bar, cx: &mut Context<Self>) -> Button {
        let name = tr!("Search or run a command");
        let narrow = matches!(self.class, LayoutClass::Compact | LayoutClass::Medium);
        if narrow {
            Button::icon_only("palette-open", Icon::Search, name)
        } else {
            Button::new("palette-open", name)
                .icon(Icon::Search)
                .kind(Kind::Secondary)
                .edge(bar.edge)
        }
        .height(Height::Compact)
        .shortcut(keys::shown(shortcuts::PALETTE))
        .expanded(self.palette.is_some())
        .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx)))
    }

    /// Everything the palette can offer now.
    fn palette_entries(&self, cx: &gpui::App) -> Vec<Entry<Does>> {
        let mut all = Collected {
            entries: Vec::new(),
            ids: HashSet::new(),
        };
        self.offer_commands(&mut all, cx);
        self.offer_places(&mut all);
        self.offer_kept(&mut all);
        self.offer_utilities(&mut all);
        all.entries
    }

    fn offer_commands(&self, all: &mut Collected, cx: &gpui::App) {
        let front = &self.front;
        let mut offers = vec![
            Deed::new(
                tr!("Add project"),
                Some(Icon::Plus),
                vec![Action::AddConnection],
            )
            .unless(front.blocked())
            .into(),
        ];
        let keys_of = if self.is_web() {
            shortcuts::NEW_TAB_WEB
        } else {
            shortcuts::NEW_TAB
        };
        offers.push(
            Deed::new(tr!("New tab"), Some(Icon::Plus), vec![Action::NewTab])
                .shortcut(Some(keys::shown(keys_of)))
                .into(),
        );
        let [next, previous] = shortcuts::areas(self.is_web()).map(keys::shown);
        offers.push(
            Deed::does(
                tr!("Go to the next area of the window"),
                Some(Icon::ChevronRight),
                |this, window, cx| this.go_to_area(true, window, cx),
            )
            .shortcut(Some(next))
            .into(),
        );
        offers.push(
            Deed::does(
                tr!("Go to the previous area of the window"),
                Some(Icon::ChevronLeft),
                |this, window, cx| this.go_to_area(false, window, cx),
            )
            .shortcut(Some(previous))
            .into(),
        );
        offers.extend(self.place_offers());
        offers.extend(self.undo_offer());
        all.offers(Group::Commands, wire!("app"), "", offers);
        let Some(view) = front.shown() else {
            return;
        };
        let mut offers = vec![
            Deed::does(
                tr!("Show or hide the navigator"),
                Some(Icon::ListTree),
                Self::toggle_navigator,
            )
            .shortcut(Some(keys::shown(shortcuts::TOGGLE_NAVIGATOR)))
            .into(),
        ];
        if self.has_inspector() {
            let toggle = Deed::does(
                tr!("Show or hide the details"),
                Some(Icon::PanelRight),
                Self::toggle_inspector,
            );
            let keys = keys::shown(shortcuts::TOGGLE_INSPECTOR);
            offers.push(toggle.shortcut(Some(keys)).into());
        }
        if self.has_databases() {
            let keys = (!self.is_web()).then(|| keys::shown(shortcuts::DATABASE_PICKER));
            offers.push(
                Deed::does(
                    tr!("Choose a database"),
                    Some(Icon::Database),
                    Self::open_picker,
                )
                .shortcut(keys)
                .into(),
            );
        }
        // Opening it is under Go to.
        offers.extend(self.connection_offers(&view.id).into_iter().skip(1));
        all.offers(Group::Commands, wire!("connection"), &view.name, offers);
        self.offer_come_from(all);
        if let Some(tab) = front.workspace.focused_tab().map(|tab| tab.id()) {
            let mut offers = self.writing_offers();
            offers.extend(self.pointed_offers(tab, cx));
            offers.extend(self.reading_offers());
            if front.firestore_tab().is_some() || self.is_result(tab) {
                offers.extend(self.here_offers(tab));
                offers.extend(self.written_offers(tab));
                offers.extend(self.trail_offers(tab));
            }
            offers.extend(self.going_offers());
            offers.extend(self.tab_offers(tab));
            let title = front.tab_title(tab);
            all.offers(Group::Commands, wire!("tab"), &title, offers);
        }
    }

    /// Going to another tab of the pane in use, where there is one to go to.
    fn going_offers(&self) -> Vec<Offer> {
        let workspace = &self.front.workspace;
        let Some(pane) = workspace.pane(workspace.focused_pane()) else {
            return Vec::new();
        };
        let web = self.is_web();
        let [next, previous] = if web {
            [shortcuts::NEXT_TAB_WEB, shortcuts::PREVIOUS_TAB_WEB]
        } else {
            [shortcuts::NEXT_TAB, shortcuts::PREVIOUS_TAB]
        };
        let several = pane.tabs().len() > 1;
        let is_last = pane.tabs().last().map(|tab| tab.id()) == pane.focused();
        [
            (tr!("Next tab"), next, Action::NextTab, several),
            (tr!("Previous tab"), previous, Action::PreviousTab, several),
            (
                tr!("Go to last tab"),
                shortcuts::last_tab(web),
                Action::GoToLastTab,
                !is_last,
            ),
        ]
        .into_iter()
        .filter(|(_, _, _, moves)| *moves)
        .map(|(title, keys, action, _)| {
            Deed::new(title, None, vec![action])
                .shortcut(Some(keys::shown(keys)))
                .into()
        })
        .collect()
    }

    /// What the menu of the item offers that had the focus when the palette opened.
    fn offer_come_from(&self, all: &mut Collected) {
        let from = self
            .palette
            .as_ref()
            .and_then(|open| open.came_from.as_ref());
        let of = match from {
            Some(CameFrom::Item(id)) => self.side_offers(id),
            Some(CameFrom::Run(entry)) => Some((tr!("Run"), self.run_offers(*entry))),
            None => None,
        };
        if let Some((name, offers)) = of {
            let name = short(&name);
            all.offers(Group::Commands, wire!("item"), &name, about(&name, offers));
        }
    }

    /// Reading again, and going back and forward, in the tab in front when it shows Firestore.
    fn reading_offers(&self) -> Vec<Offer> {
        let front = &self.front;
        let Some(tab) = front.workspace.focused_tab() else {
            return Vec::new();
        };
        let id = tab.id();
        let result = self.is_result(id);
        if front.firestore_tab().is_none() && !result {
            return Vec::new();
        }
        let web = self.is_web();
        let (read, refresh) = if tab.loaded() {
            (Reading::Refresh(id), tr!("Refresh"))
        } else {
            (Reading::Load(id), tr!("Read what the tab shows"))
        };
        let refresh_keys = if web {
            shortcuts::REFRESH_WEB
        } else {
            shortcuts::REFRESH
        };
        let mut offers: Vec<Offer> = self.find_offer().into_iter().collect();
        offers.push(
            Deed::new(
                refresh,
                Some(Icon::RefreshCw),
                vec![Action::Firestore(read)],
            )
            .shortcut(Some(keys::shown(refresh_keys)))
            .into(),
        );
        offers.push(self.clear_offer(id).into());
        let spot = self.front.spot_of(id);
        if result || spot.is_some_and(|spot| spot.kind() == SpotKind::Collection) {
            offers.push(Self::page_size_offer(id).into());
            if self.front.firestore.laid(id).is_some() {
                offers.push(self.views_offer(id));
                offers.extend(self.preview_offer(id));
            }
        }
        if result {
            return offers;
        }
        offers.extend(self.targets_offer(id));
        offers.extend(self.save_now_offer(id).map(Offer::from));
        offers.extend(self.file_offers(id));
        offers.extend(self.queries_file_offers(None));
        offers.push(
            Deed::does(
                tr!("Edit the path"),
                Some(Icon::Code),
                move |this, window, cx| this.edit_path(id, window, cx),
            )
            .into(),
        );
        if tab.can_go_back() {
            let back = vec![Action::Firestore(Reading::Back(id))];
            offers.push(Deed::new(tr!("Go back in the tab"), Some(Icon::ChevronLeft), back).into());
        }
        if tab.can_go_forward() {
            let forward = vec![Action::Firestore(Reading::Forward(id))];
            offers.push(
                Deed::new(
                    tr!("Go forward in the tab"),
                    Some(Icon::ChevronRight),
                    forward,
                )
                .into(),
            );
        }
        offers
    }

    fn offer_places(&self, all: &mut Collected) {
        let front = &self.front;
        all.add(Entry {
            id: wire!("go_to_path").to_owned(),
            group: Group::GoTo,
            title: tr!("Go to path"),
            detail: tr!("Opens a collection or a document by its path"),
            icon: Icon::ChevronRight,
            shortcut: Some(keys::shown(shortcuts::GO_TO_PATH)),
            act: (Vec::new(), Some(Rc::new(Self::open_going))),
        });
        for tab in front.workspace.tabs() {
            let place = &tab.visit().place;
            let view = front.connections.known(&place.connection);
            let environment = view.map(connections::environment);
            let of_kind = icon_of_place(place).or_else(|| environment.map(|it| it.icon()));
            let detail = match (view, environment) {
                (Some(view), Some(environment)) => tr!(
                    "Open tab · {connection} · {environment}",
                    connection = view.name.as_str(),
                    environment = environment.name()
                ),
                // It is open all the same, and its banner says why (LOC-015).
                _ => tr!("Open tab · its connection cannot be read"),
            };
            all.go(
                format!("open/{:?}", tab.id()),
                front.tab_title(tab.id()),
                detail,
                of_kind.unwrap_or(Icon::TriangleAlert),
                Action::ShowTab(tab.id()),
            );
        }
        for view in front.connections.listed() {
            let environment = connections::environment(view);
            all.go(
                format!("project/{}", view.id),
                view.name.clone(),
                tr!(
                    "Connection · {environment}",
                    environment = environment.name()
                ),
                environment.icon(),
                Action::OpenConnection(view.id.clone()),
            );
        }
        for spot in front.palette.names() {
            let Some(view) = front.connections.get(&spot.connection) else {
                continue;
            };
            let environment = connections::environment(view).name();
            let (title, detail) = match spot.path() {
                Some(path) => (
                    path.to_owned(),
                    tr!(
                        "Collection in {database} · {connection} · {environment}",
                        database = spot.database.as_str(),
                        connection = view.name.as_str(),
                        environment = environment
                    ),
                ),
                None => (
                    spot.database.clone(),
                    tr!(
                        "Database · {connection} · {environment}",
                        connection = view.name.as_str(),
                        environment = environment
                    ),
                ),
            };
            all.go(
                format!(
                    "seen/{}/{}/{}",
                    spot.connection,
                    spot.database,
                    spot.path().unwrap_or_default()
                ),
                title,
                detail,
                icon_of(spot.kind()),
                Action::Firestore(Reading::Open(spot)),
            );
        }
    }

    /// The saved queries and the last runs. Choosing one opens it, and sends nothing.
    fn offer_kept(&self, all: &mut Collected) {
        let front = &self.front;
        let named = |id: &str| {
            let Some(view) = front.connections.known(id) else {
                let unread = front.connections.unread(id);
                return unread.map(|_| unread_connection());
            };
            let environment = connections::environment(view).name();
            Some(tr!(
                "{connection} · {environment}",
                connection = view.name.as_str(),
                environment = environment
            ))
        };
        let mut add = |group, id: String, title, detail, icon, deed: LibraryDeed| {
            all.add(Entry {
                id,
                group,
                title,
                detail,
                icon,
                shortcut: None,
                act: (
                    Vec::new(),
                    Some(Rc::new(move |this: &mut Self, window, cx| {
                        this.open_kept(deed.clone(), window, cx);
                    })),
                ),
            });
        };
        let library = &front.firestore.library;
        let saved = library.saved().and_then(Load::ready);
        for query in saved.into_iter().flat_map(|saved| &saved.queries) {
            // Opening one whose connection only cannot be read now says why.
            let away = no_place(query, &front.connections);
            if away.as_ref().is_some_and(|away| away.unread.is_none()) {
                continue;
            }
            let place = match &query.scope {
                ScopeView::All => Some(tr!("Every connection")),
                ScopeView::Connection(on) => named(&on.id),
                ScopeView::Databases(on) => {
                    let is_there = |on: &&DatabaseView| {
                        away.is_some()
                            || on.unresolved.is_none()
                                && front.connections.unread(&on.connection).is_none()
                    };
                    on.iter()
                        .filter(is_there)
                        .find_map(|on| named(&on.connection))
                }
            };
            let target = query.query.target.as_ref();
            let parts = [
                (!query.folder.is_empty()).then(|| query.folder.clone()),
                target.map(|target| inert(&target.path).0),
                place,
                away.map(|_| cannot_be_read()),
            ];
            let parts: Vec<String> = parts.into_iter().flatten().collect();
            let id = query.id.clone();
            add(
                Group::Saved,
                format!("saved/{id}"),
                query.name.clone(),
                parts.join(" · "),
                Icon::Star,
                LibraryDeed::OpenSaved { id, run: false },
            );
        }
        for run in front.palette.runs() {
            let Some(place) = named(&run.connection).filter(|_| !run.unreadable) else {
                continue;
            };
            let ago = run.time.map(|at| dates::ago(at, front.now()));
            let parts = [Some(place), Some(inert(&run.database).0), ago];
            let parts: Vec<String> = parts.into_iter().flatten().collect();
            let entry = run.entry;
            add(
                Group::Runs,
                format!("run/{entry}"),
                format!("{} · {}", inert(&run.path).0, self.told_run(run)),
                parts.join(" · "),
                Icon::History,
                LibraryDeed::OpenRun { entry, run: false },
            );
        }
    }

    fn offer_utilities(&self, all: &mut Collected) {
        let front = &self.front;
        let data = || Action::OpenSettings(Some(Section::Data));
        let [export, import] = self.files_blocked();
        let mut offers = self.utility_offers();
        offers.extend(Self::id_offers());
        offers.extend([
            Deed::new(
                if front.is_verbose() {
                    tr!("Stop the verbose log")
                } else {
                    tr!("Keep a verbose log for this session")
                },
                Some(Icon::Info),
                vec![Action::ToggleVerboseLogging],
            )
            .into(),
            Deed::new(
                tr!("Export settings"),
                Some(Icon::Settings),
                vec![data(), Action::ExportSettings],
            )
            .unless(export)
            .into(),
            Deed::new(
                tr!("Import settings"),
                Some(Icon::Settings),
                vec![data(), Action::ImportSettings],
            )
            .unless(import)
            .into(),
            Deed::new(
                tr!("Reset all settings"),
                Some(Icon::Undo),
                vec![Action::ResetSettings(None)],
            )
            .into(),
            Deed::new(
                tr!("Erase all data"),
                Some(Icon::Trash),
                vec![data(), Action::EraseAllData],
            )
            .unless(self.erase_blocked())
            .into(),
        ]);
        all.offers(Group::Utilities, wire!("utility"), "", offers);
        for setting in Setting::ALL {
            if setting.applies(front.platform) {
                all.add(Entry {
                    id: format!("setting/{setting:?}"),
                    group: Group::Utilities,
                    title: setting.label(),
                    detail: tr!(
                        "Setting · {section}",
                        section = Section::of(setting).title()
                    ),
                    icon: Icon::Settings,
                    shortcut: None,
                    act: (vec![Action::ShowSetting(setting)], None),
                });
            }
        }
    }

    /// What the words and the scope of the open palette find.
    fn palette_found(&self, open: &Palette, cx: &gpui::App) -> Vec<palette::Group> {
        let scope = open.scope().and_then(|at| Group::ALL.get(at)).copied();
        let entries = self.palette_entries(cx);
        components(self.front.palette.found(entries, open.words(cx), scope))
    }

    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_covered() {
            return;
        }
        self.front.open_palette();
        let came_from = if self.handles.side.contains_focused(window, cx) {
            self.focused_item().map(CameFrom::Item)
        } else {
            self.held.run.get().map(CameFrom::Run)
        };
        let scopes = Group::ALL
            .map(|group| Scope {
                label: group.title().into(),
                mark: group.mark(),
            })
            .to_vec();
        let opener = Opener::remember(window, cx);
        let palette = cx.new(|cx| {
            Palette::new(
                tr!("Search or run a command"),
                scopes,
                Vec::new(),
                window,
                cx,
            )
        });
        let events =
            cx.subscribe_in(
                &palette,
                window,
                |this, palette, event, window, cx| match event {
                    Event::Searched => {
                        let words = palette.read(cx).words(cx).to_owned();
                        this.front.search_palette(&words);
                        let found = this.palette_found(palette.read(cx), cx);
                        palette.update(cx, |palette, cx| palette.set(found, cx));
                    }
                    Event::Chosen(id) => this.choose_in_palette(id, window, cx),
                    Event::Dismissed => this.close_palette(window, cx),
                },
            );
        let field = palette.read(cx).focus_handle(cx);
        window.focus(&field, cx);
        self.palette = Some(Open {
            palette,
            place: cx.focus_handle(),
            opener,
            came_from,
            _events: events,
        });
        self.sync_palette(cx);
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut open) = self.palette.take() {
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    fn choose_in_palette(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self
            .palette_entries(cx)
            .into_iter()
            .find(|entry| entry.id == id);
        let Some(chosen) = chosen else {
            // It went while the palette was open: what is there now is shown.
            self.sync_palette(cx);
            return;
        };
        self.front.palette.remember(id);
        self.close_palette(window, cx);
        let (actions, act) = chosen.act;
        if let Some(act) = act {
            act(self, window, cx);
        }
        for action in actions {
            self.perform(action, window, cx);
        }
    }

    /// Shows what there is to find now: a name that was read, a tab that went.
    pub(super) fn sync_palette(&self, cx: &mut Context<Self>) {
        if let Some(open) = &self.palette {
            let found = self.palette_found(open.palette.read(cx), cx);
            let note = self.front.palette.note();
            open.palette
                .update(cx, |palette, cx| palette.refresh(found, note, cx));
        }
    }

    pub(super) fn palette_panel(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.palette.as_ref()?;
        let size = window.viewport_size();
        let (next, previous) = (open.place.clone(), open.place.clone());
        let inside = div()
            .id("palette-place")
            .max_w_full()
            .occlude()
            .track_focus(&open.place)
            .on_action(move |_: &FocusNext, window, cx| walk(&next, true, window, cx))
            .on_action(move |_: &FocusPrevious, window, cx| walk(&previous, false, window, cx))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(open.palette.clone());
        let compact = self.class == LayoutClass::Compact;
        let layer = div()
            .id("outside-palette")
            .w(size.width)
            .h(size.height)
            .occlude()
            .bg(theme.colors.backdrop)
            .flex()
            .justify_center()
            .items_start()
            .p(theme.space.s)
            .when(!compact, |el| el.pt(theme.space.xxxl))
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_palette(window, cx);
            }))
            .child(inside);
        Some(
            deferred(anchored().position(Point::default()).child(layer))
                .with_priority(popup::MENU)
                .into_any_element(),
        )
    }
}
