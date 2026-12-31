//! What stands in the dialogs that Settings opens: a change that must be confirmed, a reset,
//! clearing, erasing, a settings file, and the passphrase.

use firecraft_engine::Invoker;
use firecraft_engine::commands::data::DataFamily;
use firecraft_engine::commands::settings::{Choice as Pick, ConnectionImport};
use firecraft_engine::connections::view::Shown as Outside;
use firecraft_engine::settings::SettingChange;
use firecraft_i18n::tr;
use firecraft_ui_core::app::confirming::{Statement as Changes, change_words};
use firecraft_ui_core::app::connections::some_of;
use firecraft_ui_core::app::data::{
    Statement, clear_action, copy_goes_too, erase_removes, family_clears, import_deletes,
    import_leaves_out, import_skips, unconfirmed,
};
use firecraft_ui_core::app::front::capturing::{
    Already, Capturing, follows, import_leaves, kept_now,
};
use firecraft_ui_core::app::front::data::{Asking, Exporting, Review};
use firecraft_ui_core::app::front::settings::{Scope, reset_words};
use firecraft_ui_core::app::front::vault::{Deed, Vault};
use firecraft_ui_core::app::importing::{
    Names, choice_words, confirmation_words, copy_name, difference_lines, environment_of,
    method_words, needs_words, not_replaced, unusable_words,
};
use firecraft_ui_core::app::kept::setting_of;
use firecraft_ui_core::app::settings::Setting;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::app::{emulators, vault};
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Entity, Stateful, Window, div};

use crate::app::AppView;
use crate::app::firestore::library::filing::File;
use crate::app::home::guarded;
use crate::app::parts::{banner, environment_tag, failure, id_of, line, loading, say, titled};
use crate::components::Use;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::components::field::{Breaks, TextField};
use crate::components::tag::{Tag, Tone};
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

/// The fields of the passphrase's question; those it does not need are not there.
pub(in crate::app) struct Passphrase {
    pub current: Option<Entity<TextField>>,
    pub new: Option<[Entity<TextField>; 2]>,
    /// How many attempts had failed when the fields were last cleared.
    pub failures: u64,
}

impl Passphrase {
    pub(in crate::app) fn new(
        deed: Deed,
        failures: u64,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Self {
        Self {
            current: (deed != Deed::Set)
                .then(|| secret_field(tr!("Current passphrase"), window, cx)),
            new: (deed != Deed::Remove).then(|| {
                [
                    secret_field(tr!("New passphrase"), window, cx),
                    secret_field(tr!("New passphrase again"), window, cx),
                ]
            }),
            failures,
        }
    }

    pub(in crate::app) fn all(&self) -> impl Iterator<Item = &Entity<TextField>> {
        self.current.iter().chain(self.new.iter().flatten())
    }
}

impl Passphrase {
    /// Takes what is typed out of the fields and gives it to the engine; or says what is wrong
    /// with it before anything is derived.
    pub(in crate::app) fn send(
        &self,
        deed: Deed,
        flow: &mut Vault,
        engine: &Invoker,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        if flow.is_working() || !flow.can_confirm(deed) {
            return;
        }
        if let Some(blank) = self.all().find(|field| field.read(cx).is_blank()).cloned() {
            blank.update(cx, |blank, cx| blank.focus(window, cx));
            return;
        }
        if let Some([new, again]) = &self.new {
            let short = new.read(cx).value().chars().count() < vault::LEAST;
            let differ = new.read(cx).value() != again.read(cx).value();
            let problems = [
                (new, short.then(vault::too_short)),
                (again, differ.then(|| tr!("The two are not the same."))),
            ];
            for (field, problem) in &problems {
                let problem = problem.clone().map(Into::into);
                field.update(cx, |field, cx| field.set_error(problem, cx));
            }
            if let Some((wrong, _)) = problems.iter().find(|(_, problem)| problem.is_some()) {
                wrong.update(cx, |wrong, cx| wrong.focus(window, cx));
                return;
            }
        }
        let mut take =
            |field: &Entity<TextField>| field.update(cx, |field, cx| field.take_secret(cx));
        let current = self.current.as_ref().map(&mut take);
        let new = self.new.as_ref().map(|[new, again]| {
            // The second was only there to compare.
            let _ = take(again);
            take(new)
        });
        match (deed, current, new) {
            (Deed::Set, _, Some(new)) => flow.set(engine, &new),
            (Deed::Change, Some(current), Some(new)) => flow.change(engine, &current, &new),
            (Deed::Remove, Some(current), _) => flow.remove(engine, &current),
            _ => {}
        }
    }

