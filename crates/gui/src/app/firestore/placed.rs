//! What can be done with a place that is only named: an item of the navigator, or a part of a path
//! (FS-301). A document that no view holds is opened first, and what was asked is done once it is
//! read.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::document::Found;
use firecraft_ui_core::app::front::firestore::document_files::FileDeed;
use firecraft_ui_core::app::front::firestore::listed::Listed;
use firecraft_ui_core::app::front::firestore::many::Among;
use firecraft_ui_core::app::front::firestore::query::totals::Totals;
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::front::firestore::writing::{New, WriteDeed};
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::json::{fields_text, plain_fields_text};
use firecraft_ui_core::status::Status;
use gpui::{Context, Window};

use super::super::AppView;
use super::super::offers::{Deed, Does, Offer};
use super::super::parts::{short, tone};
use super::copy::copy_text;
use super::tab::read;
use crate::clipboard;
use crate::components::toast::Toast;
use crate::icons::Icon;

/// What is done with a document once it is loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Then {
    Duplicate,
    Delete,
    SaveFile,
    /// Its fields to the clipboard: as Typed JSON, or as plain JSON.
    Copy {
        typed: bool,
    },
}

/// A document that is opened for something.
pub(super) struct Waiting {
    pub spot: Spot,
    pub then: Then,
}

impl AppView {
    /// The ID and the path of `spot` to the clipboard, which the palette calls by its name.
    pub(super) fn name_copies(spot: &Spot) -> Vec<Offer> {
        let name = short(spot.id());
        let mut offers = vec![
            copy_text(tr!("Copy ID"), spot.id().to_owned())
                .away(tr!("Copy the ID of {name}", name = name.as_str()))
                .doing(Does::Copy),
        ];
        if let Some(path) = spot.path() {
            offers.push(
                copy_text(tr!("Copy path"), path.to_owned())
                    .away(tr!("Copy the path of {name}", name = name)),
            );
        }
        offers
    }

    /// Whether the navigator lists a path at `spot` that holds no document.
    fn is_listed_missing(&self, spot: &Spot) -> bool {
        let above = spot.path().and_then(|path| path.rsplit_once('/'));
        let listed = above.and_then(|(above, _)| self.front.firestore.listed(&spot.at(above)));
        let mut entries = listed.map_or(&[][..], Listed::entries).iter();
        entries.any(|entry| entry.missing && entry.spot == *spot)
    }

    /// The tab in front, when it holds what is known of the document at `spot`.
    fn holds_document(&self, spot: &Spot) -> Option<(TabId, Found)> {
        let (tab, _) = self.front.firestore_tab()?;
        let found = self.front.firestore.known_in(tab, None, spot)?;
        Some((tab, found))
    }

    /// What can be done with what is at `spot`, besides opening it and copying its name.
    pub(super) fn named_offers(&self, spot: &Spot) -> Vec<Offer> {
        match spot.kind() {
            SpotKind::Database => {
                let mut offers = vec![self.collection_offer(spot).into()];
                offers.extend(self.database_offers(spot));
                offers
            }
            SpotKind::Collection => vec![
                self.new_offer(
                    tr!("New document…"),
                    Some(Icon::Plus),
                    New::Document(spot.clone()),
                )
                .into(),
                self.count_offer(spot).into(),
                Deed::new(
                    tr!("Query the collection group with this ID"),
                    Some(Icon::Search),
                    vec![read(Reading::OpenGroup(spot.clone()))],
                )
                .into(),
            ],
            SpotKind::Document => {
                let held = self.holds_document(spot);
                let missing = match &held {
                    Some((_, found)) => matches!(found, Found::Missing { .. }),
                    None => self.is_listed_missing(spot),
                };
                if missing {
                    let label = tr!("Create the document here…");
                    return vec![
                        self.new_offer(label, Some(Icon::Plus), New::Document(spot.clone()))
                            .into(),
                        self.collection_offer(spot).into(),
                    ];
                }
                self.named_document_offers(spot, held.is_some())
            }
        }
    }

