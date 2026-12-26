//! The saved queries in the navigator (FS-056): those that can run on the connection it shows, in
//! their folders.

use firecraft_engine::commands::saved_queries::{SavedQueryView, ScopeView};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Front;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::library::{
    Doomed, Exported, LibraryDeed, Naming, no_place, session_words,
};
use firecraft_ui_core::app::view::Load;
use gpui::{Context, Window};
use std::collections::BTreeMap;

use super::super::super::AppView;
use super::super::super::bar::cannot_be_read;
use super::super::super::offers::{Deed, Does, Offer};
use super::super::navigator::{Fitting, Items, Say, Stands};
use super::super::tab::read;
use crate::components::tag::Tone;
use crate::components::tree::Node;
use crate::icons::Icon;
use crate::keys;
use firecraft_ui_core::shortcuts;

/// What the lines about the section as a whole are about.
const SECTION: &str = "saved-queries";

/// A folder with what is in it.
#[derive(Default)]
struct Folder<'a> {
    folders: BTreeMap<&'a str, Folder<'a>>,
    queries: Vec<&'a SavedQueryView>,
}

impl<'a> Folder<'a> {
    fn put(&mut self, query: &'a SavedQueryView) {
        let names = query.folder.split('/').filter(|name| !name.is_empty());
        let folder = names.fold(self, |folder, name| folder.folders.entry(name).or_default());
        folder.queries.push(query);
    }

    fn items(&self, path: &str, level: usize, front: &Front, all: bool, items: &mut Items) {
        let library = &front.firestore.library;
        let inner = level.saturating_add(1);
        for (name, folder) in &self.folders {
            let path = if path.is_empty() {
                (*name).to_owned()
            } else {
                format!("{path}/{name}")
            };
            // What is looked for is found in a folder that is folded too.
            let open = all || !library.is_folded(&path);
            let node = Node::new(format!("folder:{path}"), (*name).to_owned(), Icon::Folder);
            let stands = Stands::Folder(path.clone());
            items.push(level, None, node.open(open), Some(stands));
            if open {
                folder.items(&path, inner, front, all, items);
            }
        }
        for query in &self.queries {
            let node = Node::new(
                format!("query:{}", query.id),
                query.name.clone(),
                Icon::Star,
            )
            .leads();
            let node = match no_place(query, &front.connections) {
                None => node,
                Some(gone) => node
                    .detail(if gone.unread.is_some() {
                        cannot_be_read()
                    } else {
                        tr!("No connection")
                    })
                    .hint(gone.why()),
            };
            items.push(level, None, node, Some(Stands::Saved(query.id.clone())));
        }
    }
}

impl AppView {
    /// The saved queries in the tree of `view`, those that fit `typed`. None are shown while
    /// there are none.
    pub(in crate::app) fn saved_nodes(&self, view: &ConnectionView, typed: &str) -> Fitting {
        let mut items = Items::default();
        let library = &self.front.firestore.library;
        match library.saved() {
            Some(Load::Failed(report)) => {
                let said = [report.message.as_str(), &report.next_step].join(" ");
                let icon = Icon::CircleAlert;
                items.say(Say::Failed, SECTION, 0, said.trim(), icon, Tone::Danger);
                items.offer(
                    Say::Again,
                    SECTION,
                    0,
                    tr!("Try again"),
                    Icon::RefreshCw,
                    Stands::does(Reading::Library(LibraryDeed::ReadAgain)),
                );
            }
            Some(Load::Ready(saved)) => {
                let mut root = Folder::default();
                library.saved_for(&view.id).for_each(|it| root.put(it));
                root.items("", 0, &self.front, !typed.is_empty(), &mut items);
                if saved.session_only && !saved.queries.is_empty() {
                    let said = session_words();
                    items.say(Say::Note, "session", 0, &said, Icon::Info, Tone::Neutral);
                }
                if saved.unreadable > 0 {
                    let said = tr!(
                        one: "{count} saved query cannot be read by this version.",
                        other: "{count} saved queries cannot be read by this version.",
                        count = saved.unreadable,
                    );
                    items.say(Say::Note, SECTION, 0, &said, Icon::Info, Tone::Neutral);
                }
            }
            Some(Load::Loading) | None => {}
        }
        items.filter(typed)
    }

    pub(in crate::app) fn saved_offers(&self, id: &str) -> Vec<Offer> {
        let Some(query) = self.front.firestore.library.query(id) else {
            return Vec::new();
        };
        let gone = || no_place(query, &self.front.connections).map(|gone| gone.why());
        let open = |run: bool| {
            let id = id.to_owned();
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let id = id.clone();
                this.open_kept(LibraryDeed::OpenSaved { id, run }, window, cx);
            }
        };
        let deed =
            |label, icon, deed| Deed::new(label, Some(icon), vec![read(Reading::Library(deed))]);
        let several = matches!(&query.scope, ScopeView::Databases(all) if all.len() > 1);
        let alone = (!several).then(|| tr!("It is not saved for several databases."));
        vec![
            Deed::does(tr!("Open in the builder"), Some(Icon::Pencil), open(false))
                .unless(gone())
                .into(),
            Deed::does(tr!("Run"), None, open(true))
                .unless(gone())
                .into(),
            deed(
                tr!("Run on its databases…"),
                Icon::Database,
                LibraryDeed::RunOnScope(id.to_owned()),
            )
            .unless(gone())
            .unless(alone)
            .into(),
            Deed::new(
                tr!("Peek"),
                Some(Icon::Eye),
                vec![read(Reading::PeekSaved(id.to_owned()))],
            )
            .shortcut(Self::peek_keys())
            .into(),
            Offer::Line,
            deed(
                tr!("Rename or move"),
                Icon::Folder,
                LibraryDeed::Name(Naming::Rename(id.to_owned())),
            )
            .into(),
            deed(
                tr!("Duplicate"),
                Icon::Copy,
                LibraryDeed::Name(Naming::Copy(id.to_owned())),
            )
            .into(),
            deed(
                tr!("Export to a file…"),
                Icon::FileText,
                LibraryDeed::SaveToFile(Exported::One(id.to_owned())),
            )
            .unless(
                self.front
                    .files
                    .is_none()
                    .then(|| tr!("Files cannot be chosen here.")),
            )
            .into(),
            Offer::Line,
            deed(
                tr!("Delete"),
                Icon::Trash,
                LibraryDeed::Delete(Doomed::Saved(id.to_owned())),
            )
            .doing(Does::Delete)
            .shortcut(Some(keys::shown(shortcuts::DELETE)))
            .danger()
            .into(),
        ]
    }

    pub(in crate::app) fn folder_offers(&self, path: &str) -> Vec<Offer> {
        let deed =
            |label, icon, deed| Deed::new(label, Some(icon), vec![read(Reading::Library(deed))]);
        let mut offers = self.queries_file_offers(Some(path));
        offers.extend([
            deed(
                tr!("Rename or move the folder"),
                Icon::Pencil,
                LibraryDeed::Name(Naming::Folder(path.to_owned())),
            )
            .into(),
            deed(
                tr!("Delete the folder"),
                Icon::Trash,
                LibraryDeed::Delete(Doomed::Folder(path.to_owned())),
            )
            .doing(Does::Delete)
            .shortcut(Some(keys::shown(shortcuts::DELETE)))
            .danger()
            .into(),
        ]);
        offers
    }
}
