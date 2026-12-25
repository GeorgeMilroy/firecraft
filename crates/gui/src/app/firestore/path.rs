//! The path bar of a tab (UX-027, UX-314): the path from the database to what is shown, whose
//! parts open what they name and have a menu, and the field in which the path is typed.

use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::shortcuts;
use firecraft_ui_core::tokens::workspace::{FEW_PARTS, SHORT_ID, SOME_PARTS, TRAIL_PARTS};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, Focusable as _, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Point, Role, SharedString, Subscription, Window, div,
};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::super::parts::{environment_tag, id_of, short_name, words};
use super::copy::copy_text;
use super::navigator::icon_of;
use super::tab::read;
use crate::clipboard;
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::asks_for_menu;
use crate::components::field::{Breaks, Event, TextField, message};
use crate::components::menu::Place;
use crate::components::{Look, focus_of, inner_ring, is_ringed};
use crate::icons::Icon;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

/// The path of a tab while it is typed.
pub(in crate::app) struct PathEdit {
    tab: TabId,
    /// What the tab showed when typing began: a path is never applied to another place.
    spot: Spot,
    field: Entity<TextField>,
    /// Why what is typed was not opened.
    wrong: Option<SharedString>,
    _events: Subscription,
}

/// What the field holds first, and from where it is selected (UX-314).
fn typed_first(spot: &Spot) -> (String, usize) {
    let path = spot.path().unwrap_or_default().to_owned();
    match spot.kind() {
        SpotKind::Database => (path, 0),
        SpotKind::Collection => {
            let path = format!("{path}/");
            let end = path.len();
            (path, end)
        }
        SpotKind::Document => {
            let from = path.rfind('/').map_or(0, |at| at.saturating_add(1));
            (path, from)
        }
    }
}

/// The last part of a path: the heading of the tab. It opens nothing, but it takes the focus, so
/// that the keys reach what its menu offers.
#[derive(IntoElement)]
struct Name {
    text: String,
}

impl RenderOnce for Name {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let id = ElementId::from("place");
        let focus = focus_of(&id, window, cx);
        let ringed = is_ringed(&focus, Look::Live, window);
        let ink = theme.colors.text;
        div()
            .id(id)
            .semantics(Role::Heading, spoken(&self.text), States::default())
            .track_focus(&focus)
            .relative()
            .flex()
            .items_center()
            .h(theme.control_compact)
            .min_w_0()
            .rounded(theme.radius_control)
            .px(theme.space.xs)
            .child(
                words(&self.text, Type::Mono, ink, &theme)
                    .min_w_0()
                    .truncate(),
            )
            // The bar cuts off what is outside of it.
            .when(ringed, |el| {
                el.child(inner_ring(&theme, theme.radius_control))
            })
    }
}

/// Whether the bar has room for what its menu offers too.
pub(super) const fn is_roomy(class: LayoutClass) -> bool {
    matches!(class, LayoutClass::Expanded | LayoutClass::Wide)
}

/// Whether the ID of `spot` is so short that it is shown whole.
fn is_short(spot: &Spot) -> bool {
    spot.id().chars().nth(SHORT_ID).is_none()
}

impl AppView {
    /// Begins to type the path of `tab`.
    pub(in crate::app) fn edit_path(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let spot = self.front.spot_of(tab);
        // The path of a connection that cannot be read is not shown either.
        let known = |spot: &Spot| self.front.connections.get(&spot.connection).is_some();
        let Some(spot) = spot.filter(known) else {
            return;
        };
        let (text, from) = typed_first(&spot);
        let field = cx.new(|cx| {
            TextField::new(tr!("Path in the database"), Breaks::of_path(), window, cx)
                .label_hidden()
                .placeholder(tr!("collection/document"))
                .mono()
                .compact()
                .error_apart()
                .text(text)
        });
        field.update(cx, |field, cx| field.select_from(from, cx));
        let events = cx.subscribe_in(
            &field,
            window,
            |this, field, event, window, cx| match event {
                Event::Submitted => this.open_path(window, cx),
                Event::Changed => {
                    field.update(cx, |field, cx| field.set_error(None, cx));
                    if let Some(edit) = &mut this.path_edit {
                        edit.wrong = None;
                    }
                    cx.notify();
                }
                _ => {}
            },
        );
        let focus = field.focus_handle(cx);
        self.path_edit = Some(PathEdit {
            tab,
            spot,
            field,
            wrong: None,
            _events: events,
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Whether the path of `tab` is being typed.
    pub(super) fn is_path_edited(&self, tab: TabId) -> bool {
        self.path_edit.as_ref().is_some_and(|edit| edit.tab == tab)
    }

    /// Why the path that is typed for `tab` was not opened, for the whole width of the bar: the
    /// field itself has too little.
    pub(super) fn path_refusal(&self, tab: TabId, theme: &Theme) -> Option<Div> {
        let edit = self.path_edit.as_ref().filter(|edit| edit.tab == tab)?;
        Some(message(edit.wrong.as_ref()?, true, theme))
    }

    /// Ends typing the path; the focus goes to the pane if the field had it.
    fn end_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.path_edit.take() {
            if edit.field.focus_handle(cx).is_focused(window) {
                self.focus_workspace(window, cx);
            }
            cx.notify();
        }
    }

    /// Ends typing the path of a tab that shows something else now.
    pub(in crate::app) fn sync_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stale = |edit: &PathEdit| self.front.spot_of(edit.tab).as_ref() != Some(&edit.spot);
        if self.path_edit.as_ref().is_some_and(stale) {
            self.end_path(window, cx);
        }
    }

    /// Opens the path that was typed. One that is not valid is refused under the field, and
    /// nothing is opened.
    fn open_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.path_edit else {
            return;
        };
        let (spot, field) = (edit.spot.clone(), edit.field.clone());
        let typed = self.front.typed_place(&spot, field.read(cx).value());
        match typed {
            Ok(to) => {
                self.end_path(window, cx);
                self.perform(read(Reading::Open(to)), window, cx);
            }
            Err(said) => {
                edit.wrong = Some(said.clone().into());
                field.update(cx, |field, cx| field.set_error(Some(said.into()), cx));
                cx.notify();
            }
        }
    }

