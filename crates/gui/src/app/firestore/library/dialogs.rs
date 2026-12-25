//! The dialogs of the queries that are kept: the name and the folder of one, the question before
//! something is deleted, and the values that a query asks for before it runs (FS-057, FS-208).

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::asking::{Answer, Asking, Asks, Then};
use firecraft_ui_core::app::front::firestore::library::{
    Doomed, Naming, Part, Reach, Removing, Saving, session_words,
};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::data_views::editors::Draft;
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, Focusable as _, Role, Subscription, Window, div,
};

use super::super::super::AppView;
use super::super::super::dialogs::named;
use super::super::super::parts::{banner, failure, labelled, loading, say};
use super::super::query::inputs::in_the_query;
use super::super::tab::read;
use crate::components::Use;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::components::editor::{self, Allowed, ValueEditor};
use crate::components::field::{self, Breaks, TextField};
use crate::components::tag::Tone;
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// Which of the dialogs is open, by the number of its question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Kind {
    Ask(u64),
    Save(u64),
    Remove(u64),
    /// Where a query runs.
    Choose(u64),
    /// What becomes of the saved queries of a file.
    Import(u64),
}

/// The control of an answer.
pub(in crate::app) enum Control {
    Text(Entity<TextField>),
    Value(Entity<ValueEditor>),
}

impl Control {
    fn focus(&self, cx: &Context<AppView>) -> FocusHandle {
        match self {
            Self::Text(field) => field.focus_handle(cx),
            Self::Value(value) => value.focus_handle(cx),
        }
    }

    fn draw(&self) -> AnyElement {
        match self {
            Self::Text(field) => field.clone().into_any_element(),
            Self::Value(value) => value.clone().into_any_element(),
        }
    }
}

/// What is typed in the open dialog.
pub(in crate::app) enum Fields {
    None,
    Save {
        name: Entity<TextField>,
        folder: Entity<TextField>,
        /// Only where there are many databases.
        filter: Option<Entity<TextField>>,
    },
    Ask(Vec<Control>),
    Choose {
        /// Only where there are many databases.
        filter: Option<Entity<TextField>>,
        path: Entity<TextField>,
    },
}

/// The name of an answer, with its place among them.
fn label(at: usize, answer: &Answer) -> String {
    let number = at.saturating_add(1).to_string();
    let name = inert(&answer.name).0;
    match answer.asks {
        Asks::Id => format!("{number}. {{{name}}}"),
        Asks::Value { .. } => format!("{number}. ${name}"),
    }
}

/// What is asked for, its type, and what an empty answer does.
fn hint(answer: &Answer) -> String {
    match answer.asks {
        Asks::Id => answer.hint(),
        Asks::Value { kind, .. } => format!("{} · {}", type_name(kind), answer.hint()),
    }
}

impl AppView {
    pub(in crate::app) fn wanted_of_library(&self) -> Option<Kind> {
        let firestore = &self.front.firestore;
        if let Some(removing) = &firestore.library.removing {
            return Some(Kind::Remove(removing.number));
        }
        if let Some(saving) = &firestore.library.saving {
            return Some(Kind::Save(saving.number));
        }
        if let Some(asking) = &firestore.asking {
            return Some(Kind::Ask(asking.number));
        }
        if let Some(importing) = &firestore.filing.importing {
            return Some(Kind::Import(importing.number));
        }
        let choosing = firestore.choosing.as_ref();
        choosing.map(|it| Kind::Choose(it.number))
    }