    /// Empties the fields after a failed attempt, and keeps them from being used during one.
    pub(in crate::app) fn sync(&mut self, failures: u64, working: bool, cx: &mut Context<AppView>) {
        let failed = failures != self.failures;
        self.failures = failures;
        for field in self.all() {
            field.update(cx, |field, cx| {
                if failed {
                    let _ = field.take_secret(cx);
                }
                field.set_usable(in_use(working), cx);
            });
        }
    }
}

/// Whether a passphrase can be typed now.
pub(in crate::app) fn in_use(working: bool) -> Use {
    if working {
        Use::Disabled(tr!("Wait until the passphrase was tried.").into())
    } else {
        Use::Ready
    }
}

/// A field that draws dots, and can show what is typed while the button is used.
pub(in crate::app) fn secret_field(
    label: String,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Entity<TextField> {
    let reveal = (tr!("Show the passphrase"), tr!("Hide the passphrase"));
    cx.new(|cx| {
        TextField::new(label, Breaks::Kept, window, cx)
            .masked(Some((reveal.0.into(), reveal.1.into())))
    })
}

fn main(label: String) -> Button {
    Button::new("confirm", label).kind(Look::Primary)
}

fn danger(label: String) -> Button {
    Button::new("confirm", label).kind(Look::Danger)
}

/// The changes that weaken a protection, each with its old and new value, and what they delete.
fn weakening(statement: &Changes, theme: &Theme) -> Vec<AnyElement> {
    if statement.is_empty() {
        return Vec::new();
    }
    let c = theme.colors;
    let intro = tr!("This makes FireCraft less safe, or changes what it keeps on this device:");
    std::iter::once(say(&intro, Type::Small, c.text, theme).into_any_element())
        .chain(
            statement
                .lines()
                .iter()
                .map(|change| say(change, Type::Button, c.text, theme).into_any_element()),
        )
        .chain(statement.deletes().map(|deletes| {
            banner("deletes", Status::Warning, &deletes, Vec::new(), theme).into_any_element()
        }))
        .collect()
}

/// Whether `change` turns off that what a change replaces is kept.
fn turns_off_capture(change: &SettingChange) -> bool {
    setting_of(change.key) == Some(Setting::Capture) && change.to.as_bool() == Some(false)
}

impl AppView {
    pub(in crate::app) fn change_body(
        &self,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let statement = self.front.settings.asked().unwrap_or_default();
        let confirm = main(tr!(
            one: "Change setting",
            other: "Change {count} settings",
            count = statement.changes.len(),
        ));
        let body = body.children(weakening(&statement, theme));
        if !self.front.settings.asks_to_keep_none() {
            return (body, confirm);
        }
        let (capturing, data) = (&self.front.capturing, &self.front.data);
        let confirm = if capturing.removes(data) {
            danger(tr!("Change and delete")).icon(Icon::Trash)
        } else {
            confirm
        };
        let blocked = capturing.blocked(data);
        (
            self.keeping_none(body, theme, cx),
            guarded(confirm, blocked.as_deref()),
        )
    }

    /// What turning off the undo snapshots means, and what becomes of those kept (JOB-136).
    fn keeping_none(&self, body: Div, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let (capturing, data) = (&self.front.capturing, &self.front.data);
        let text = |text: &str| say(text, Type::Small, theme.colors.text, theme);
        let body = body
            .child(text(&follows(data)))
            .children(kept_now(data).map(|kept| text(&kept)));
        if !Capturing::chooses(data) {
            return body;
        }
        let items = Already::ALL
            .into_iter()
            .enumerate()
            .map(|(at, already)| Item::new(at.to_string(), already.name()))
            .collect();
        let chosen = capturing.chosen();
        let place = chosen.and_then(|chosen| Already::ALL.iter().position(|one| *one == chosen));
        let choice = Choice::radios("already", tr!("What is kept already"), items, place)
            .on_choose(cx.processor(|this: &mut Self, at: usize, _, cx| {
                if let Some(already) = Already::ALL.get(at) {
                    this.front.capturing.choose(*already);
                }
                cx.notify();
            }));
        let body = body
            .child(choice)
            .children(chosen.map(|chosen| text(&chosen.says(data))));
        match capturing.deletes().filter(|_| capturing.removes(data)) {
            Some(Load::Ready(statement)) if statement.deletes_copy => {
                body.child(text(&copy_goes_too()))
            }
            // What it says already gives the reason where they are not read.
            Some(Load::Failed(report)) if data.not_read(DataFamily::UndoSnapshots).is_none() => {
                body.child(failure("statement", report, Vec::new(), theme))
            }
            _ => body,
        }
    }

    pub(in crate::app) fn reset_body(
        &self,
        scope: Scope,
        body: Div,
        theme: &Theme,
    ) -> (Div, Button) {
        let resetting = &self.front.resetting;
        let statement = resetting.statement(&self.front.settings);
        let failed = resetting
            .failed()
            .map(|report| failure("statement", report, Vec::new(), theme));
        let (_, says) = reset_words(
            scope,
            statement.deletes().is_some(),
            self.front.settings.keeps(),
        );
        (
            body.child(say(&says, Type::Small, theme.colors.text, theme))
                .children(weakening(&statement, theme))
                .children(failed),
            guarded(main(tr!("Reset settings")), resetting.blocked().as_deref()),
        )
    }

    /// What is common to clearing and erasing: reading what it removes, or why that failed.
    fn removal<T>(asking: Option<&Asking<T>>, body: Div, theme: &Theme) -> Result<Statement, Div> {
        match asking.map(|asking| &asking.statement) {
            Some(Load::Ready(statement)) => Ok(statement.clone()),
            Some(Load::Failed(report)) => {
                Err(body.child(failure("statement", report, Vec::new(), theme)))
            }
            _ => Err(body.child(loading(
                "statement",
                &tr!("Reading what this would remove"),
                theme,
            ))),
        }
    }

    fn sign_ins(
        &self,
        statement: &Statement,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(sentence) = statement.sign_ins_sentence() else {
            return Vec::new();
        };
        std::iter::once(say(&sentence, Type::Small, theme.colors.text, theme).into_any_element())
            .chain(
                statement
                    .revoke_at
                    .as_deref()
                    .map(|page| self.page(page, theme, cx)),
            )
            .collect()
    }

    pub(in crate::app) fn clear_body(
        &self,
        family: DataFamily,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let text = |text: &str| say(text, Type::Small, theme.colors.text, theme);
        let confirm = danger(clear_action(family)).icon(Icon::Trash);
        let asking = self.front.data.clear.as_ref().map(|(_, asking)| asking);
        match Self::removal(asking, body, theme) {
            Err(body) => {
                let why = unconfirmed(asking.map(|asking| &asking.statement));
                (body, confirm.disabled(why))
            }
            Ok(statement) => {
                let copy = statement.deletes_copy && family != DataFamily::PremigrationCopy;
                (
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(theme.space.m)
                        .children(statement.again_sentence().map(|again| {
                            banner("again", Status::Warning, &again, Vec::new(), theme)
                        }))
                        .child(text(&family_clears(family)))
                        .children(statement.deletes_sentence().map(|deletes| {
                            banner("deletes", Status::Warning, &deletes, Vec::new(), theme)
                        }))
                        .children(copy.then(|| text(&copy_goes_too())))
                        .children(self.sign_ins(&statement, theme, cx))
                        .child(text(&tr!("This cannot be undone."))),
                    confirm,
                )
            }
        }
    }

    pub(in crate::app) fn erase_body(
        &self,
        typed: &Entity<TextField>,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let confirm = danger(tr!("Erase all data")).icon(Icon::Trash);
        match Self::removal(self.front.data.erase.as_ref(), body, theme) {
            // The field is there from the start: it has the focus.
            Err(body) => (
                body.child(typed.clone()),
                confirm.disabled(tr!("Wait until it says what is removed.")),
            ),
            Ok(statement) => {
                let word = statement.confirm.as_str();
                let missing = (typed.read(cx).value().trim() != word)
                    .then(|| tr!("Type {word} first.", word = word));
                let says = say(&erase_removes(), Type::Small, theme.colors.text, theme);
                (
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(theme.space.m)
                        .child(says)
                        .children(self.sign_ins(&statement, theme, cx))
                        .child(typed.clone()),
                    guarded(confirm, missing.as_deref()),
                )
            }
        }
    }

    // ----- a settings file ------------------------------------------------------------------

    fn review(&mut self, change: impl FnOnce(&mut Review), cx: &mut Context<Self>) {
        self.front.change_review(change);
        cx.notify();
    }

    pub(in crate::app) fn import_body(
        &self,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let Some(review) = &self.front.data.review else {
            return (body, main(String::new()));
        };
        let blocked = review.blocked();
        let confirm = main(tr!(
            one: "Import {count} change",
            other: "Import {count} changes",
            count = review.changes(),
        ));
        let intro =
            tr!("Nothing changes until you import. Imported settings replace the ones you have.");
        let body = body
            .gap(theme.space.l)
            .child(say(&intro, Type::Small, theme.colors.text, theme))
            .child(self.import_settings(review, theme, cx))
            .children(self.import_connections(review, theme, cx))
            .children(self.import_queries(review, theme, cx))
            // Why it waits is said in words too, not only on the button, and once.
            .children(
                blocked
                    .as_deref()
                    .filter(|why| {
                        !review.output.changes.is_empty()
                            || *why != tr!("The file changes no setting.")
                    })
                    .map(|why| say(why, Type::Small, theme.colors.text_secondary, theme)),
            );
        let confirm = if self.front.data.is_renewing() {
            confirm.usable(Use::Busy)
        } else {
            guarded(confirm, blocked.as_deref())
        };
        (body, confirm)
    }

    /// What is chosen of the settings file that is to be written (LOC-040).
    pub(in crate::app) fn export_settings_body(
        &self,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let asked = self.front.data.export.unwrap_or_default();
        let choose = |id: &'static str,
                      label: String,
                      on: bool,
                      set: fn(&mut Exporting, bool),
                      cx: &mut Context<Self>| {
            Toggle::checkbox(id, label, on).on_change(cx.processor(
                move |this: &mut Self, on: bool, _, cx| {
                    if let Some(asked) = &mut this.front.data.export {
                        set(asked, on);
                    }
                    cx.notify();
                },
            ))
        };
        let settings = choose(
            "export-settings",
            tr!("Settings"),
            asked.settings,
            |asked, on| asked.settings = on,
            cx,
        );
        let connections = if self.front.connections.is_whole() {
            tr!(
                one: "{count} connection, without its credential",
                other: "{count} connections, without their credentials",
                count = self.front.connections.listed().len()
            )
        } else {
            tr!("The connections that can be read, without their credentials")
        };
        let connections = choose(
            "export-connections",
            connections,
            asked.connections,
            |asked, on| asked.connections = on,
            cx,
        );
        let queries = choose(
            "export-queries",
            tr!("Saved queries"),
            asked.queries,
            |asked, on| asked.queries = on,
            cx,
        );
        let holds = tr!(
            "Saved queries may hold values from your data, such as what a condition compares \
             with. The file is not encrypted: whoever can open it can read them."
        );
        let holds = if asked.queries {
            banner("export-warns", Status::Warning, &holds, Vec::new(), theme).into_any_element()
        } else {
            say(&holds, Type::Small, theme.colors.text_secondary, theme).into_any_element()
        };
        let names = tr!(
            "The settings hold the names of the fields, or the text of the template, that closed \
             records show in every tree."
        );
        let names = say(&names, Type::Small, theme.colors.text_secondary, theme);
        let confirm = main(tr!("Choose the file…"));
        (
            body.child(settings)
                .child(names)
                .child(connections)
                .child(queries)
                .child(holds),
            guarded(confirm, asked.refusal().as_deref()),
        )
    }

    /// The saved queries of the file, what becomes of each, and what is asked about them (FS-058).
    fn import_queries(
        &self,
        review: &Review,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let picks = review.query_picks.as_ref()?;
        let label = tr!(
            one: "Saved queries: {count} in the file",
            other: "Saved queries: {count} in the file",
            count = picks.review.total,
        );
        let section = Toggle::checkbox("import-queries", label, review.queries).on_change(
            cx.processor(|this: &mut Self, on: bool, _, cx| {
                this.review(|review| review.queries = on, cx);
            }),
        );
        let parts = if review.queries && picks.review.total > 0 {
            self.queries_of_file(File::Settings, picks, theme, cx)
        } else {
            Vec::new()
        };
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.m)
                .child(line(theme))
                .child(section)
                .children(parts),
        )
    }

