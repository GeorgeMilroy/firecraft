//! The dialog that asks where a query runs (FS-211, FS-212): databases and collections, with what
//! the run reads at most before it is sent (PRD-015).

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::several::choosing::{Choosing, path_words};
use firecraft_ui_core::app::front::firestore::several::picks::Picks;
use firecraft_ui_core::app::{connections, layout::LayoutClass};
use firecraft_ui_core::data_views::value::inert;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Entity, FocusHandle, Focusable as _, Role, Subscription};
use gpui::{Window, div};

use super::super::super::AppView;
use super::super::super::parts::{say, titled};
use super::dialogs::Fields;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::field::{self, Breaks, TextField};
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

fn group(id: &'static str, name: String, theme: &Theme) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .semantics(Role::Group, name, States::default())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space.xs)
}

impl AppView {
    /// The field that looks for a database by its name, and what listens to it.
    pub(super) fn database_filter(
        window: &mut Window,
        cx: &mut Context<Self>,
        look_for: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) + 'static,
    ) -> (Entity<TextField>, Subscription) {
        let filter = cx.new(|cx| {
            TextField::new(tr!("Find a database"), Breaks::AtEnd, window, cx)
                .label_hidden()
                .compact()
                .placeholder(tr!("Find a connection or a database"))
                .search()
        });
        let typed = cx.subscribe_in(
            &filter,
            window,
            move |this, field, event: &field::Event, window, cx| {
                if matches!(event, field::Event::Changed) {
                    let text = field.read(cx).value().to_owned();
                    look_for(this, &text, window, cx);
                }
            },
        );
        (filter, typed)
    }

    /// The databases of `picks`, each with whether it is chosen.
    pub(super) fn databases_of(
        &self,
        picks: &Picks,
        filter: Option<&Entity<TextField>>,
        theme: &Theme,
        cx: &mut Context<Self>,
        choose: impl Fn(&mut Self, usize, bool, &mut Window, &mut Context<Self>) + Copy + 'static,
    ) -> AnyElement {
        let quiet = |text: &str| say(text, Type::Caption, theme.colors.text_secondary, theme);
        let (listed, more) = picks.listed();
        let databases: Vec<AnyElement> = listed
            .into_iter()
            .map(|(at, pick)| {
                let view = self.front.connections.known(&pick.connection);
                let name = view.map_or_else(
                    || {
                        pick.project.as_ref().map_or_else(
                            || tr!("Unknown connection"),
                            |project| tr!("Unknown connection of {project}", project = project),
                        )
                    },
                    connections::short_name,
                );
                let label = tr!(
                    "{connection} / {database}",
                    connection = name,
                    database = inert(&pick.database).0
                );
                let toggle = Toggle::checkbox(("target-database", at), label, pick.chosen);
                let toggle = match &pick.why_not {
                    Some(reason) => toggle.disabled(reason.clone()),
                    None => toggle.on_change(cx.processor(
                        move |this: &mut Self, on: bool, window, cx| {
                            choose(this, at, on, window, cx);
                        },
                    )),
                };
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(toggle)
                    .children(
                        pick.why_not
                            .as_ref()
                            .map(|reason| quiet(reason).pl(theme.space.xl)),
                    )
                    .into_any_element()
            })
            .collect();
        let more = (more > 0).then(|| {
            quiet(&tr!(
                one: "{count} more is not listed. Find it by its name.",
                other: "{count} more are not listed. Find them by their names.",
                count = more
            ))
        });
        group("target-databases", tr!("Databases"), theme)
            .children(filter.cloned())
            .children(databases)
            .children(more)
            .into_any_element()
    }

    pub(super) fn choosing_fields(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Fields, Option<FocusHandle>, Vec<Subscription>) {
        let Some(choosing) = &self.front.firestore.choosing else {
            return (Fields::None, None, Vec::new());
        };
        let mut events = Vec::new();
        let filter = choosing.databases.is_long().then(|| {
            let (filter, typed) = Self::database_filter(window, cx, |this, text, window, cx| {
                this.change_choosing(|it| it.databases.look_for(text), window, cx);
            });
            events.push(typed);
            filter
        });
        let path = cx.new(|cx| {
            TextField::new(tr!("Another collection"), Breaks::of_path(), window, cx)
                .label_hidden()
                .compact()
                .mono()
                .placeholder(tr!("Path of another collection"))
        });
        events.push(cx.subscribe_in(
            &path,
            window,
            |this, field, event: &field::Event, window, cx| match event {
                field::Event::Submitted => this.add_target_path(window, cx),
                field::Event::Changed => {
                    let text = field.read(cx).value().to_owned();
                    this.change_choosing(|choosing| choosing.type_path(&text), window, cx);
                }
                _ => {}
            },
        ));
        let first = filter.as_ref().map(|filter| filter.focus_handle(cx));
        (Fields::Choose { filter, path }, first, events)
    }

    fn change_choosing(
        &mut self,
        how: impl FnOnce(&mut Choosing),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(choosing) = &mut self.front.firestore.choosing {
            how(choosing);
        }
        self.settle(window, cx);
    }

    fn add_target_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = self.dialog.as_ref().and_then(|shown| shown.of_library());
        let Some(Fields::Choose { path, .. }) = fields else {
            return;
        };
        let path = path.clone();
        let typed = path.read(cx).value().to_owned();
        let choosing = self.front.firestore.choosing.as_mut();
        if choosing.is_some_and(|choosing| choosing.add_path(&typed, choosing.group)) {
            path.update(cx, |path, cx| path.set("", cx));
        }
        window.focus(&path.focus_handle(cx), cx);
        self.settle(window, cx);
    }

    pub(super) fn sync_choosing(&self, path: &Entity<TextField>, cx: &mut Context<Self>) {
        let choosing = self.front.firestore.choosing.as_ref();
        let problem = choosing.and_then(|choosing| choosing.problem.clone());
        path.update(cx, |path, cx| path.set_error(problem.map(Into::into), cx));
    }

    pub(super) fn choosing_body(
        &self,
        choosing: &Choosing,
        (filter, path): (Option<&Entity<TextField>>, &Entity<TextField>),
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let c = theme.colors;
        let databases = self.databases_of(
            &choosing.databases,
            filter,
            theme,
            cx,
            |this, at, on, window, cx| {
                this.change_choosing(|it| it.databases.choose(at, on), window, cx);
            },
        );
        let paths: Vec<AnyElement> = choosing
            .paths()
            .iter()
            .enumerate()
            .map(|(at, path)| {
                Toggle::checkbox(("target-path", at), path_words(&path.way), path.chosen)
                    .on_change(cx.processor(move |this: &mut Self, on: bool, window, cx| {
                        this.change_choosing(|it| it.choose_path(at, on), window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let stacked = self.class == LayoutClass::Compact;
        // A saved query runs on the databases it is saved for, and reads what it is saved for.
        let adds = (!choosing.scoped).then(|| {
            let add = Button::new("add-path", tr!("Add"))
                .icon(Icon::Plus)
                .kind(Look::Secondary)
                .height(Height::Compact)
                .on_click(cx.listener(|this, _, window, cx| this.add_target_path(window, cx)));
            let every = Toggle::checkbox(
                "every-collection",
                tr!("Every collection with this ID"),
                choosing.group,
            )
            .on_change(cx.processor(|this: &mut Self, on: bool, window, cx| {
                this.change_choosing(|it| it.group = on, window, cx);
            }));
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.xs)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .gap(theme.space.s)
                        .map(|el| {
                            if stacked {
                                el.flex_col().items_start()
                            } else {
                                el.items_start()
                            }
                        })
                        .child(div().flex_1().min_w_0().w_full().child(path.clone()))
                        .child(add),
                )
                .child(every)
        });
        let collections = group("target-paths", tr!("Collections"), theme)
            .children(paths)
            .children(adds);
        let refusal = choosing.refusal();
        let page = self.front.preferences().page_size;
        let said = match &refusal {
            Some(refusal) => refusal.clone(),
            None => choosing.cost(page),
        };
        let run = Button::new("confirm", tr!("Run")).kind(Look::Primary);
        let run = match refusal {
            Some(refusal) => run.disabled(refusal),
            None => run,
        };
        let body = body
            .child(titled(
                &tr!("Databases"),
                div().w_full().child(databases),
                theme,
            ))
            .child(titled(
                &tr!("Collections"),
                div().w_full().child(collections),
                theme,
            ))
            .child(
                div()
                    .id("targets-cost")
                    .semantics(Role::Status, said.clone(), States::default())
                    .w_full()
                    .child(say(&said, Type::Small, c.text, theme)),
            );
        (body, run)
    }
}
