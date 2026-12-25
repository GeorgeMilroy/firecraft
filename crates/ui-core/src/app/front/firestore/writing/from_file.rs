//! A document of a file that takes the place of what is typed in an editor (FS-221), after a
//! question when something typed would be lost (UX-365). Nothing is sent by it.

use firecraft_i18n::tr;

use super::super::document_files::{Loaded, why_not_loaded};
use super::{Answer, Sheet, Writing};
use crate::data_views::json::{fields_text, max_text_bytes};
use crate::dates;

/// The question before what is typed in an editor is replaced by a file.
pub struct Replacing {
    pub number: u64,
    /// The number of the editor.
    pub edit: u64,
    pub loaded: Loaded,
}

impl Writing {
    /// Loads a file into the editor `number`, or asks first when something typed there would be
    /// lost.
    ///
    /// # Errors
    ///
    /// Why it cannot be loaded there.
    pub(in super::super) fn take_file(
        &mut self,
        number: u64,
        loaded: Loaded,
    ) -> Result<(), String> {
        let Some(edit) = self.edit(number) else {
            return Err(tr!("The document is not being edited any more."));
        };
        if edit.verdict().changed && why_not_loaded(edit).is_none() {
            let sheet = Sheet::Replacing(Box::new(Replacing {
                number: self.number(),
                edit: number,
                loaded,
            }));
            self.open_sheet(sheet, true);
            return Ok(());
        }
        self.put_in(number, loaded)
    }

    fn put_in(&mut self, number: u64, loaded: Loaded) -> Result<(), String> {
        let Some(edit) = self.edit_mut(number) else {
            return Err(tr!("The document is not being edited any more."));
        };
        if let Some(why) = why_not_loaded(edit) {
            return Err(why);
        }
        let text = fields_text(&loaded.document.fields, &edit.this());
        let most = max_text_bytes(edit.drafts().borrow().edition());
        if text.len() > most {
            return Err(tr!(
                "Written out, its fields are larger than {limit}, the most that the editor takes.",
                limit = dates::size(most as u64)
            ));
        }
        edit.load(loaded, text);
        Ok(())
    }

    /// Takes the answer to the question that is open.
    pub(super) fn answer_replacing(&mut self, answer: Answer) {
        if !matches!(answer, Answer::Yes | Answer::No) {
            return;
        }
        let Some(Sheet::Replacing(replacing)) = self.sheets.pop() else {
            return;
        };
        if answer == Answer::No {
            return;
        }
        let name = replacing.loaded.name.clone();
        if let Err(why) = self.put_in(replacing.edit, replacing.loaded) {
            self.say_not_loaded(&name, &why);
        }
    }

    pub(in super::super) fn say_not_loaded(&mut self, name: &str, why: &str) {
        let said = tr!(
            "{name} was not loaded, and nothing was changed. {reason}",
            name = name,
            reason = why
        );
        self.say(crate::status::Status::Warning, said);
    }
}
