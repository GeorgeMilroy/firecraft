//! The question before the saved queries of a file are brought in (FS-058): what is new, what is
//! saved here already and what becomes of it, and which connection is meant where several could
//! be.

use firecraft_engine::commands::query_files::{Ambiguous, Existing, ImportedQuery};
use firecraft_engine::commands::saved_queries::KeepDatabase;
use firecraft_engine::commands::settings::Choice as Pick;
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::filing::bringing::{QueryPicks, unresolved_words};
use firecraft_ui_core::app::front::firestore::filing::queries::Importing;
use firecraft_ui_core::app::front::firestore::library::{Exported, LibraryDeed, session_words};
use firecraft_ui_core::app::importing::choice_words;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::dates::number;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Context, Div, ElementId, Role, Stateful, Window, div};

use super::super::super::AppView;
use super::super::super::offers::{Deed, Offer};
use super::super::super::parts::{banner, id_of, say, titled};
use super::super::tab::read;
use crate::components::Use;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

const WAYS: [Existing; 3] = [Existing::Skip, Existing::Replace, Existing::Copy];

fn way_words(way: Existing) -> String {
    match way {
        Existing::Skip => choice_words(Pick::Skip),
        Existing::Replace => choice_words(Pick::Replace),
        Existing::Copy => choice_words(Pick::Copy),
    }
}

/// The file whose saved queries the user is asked about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum File {
    /// One of saved queries.
    Queries,
    /// A settings file, with its other sections.
    Settings,
}

impl AppView {
    /// The saved queries to a file, those of `folder` or all of them, and from one.
    pub(in crate::app) fn queries_file_offers(&self, folder: Option<&str>) -> Vec<Offer> {
        let library = &self.front.firestore.library;
        let none = library
            .saved()
            .and_then(|saved| saved.ready())
            .is_none_or(|saved| saved.queries.is_empty());
        let no_files = self.front.files.is_none();
        let no_files = || no_files.then(|| tr!("Files cannot be chosen here."));
        let label = match folder {
            Some(_) => tr!("Export the folder to a file…"),
            None => tr!("Export the saved queries to a file…"),
        };
        let which = folder.map_or(Exported::All, |folder| Exported::Folder(folder.to_owned()));
        let to = LibraryDeed::SaveToFile(which);
        let to = Deed::new(
            label,
            Some(Icon::FileText),
            vec![read(Reading::Library(to))],
        )
        .unless(none.then(|| tr!("There is no saved query.")))
        .unless(no_files());
        let from = Deed::new(
            tr!("Import saved queries from a file…"),
            None,
            vec![read(Reading::Library(LibraryDeed::OpenFromFile))],
        )
        .unless(no_files());
        let mut offers = vec![to.into()];
        if folder.is_none() {
            offers.push(from.into());
        }
        offers
    }

    pub(super) fn importing_words(importing: Option<&Importing>) -> (String, String) {
        let Some(importing) = importing else {
            return Default::default();
        };
        let title = tr!(
            one: "Import {count} saved query from {name}?",
            other: "Import {count} saved queries from {name}?",
            count = importing.picks.review.total,
            name = importing.name.as_str()
        );
        let text = tr!("Nothing is run, and nothing is changed before you import them.");
        (title, text)
    }

    pub(super) fn importing_body(
        &self,
        importing: &Importing,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let c = theme.colors;
        let picks = &importing.picks;
        let others = (!importing.others.is_empty()).then(|| {
            let said = tr!(
                "The file holds more, which is not brought in here: {list}.",
                list = importing.others.join(", ")
            );
            say(&said, Type::Caption, c.text_secondary, theme)
        });
        let body = body
            .children(self.queries_of_file(File::Queries, picks, theme, cx))
            .children(others);
        let confirm = Button::new("confirm", tr!("Import")).kind(Look::Primary);
        let confirm = if importing.is_busy() {
            confirm.usable(Use::Busy)
        } else if let Some(refusal) = picks.refusal() {
            confirm.disabled(refusal)
        } else {
            confirm
        };
        (body, confirm)
    }