    /// The title, what is said under it, and the tone.
    pub(in crate::app) fn library_words(&self, kind: Kind) -> (String, String, Tone) {
        let firestore = &self.front.firestore;
        let library = &firestore.library;
        let title = match kind {
            Kind::Ask(_) => {
                let Some(asking) = &firestore.asking else {
                    return Default::default();
                };
                let target = &asking.query().target;
                let path = if target.all_descendants || target.parent.is_empty() {
                    target.collection_id.clone()
                } else {
                    format!("{}/{}", target.parent_text(), target.collection_id)
                };
                let path = inert(&path).0;
                let title = match asking.then {
                    Then::Open => tr!("Which collection?"),
                    Then::Run(_) | Then::Calculate(_) | Then::OpenAndRun | Then::Choose => {
                        tr!("What the query asks for")
                    }
                };
                let text = match asking.then {
                    Then::Open => tr!(
                        "The query reads {path}. Nothing is sent before you run it.",
                        path = path
                    ),
                    Then::Run(_) | Then::Calculate(_) | Then::OpenAndRun | Then::Choose => {
                        tr!("It reads {path}.", path = path)
                    }
                };
                return (title, text, Tone::Neutral);
            }
            Kind::Save(_) => match library.saving.as_ref().map(|saving| &saving.what) {
                Some(Naming::Written(_) | Naming::Run(_)) => tr!("Save the query"),
                Some(Naming::Rename(id)) => {
                    let name = library.query(id).map_or("", |it| it.name.as_str());
                    tr!("Rename or move {name}", name = name)
                }
                Some(Naming::Copy(id)) => {
                    let name = library.query(id).map_or("", |it| it.name.as_str());
                    tr!("Duplicate {name}", name = name)
                }
                Some(Naming::Folder(path)) => {
                    tr!("Rename or move the folder {path}", path = path.as_str())
                }
                None => String::new(),
            },
            Kind::Choose(_) => {
                let scoped = firestore.choosing.as_ref().is_some_and(|it| it.scoped);
                let text = if scoped {
                    tr!("It runs on the databases it is saved for, on each on its own.")
                } else {
                    tr!(
                        "It runs on every chosen collection in every chosen database, on each on its own."
                    )
                };
                return (tr!("Where should the query run?"), text, Tone::Neutral);
            }
            Kind::Import(_) => {
                let words = Self::importing_words(firestore.filing.importing.as_ref());
                return (words.0, words.1, Tone::Neutral);
            }
            Kind::Remove(_) => {
                let title = match library.removing.as_ref().map(|removing| &removing.what) {
                    Some(Doomed::Run(_)) => tr!("Delete this run from the history?"),
                    Some(Doomed::History(Some(id))) => {
                        let name = self.front.connections.get(id);
                        let name = name.map_or("", |view| view.name.as_str());
                        tr!("Clear the query history of {name}?", name = name)
                    }
                    Some(Doomed::History(None)) => tr!("Clear the whole query history?"),
                    Some(Doomed::Saved(id)) => {
                        let name = library.query(id).map_or("", |it| it.name.as_str());
                        tr!("Delete the saved query {name}?", name = name)
                    }
                    Some(Doomed::Folder(path)) => {
                        tr!("Delete the folder {path}?", path = path.as_str())
                    }
                    None => String::new(),
                };
                return (title, String::new(), Tone::Danger);
            }
        };
        (title, String::new(), Tone::Neutral)
    }

    /// The controls of the dialog, what has the focus first, and what is listened to.
    pub(in crate::app) fn library_fields(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        kind: Kind,
    ) -> (Fields, Option<FocusHandle>, Vec<Subscription>) {
        match kind {
            Kind::Remove(_) | Kind::Import(_) => (Fields::None, None, Vec::new()),
            Kind::Save(_) => self.saving_fields(window, cx),
            Kind::Ask(_) => self.asking_fields(window, cx),
            Kind::Choose(_) => self.choosing_fields(window, cx),
        }
    }

    fn saving_fields(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Fields, Option<FocusHandle>, Vec<Subscription>) {
        let Some(saving) = &self.front.firestore.library.saving else {
            return (Fields::None, None, Vec::new());
        };
        let name = cx.new(|cx| {
            TextField::new(tr!("Name"), Breaks::of_name(), window, cx).text(&*saving.name)
        });
        let folder = cx.new(|cx| {
            TextField::new(tr!("Folder"), Breaks::of_name(), window, cx)
                .text(&*saving.folder)
                .hint(tr!(
                    "Empty for none. A slash puts a folder in another: shop/orders"
                ))
        });
        let renames_folder = matches!(saving.what, Naming::Folder(_));
        let first = if renames_folder { &folder } else { &name }.focus_handle(cx);
        let mut events = Vec::new();
        for (part, field) in [(Part::Name, &name), (Part::Folder, &folder)] {
            events.push(cx.subscribe_in(
                field,
                window,
                move |this, field, event: &field::Event, window, cx| match event {
                    field::Event::Changed => {
                        let text = field.read(cx).value().to_owned();
                        this.change_saving(
                            |saving| match part {
                                Part::Name => saving.name = text,
                                Part::Folder => saving.folder = text,
                                Part::Databases | Part::Whole => {}
                            },
                            window,
                            cx,
                        );
                    }
                    field::Event::Submitted => this.save_kept(false, window, cx),
                    _ => {}
                },
            ));
        }
        let filter = saving.databases.is_long().then(|| {
            let (filter, typed) = Self::database_filter(window, cx, |this, text, window, cx| {
                this.change_saving(|saving| saving.databases.look_for(text), window, cx);
            });
            events.push(typed);
            filter
        });
        let fields = Fields::Save {
            name,
            folder,
            filter,
        };
        (fields, Some(first), events)
    }

