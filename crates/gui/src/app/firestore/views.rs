//! The dialog of the saved views of a collection (UX-213): applying one, saving how the tab
//! looks, the default, renaming and deleting. All of it is kept by
//! `firecraft_ui_core::app::front::firestore::views`.

use firecraft_engine::commands::data_views::SavedViewShown;
use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::library::session_words;
use firecraft_ui_core::app::front::firestore::views::ViewDeed;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::value::inert;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable as _, ScrollHandle, Subscription, Window,
    div,
};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::super::parts::{failure, id_of, loading, say};
use super::columns::Sheet;
use super::tab::read;
use crate::components::button::{Button, Height, Kind};
use crate::components::field::{self, Breaks, TextField};
use crate::components::popup::{Opener, list_height};
use crate::components::scroll::ScrollArea;
use crate::components::tag::Tone;
use crate::components::toast::Toast;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

/// The dialog while it is open.
pub(in crate::app) struct Open {
    tab: TabId,
    /// The dialog as a whole, inside of which the focus stays.
    place: FocusHandle,
    opener: Opener,
    /// The name to save the view under.
    name: Entity<TextField>,
    /// Another view has that name, and may be replaced.
    taken: bool,
    /// The view that gets another name, and the field for it.
    renaming: Option<(String, Entity<TextField>, Subscription)>,
    scroll: ScrollHandle,
    _events: Subscription,
}

fn asks(deed: ViewDeed) -> firecraft_ui_core::app::front::Action {
    read(Reading::Views(deed))
}

impl AppView {
    pub(in crate::app) fn views_offer(&self, tab: TabId) -> Offer {
        let laid = self.front.firestore.laid(tab);
        let several = laid.is_some_and(|laid| laid.is_of_several());
        let unread = self.is_result(tab) && laid.is_none_or(|laid| laid.columns().is_empty());
        let label = match self.named_beside_panels(tab) {
            Some(name) => tr!("Saved views of {collection}…", collection = name),
            None => tr!("Saved views…"),
        };
        Deed::does(label, Some(Icon::Star), |this, window, cx| {
            this.open_views(window, cx)
        })
        .unless(unread.then(|| tr!("No document is loaded.")))
        .unless(
            several.then(|| {
                tr!("Its targets are of several collection paths. A view is saved for one.")
            }),
        )
        .into()
    }

