//! The question before the saved queries of a file are brought in (FS-058): what is new, what is
//! saved here already and what becomes of it, and which connection is meant where several could
//! be.

use firecraft_engine::commands::query_files::{Ambiguous, Existing};
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::filing::queries::{Importing, unresolved_words};
use firecraft_ui_core::app::front::firestore::library::{LibraryDeed, session_words};
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::tokens::data::{LISTED_CANDIDATES, LISTED_IMPORTS, LISTED_UNSURE};
use gpui::prelude::*;
use gpui::{Context, Div, Role, div};

use super::super::super::AppView;
use super::super::super::offers::{Deed, Offer};
use super::super::super::parts::{banner, say, titled};
use super::super::tab::read;
use crate::components::Use;
use crate::components::button::{Button, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

const WAYS: [Existing; 3] = [Existing::Skip, Existing::Replace, Existing::Copy];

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
        let to = LibraryDeed::SaveToFile(folder.map(str::to_owned));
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
            count = importing.review.total,
            name = importing.name.as_str()
        );
        let text = tr!("Nothing is run, and nothing is changed before you import them.");
        (title, text)
    }

    fn change_importing(
        &mut self,
        how: impl FnOnce(&mut Importing),
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(importing) = &mut self.front.firestore.filing.importing {
            how(importing);
        }
        self.settle(window, cx);
    }

    pub(super) fn importing_body(
        &self,
        importing: &Importing,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let c = theme.colors;
        let quiet = |text: &str| say(text, Type::Caption, c.text_secondary, theme);
        let review = &importing.review;
        let listed = review.queries.iter().take(LISTED_IMPORTS).map(|query| {
            let name = if query.folder.is_empty() {
                inert(&query.name).0
            } else {
                format!("{}/{}", inert(&query.folder).0, inert(&query.name).0)
            };
            let known = query.saved_as.as_ref().map(|saved| {
                if *saved == query.name {
                    tr!("Saved here already")
                } else {
                    tr!("Saved here already as {name}", name = inert(saved).0)
                }
            });
            div()
                .w_full()
                .child(say(&name, Type::Small, c.text, theme))
                .children(known.map(|known| quiet(&known)))
        });
        let shown = review.queries.len().min(LISTED_IMPORTS);
        let more = review.total.saturating_sub(shown);
        let more = (more > 0).then(|| {
            quiet(&tr!(
                one: "{count} more is not listed.",
                other: "{count} more are not listed.",
                count = more
            ))
        });
        let queries = div()
            .id("imported-queries")
            .semantics(Role::Group, tr!("Saved queries"), States::default())
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .children(listed)
            .children(more);
        let existing = (review.existing > 0).then(|| Self::existing_choice(importing, theme, cx));
        let unsure = review.ambiguous.iter().take(LISTED_UNSURE).enumerate();
        let unsure: Vec<Div> = unsure
            .map(|(at, of)| self.unsure_choice(importing, at, of, theme, cx))
            .collect();
        let others: Vec<String> = review
            .skipped_sections
            .iter()
            .map(|it| (*it).to_owned())
            .collect();
        let others = (!others.is_empty()).then(|| {
            quiet(&tr!(
                "The file holds more, which is not brought in here: {list}.",
                list = others.join(", ")
            ))
        });
        let session = review.session_only.then(|| {
            banner(
                "session",
                Status::Warning,
                &session_words(),
                Vec::new(),
                theme,
            )
        });
        let unresolved = unresolved_words(importing.unresolved())
            .map(|said| banner("unresolved", Status::Info, &said, Vec::new(), theme));
        let body = body
            .children(session)
            .child(titled(
                &tr!("Saved queries"),
                div().w_full().child(queries),
                theme,
            ))
            .children(existing)
            .children(unsure)
            .children(unresolved)
            .children(others);
        let confirm = Button::new("confirm", tr!("Import")).kind(Look::Primary);
        let confirm = if importing.is_sending() {
            confirm.usable(Use::Busy)
        } else if let Some(refusal) = importing.refusal() {
            confirm.disabled(refusal)
        } else {
            confirm
        };
        (body, confirm)
    }

    fn existing_choice(importing: &Importing, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let count = importing.review.existing;
        let title = tr!(
            one: "{count} query is saved here already",
            other: "{count} queries are saved here already",
            count = count
        );
        let items = vec![
            Item::new("skip", tr!("Keep mine as it is")),
            Item::new("replace", tr!("Replace mine by that of the file")),
            Item::new("copy", tr!("Add that of the file as a copy")),
        ];
        let at = WAYS.iter().position(|it| Some(*it) == importing.existing);
        let choice = Choice::radios("existing", title.clone(), items, at).on_choose(cx.processor(
            |this: &mut Self, at: usize, window, cx| {
                let way = WAYS.get(at).copied();
                this.change_importing(|it| it.existing = way, window, cx);
            },
        ));
        titled(&title, div().w_full().child(choice), theme)
    }

    /// Which of several connections the one `of` of the file is.
    fn unsure_choice(
        &self,
        importing: &Importing,
        number: usize,
        of: &Ambiguous,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let project = inert(&of.project).0;
        let title = if of.emulator {
            tr!(
                "Which connection is meant to the emulator of {project}?",
                project = project
            )
        } else {
            tr!("Which connection is meant to {project}?", project = project)
        };
        let listed = of.candidates.iter().take(LISTED_CANDIDATES).enumerate();
        let mut items: Vec<Item> = listed
            .map(|(at, candidate)| {
                let name = inert(&candidate.name).0;
                // Two of one project often differ by their environment only.
                let view = self.front.connections.get(&candidate.id);
                let label = view.map_or(name.clone(), |view| {
                    format!("{name} · {}", connections::environment(view).name())
                });
                Item::new(format!("candidate-{at}"), label)
            })
            .collect();
        let none = items.len();
        items.push(Item::new("none", tr!("None of them for now")));
        let at = importing.chosen(of).unwrap_or(none);
        let id = ("unsure", number);
        let choice = Choice::radios(id, title.clone(), items, Some(at)).on_choose(cx.processor(
            move |this: &mut Self, at: usize, window, cx| {
                let at = (at != none).then_some(at);
                this.change_importing(|it| it.choose(number, at), window, cx);
            },
        ));
        titled(&title, div().w_full().child(choice), theme)
    }
}