    /// Changes what is chosen for the saved queries of `file`.
    fn pick_queries(
        &mut self,
        file: File,
        how: impl FnOnce(&mut QueryPicks),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match file {
            File::Queries => self.front.change_import(how),
            File::Settings => self.front.change_review(|review| {
                if let Some(picks) = &mut review.query_picks {
                    how(picks);
                }
            }),
        }
        self.settle(window, cx);
    }

    /// The saved queries of a file, what becomes of each, and what the user is asked about them.
    pub(in crate::app) fn queries_of_file(
        &self,
        file: File,
        picks: &QueryPicks,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = theme.colors;
        let review = &picks.review;
        let quiet = |text: &str| say(text, Type::Caption, c.text_secondary, theme);
        let mut parts: Vec<AnyElement> = Vec::new();
        if review.session_only {
            let said = session_words();
            let said = banner("session", Status::Warning, &said, Vec::new(), theme);
            parts.push(said.into_any_element());
        }
        if review.existing > 1 {
            parts.push(Self::choice_for_all(file, picks, theme, cx).into_any_element());
        }
        let listed: Vec<Stateful<Div>> = picks
            .listed()
            .map(|query| Self::query_of_file(file, picks, query, theme, cx))
            .collect();
        let list = div()
            .id("imported-queries")
            .semantics(Role::Group, tr!("Saved queries"), States::default())
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .children(listed);
        parts.push(
            titled(&tr!("Saved queries"), div().w_full().child(list), theme).into_any_element(),
        );
        parts
            .extend(Self::pages_of_file(file, picks, theme, cx).map(IntoElement::into_any_element));
        if review.renamed > 0 {
            let said = tr!(
                one: "{count} name is taken here and gets a number, as the list says.",
                other: "{count} names are taken here and get a number, as the list says.",
                count = review.renamed
            );
            parts.push(quiet(&said).into_any_element());
        }
        if picks.replaces() > 0 {
            let said = tr!(
                one: "The query that is replaced cannot be brought back.",
                other: "The {count} queries that are replaced cannot be brought back.",
                count = picks.replaces()
            );
            let said = banner("replaces", Status::Warning, &said, Vec::new(), theme);
            parts.push(said.into_any_element());
        }
        if review.differing > 0 {
            parts.push(Self::choice_of_database(file, picks, theme, cx).into_any_element());
        }
        parts.extend(picks.asked().map(|(at, of)| {
            self.unsure_choice(file, picks, at, of, theme, cx)
                .into_any_element()
        }));
        let (shown, more) = picks.asked_shown();
        let all = review.ambiguous.len();
        let turns = Self::pager(
            ("connections-before".into(), tr!("Previous connections")),
            ("connections-after".into(), tr!("Next connections")),
            (shown, all, more),
            move |on| Box::new(move |picks| picks.turn_asked(on)),
            file,
            theme,
            cx,
        );
        parts.extend(turns.map(IntoElement::into_any_element));
        let unresolved = unresolved_words(review).into_iter().enumerate();
        parts.extend(unresolved.map(|(at, said)| {
            let id = ("unresolved", at);
            banner(id, Status::Info, &said, Vec::new(), theme).into_any_element()
        }));
        parts
    }