    fn import_settings(&self, review: &Review, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let section = Toggle::checkbox("import-settings", tr!("Settings"), review.settings)
            .on_change(cx.processor(|this: &mut Self, on: bool, _, cx| {
                this.review(|review| review.settings = on, cx);
            }));
        let none = review
            .output
            .changes
            .is_empty()
            .then(|| tr!("The file changes no setting."));
        let changes = review.output.changes.iter().map(|change| {
            let (label, from, to) = change_words(change);
            let key = change.key;
            let words = tr!(
                "{setting}: {from} to {to}",
                setting = label.as_str(),
                from = from,
                to = to
            );
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.xs)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(theme.space.s)
                        .child(say(&words, Type::Small, c.text, theme))
                        .children(change.weakens.then(|| {
                            Tag::new(id_of("less-safe", key), tr!("Less safe"))
                                .tone(Tone::Warning)
                                .icon(Icon::TriangleAlert)
                        })),
                )
                .children(
                    turns_off_capture(change)
                        .then(|| import_leaves(&self.front.data))
                        .map(|leaves| say(&leaves, Type::Small, c.text_secondary, theme)),
                )
                .children(change.weakens.then(|| {
                    let apply = Toggle::checkbox(
                        id_of("weaken", key),
                        tr!("Apply this change to {setting}", setting = label.as_str()),
                        review.turned_on.contains(&key),
                    )
                    .on_change(cx.processor(
                        move |this: &mut Self, on: bool, _, cx| {
                            this.review(
                                |review| {
                                    review.turned_on.retain(|other| *other != key);
                                    if on {
                                        review.turned_on.push(key);
                                    }
                                },
                                cx,
                            );
                        },
                    ));
                    // As wide as the dialog, so that a long name wraps in a narrow window.
                    div().w_full().child(apply)
                }))
        });
        let mut left_out = import_leaves_out(&review.output);
        if !review.output.skipped_sections.is_empty() {
            left_out.push(format!(
                "{} {}",
                import_skips(),
                review.output.skipped_sections.join(", ")
            ));
        }
        let deletes = if review.settings {
            import_deletes(&review.output)
        } else {
            Vec::new()
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.s)
            .child(section)
            .children(deletes.iter().enumerate().map(|(at, text)| {
                let id = id_of("import-deletes", &at.to_string());
                banner(id, Status::Warning, text, Vec::new(), theme)
            }))
            .children(none.map(|none| say(&none, Type::Small, c.text_secondary, theme)))
            .children(changes)
            .children(
                left_out
                    .iter()
                    .map(|text| say(text, Type::Small, c.text_secondary, theme)),
            )
    }

    fn import_connections(
        &self,
        review: &Review,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let connections = &review.output.connections;
        if connections.is_empty() {
            return None;
        }
        let label = tr!(
            one: "Connections: {count} in the file",
            other: "Connections: {count} in the file",
            count = connections.len(),
        );
        let section = Toggle::checkbox("import-connections", label, review.connections).on_change(
            cx.processor(|this: &mut Self, on: bool, _, cx| {
                this.review(|review| review.connections = on, cx);
            }),
        );
        let note =
            tr!("Connections come without their credentials. Choose what to do with each one.");
        let listed: Vec<Stateful<Div>> = if review.connections {
            connections
                .iter()
                .map(|one| {
                    // Two connections can say the same.
                    div()
                        .id(id_of("import-one", &one.id))
                        .w_full()
                        .child(self.import_one(review, one, theme, cx))
                })
                .collect()
        } else {
            Vec::new()
        };
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.m)
                .child(line(theme))
                .child(section)
                .when(review.connections, |el| {
                    el.child(say(&note, Type::Small, theme.colors.text_secondary, theme))
                })
                .children(listed),
        )
    }

    /// One connection of the file, the choices it takes, and what the choice made does.
    fn import_one(
        &self,
        review: &Review,
        one: &ConnectionImport,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = theme.colors;
        let name = one.name.shown.as_str();
        let note = |text: &str| say(text, Type::Small, c.text, theme);
        let quiet = |text: &str| say(text, Type::Small, c.text_secondary, theme);
        let chosen = review.picks.chosen(&one.id);
        let shown = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.xs)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.s)
                    .child(say(name, Type::Button, c.text, theme))
                    .child(environment_tag(environment_of(one.environment))),
            )
            .child(quiet(&tr!(
                "Project {project}, {method}",
                project = Outside::of(&one.project_id).shown,
                method = method_words(one.method)
            )))
            .children(one.saved_name.as_ref().map(|saved| {
                quiet(&tr!(
                    "Already saved here, as {name}.",
                    name = saved.shown.as_str()
                ))
            }))
            // The addresses it would bring in, before anything is chosen (CON-035).
            .when(one.saved_name.is_none() || chosen == Some(Pick::Copy), |el| {
                let warning = emulators::named_warning(&one.emulators)
                    .filter(|_| one.unusable.is_none())
                    .map(|text| {
                        let id = id_of("not-encrypted", &one.id);
                        banner(id, Status::Warning, &text, Vec::new(), theme)
                    });
                el.children(warning).children(
                    emulators::named_lines(&one.emulators)
                        .iter()
                        .map(|text| quiet(text)),
                )
            });
        if let Some(code) = &one.unusable {
            return shown.child(note(&unusable_words(code)));
        }
        let offered = one.offered.clone();
        let at = chosen.and_then(|chosen| offered.iter().position(|one| *one == chosen));
        let items = offered
            .iter()
            .enumerate()
            .map(|(at, choice)| Item::new(at.to_string(), choice_words(*choice)))
            .collect();
        let id = one.id.clone();
        let choice = Choice::radios(
            id_of("import-choice", &one.id),
            tr!("What to do with {name}", name = name),
            items,
            at,
        )
        .on_choose(cx.processor(move |this: &mut Self, at: usize, _, cx| {
            if let Some(choice) = offered.get(at).copied() {
                this.review(|review| review.picks.choose(&id, choice), cx);
            }
        }));
        let shown = shown
            .children(not_replaced(one).map(|why| note(&why)))
            .child(choice);
        match chosen {
            Some(Pick::Add) => shown.child(note(&needs_words(one.method))),
            Some(Pick::Copy) => shown
                .child(note(&tr!(
                    "The copy gets a new ID and the name {name}.",
                    name = Outside::of(&copy_name(one)).shown
                )))
                .child(note(&needs_words(one.method))),
            Some(Pick::Replace) => shown.children(self.import_differences(review, one, theme, cx)),
            Some(Pick::Skip) | None => shown,
        }
    }

    /// The names that a line has no room for, as far as the user had them shown, and the button that
    /// shows more of them (SEC-065).
    fn import_names(
        review: &Review,
        names: &Names,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ink = theme.colors.text_secondary;
        let listed = names.first(review.picks.listed(names));
        let listed = listed.map(|name| say(&name, Type::Small, ink, theme));
        let (key, count) = (names.key.clone(), names.count());
        let more = Button::new("more", review.picks.list_name(names))
            .shown(review.picks.list_words(names))
            .kind(Look::Quiet)
            .height(Height::Compact)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.review(|review| review.picks.list_more(&key, count), cx);
            }));
        div()
            .id(id_of("import-names", &names.key))
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .children(listed)
            .child(more)
            .into_any_element()
    }

    /// What a replace changes, with a box under each change that is confirmed on its own.
    fn import_differences(
        &self,
        review: &Review,
        one: &ConnectionImport,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = theme.colors;
        let confirm = |key: &String, label: String| {
            let id = id_of("import-confirm", key);
            let on = review.picks.is_confirmed(key);
            let key = key.clone();
            Toggle::checkbox(id, label, on)
                .on_change(cx.processor(move |this: &mut Self, on: bool, _, cx| {
                    this.review(|review| review.picks.confirm(&key, on), cx);
                }))
                .into_any_element()
        };
        let mut rows = Vec::new();
        if one.differences.is_empty() {
            let same = tr!("The saved connection already has the file's values.");
            rows.push(say(&same, Type::Small, c.text, theme).into_any_element());
        }
        for difference in &one.differences {
            for line in difference_lines(&one.id, &one.name.shown, difference) {
                rows.push(say(&line.words, Type::Small, c.text, theme).into_any_element());
                if let Some(names) = line.names {
                    rows.push(Self::import_names(review, &names, theme, cx));
                }
            }
            if let Some(key) = &difference.confirm {
                rows.push(confirm(key, confirmation_words(difference)));
            }
        }
        if let Some(key) = &one.drops_credential {
            rows.push(confirm(
                key,
                tr!(
                    "Drop its link to its credential: the method, project or account changes, so \
                     it asks for its credential again. The credential stays saved."
                ),
            ));
        }
        rows
    }

    // ----- the passphrase -------------------------------------------------------------------

    pub(in crate::app) fn passphrase_words(deed: Deed) -> (String, String, Tone) {
        match deed {
            Deed::Set => (tr!("Set a passphrase"), vault::no_recovery(), Tone::Neutral),
            Deed::Change => (
                tr!("Change the passphrase"),
                vault::no_recovery(),
                Tone::Neutral,
            ),
            Deed::Remove => (
                tr!("Remove the passphrase?"),
                tr!(
                    "What is saved in this browser is then no longer protected by it, and no \
                     credential stays saved."
                ),
                Tone::Danger,
            ),
        }
    }

    pub(in crate::app) fn passphrase_body(
        &self,
        deed: Deed,
        fields: &Passphrase,
        body: Div,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> (Div, Button) {
        let flow = &self.front.vault;
        let c = theme.colors;
        let working = flow.is_working();
        let blank = fields.all().any(|field| field.read(cx).is_blank());
        let confirm = match deed {
            Deed::Set => main(tr!("Set passphrase")),
            Deed::Change => main(tr!("Change passphrase")),
            Deed::Remove => danger(tr!("Remove passphrase")),
        };
        let confirm = if working {
            confirm.usable(Use::Busy)
        } else {
            let unread = !flow.can_confirm(deed);
            let reason = if unread {
                Some(tr!("Wait until it says what is removed."))
            } else {
                blank.then(|| tr!("Fill in every field first."))
            };
            guarded(confirm, reason.as_deref())
        };
        let unread = (deed == Deed::Remove)
            .then(|| match flow.status() {
                Some(Load::Ready(_)) => None,
                Some(Load::Failed(report)) => {
                    Some(failure("credentials", report, Vec::new(), theme).into_any_element())
                }
                _ => {
                    let text = tr!("Reading what this would remove");
                    Some(loading("credentials", &text, theme).into_any_element())
                }
            })
            .flatten();
        let lost = (deed == Deed::Remove)
            .then(|| flow.status().and_then(Load::ready))
            .flatten()
            .map(|status| {
                let saved = status.saved_credentials.iter();
                let names: Vec<String> = saved.map(|saved| saved.name.shown.clone()).collect();
                let any = !names.is_empty();
                let all = some_of(&names);
                let none = tr!("No connection has a credential saved in this browser.");
                let unnamed = vault::unnamed(status.unnamed_credentials);
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.s)
                    .map(|el| {
                        if any {
                            el.child(titled(
                                &tr!("Their credentials are deleted"),
                                div().child(say(&all, Type::Small, c.text, theme)),
                                theme,
                            ))
                        } else {
                            el.child(say(&none, Type::Small, c.text, theme))
                        }
                    })
                    .children(unnamed.map(|text| say(&text, Type::Small, c.text, theme)))
            });
        let body = body
            .children(
                flow.problem
                    .as_ref()
                    .map(|problem| failure("problem", problem, Vec::new(), theme)),
            )
            .children(unread)
            .children(lost)
            .children(fields.all().cloned())
            .when(working, |el| {
                let text = tr!("Working out the key. This takes a few seconds.");
                el.child(loading("deriving", &text, theme))
            });
        (body, confirm)
    }
}