    fn named_document_offers(&self, spot: &Spot, held: bool) -> Vec<Offer> {
        let locked = self.why_not_written(spot);
        let busy = self.front.firestore.writing.is_changing(spot);
        let busy = busy.then(|| tr!("A change of it is under way."));
        let unread = (!held && self.is_web())
            .then(|| tr!("A page can copy only what is loaded. Open the document first."));
        let deed = |label: String, icon: Icon, then: Then| {
            let spot = spot.clone();
            let deed = Deed::does(label, Some(icon), move |this, window, cx| {
                this.do_with(spot.clone(), then, window, cx);
            });
            if held {
                deed
            } else {
                deed.note(tr!(
                    "It is not loaded in this tab: this opens it first, which is one read."
                ))
            }
        };
        let after = Reading::StartAfterNamed(spot.clone());
        vec![
            deed(tr!("Duplicate the document…"), Icon::Copy, Then::Duplicate)
                .unless(locked.clone())
                .into(),
            self.collection_offer(spot).into(),
            Deed::new(
                tr!("Start after this document"),
                Some(Icon::ArrowDown),
                vec![read(after)],
            )
            .note(tr!(
                "Writes the query of its collection with this start, in a new tab. It counts once \
                 you run it."
            ))
            .into(),
            deed(tr!("Delete the document…"), Icon::Trash, Then::Delete)
                .doing(Does::Delete)
                .danger()
                .unless(locked)
                .unless(busy)
                .into(),
            Offer::Line,
            deed(
                tr!("Save the document to a file…"),
                Icon::FileText,
                Then::SaveFile,
            )
            .unless(self.why_no_files())
            .into(),
            deed(
                tr!("Copy the document as Typed JSON"),
                Icon::Braces,
                Then::Copy { typed: true },
            )
            .unless(unread.clone())
            .into(),
            deed(
                tr!("Copy as plain JSON, which loses types"),
                Icon::Braces,
                Then::Copy { typed: false },
            )
            .unless(unread)
            .into(),
        ]
    }

    /// Creating something at a place that the tab in front need not show.
    fn new_offer(&self, label: String, icon: Option<Icon>, new: New) -> Deed {
        let (New::Document(spot) | New::Collection(spot)) = &new;
        let reason = self.why_not_written(spot);
        Deed::does(label, icon, move |this, window, cx| {
            if this.front.workspace.focused_tab().is_none() {
                this.perform(Action::NewTab, window, cx);
            }
            if let Some(tab) = this.front.workspace.focused_tab().map(|tab| tab.id()) {
                this.write(WriteDeed::CreateNew(tab, new.clone()), window, cx);
            }
        })
        .doing(Does::New)
        .unless(reason)
    }

    /// Adding a collection to a database, or below a document (FS-219).
    pub(super) fn collection_offer(&self, spot: &Spot) -> Deed {
        let label = tr!("Add a collection…");
        self.new_offer(label, Some(Icon::Folder), New::Collection(spot.clone()))
    }

    // ----- counting -----------------------------------------------------------------------------

    /// Counting the documents of a collection that is named (FS-010), or stopping that.
    fn count_offer(&self, spot: &Spot) -> Deed {
        let running = self.front.firestore.count_of(spot);
        if running.is_some_and(Totals::is_running) {
            return Deed::new(
                tr!("Stop counting"),
                Some(Icon::X),
                vec![read(Reading::StopCounting(spot.clone()))],
            );
        }
        Deed::new(
            tr!("Count the documents"),
            Some(Icon::Info),
            vec![read(Reading::Count(spot.clone()))],
        )
        .note(count_costs())
    }

    /// Counting the documents of what `tab` shows.
    pub(super) fn count_shown_offer(&self, tab: TabId) -> Option<Deed> {
        let collection = self.front.firestore.collection(tab)?;
        let running = collection.totals().is_running();
        let label = match self.named_beside_panels(tab) {
            Some(name) => tr!("Count the documents of {collection}", collection = name),
            None => tr!("Count the documents"),
        };
        Some(
            Deed::new(
                label,
                Some(Icon::Info),
                vec![read(Reading::CountShown(tab))],
            )
            .note(count_costs())
            .unless(running.then(|| tr!("The totals are being calculated."))),
        )
    }