    fn open_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, laid)) = self.table_in_front() else {
            return;
        };
        let unread = self.is_result(tab) && laid.columns().is_empty();
        if laid.is_of_several() || unread || self.is_covered() {
            return;
        }
        let applied = laid.saved_view().unwrap_or_default().to_owned();
        let opener = Opener::remember(window, cx);
        let place = cx.focus_handle();
        let name = cx.new(|cx| {
            TextField::new(tr!("Save this view as"), Breaks::of_name(), window, cx)
                .placeholder(tr!("Name of the view"))
                .text(applied)
                .compact()
        });
        let events = cx.subscribe_in(&name, window, |this, name, event, window, cx| match event {
            field::Event::Changed => {
                name.update(cx, |name, cx| name.set_error(None, cx));
                if let Some(open) = &mut this.saved_views {
                    open.taken = false;
                }
                cx.notify();
            }
            field::Event::Submitted => this.save_view(false, window, cx),
            _ => {}
        });
        window.focus(&place, cx);
        self.front.firestore.views.refused = None;
        self.saved_views = Some(Open {
            tab,
            place,
            opener,
            name,
            taken: false,
            renaming: None,
            scroll: ScrollHandle::new(),
            _events: events,
        });
        cx.notify();
    }

    fn close_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut open) = self.saved_views.take() {
            self.front.firestore.views.removing = None;
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    fn save_view(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.saved_views {
            let (tab, name) = (open.tab, open.name.read(cx).value().to_owned());
            self.perform(asks(ViewDeed::Save { tab, name, replace }), window, cx);
        }
    }

    /// Asks for another name of the view `from`, or for none any more.
    fn rename_view(&mut self, from: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.saved_views else {
            return;
        };
        open.renaming = from.map(|from| {
            let name = cx.new(|cx| {
                TextField::new(tr!("New name"), Breaks::of_name(), window, cx)
                    .text(from.clone())
                    .compact()
            });
            let events =
                cx.subscribe_in(&name, window, |this, name, event, window, cx| match event {
                    field::Event::Changed => name.update(cx, |name, cx| name.set_error(None, cx)),
                    field::Event::Submitted => this.send_new_name(window, cx),
                    _ => {}
                });
            (from, name, events)
        });
        let focus = match &open.renaming {
            Some((_, name, _)) => {
                name.update(cx, |name, cx| name.select_all(cx));
                name.focus_handle(cx)
            }
            None => open.place.clone(),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    fn send_new_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.saved_views else {
            return;
        };
        let Some((from, name, _)) = &open.renaming else {
            return;
        };
        let (tab, from, to) = (open.tab, from.clone(), name.read(cx).value().to_owned());
        if from == to {
            self.rename_view(None, window, cx);
            return;
        }
        self.perform(asks(ViewDeed::Rename { tab, from, to }), window, cx);
    }

    /// Does `deed`, whose button is not there afterwards: the focus goes to the dialog.
    fn does_to_view(
        &self,
        deed: impl Fn() -> ViewDeed + 'static,
        cx: &Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
        cx.listener(move |this, _, window: &mut Window, cx| {
            if let Some(open) = &this.saved_views {
                window.focus(&open.place, cx);
            }
            this.perform(asks(deed()), window, cx);
        })
    }

    /// Says what was done, puts a refusal where it belongs, and closes the dialog when its
    /// collection is not in front any more.
    pub(in crate::app) fn sync_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let views = &mut self.front.firestore.views;
        let said = std::mem::take(&mut views.said);
        if said.iter().any(Result::is_ok)
            && let Some(open) = &mut self.saved_views
        {
            // What was refused before is over.
            open.taken = false;
            open.name.update(cx, |name, cx| name.set_error(None, cx));
        }
        for said in said {
            let toast = match said {
                Ok(text) => Toast::new(Tone::Info, text),
                Err(text) => Toast::new(Tone::Danger, text),
            };
            let toasts = &self.held.toasts;
            toasts.update(cx, |toasts, cx| toasts.show(toast, window, cx));
        }
        let refused = views.refused.take();
        let sending = views.is_sending();
        let Some(open) = &mut self.saved_views else {
            return;
        };
        // `table_in_front` borrows all of the view.
        let front = self.front.workspace.focused_tab().map(|tab| tab.id());
        let laid = self.front.firestore.laid(open.tab);
        // A result that let go of its documents has none to list.
        let of_result = self.front.firestore.several(open.tab).is_some();
        let there = laid.is_some_and(|laid| !of_result || !laid.columns().is_empty());
        if front != Some(open.tab) || !there {
            self.close_views(window, cx);
            return;
        }
        // It has its name, or is not there any more.
        if let Some((from, ..)) = &open.renaming
            && !sending
            && refused.is_none()
            && let Some(Load::Ready(saved)) = self.front.firestore.views_in(open.tab)
            && !saved.views.iter().any(|view| view.name == *from)
        {
            self.rename_view(None, window, cx);
            return;
        }
        let Some(refused) = refused else {
            return;
        };
        let field = match &refused.deed {
            ViewDeed::Save { .. } => Some(open.name.clone()),
            ViewDeed::Rename { from, .. } => {
                let renaming = open.renaming.as_ref().filter(|(of, ..)| of == from);
                renaming.map(|(_, name, _)| name.clone())
            }
            _ => None,
        };
        open.taken = refused.taken;
        match field {
            Some(field) => field.update(cx, |field, cx| {
                field.set_error(Some(refused.message.into()), cx);
                field.focus(window, cx);
            }),
            None => self.say_briefly(refused.message, window, cx),
        }
        cx.notify();
    }

    /// One saved view with what can be done to it.
    fn view_row(
        &self,
        open: &Open,
        view: &SavedViewShown,
        applied: bool,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let tab = open.tab;
        let name = inert(&view.name).0;
        let id = |what: &'static str| id_of(what, &view.name);
        let small = |what, icon, name: String| {
            Button::icon_only(id(what), icon, name)
                .kind(Kind::Quiet)
                .height(Height::Compact)
        };
        let row = div()
            .id(id("view"))
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space.xs)
            .px(theme.space.m);
        if let Some((from, field, _)) = &open.renaming
            && *from == view.name
        {
            let rename = Button::new("rename-view", tr!("Rename"))
                .height(Height::Compact)
                .on_click(cx.listener(|this, _, window, cx| this.send_new_name(window, cx)));
            let cancel = small("keep-name", Icon::X, tr!("Keep the name"))
                .on_click(cx.listener(|this, _, window, cx| this.rename_view(None, window, cx)));
            return row
                .items_end()
                .child(div().flex_1().min_w_0().child(field.clone()))
                .child(rename)
                .child(cancel)
                .into_any_element();
        }
        let removing = self.front.firestore.views.removing.as_ref();
        if let Some(removing) = removing.filter(|it| it.tab == tab && it.name == view.name) {
            let delete = Button::new("delete-view", tr!("Delete the view"))
                .kind(Kind::Danger)
                .height(Height::Compact);
            let delete = match &removing.statement {
                Load::Ready(_) => delete.on_click(self.does_to_view(|| ViewDeed::Delete(true), cx)),
                Load::Failed(why) => delete.disabled(why.message.clone()),
                Load::Loading => delete.disabled(tr!("Wait until it says what is removed.")),
            };
            let keep = Button::new("keep-view", tr!("Keep it"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.does_to_view(|| ViewDeed::Delete(false), cx));
            let question = tr!(
                "Delete the saved view {name}? A tab that shows it stays as it is.",
                name = name
            );
            return row
                .flex_wrap()
                .child(say(&question, Type::Small, theme.colors.text, theme))
                .child(delete)
                .child(keep)
                .into_any_element();
        }
        let of = |deed: fn(TabId, String) -> ViewDeed| {
            let name = view.name.clone();
            move || deed(tab, name.clone())
        };
        let apply = Button::new(id("apply-view"), name.clone())
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .starts()
            .pressed(applied)
            .tip(tr!("Shows the tab like this. Nothing is read."))
            .on_click(self.on(asks(ViewDeed::Apply(tab, view.name.clone())), cx));
        let default = ViewDeed::Default {
            tab,
            name: view.name.clone(),
            on: !view.default,
        };
        let star = small(
            "default-view",
            Icon::Star,
            tr!("Open this collection path with {name}", name = name),
        )
        .pressed(view.default)
        .on_click(self.on(asks(default), cx));
        let from = view.name.clone();
        let rename = small("new-name", Icon::Pencil, tr!("Rename {name}", name = name)).on_click(
            cx.listener(move |this, _, window, cx| {
                this.rename_view(Some(from.clone()), window, cx);
            }),
        );
        let delete = small(
            "ask-delete-view",
            Icon::Trash,
            tr!("Delete {name}", name = name),
        )
        .on_click(self.does_to_view(of(ViewDeed::AskDelete), cx));
        let withheld = view.filter_values_withheld && !self.is_result(tab);
        let withheld = withheld.then(|| {
            say(
                &tr!("Its filter has no values here"),
                Type::Caption,
                theme.colors.text_secondary,
                theme,
            )
        });
        row.child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(apply)
                .children(withheld),
        )
        .child(star)
        .child(rename)
        .child(delete)
        .into_any_element()
    }

    pub(in crate::app) fn views_panel(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.saved_views.as_ref()?;
        let tab = open.tab;
        let laid = self.front.firestore.laid(tab)?;
        let of_result = self.is_result(tab);
        let quiet = |text: String| say(&text, Type::Caption, theme.colors.text_secondary, theme);
        let title = tr!("Saved views");
        let applied = laid.saved_view();
        let mut notes = Vec::new();
        let list = match self.front.firestore.views_in(tab) {
            Some(Load::Ready(saved)) => {
                let usual = Button::new("usual-view", tr!("No saved view"))
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .starts()
                    .pressed(applied.is_none())
                    .tip(tr!(
                        "Shows the columns as they are remembered for this collection path, \
                         without a filter"
                    ))
                    .on_click(self.on(asks(ViewDeed::Leave(tab)), cx));
                let mut list = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.xxs)
                    .child(div().px(theme.space.m).child(usual));
                for view in &saved.views {
                    let shown = applied == Some(view.name.as_str());
                    list = list.child(self.view_row(open, view, shown, theme, cx));
                }
                if saved.views.is_empty() {
                    notes.push(tr!("No view is saved for this collection path yet."));
                } else {
                    notes.push(tr!(
                        "New tabs of this collection path open with the view that has the star."
                    ));
                }
                if saved.unreadable > 0 {
                    notes.push(tr!(
                        one: "{count} saved view cannot be read.",
                        other: "{count} saved views cannot be read.",
                        count = saved.unreadable
                    ));
                }
                if saved.session_only {
                    notes.push(session_words());
                }
                let across = tr!("{list}, across", list = title.as_str());
                let names = [title.clone().into(), across.into()];
                ScrollArea::new("views-scroll", names, list)
                    .handle(open.scroll.clone())
                    .beside_bar(theme.space.m)
                    .down_only()
                    .into_any_element()
            }
            Some(Load::Failed(why)) => {
                let again = Button::new("views-again", tr!("Try again"))
                    .height(Height::Compact)
                    .on_click(self.on(asks(ViewDeed::ReadAgain), cx));
                failure("views-failed", why, vec![again.into_any_element()], theme)
                    .into_any_element()
            }
            _ => {
                loading("views-loading", &tr!("Reading the saved views"), theme).into_any_element()
            }
        };
        let sending = self.front.firestore.views.is_sending();
        let save = Button::new(
            "save-view",
            if open.taken {
                tr!("Replace it")
            } else {
                tr!("Save")
            },
        )
        .height(Height::Compact);
        let replace = open.taken;
        let save = if sending {
            save.usable(crate::components::Use::Busy)
        } else {
            save.on_click(cx.listener(move |this, _, window, cx| {
                this.save_view(replace, window, cx);
            }))
        };
        notes.push(if of_result {
            tr!(
                "A result of several targets takes the columns of a view, and saves them alone. \
                 They are kept for this collection path in every database."
            )
        } else {
            tr!(
                "A view keeps the columns, the order, the local filter and how the documents are \
                 shown, for this collection path in every database. The values of the filter are \
                 given back on this connection and database only."
            )
        });
        let content = div()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .max_h(list_height(theme, window))
                    .child(list),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(theme.space.s)
                    .px(theme.space.m)
                    .child(div().flex_1().min_w_0().child(open.name.clone()))
                    .child(save),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space.xs)
                    .px(theme.space.m)
                    .children(notes.into_iter().map(quiet)),
            );
        let close = Button::icon_only("close-views", Icon::X, tr!("Close"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.close_views(window, cx)));
        let sheet = Sheet {
            ids: ["views-panel", "outside-views"],
            title: &title,
            place: &open.place,
            shut: Self::close_views,
        };
        Some(self.sheet(&sheet, close, content, theme, window, cx))
    }
}