    fn change_saving(
        &mut self,
        how: impl FnOnce(&mut Saving),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(saving) = &mut self.front.firestore.library.saving {
            saving.change(how);
        }
        self.settle(window, cx);
    }

    fn save_kept(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.perform(read(Reading::Save { replace }), window, cx);
    }

    fn asking_fields(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Fields, Option<FocusHandle>, Vec<Subscription>) {
        let Some(asking) = &self.front.firestore.asking else {
            return (Fields::None, None, Vec::new());
        };
        let mut events = Vec::new();
        let mut controls = Vec::new();
        for (at, answer) in asking.answers().iter().enumerate() {
            let control = match answer.asks {
                Asks::Id => {
                    let text = match answer.draft() {
                        Draft::String(text) => text.clone(),
                        _ => String::new(),
                    };
                    let field = cx.new(|cx| {
                        TextField::new(label(at, answer), Breaks::of_path(), window, cx)
                            .label_hidden()
                            .compact()
                            .mono()
                            .placeholder(tr!("ID of a document"))
                            .text(text)
                    });
                    events.push(cx.subscribe_in(
                        &field,
                        window,
                        move |this, field, event: &field::Event, window, cx| match event {
                            field::Event::Changed => {
                                let text = field.read(cx).value().to_owned();
                                this.answer(at, Draft::String(text), window, cx);
                            }
                            field::Event::Submitted => this.confirm_library(window, cx),
                            _ => {}
                        },
                    ));
                    Control::Text(field)
                }
                Asks::Value { kind, .. } => {
                    let allowed = Allowed {
                        this: asking.this().clone(),
                        edition: asking.edition,
                        kinds: vec![kind],
                        items: None,
                        level: 0,
                        breaks: in_the_query(),
                    };
                    let draft = answer.draft().clone();
                    let value = cx.new(|cx| ValueEditor::new(draft, allowed, window, cx));
                    events.push(cx.subscribe_in(
                        &value,
                        window,
                        move |this, value, _: &editor::Changed, window, cx| {
                            let draft = value.read(cx).draft().clone();
                            this.answer(at, draft, window, cx);
                        },
                    ));
                    Control::Value(value)
                }
            };
            controls.push(control);
        }
        // One that is left out is not drawn.
        let mut drawn = controls.iter().zip(asking.answers());
        let first = drawn.find(|(_, answer)| !answer.leave_out);
        let first = first.map(|(control, _)| control.focus(cx));
        (Fields::Ask(controls), first, events)
    }

    fn answer(&mut self, at: usize, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(asking) = &mut self.front.firestore.asking {
            asking.set(at, draft);
        }
        self.settle(window, cx);
    }

