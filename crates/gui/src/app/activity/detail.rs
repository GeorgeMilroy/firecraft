//! An entry of the activity log in full (JOB-121, JOB-131): what it did to each document, what
//! became of it, and whether it can be undone, which goes the way of every other undo.

use firecraft_engine::commands::activity::{BeforeView, EntryView, OutcomeName};
use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_ui_core::app::emulators::address_text;
use firecraft_ui_core::app::front::activity::{
    ActivityDeed, Detail, Opened, environment, outcome_name, outcome_status, outcome_words, place,
    settles_at, time_of, title, today, why_not_looked_up, why_not_undone,
};
use firecraft_ui_core::app::front::firestore::logged::{
    Logged, Looking, Told, before_text, parameters, parts, why_not_read,
};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::writing::why_not;
use firecraft_ui_core::app::front::firestore::{Reading, is_emulator};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::data_views::diff::diff_fields;
use firecraft_ui_core::data_views::value;
use firecraft_ui_core::dates::date_time;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::tokens::data::COMPARED_DOCUMENTS;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Entity, Role, div};

use super::super::AppView;
use super::super::firestore::tab::{middle, read, strip};
use super::super::home::guarded;
use super::super::parts::{
    banner, caption, card, environment_tag, facts, failure, heading, id_of, loading, say, short,
    tone, whole,
};
use super::{Pane, deed};
use crate::components::Use;
use crate::components::button::{Button, Height, Kind};
use crate::components::diff::Differences;
use crate::components::scroll::ScrollArea;
use crate::components::tag::Tag;
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// What is known of one document of the entry.
enum Shown {
    Compared(Entity<Differences>),
    /// It as it was before, as the log keeps it, and whether that is all of it.
    Before(String, bool),
    /// There was none before, and what the change wrote is not told.
    Created,
    Nothing,
}

/// The documents of the entry that is open, as far as they are shown.
pub(super) struct Documents {
    /// Of which reading of which entry.
    turn: u64,
    shown: Vec<Shown>,
    /// How many are asked for.
    most: usize,
}

fn documents_of(detail: &Detail, from: usize, most: usize, cx: &mut gpui::App) -> Vec<Shown> {
    let entry = &detail.output.change;
    let database = entry.database.as_deref();
    let this = database.and_then(|id| DatabaseName::new(&entry.project, id));
    let Some(this) = this else {
        return Vec::new();
    };
    let paths = entry.targets.iter().skip(from);
    let paths: Vec<String> = paths.take(most.saturating_sub(from)).cloned().collect();
    let after = if entry.outcome == OutcomeName::Succeeded {
        tr!("After the change")
    } else {
        tr!("As the change was to leave it")
    };
    let parts = parts(&detail.output, &this, &paths);
    let shown = parts.into_iter().zip(&paths).map(|(part, path)| {
        let (before, now) = match (&part.before, &part.after) {
            (Told::Is(before), Told::Is(now)) => (before, now),
            (Told::Is(None), Told::Not) => return Shown::Created,
            (Told::Is(Some(_)), Told::Not) => {
                let is = |it: &&BeforeView| it.path == *path;
                let kept = detail.output.before.iter().find(is);
                let kept = kept.and_then(|it| it.document.as_deref());
                return kept.map_or(Shown::Nothing, |text| {
                    let (text, whole) = before_text(text);
                    Shown::Before(text, whole)
                });
            }
            (Told::Not, _) => return Shown::Nothing,
        };
        let names = [tr!("Before the change").into(), after.clone().into()];
        let title = value::inert(path).0;
        let diff = diff_fields(before.as_ref(), now.as_ref());
        let whole = (before.clone(), now.clone());
        Shown::Compared(
            cx.new(|_| Differences::new(title, names, diff, this.clone()).whole(whole.0, whole.1)),
        )
    });
    shown.collect()
}

impl AppView {
    /// Compares the documents of the entry that is open, when that is another or was read again.
    pub(super) fn sync_detail(&self, pane: &mut Pane, cx: &mut Context<Self>) {
        let activity = &self.front.activity;
        let Some(detail) = activity.detail() else {
            pane.detail = None;
            return;
        };
        let turn = activity.turn();
        if let Some(documents) = pane.detail.as_mut().filter(|it| it.turn == turn) {
            let from = documents.shown.len();
            if from < documents.most {
                let more = documents_of(detail, from, documents.most, cx);
                documents.shown.extend(more);
            }
            return;
        }
        pane.detail = Some(Documents {
            turn,
            shown: documents_of(detail, 0, COMPARED_DOCUMENTS, cx),
            most: COMPARED_DOCUMENTS,
        });
    }