    /// One query of the file: what is here of it, and what becomes of it.
    fn query_of_file(
        file: File,
        picks: &QueryPicks,
        query: &ImportedQuery,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let quiet = |text: &str| say(text, Type::Caption, c.text_secondary, theme);
        let own = inert(&query.name).0;
        let name = if query.folder.is_empty() {
            own.clone()
        } else {
            format!("{}/{own}", inert(&query.folder).0)
        };
        let known = query.saved_as.as_ref().map(|saved| {
            if *saved == query.name {
                tr!("Saved here already")
            } else {
                tr!("Saved here already as {name}", name = inert(saved).0)
            }
        });
        let new_name = query.new_name.as_ref().map(|name| inert(name).0);
        let becomes = match (&known, new_name) {
            (None, None) => Some(tr!("Is added")),
            (None, Some(name)) => Some(tr!(
                "Is added as {name}, because its name is taken",
                name = name
            )),
            (Some(_), name) => {
                name.map(|name| tr!("Its name is taken: it comes in as {name}", name = name))
            }
        };
        let elsewhere = (query.project_changed > 0).then(|| {
            tr!(
                one: "{count} database it is saved for is of a connection that is another \
                      project's here",
                other: "{count} databases it is saved for are of connections that are another \
                        project's here",
                count = query.project_changed
            )
        });
        let moved = query
            .other_project
            .then(|| tr!("The connection it is saved for is of another project here"));
        let two = query.databases.as_ref().map(|two| {
            tr!(
                "Saved for the database {scope}, while the query names {query}",
                scope = inert(&two.scope).0,
                query = inert(&two.query).0
            )
        });
        let choice = known.is_some().then(|| {
            let items = WAYS.iter().enumerate();
            let items = items
                .map(|(at, way)| Item::new(at.to_string(), way_words(*way)))
                .collect();
            let chosen = picks.chosen(&query.id);
            let at = WAYS.iter().position(|it| Some(*it) == chosen);
            let id = query.id.clone();
            Choice::radios(
                id_of("query-choice", &query.id),
                tr!("What to do with {name}", name = own),
                items,
                at,
            )
            .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                if let Some(way) = WAYS.get(at) {
                    this.pick_queries(file, |picks| picks.choose(&id, *way), window, cx);
                }
            }))
        });
        let said = [known, becomes, moved, elsewhere, two];
        div()
            // Two of them may say the same.
            .id(id_of("imported-query", &query.id))
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .child(say(&name, Type::Small, c.text, theme))
            .children(said.into_iter().flatten().map(|said| quiet(&said)))
            .children(choice)
    }

    /// Which queries are listed, and the way to the others.
    fn pages_of_file(
        file: File,
        picks: &QueryPicks,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        Self::pager(
            ("queries-before".into(), tr!("Previous queries")),
            ("queries-after".into(), tr!("Next queries")),
            (picks.shown(), picks.review.total, picks.more()),
            move |on| Box::new(move |picks| picks.turn(on)),
            file,
            theme,
            cx,
        )
    }

    /// Which entries of a list are shown, and the way to those before and after them; nothing when
    /// all of them are.
    fn pager(
        (before_id, before_label): (ElementId, String),
        (after_id, after_label): (ElementId, String),
        ((first, last), total, (before, after)): ((usize, usize), usize, (bool, bool)),
        turns: impl Fn(bool) -> Box<dyn Fn(&mut QueryPicks)>,
        file: File,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !before && !after {
            return None;
        }
        let shown = tr!(
            "{first} to {last} of {total}",
            first = number(first),
            last = number(last),
            total = number(total)
        );
        let turn = |id: ElementId, label: String, on: bool, can: bool, why: String| {
            let turns = turns(on);
            let button = Button::new(id, label).height(Height::Compact);
            let button = if can { button } else { button.disabled(why) };
            button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pick_queries(file, |picks| turns(picks), window, cx);
            }))
        };
        let back = turn(
            before_id,
            before_label,
            false,
            before,
            tr!("These are the first."),
        );
        let on = turn(
            after_id,
            after_label,
            true,
            after,
            tr!("These are the last."),
        );
        Some(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme.space.s)
                .child(back)
                .child(on)
                .child(say(
                    &shown,
                    Type::Caption,
                    theme.colors.text_secondary,
                    theme,
                )),
        )
    }

    fn choice_for_all(
        file: File,
        picks: &QueryPicks,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let title = tr!(
            one: "{count} query is saved here already",
            other: "{count} queries are saved here already",
            count = picks.review.existing
        );
        let items = vec![
            Item::new("skip", tr!("Keep all of mine as they are")),
            Item::new("replace", tr!("Replace mine by those of the file")),
            Item::new("copy", tr!("Add those of the file as copies")),
        ];
        let chosen = picks.chosen_for_all();
        let at = WAYS.iter().position(|it| Some(*it) == chosen);
        let choice = Choice::radios("existing", title.clone(), items, at).on_choose(cx.processor(
            move |this: &mut Self, at: usize, window, cx| {
                if let Some(way) = WAYS.get(at) {
                    this.pick_queries(file, |picks| picks.choose_for_all(*way), window, cx);
                }
            },
        ));
        let note = tr!("Or choose for each of them in the list.");
        let note = say(&note, Type::Caption, theme.colors.text_secondary, theme);
        titled(&title, div().w_full().child(choice).child(note), theme)
    }

    /// Which database is kept where a query is saved for one and names another (FS-212).
    fn choice_of_database(
        file: File,
        picks: &QueryPicks,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        const KEPT: [KeepDatabase; 2] = [KeepDatabase::Scope, KeepDatabase::Query];
        let title = tr!(
            one: "{count} query names another database than it is saved for",
            other: "{count} queries name another database than they are saved for",
            count = picks.review.differing
        );
        let items = vec![
            Item::new("scope", tr!("Run on the database it is saved for")),
            Item::new("query", tr!("Run on the database that the query names")),
        ];
        let at = KEPT.iter().position(|it| Some(*it) == picks.keep);
        let choice = Choice::radios("keep-database", title.clone(), items, at).on_choose(
            cx.processor(move |this: &mut Self, at: usize, window, cx| {
                let keep = KEPT.get(at).copied();
                this.pick_queries(file, |picks| picks.keep = keep, window, cx);
            }),
        );
        titled(&title, div().w_full().child(choice), theme)
    }

    /// Which of several connections the one `of` of the file is.
    fn unsure_choice(
        &self,
        file: File,
        picks: &QueryPicks,
        number: usize,
        of: &Ambiguous,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let project = inert(&of.project).0;
        let title = if of.emulator {
            tr!(
                "Which connection is meant to the emulator of {project}?",
                project = project
            )
        } else {
            tr!("Which connection is meant to {project}?", project = project)
        };
        // The one that is chosen stays in view while others are looked through.
        let chosen = picks.connection(of);
        let mut listed: Vec<_> = picks.candidates(of).collect();
        let is_away = |at: &usize| listed.iter().all(|(listed, _)| listed != at);
        if let Some(at) = chosen.filter(is_away)
            && let Some(candidate) = of.candidates.get(at)
        {
            listed.insert(0, (at, candidate));
        }
        let mut items: Vec<Item> = listed
            .iter()
            .map(|(at, candidate)| {
                let name = inert(&candidate.name).0;
                // Two of one project often differ by their environment only.
                let view = self.front.connections.known(&candidate.id);
                let label = view.map_or(name.clone(), |view| {
                    format!("{name} · {}", connections::environment(view).name())
                });
                Item::new(format!("candidate-{at}"), label)
            })
            .collect();
        let none = items.len();
        items.push(Item::new("none", tr!("None of them for now")));
        let numbers: Vec<usize> = listed.iter().map(|(at, _)| *at).collect();
        let at = numbers.iter().position(|at| chosen == Some(*at));
        let at = at.unwrap_or(none);
        let id = ("unsure", number);
        let choice = Choice::radios(id, title.clone(), items, Some(at)).on_choose(cx.processor(
            move |this: &mut Self, at: usize, window, cx| {
                let at = numbers.get(at).copied();
                this.pick_queries(
                    file,
                    |picks| picks.choose_connection(number, at),
                    window,
                    cx,
                );
            },
        ));
        let (shown, more) = picks.candidates_shown(of);
        let turns = Self::pager(
            (
                ("candidates-before", number).into(),
                tr!("Previous choices"),
            ),
            (("candidates-after", number).into(), tr!("Next choices")),
            (shown, of.candidates.len(), more),
            move |on| Box::new(move |picks| picks.turn_candidates(number, on)),
            file,
            theme,
            cx,
        );
        let choice = div().w_full().child(choice).children(turns);
        // Two of one project have the same words.
        titled(&title, choice, theme).id(("unsure-connection", number))
    }
}