    /// Puts what was refused on its field, and lets nothing be typed while it is saved.
    pub(in crate::app) fn sync_library_fields(&self, fields: &Fields, cx: &mut Context<Self>) {
        let firestore = &self.front.firestore;
        if let (Fields::Ask(controls), Some(asking)) = (fields, &firestore.asking) {
            for (control, answer) in controls.iter().zip(asking.answers()) {
                if let Control::Text(field) = control {
                    let problem = answer.problem.clone().map(Into::into);
                    field.update(cx, |field, cx| field.set_error(problem, cx));
                }
            }
        }
        if let Fields::Choose { path, .. } = fields {
            self.sync_choosing(path, cx);
        }
        let (Fields::Save { name, folder, .. }, Some(saving)) = (fields, &firestore.library.saving)
        else {
            return;
        };
        let problem = |part| {
            let problem = saving.problem.as_ref().filter(|(of, _)| *of == part);
            problem.map(|(_, said)| said.clone().into())
        };
        for (part, field) in [(Part::Name, name), (Part::Folder, folder)] {
            let usable = if saving.is_sending() {
                Use::Disabled(tr!("Wait until it is saved.").into())
            } else {
                Use::Ready
            };
            let error = problem(part);
            field.update(cx, |field, cx| {
                field.set_error(error, cx);
                field.set_usable(usable, cx);
            });
        }
    }

    pub(in crate::app) fn cancel_library(
        &mut self,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.held.opens = false;
        let reading = match kind {
            Kind::Ask(_) => Reading::Settle(false),
            Kind::Save(_) => Reading::StopSaving,
            Kind::Remove(_) => Reading::Delete(false),
            Kind::Choose(_) => Reading::RunOnTargets(false),
            Kind::Import(_) => Reading::Import(false),
        };
        self.perform(read(reading), window, cx);
    }