    fn more_documents(&mut self, cx: &mut Context<Self>) {
        let Some(mut pane) = self.activity.take() else {
            return;
        };
        if let Some(documents) = &mut pane.detail {
            documents.most = documents.most.saturating_add(COMPARED_DOCUMENTS);
        }
        self.sync_detail(&mut pane, cx);
        self.activity = Some(pane);
        cx.notify();
    }

    /// The entry that is open: what can be done about it, and all that is kept of it.
    pub(super) fn entry_view(
        &self,
        pane: &Pane,
        opened: &Opened,
        beside: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = opened
            .detail
            .ready()
            .map_or_else(|| tr!("Change"), |detail| title(&detail.output.change));
        let back = if beside {
            Button::icon_only("leave-entry", Icon::X, tr!("Close the entry"))
        } else {
            Button::icon_only(
                "leave-entry",
                Icon::ChevronLeft,
                tr!("Back to the activity log"),
            )
        };
        let back = back
            .height(Height::Compact)
            .focus(pane.back.clone())
            .on_click(cx.listener(|this, _, window, cx| this.leave_entry(window, cx)));
        let bar = strip("entry-bar", theme)
            .border_b(theme.hairline)
            .when(!beside, |el| el.child(div().flex_none()))
            .map(|el| {
                let title = div()
                    .flex_1()
                    .min_w_0()
                    .child(heading(&name, Type::Heading, theme));
                if beside {
                    el.child(title).child(back)
                } else {
                    el.child(back).child(title)
                }
            });
        let body = match &opened.detail {
            Load::Ready(detail) => self.entry_body(pane, detail, theme, cx),
            Load::Loading => middle(
                "entry-middle",
                loading("entry-loading", &tr!("Reading the entry"), theme),
                theme,
            ),
            Load::Failed(report) => {
                let again = Button::new("entry-again", tr!("Try again"))
                    .icon(Icon::RefreshCw)
                    .height(Height::Compact)
                    .on_click(self.on(deed(ActivityDeed::ReadAgain), cx));
                let failed = failure(
                    "entry-failed",
                    report,
                    vec![again.into_any_element()],
                    theme,
                );
                middle("entry-middle", failed, theme)
            }
        };
        div()
            .id("entry")
            .semantics(Role::Region, name, States::default())
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .child(body)
            .into_any_element()
    }

    /// Whether the connection of `entry` cannot be read now, and is not known to be removed.
    fn is_away(&self, entry: &EntryView) -> bool {
        self.front.connections.unread(&entry.connection).is_some()
    }