    /// A click that opens `spot`: with `Mod` held, in a tab of its own (UX-020), and with Alt held
    /// only to be looked at (UX-312).
    pub(super) fn opens(
        &self,
        spot: &Spot,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
        let spot = spot.clone();
        cx.listener(move |this, event: &ClickEvent, window, cx| {
            let spot = spot.clone();
            if event.modifiers().alt {
                this.peek_at(spot, window, cx);
                return;
            }
            let reading = if keys::command(event.modifiers()) {
                Reading::OpenInNewTab(spot)
            } else {
                Reading::Open(spot)
            };
            this.perform(read(reading), window, cx);
        })
    }

    /// `part`, which opens `spot`, with what the middle button does and with its menu.
    pub(super) fn with_menu(
        &self,
        part: impl IntoElement,
        spot: &Spot,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let (beside, pressed, asked) = (spot.clone(), spot.clone(), spot.clone());
        let peeked = spot.clone();
        div()
            .id(id_of("of", spot.path().unwrap_or_default()))
            .min_w(Theme::of(cx).target)
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    let reading = Reading::OpenInNewTab(beside.clone());
                    this.perform(read(reading), window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.segment_menu(&pressed, event.position, window, cx);
                }),
            )
            // Before the part itself takes the key as a press.
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if keys::is(shortcuts::PEEK, event) {
                    cx.stop_propagation();
                    window.prevent_default();
                    this.peek_at(peeked.clone(), window, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if asks_for_menu(event) {
                    cx.stop_propagation();
                    let at = this.tab_in_front().map(|tab| this.under_strip(tab));
                    let at = at.unwrap_or_default();
                    this.segment_menu(&asked, at, window, cx);
                }
            }))
            .child(part)
    }

    fn segment_menu(
        &mut self,
        spot: &Spot,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = tr!("Actions for {name}", name = spot.id());
        let offers = self.segment_offers(spot);
        self.open_menu(name, offers, Place::At(at), window, cx);
    }

    /// What is offered for the part `spot` of a path (UX-314).
    fn segment_offers(&self, spot: &Spot) -> Vec<Offer> {
        let mut offers: Vec<Offer> = vec![
            Deed::new(
                tr!("Open"),
                Some(icon_of(spot.kind())),
                vec![read(Reading::Open(spot.clone()))],
            )
            .into(),
            Deed::new(
                tr!("Open in a new tab"),
                Some(Icon::Plus),
                vec![read(Reading::OpenInNewTab(spot.clone()))],
            )
            .into(),
            self.peek_offer(spot, tr!("Peek"))
                .shortcut(Self::peek_keys())
                .into(),
            Offer::Line,
        ];
        offers.extend(self.named_offers(spot));
        offers.push(Offer::Line);
        if let Some(path) = spot.path() {
            let copy = copy_text(tr!("Copy the path up to here"), path.to_owned());
            offers.push(copy);
        }
        offers.push(copy_text(tr!("Copy ID"), spot.id().to_owned()));
        offers
    }

    /// What is offered for each part of the path that `tab` shows but the last, for the palette.
    pub(in crate::app) fn trail_offers(&self, tab: TabId) -> Vec<Offer> {
        let mut parts = self.front.spot_of(tab).map(|spot| spot.trail());
        let mut offers = Vec::new();
        if let Some(parts) = &mut parts {
            parts.pop();
            for part in parts {
                let path = inert(part.path().unwrap_or_else(|| part.id())).0;
                let menu = Deed::new(short_name(&path), None, Vec::new());
                offers.push(menu.inner(self.segment_offers(part)).into());
            }
        }
        offers
    }

    /// The part `spot` of a path in the menu of those that are not shown, with the same menu that
    /// it has in the bar. It shows its own ID: whole paths begin alike, and are cut before they
    /// differ.
    fn further_offer(&self, spot: &Spot) -> Offer {
        let path = inert(spot.path().unwrap_or_else(|| spot.id())).0;
        Deed::new(inert(spot.id()).0, Some(icon_of(spot.kind())), Vec::new())
            .spoken(path)
            .inner(self.segment_offers(spot))
            .into()
    }

    /// The path from the database to `spot`, or the field in which it is typed, with what can be
    /// done with it.
    pub(super) fn path_bar(
        &self,
        tab: TabId,
        spot: &Spot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let class = self.class_in(tab);
        let mut parts = Vec::new();
        // Beside other panes, each says itself where a change would go (UX-309, UX-123).
        if self.is_split()
            && let Some(view) = self.front.connections.known(&spot.connection)
        {
            parts.push(
                div()
                    .flex_none()
                    .child(environment_tag(connections::environment(view)))
                    .into_any_element(),
            );
        }
        let edit = self.path_edit.as_ref().filter(|edit| edit.tab == tab);
        if let Some(edit) = edit {
            let c = theme.colors;
            parts.push(
                div()
                    .id("path-edit")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(theme.space.xs)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            this.end_path(window, cx);
                        }
                    }))
                    .when(class != LayoutClass::Compact, |el| {
                        el.child(
                            words(&spot.database, Type::MonoSmall, c.text_secondary, theme)
                                .flex_none()
                                .py(theme.space.xs),
                        )
                    })
                    .child(div().flex_1().min_w_0().child(edit.field.clone()))
                    .child(
                        Button::new("open-path", tr!("Open"))
                            .height(Height::Compact)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_path(window, cx);
                            })),
                    )
                    .child(
                        Button::icon_only("leave-path", Icon::X, tr!("Leave the path as it is"))
                            .kind(Kind::Quiet)
                            .height(Height::Compact)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.end_path(window, cx);
                            })),
                    )
                    .into_any_element(),
            );
            return parts;
        }
        parts.push(self.trail(tab, spot, theme, cx).into_any_element());
        parts.push(
            Button::icon_only("edit-path", Icon::Code, tr!("Edit the path"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_path(tab, window, cx);
                }))
                .into_any_element(),
        );
        // A narrow window has it in the menu.
        if let Some(path) = spot.path().filter(|_| is_roomy(class)) {
            let path = path.to_owned();
            parts.push(
                Button::icon_only("copy-path", Icon::Copy, tr!("Copy path"))
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        clipboard::write(path.clone(), cx).detach();
                    }))
                    .into_any_element(),
            );
        }
        parts
    }

    /// The path from the database to `spot`, whose parts open what they name.
    fn trail(&self, tab: TabId, spot: &Spot, theme: &Theme, cx: &mut Context<Self>) -> Div {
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
        // A path can be a hundred collections deep: the database and the nearest parts are shown,
        // and those between them are in a menu. A narrow window has room for the one above alone,
        // and the menu has the database too.
        let class = self.class_in(tab);
        let (first, most): (usize, usize) = match class {
            LayoutClass::Compact => (0, 1),
            LayoutClass::Medium => (1, FEW_PARTS),
            LayoutClass::Expanded => (1, SOME_PARTS),
            LayoutClass::Wide => (1, TRAIL_PARTS),
        };
        let between = parts.len().saturating_sub(most);
        let between: Vec<Spot> = if between > 0 {
            parts.drain(first..first.saturating_add(between)).collect()
        } else {
            Vec::new()
        };
        for (at, part) in parts.into_iter().enumerate() {
            if at == first && !between.is_empty() {
                let between = between.clone();
                let name = tr!(
                    one: "{count} more part of the path",
                    other: "{count} more parts of the path",
                    count = between.len()
                );
                let more = Button::new("path-between", name.clone())
                    .shown("…")
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .on_click(self.opens_menu(
                        name.into(),
                        move |this| between.iter().map(|it| this.further_offer(it)).collect(),
                        cx,
                    ));
                line = line.child(more).child(slash());
            }
            let name = tr!("{kind} {id}", kind = part.kind().name(), id = part.id());
            let button = Button::new(id_of("part", part.path().unwrap_or_default()), name)
                .shown(part.id().to_owned())
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .fits()
                .on_click(self.opens(&part, cx));
            let part = self
                .with_menu(button, &part, cx)
                .when(is_short(&part), Styled::flex_none);
            line = line.child(part).child(slash());
        }
        line.children(last.map(|last| {
            let name = Name {
                text: last.id().to_owned(),
            };
            let here = last.clone();
            let place = self
                .with_menu(name, &last, cx)
                .when(is_short(&last), Styled::flex_none);
            place.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.modifiers.alt {
                        this.peek_at(here.clone(), window, cx);
                    }
                }),
            )
        }))
    }
}
