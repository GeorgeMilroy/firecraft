//! What is done to a database in the list of its connection: its read-only mark, and taking off
//! one that was added by hand (SEC-110, CON-042, CON-104); and the state of a project that has
//! none (CON-115).

use firecraft_engine::LeadsTo;
use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::home::Outcome;
use firecraft_ui_core::app::front::marking::{MarkDeed, OnDatabase, is_added, is_marked};
use firecraft_ui_core::data_views::value::inert;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Window, div, px};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::super::overview::copy_button;
use super::super::parts::{empty, say};
use crate::components::button::{Button, Height, Kind};
use crate::components::tag::Tone;
use crate::components::toast::Toast;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

impl AppView {
    /// What can be done to `database` in the list of `view`, by name, icon and deed.
    pub(super) fn mark_deeds(
        &self,
        view: &ConnectionView,
        database: &str,
    ) -> Vec<(String, Icon, Action)> {
        let on = |deed| {
            Action::OnDatabase(OnDatabase {
                connection: view.id.clone(),
                database: database.to_owned(),
                leads: LeadsTo::of(view),
                deed,
            })
        };
        let mark = if is_marked(view, database) {
            (
                tr!("Remove the read-only mark…"),
                Icon::Lock,
                on(MarkDeed::Unmark),
            )
        } else {
            (tr!("Mark as read-only"), Icon::Lock, on(MarkDeed::Mark))
        };
        let remove = is_added(view, database)
            .then(|| (tr!("Take off the list"), Icon::Trash, on(MarkDeed::Remove)));
        std::iter::once(mark).chain(remove).collect()
    }

    /// The same as the entries of a menu.
    pub(super) fn mark_offers(&self, view: &ConnectionView, database: &str) -> Vec<Offer> {
        let blocked = self.front.blocked();
        let deeds = self.mark_deeds(view, database).into_iter();
        deeds
            .map(|(label, icon, action)| {
                Deed::new(label, Some(icon), vec![action])
                    .unless(blocked.clone())
                    .into()
            })
            .collect()
    }

    /// The same for the database at `spot`, wherever it is named, while its connection is saved.
    pub(super) fn database_offers(&self, spot: &Spot) -> Vec<Offer> {
        let view = self.front.connections.get(&spot.connection);
        view.map_or_else(Vec::new, |view| self.mark_offers(view, &spot.database))
    }

    /// The same as buttons.
    pub(super) fn mark_buttons(
        &self,
        view: &ConnectionView,
        database: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let blocked = self.front.blocked();
        let deeds = self.mark_deeds(view, database).into_iter().enumerate();
        deeds
            .map(|(at, (label, icon, action))| {
                let button = Button::new(("mark-deed", at), label)
                    .icon(icon)
                    .height(Height::Compact)
                    .on_click(self.on(action, cx));
                super::super::home::guarded(button, blocked.as_deref()).into_any_element()
            })
            .collect()
    }

    /// Says what came of the last ones, wherever the user is by then.
    pub(in crate::app) fn say_marking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for outcome in std::mem::take(&mut self.front.marking.outcomes) {
            let toast = match outcome {
                Outcome::Done(text) => Toast::new(Tone::Success, text),
                Outcome::Failed(report) => {
                    let said = [report.message, report.next_step, report.detail];
                    let said: Vec<String> = said.into_iter().filter(|it| !it.is_empty()).collect();
                    Toast::new(Tone::Danger, said.join(" "))
                }
            };
            let toasts = &self.held.toasts;
            toasts.update(cx, |toasts, cx| toasts.show(toast, window, cx));
        }
    }

    /// The title of the question whether to take a mark away, and what is said under it.
    pub(in crate::app) fn marking_words(&self) -> (String, String) {
        let Some(on) = &self.front.marking.asked else {
            return (String::new(), String::new());
        };
        let database = inert(&on.database).0;
        if on.deed == MarkDeed::Remove {
            (
                tr!("Take {database} off the list?", database = database),
                tr!(
                    "The database itself is not touched. Its read-only mark goes with it: opened \
                     again by its ID, it can be changed."
                ),
            )
        } else {
            (
                tr!(
                    "Remove the read-only mark of {database}?",
                    database = database
                ),
                tr!("FireCraft then no longer refuses changes in this database."),
            )
        }
    }

    /// The change in words, and what still protects the database afterwards.
    pub(in crate::app) fn marking_body(&self, body: Div, theme: &Theme) -> (Div, Button) {
        let c = theme.colors;
        let asked = self.front.marking.asked.as_ref();
        let view = asked.and_then(|on| self.front.connections.known(&on.connection));
        let locked = view.is_some_and(|view| view.read_only);
        let body = body
            .child(say(
                &tr!("Read-only mark: On to Off"),
                Type::Button,
                c.text,
                theme,
            ))
            .children(view.map(|view| super::super::dialogs::named(view, theme)))
            .when(locked, |el| {
                el.child(say(
                    &tr!("The connection stays read-only, and refuses changes itself."),
                    Type::Small,
                    c.text,
                    theme,
                ))
            });
        let removes = asked.is_some_and(|on| on.deed == MarkDeed::Remove);
        let label = if removes {
            tr!("Take off the list")
        } else {
            tr!("Remove the mark")
        };
        (body, Button::new("confirm", label).kind(Kind::Primary))
    }

    /// The state of the project of `view` when its listing says it has no database: what to do
    /// about it, with the console's page to copy. Nothing is opened from here.
    pub(super) fn no_database(
        &self,
        view: &ConnectionView,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let databases = self.front.firestore.databases(&view.id)?;
        let page = databases.none_there()?;
        let c = theme.colors;
        let again = Button::new("list-databases-again", tr!("List the databases again"))
            .icon(Icon::RefreshCw)
            .height(Height::Compact)
            .on_click(self.on(
                Action::Firestore(Reading::ListDatabases(view.id.clone())),
                cx,
            ));
        let again = if databases.is_loading() {
            again.usable(crate::components::Use::Busy)
        } else {
            again
        };
        let page = page.map(|page| {
            div()
                .w_full()
                .max_w(px(theme.widths.dialog))
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(theme.space.xs)
                .child(say(page, Type::MonoSmall, c.text_secondary, theme))
                .child(
                    copy_button("copy-console", tr!("Copy the address"), page)
                        .kind(Kind::Secondary),
                )
        });
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(theme.space.m)
                .child(empty(
                    Icon::Database,
                    &tr!("No Firestore database"),
                    &tr!(
                        "The project {project} has no Firestore database yet. Create one on this \
                         page of the Firebase console, and list the databases again:",
                        project = view.project_id.as_str()
                    ),
                    None,
                    theme,
                ))
                .children(page)
                .child(again)
                .into_any_element(),
        )
    }
}