    /// Does what the main button of the open dialog says.
    pub(in crate::app) fn confirm_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.wanted_of_library() {
            Some(Kind::Save(_)) => self.save_kept(false, window, cx),
            Some(Kind::Remove(_)) => self.perform(read(Reading::Delete(true)), window, cx),
            Some(Kind::Ask(number)) => {
                self.perform(read(Reading::Settle(true)), window, cx);
                self.to_first_problem(number, window, cx);
            }
            Some(Kind::Import(_)) => self.perform(read(Reading::Import(true)), window, cx),
            Some(Kind::Choose(_)) => {
                self.held.to_result = true;
                self.perform(read(Reading::RunOnTargets(true)), window, cx);
            }
            None => {}
        }
    }

    /// Moves the focus to the first answer that was refused.
    fn to_first_problem(&self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        let asking = self.front.firestore.asking.as_ref();
        let Some(asking) = asking.filter(|asking| asking.number == number) else {
            return;
        };
        let at = asking.answers().iter().position(|it| it.problem.is_some());
        let fields = self.dialog.as_ref().and_then(|shown| shown.of_library());
        if let (Some(at), Some(Fields::Ask(controls))) = (at, fields)
            && let Some(control) = controls.get(at)
        {
            window.focus(&control.focus(cx), cx);
        }
    }

    /// What stands between the title and the buttons, and the main button.
    pub(in crate::app) fn library_body(
        &self,
        kind: Kind,
        fields: &Fields,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let main = |label: String| Button::new("confirm", label).kind(Look::Primary);
        let firestore = &self.front.firestore;
        match (kind, fields) {
            (Kind::Ask(_), Fields::Ask(controls)) => {
                let Some(asking) = &firestore.asking else {
                    return (body, main(String::new()));
                };
                let confirm = main(match asking.then {
                    Then::Open => tr!("Open"),
                    Then::Run(_) | Then::OpenAndRun => tr!("Run"),
                    Then::Calculate(_) => tr!("Calculate"),
                    Then::Choose => tr!("Go on"),
                });
                (self.asking_body(asking, controls, body, theme, cx), confirm)
            }
            (
                Kind::Save(_),
                Fields::Save {
                    name,
                    folder,
                    filter,
                },
            ) => {
                let Some(saving) = &firestore.library.saving else {
                    return (body, main(String::new()));
                };
                let confirm = main(match saving.what {
                    Naming::Copy(_) => tr!("Duplicate"),
                    _ => tr!("Save"),
                });
                let confirm = confirm.usable(if saving.is_sending() {
                    Use::Busy
                } else {
                    Use::Ready
                });
                let body =
                    self.saving_body(saving, (name, folder, filter.as_ref()), body, theme, cx);
                (body, confirm)
            }
            (Kind::Choose(_), Fields::Choose { filter, path }) => match &firestore.choosing {
                Some(choosing) => {
                    self.choosing_body(choosing, (filter.as_ref(), path), body, theme, cx)
                }
                None => (body, main(String::new())),
            },
            (Kind::Import(_), _) => match &firestore.filing.importing {
                Some(importing) => self.importing_body(importing, body, theme, cx),
                None => (body, main(String::new())),
            },
            (Kind::Remove(_), _) => match &firestore.library.removing {
                Some(removing) => Self::removing_body(removing, body, theme),
                None => (body, main(String::new())),
            },
            _ => (body, main(String::new())),
        }
    }

    fn removing_body(removing: &Removing, body: Div, theme: &Theme) -> (Div, Button) {
        let count = removing.count.unwrap_or(1);
        let label = match (&removing.what, removing.count) {
            (Doomed::Run(_), _) => tr!("Delete the run"),
            (Doomed::History(_), None) => tr!("Clear the history"),
            (Doomed::History(_), Some(_)) => tr!(
                one: "Clear {count} run",
                other: "Clear {count} runs",
                count = count,
            ),
            (Doomed::Saved(_), _) => tr!("Delete the query"),
            (Doomed::Folder(_), None) => tr!("Delete the folder"),
            (Doomed::Folder(_), Some(_)) => tr!(
                one: "Delete {count} query",
                other: "Delete {count} queries",
                count = count,
            ),
        };
        let confirm = Button::new("confirm", label)
            .kind(Look::Danger)
            .icon(Icon::Trash);
        let text = |text: &str| say(text, Type::Small, theme.colors.text, theme);
        let statement = match &removing.statement {
            Load::Ready(statement) => statement,
            other => {
                let body = match other {
                    Load::Failed(report) => {
                        body.child(failure("statement", report, Vec::new(), theme))
                    }
                    _ => body.child(loading(
                        "statement",
                        &tr!("Reading what this would remove"),
                        theme,
                    )),
                };
                let wait = tr!("Wait until it says what is removed.");
                return (body, confirm.disabled(wait));
            }
        };
        let said = match &removing.what {
            Doomed::Run(_) => {
                tr!("The query is no longer listed. What it read is not kept in any case.")
            }
            Doomed::History(_) => tr!(
                "The queries that were run, and the values given to them, are removed from this \
                 device. Saved queries stay."
            ),
            Doomed::Saved(_) => {
                tr!("It is removed from this device. A tab that shows it keeps what is written.")
            }
            Doomed::Folder(_) => tr!(
                "The folder goes with the saved queries in it and in the folders below it. The \
                 history stays."
            ),
        };
        let warnings = [
            ("again", statement.again_sentence()),
            ("deletes", statement.deletes_sentence()),
        ];
        let warnings = warnings
            .into_iter()
            .filter_map(|(id, said)| Some(banner(id, Status::Warning, &said?, Vec::new(), theme)));
        let body = body
            .children(warnings)
            .child(text(&said))
            .child(text(&tr!("This cannot be undone.")));
        (body, confirm)
    }

    fn saving_body(
        &self,
        saving: &Saving,
        (name, folder, filter): (
            &Entity<TextField>,
            &Entity<TextField>,
            Option<&Entity<TextField>>,
        ),
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let stacked = self.class == LayoutClass::Compact;
        let refused = saving.problem.as_ref();
        let refused = refused.filter(|(part, _)| *part == Part::Whole);
        let refused =
            refused.map(|(_, said)| banner("not-saved", Status::Danger, said, Vec::new(), theme));
        let taken = saving.taken.then(|| {
            let replace = Button::new("replace", tr!("Replace the saved query"))
                .kind(Look::Danger)
                .height(Height::Compact)
                .on_click(cx.listener(|this, _, window, cx| this.save_kept(true, window, cx)))
                .into_any_element();
            let said = tr!("Give it another name, or replace the one that is saved.");
            banner("taken", Status::Warning, &said, vec![replace], theme)
        });
        let named = !matches!(saving.what, Naming::Folder(_));
        let filed = !matches!(saving.what, Naming::Copy(_));
        let reach = saving.is_new().then(|| {
            let items = ["database", "databases", "connection", "all"].into_iter();
            let items = items
                .zip(Reach::ALL)
                .map(|(id, reach)| Item::new(id, reach.label()))
                .collect();
            let at = Reach::ALL.iter().position(|it| *it == saving.reach);
            let choice = Choice::radios("reach", tr!("Runs on"), items, at).on_choose(
                cx.processor(|this: &mut Self, at: usize, window, cx| {
                    if let Some(reach) = Reach::ALL.get(at) {
                        this.change_saving(|saving| saving.reach = *reach, window, cx);
                    }
                }),
            );
            labelled(&tr!("Runs on"), choice, stacked, theme)
        });
        let databases = (saving.is_new() && saving.reach == Reach::Databases).then(|| {
            let refused = saving.problem.as_ref();
            let refused = refused.filter(|(part, _)| *part == Part::Databases);
            let refused = refused
                .map(|(_, said)| banner("no-databases", Status::Danger, said, Vec::new(), theme));
            let picks = self.databases_of(
                &saving.databases,
                filter,
                theme,
                cx,
                |this, at, on, window, cx| {
                    this.change_saving(|saving| saving.databases.choose(at, on), window, cx);
                },
            );
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .children(refused)
                .child(picks)
        });
        let ids = saving.path_with_ids().map(|path| {
            let path = inert(&path).0;
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.xxs)
                .child(
                    Toggle::checkbox(
                        "ask-ids",
                        tr!("Ask for the document IDs in the path when it runs"),
                        saving.ask_ids,
                    )
                    .on_change(cx.processor(
                        |this: &mut Self, on: bool, window, cx| {
                            this.change_saving(|saving| saving.ask_ids = on, window, cx);
                        },
                    )),
                )
                .child(say(
                    &path,
                    Type::MonoSmall,
                    theme.colors.text_secondary,
                    theme,
                ))
        });
        let library = &self.front.firestore.library;
        let session =
            (library.session_only() && !matches!(saving.what, Naming::Folder(_))).then(|| {
                banner(
                    "session",
                    Status::Warning,
                    &session_words(),
                    Vec::new(),
                    theme,
                )
            });
        body.children(refused)
            .children(session)
            .children(named.then(|| name.clone()))
            .children(taken)
            .children(filed.then(|| folder.clone()))
            .children(reach)
            .children(databases)
            .children(ids)
    }

    fn asking_body(
        &self,
        asking: &Asking,
        controls: &[Control],
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = theme.colors;
        let view = self.front.connections.get(&asking.at.connection);
        let place = view.map(|view| {
            named(view, theme).child(say(
                asking.database(),
                Type::MonoSmall,
                c.text_secondary,
                theme,
            ))
        });
        let refused = asking
            .refusal
            .as_ref()
            .map(|said| banner("refused", Status::Danger, said, Vec::new(), theme));
        let rows = asking.answers().iter().zip(controls).enumerate();
        let rows = rows.map(|(at, (answer, control))| {
            let name = label(at, answer);
            let may_be_empty = matches!(
                answer.asks,
                Asks::Value {
                    may_be_empty: true,
                    ..
                }
            );
            let leave = may_be_empty.then(|| {
                Toggle::checkbox(
                    ("leave-out", at),
                    tr!("Leave its condition out"),
                    answer.leave_out,
                )
                .on_change(cx.processor(
                    move |this: &mut Self, on: bool, window, cx| {
                        if let Some(asking) = &mut this.front.firestore.asking {
                            asking.leave_out(at, on);
                        }
                        this.settle(window, cx);
                    },
                ))
            });
            // What is typed and cannot be read is said by its control.
            let problem = answer
                .problem
                .as_ref()
                .filter(|_| matches!(control, Control::Value(_)) && answer.is_empty());
            let problem =
                problem.map(|said| say(said, Type::Caption, c.danger, theme).into_any_element());
            div()
                .id(("answer", at))
                .semantics(Role::Group, name.clone(), States::default())
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.xs)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(theme.space.s)
                        .child(say(&name, Type::Mono, c.text, theme))
                        .child(say(&hint(answer), Type::Caption, c.text_secondary, theme)),
                )
                .children((!answer.leave_out).then(|| control.draw()))
                .children(problem)
                .children(leave)
        });
        let rows: Vec<_> = rows.collect();
        body.children(place).children(refused).children(rows)
    }
}