    fn entry_body(
        &self,
        pane: &Pane,
        detail: &Detail,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let entry = &detail.output.change;
        let status = outcome_status(entry.outcome);
        let outcome = Tag::new("outcome", outcome_name(entry.outcome))
            .tone(tone(status))
            .icon(status.icon());
        let text = |text: &str| say(text, Type::Small, c.text, theme).w_full();
        let today = today(entry, self.front.connections.get(&entry.connection));
        let today = today.map(|(name, tag)| {
            let said = tr!("The connection is {name} today", name = name);
            div()
                .id("today")
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme.space.s)
                .child(say(&said, Type::Small, c.text, theme))
                .child(environment_tag(tag))
        });
        let undone = entry.undoes.map(|undid| {
            Button::new("undid", tr!("Show the change that it undid"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show_entry(undid, false, window, cx);
                }))
        });
        let content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.l)
            .p(theme.space.m)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(theme.space.s)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(theme.space.s)
                            .child(outcome)
                            .child(say(
                                &place(entry, self.is_away(entry)),
                                Type::Button,
                                c.text,
                                theme,
                            ))
                            .child(environment_tag(environment(entry))),
                    )
                    .children(today)
                    .child(text(&outcome_words(entry)))
                    .children(self.entry_undo(detail, theme, cx))
                    .children(self.entry_look_up(detail, theme, cx))
                    .children(undone),
            )
            .children(self.entry_documents(pane, detail, theme, cx))
            .child(self.entry_facts(detail, theme))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.s)
                    .child(caption(&tr!("What was asked for"), theme))
                    .child(card(theme).p(theme.space.s).child(say(
                        &parameters(&detail.output),
                        Type::MonoSmall,
                        c.text,
                        theme,
                    ))),
            );
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(
                ScrollArea::new(
                    ("entry-scroll", entry.entry),
                    [tr!("Change, down").into(), tr!("Change, across").into()],
                    content,
                )
                .beside_bar(theme.space.m)
                .down_only(),
            )
            .into_any_element()
    }

    /// The button that undoes the entry, or why there is none.
    fn entry_undo(
        &self,
        detail: &Detail,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = theme.colors;
        let entry = &detail.output.change;
        let way = detail.way;
        let said = |text: &str| {
            say(text, Type::Small, c.text_secondary, theme)
                .w_full()
                .into_any_element()
        };
        // The reason that it cannot be read is said, and not that it was removed.
        if let Some(why) = why_not_undone(entry, way, self.is_away(entry)) {
            return vec![said(&why)];
        }
        let Some(logged) = detail.logged(&self.front.connections) else {
            return Vec::new();
        };
        let mut parts = Vec::new();
        let now = self.front.now();
        if let Some(from) = settles_at(entry, now) {
            parts.push(said(&tr!(
                "The server may still apply what was sent, so nothing is undone before {time}.",
                time = date_time(from, self.front.formatting())
            )));
        }
        let locked = self
            .front
            .connections
            .get(&logged.connection)
            .and_then(|view| why_not(view, &logged.database));
        let button = Button::new("undo-entry", way.button())
            .icon(Icon::Undo)
            .height(Height::Compact);
        let button = if self.front.firestore.writing.is_undoing_entry(entry.entry) {
            button.usable(Use::Busy)
        } else {
            guarded(
                button.on_click(self.on(deed(ActivityDeed::Undo(logged)), cx)),
                locked.as_deref(),
            )
        };
        parts.push(button.into_any_element());
        parts
    }

    /// For a change whose outcome is not known: reading its documents, and what that found.
    fn entry_look_up(
        &self,
        detail: &Detail,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let entry = &detail.output.change;
        let Some(logged) = detail.logged(&self.front.connections) else {
            return Vec::new();
        };
        // Once the log knows the outcome, the entry is another one, and what was found stays.
        let of = |looking: &&Looking| {
            looking.logged.entry == logged.entry && looking.logged.connection == logged.connection
        };
        let looking = self.front.firestore.looking.as_ref().filter(of);
        let view = self.front.connections.get(&logged.connection);
        let count = logged.paths.len();
        let mut parts = Vec::new();
        let mut reading = None;
        if let Some(looking) = looking {
            if looking.is_reading() {
                let said = tr!("Reading the documents");
                parts.push(loading("looking", &said, theme).into_any_element());
                reading = Some(said);
            }
            if let Some(report) = &looking.failed {
                let failed = failure("not-found-out", report, Vec::new(), theme);
                parts.push(failed.into_any_element());
            }
            if let Some(found) = looking.found() {
                let said = found.words();
                let found = banner("found-out", Status::Info, &said, Vec::new(), theme);
                parts.push(found.into_any_element());
            }
        }
        if !entry.can_look_up {
            if let Some(said) = why_not_looked_up(entry) {
                let said = say(&said, Type::Small, theme.colors.text_secondary, theme);
                parts.push(said.w_full().into_any_element());
            }
            return parts;
        }
        let label = tr!(
            one: "Look it up: read {count} document",
            other: "Look it up: read {count} documents",
            count = count
        );
        let billed = !view.is_some_and(is_emulator);
        let button = Button::new("look-up-entry", label)
            .icon(Icon::Search)
            .height(Height::Compact);
        let button = if billed {
            button.tip(tr!("Each document counts as one read"))
        } else {
            button
        };
        let why = why_not_read(self.front.connections.view(&logged.connection), &logged);
        // The button stays while its documents are read, and the focus on it.
        let why = reading.or(why);
        let press = self.on(deed(ActivityDeed::LookUp(logged)), cx);
        parts.push(guarded(button.on_click(press), why.as_deref()).into_any_element());
        parts
    }

    fn entry_documents(
        &self,
        pane: &Pane,
        detail: &Detail,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let c = theme.colors;
        let logged = detail.logged(&self.front.connections)?;
        let documents = pane.detail.as_ref()?;
        let shown = documents.shown.iter().zip(&logged.paths);
        let shown = shown.enumerate().map(|(at, (shown, path))| {
            let said = |text: &str| say(text, Type::Small, c.text_secondary, theme).w_full();
            // The differences are named by the path themselves.
            let named = matches!(shown, Shown::Compared(_));
            let name = (!named).then(|| whole(path, Type::MonoSmall, c.text));
            let what = match shown {
                Shown::Compared(differences) => vec![differences.clone().into_any_element()],
                Shown::Before(text, all) => {
                    let mut parts = vec![
                        said(&tr!(
                            "As it was before the change. What the change made of it is not \
                             told by the log."
                        ))
                        .into_any_element(),
                        card(theme)
                            .p(theme.space.s)
                            .child(say(text, Type::MonoSmall, c.text, theme))
                            .into_any_element(),
                    ];
                    if !all {
                        let cut = tr!("The document is longer; this is its beginning.");
                        parts.push(said(&cut).into_any_element());
                    }
                    parts
                }
                Shown::Created => {
                    vec![said(&tr!("There was no document before the change.")).into_any_element()]
                }
                Shown::Nothing => {
                    vec![said(&tr!("The log does not hold what it was before.")).into_any_element()]
                }
            };
            div()
                .id(("document", at))
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.xs)
                .children(name)
                .children(self.document_button(&logged, path, cx))
                .children(what)
        });
        let shown: Vec<_> = shown.collect();
        let left = logged.paths.len().saturating_sub(shown.len());
        let more = (left > 0).then(|| {
            let label = tr!(
                one: "Show the {count} document that is left",
                other: "Show more of the {count} documents that are left",
                count = left
            );
            Button::new("more-documents", label)
                .height(Height::Compact)
                .on_click(cx.listener(|this, _, _, cx| this.more_documents(cx)))
        });
        // The log names so many of them and no more.
        let named = u64::try_from(logged.paths.len()).unwrap_or(u64::MAX);
        let unnamed = detail.output.change.target_count.saturating_sub(named);
        let unnamed = (unnamed > 0).then(|| {
            let said = tr!(
                one: "{count} more document was changed, which the log does not name.",
                other: "{count} more documents were changed, which the log does not name.",
                count = unnamed
            );
            say(&said, Type::Small, c.text_secondary, theme)
        });
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.m)
                .child(caption(&tr!("Documents"), theme))
                .children(shown)
                .children(more)
                .children(unnamed),
        )
    }

    /// Opens a document of the entry, while its connection still leads there.
    fn document_button(
        &self,
        logged: &Logged,
        path: &str,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let view = self.front.connections.get(&logged.connection)?;
        if why_not_read(Ok(view), logged).is_some() {
            return None;
        }
        let spot = Spot::database(&logged.connection, &logged.database).at(path);
        let name = tr!("Open {document}", document = short(path));
        Some(
            Button::new(id_of("open-document", path), name)
                .shown(tr!("Open the document"))
                .kind(Kind::Quiet)
                .icon(Icon::ExternalLink)
                .height(Height::Compact)
                .on_click(self.on(read(Reading::OpenInNewTab(spot)), cx)),
        )
    }

    fn entry_facts(&self, detail: &Detail, theme: &Theme) -> Div {
        let entry = &detail.output.change;
        let time = time_of(entry).map(|time| date_time(time, self.front.formatting()));
        let mono = |text: &str| (value::inert(text).0, Type::MonoSmall);
        let mut rows = vec![
            (tr!("Time"), time.unwrap_or_default(), Type::Small),
            (
                tr!("Connection"),
                place(entry, self.is_away(entry)),
                Type::Small,
            ),
        ];
        let mut fact = |name: String, (value, step): (String, Type)| rows.push((name, value, step));
        fact(tr!("Project"), mono(&entry.project));
        if let Some(address) = &entry.emulator {
            fact(tr!("Emulator"), mono(&address_text(address)));
        }
        if let Some(database) = &entry.database {
            fact(tr!("Database"), mono(database));
        }
        fact(
            tr!("Account"),
            entry
                .principal
                .as_deref()
                .map_or_else(|| (tr!("Not known when it was made"), Type::Small), mono),
        );
        fact(tr!("Command"), mono(&entry.command));
        if let Some(counts) = entry.counts {
            let said = tr!(
                "{changed} changed, {failed} failed, {skipped} skipped",
                changed = counts.changed,
                failed = counts.failed,
                skipped = counts.skipped
            );
            fact(tr!("Documents"), (said, Type::Small));
        }
        fact(tr!("Entry"), mono(&entry.entry.to_string()));
        let stacked = self.class == LayoutClass::Compact;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .child(caption(&tr!("Details"), theme))
            .child(facts(&rows, stacked, theme))
    }
}
