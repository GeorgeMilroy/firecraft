//! A document saved to a file, and one loaded from a file into its editor (FS-221): where that is
//! offered, and what is said about a file that was loaded.

use firecraft_i18n::tr;
use firecraft_model::firestore::Timestamp;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::document_files::{FileDeed, why_not_loaded};
use firecraft_ui_core::app::front::firestore::edit::Edit;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::writing::from_file::Replacing;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, Context};

use super::super::super::AppView;
use super::super::super::offers::{Deed, Offer};
use super::super::super::parts::{banner, short, short_name};
use super::super::tab::read;
use crate::components::button::Button;
use crate::components::tag::Tone;
use crate::icons::Icon;
use crate::theme::Theme;

impl AppView {
    /// Why no file can be chosen, where that is so.
    pub(in crate::app::firestore) fn why_no_files(&self) -> Option<String> {
        let none = self.front.files.is_none();
        none.then(|| tr!("Files cannot be chosen here."))
    }

    /// Saving the document at `spot` to a file as `tab` has read it; in a result of several targets
    /// as the target `line` has it.
    pub(in crate::app::firestore) fn save_file_offer(
        &self,
        tab: TabId,
        line: Option<usize>,
        spot: &Spot,
    ) -> Deed {
        let deed = FileDeed::Save {
            tab,
            line,
            spot: spot.clone(),
        };
        Deed::new(
            tr!("Save the document to a file…"),
            Some(Icon::FileText),
            vec![read(Reading::DocumentFile(deed))],
        )
        .away(tr!(
            "Save the document {document} to a file…",
            document = self.name_away(tab, spot)
        ))
        .unless(self.why_no_files())
        .unless(self.front.firestore.why_not_saved_to_file())
    }

    /// What the editor `number` offers with files.
    pub(super) fn edit_file_offers(&self, number: u64) -> Vec<Offer> {
        let Some(edit) = self.front.firestore.writing.edit(number) else {
            return Vec::new();
        };
        let document = short(edit.spot().id());
        let to = Deed::new(
            tr!("Save what is typed to a file…"),
            Some(Icon::FileText),
            vec![read(Reading::DocumentFile(FileDeed::SaveTyped(number)))],
        )
        .away(tr!(
            "Save what is typed in {document} to a file…",
            document = document.as_str()
        ))
        .unless(self.why_no_files())
        .unless(self.front.firestore.why_not_saved_to_file());
        let from = Deed::new(
            tr!("Load the document from a file…"),
            None,
            vec![read(Reading::DocumentFile(FileDeed::Load(number)))],
        )
        .away(tr!(
            "Load the document {document} from a file…",
            document = document
        ))
        .unless(self.why_no_files())
        .unless(why_not_loaded(edit))
        .unless(self.front.firestore.why_no_file_loaded());
        vec![to.into(), from.into()]
    }

    pub(super) fn edit_files_button(&self, number: u64, cx: &Context<Self>) -> Button {
        self.menu_button(
            "edit-files",
            tr!("Save to a file or load from one"),
            move |this| this.edit_file_offers(number),
            cx,
        )
    }

    /// What was loaded into the editor, and what the file says that is not used.
    pub(super) fn loaded_note(&self, edit: &Edit, theme: &Theme) -> Option<AnyElement> {
        let file = edit.from_file()?;
        let mut said = vec![
            tr!(
                "Loaded from {name}. Nothing is changed in the database before you save it.",
                name = file.name.as_str()
            ),
            tr!(
                "The file is of {path}. Its path and its times are not used.",
                path = short_name(&file.path.format())
            ),
        ];
        let at = |time: Timestamp| self.read_at(&time.format_rfc3339());
        said.extend(
            file.created
                .map(|time| tr!("Created {time}.", time = at(time))),
        );
        said.extend(
            file.updated
                .map(|time| tr!("Last changed {time}.", time = at(time))),
        );
        let note = banner("loaded", Status::Info, &said.join(" "), Vec::new(), theme);
        Some(note.into_any_element())
    }

    pub(super) fn replacing_words(&self, replacing: &Replacing) -> (String, String, Tone) {
        let edit = self.front.firestore.writing.edit(replacing.edit);
        let document = edit.map_or_else(String::new, |edit| short(edit.spot().id()));
        (
            tr!("Replace what is typed in {document}?", document = document),
            tr!(
                "The document in {name} takes its place, and what is typed is lost. Nothing is \
                 changed in the database before you save it.",
                name = replacing.loaded.name.as_str()
            ),
            Tone::Warning,
        )
    }
}