    /// What the navigator says of the count of the collection at `spot`, and when it was taken.
    pub(super) fn count_words(&self, spot: &Spot) -> Option<(String, Option<String>)> {
        let count = self.front.firestore.count_of(spot)?;
        if count.is_running() {
            return Some((tr!("Counting…"), None));
        }
        // Only of an automatic one: another is said once and shows nothing here.
        if let Some(halted) = count.halted() {
            let report = &halted.report;
            let why = [report.message.as_str(), &report.next_step].join(" ");
            return Some((tr!("Not counted"), Some(why.trim_end().to_owned())));
        }
        let shown = count.shown()?;
        let number = shown.count_shown()?;
        let taken = shown.read_time.as_ref();
        let taken = taken.map(|time| tr!("Counted as of {time}", time = self.read_at(time)));
        Some((number, taken))
    }

    /// Says what was counted, and why something was not.
    pub(super) fn say_counted(&mut self, window: &Window, cx: &mut Context<Self>) {
        for (spot, count) in self.front.firestore.take_counted() {
            let name = short(spot.id());
            let (status, said) = if let Some(halted) = count.halted() {
                let report = &halted.report;
                let not = tr!("The documents of {name} were not counted.", name = name);
                let said = [not.as_str(), &report.message, &report.next_step];
                let mut said = said.join(" ").trim_end().to_owned();
                if let Some(answer) = &halted.said {
                    said = tr!(
                        "{said} The server said: {answer}",
                        said = said,
                        answer = answer
                    );
                }
                (Status::Warning, said)
            } else {
                let shown = count.shown();
                let Some((shown, number)) = shown.and_then(|it| Some((it, it.count_shown()?)))
                else {
                    continue;
                };
                let said = tr!(
                    "Documents in {name}: {number}",
                    name = name,
                    number = number
                );
                let taken = shown.read_time.as_ref().map(|time| self.read_at(time));
                let said = match taken {
                    Some(time) => tr!("{said}, as of {time}", said = said, time = time),
                    None => said,
                };
                (Status::Success, said)
            };
            let toast = Toast::new(tone(status), said);
            let toasts = &self.held.toasts;
            toasts.update(cx, |toasts, cx| toasts.show(toast, window, cx));
        }
    }

    // ----- a document that is opened first ------------------------------------------------------

    fn do_with(&mut self, spot: Spot, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        self.editors.waiting = Some(Waiting {
            spot: spot.clone(),
            then,
        });
        if self.holds_document(&spot).is_some() {
            self.settle(window, cx);
        } else {
            self.perform(read(Reading::Open(spot)), window, cx);
        }
    }

    /// Does what waited for a document, once it is read in the tab in front. When the user went
    /// elsewhere meanwhile, or it was not read, that is over.
    pub(super) fn go_on_waiting(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(Waiting { spot, then }) = self.editors.waiting.take() else {
            return;
        };
        let Some((tab, found)) = self.holds_document(&spot) else {
            let front = self.front.firestore_tab().map(|(tab, _)| tab);
            let document = front.and_then(|tab| self.front.firestore.document(tab));
            if document.is_some_and(|it| *it.spot() == spot && it.is_loading()) {
                self.editors.waiting = Some(Waiting { spot, then });
            }
            return;
        };
        let Found::Document(row) = found else {
            let said = tr!("There is no document at this path, so nothing was done.");
            self.say_briefly(said, window, cx);
            return;
        };
        let deed = match then {
            Then::Duplicate => WriteDeed::Duplicate(tab, spot),
            Then::Delete => WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None),
            Then::SaveFile => {
                let line = None;
                let deed = FileDeed::Save { tab, line, spot };
                let class = self.class;
                self.front.perform(read(Reading::DocumentFile(deed)), class);
                return;
            }
            Then::Copy { typed } => {
                if let Some(this) = self.this_of(tab) {
                    let text = if typed {
                        fields_text(&row.fields, &this)
                    } else {
                        plain_fields_text(&row.fields, &this)
                    };
                    clipboard::write(text, cx).detach();
                }
                return;
            }
        };
        self.front.perform(read(Reading::Write(deed)), self.class);
    }
}

pub(super) fn count_costs() -> String {
    tr!("The server counts them: one read for up to 1,000 documents, and none is loaded.")
}
