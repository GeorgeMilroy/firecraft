//! The dialog that asks for a key once more, to save it in the browser (SEC-076, SEC-078). What
//! is typed leaves the masked fields when it is sent, and is erased.

use firecraft_i18n::tr;
use firecraft_ui_core::app::add::KEY_FILE_LIMIT;
use firecraft_ui_core::app::front::Front;
use gpui::prelude::*;
use gpui::{Context, Div, Entity, Window};

use super::AppView;
use super::home::guarded;
use super::parts::{failure, loading, rows_of};
use super::settings::dialogs::{in_use, secret_field};
use crate::components::button::{Button, Kind};
use crate::components::field::{Breaks, TextField};
use crate::theme::Theme;

pub(super) struct SaveKey {
    /// The text of the key file; empty when the file is to be chosen.
    pub(super) key: Entity<TextField>,
    passphrase: Entity<TextField>,
    /// How many attempts had failed when the fields were last cleared.
    failures: u64,
}

impl SaveKey {
    pub(super) fn new(failures: u64, window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let key = cx.new(|cx| {
            TextField::new(tr!("Text of the key file"), Breaks::Kept, window, cx)
                .masked(None)
                .limit(KEY_FILE_LIMIT)
                .hint(tr!(
                    "Leave it empty to choose the file instead: FireCraft then asks for it."
                ))
        });
        Self {
            key,
            passphrase: secret_field(tr!("Passphrase"), window, cx),
            failures,
        }
    }

    pub(super) fn all(&self) -> [&Entity<TextField>; 2] {
        [&self.key, &self.passphrase]
    }

    /// Takes what is typed out of the fields and hands it on.
    pub(super) fn send(&self, front: &mut Front, window: &mut Window, cx: &mut Context<AppView>) {
        if front.saving.is_working() {
            return;
        }
        let missing = if self.key.read(cx).is_blank() && front.files.is_none() {
            Some(&self.key)
        } else {
            Some(&self.passphrase).filter(|field| field.read(cx).is_blank())
        };
        if let Some(missing) = missing.cloned() {
            missing.update(cx, |missing, cx| missing.focus(window, cx));
            return;
        }
        let given = !self.key.read(cx).is_blank();
        let key = self.key.update(cx, |key, cx| key.take_secret(cx));
        let passphrase = self
            .passphrase
            .update(cx, |passphrase, cx| passphrase.take_secret(cx));
        front.save_key(given.then_some(&key), passphrase);
    }

    pub(super) fn sync(&mut self, failures: u64, working: bool, cx: &mut Context<AppView>) {
        let failed = failures != self.failures;
        self.failures = failures;
        for field in [&self.key, &self.passphrase] {
            field.update(cx, |field, cx| {
                if failed {
                    let _ = field.take_secret(cx);
                }
                field.set_usable(in_use(working), cx);
            });
        }
    }
}

impl AppView {
    pub(super) fn save_key_body(
        &self,
        fields: &SaveKey,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let saving = &self.front.saving;
        let working = saving.is_working();
        let blank = |field: &Entity<TextField>| field.read(cx).is_blank();
        let why = if working {
            Some(tr!("Wait until the key was saved."))
        } else if blank(&fields.passphrase) {
            Some(tr!("Type the passphrase first."))
        } else if blank(&fields.key) && self.front.files.is_none() {
            Some(tr!("Paste the text of the key file first."))
        } else {
            None
        };
        let label = if blank(&fields.key) && self.front.files.is_some() {
            tr!("Choose the file and save")
        } else {
            tr!("Save the key")
        };
        let problem = saving
            .problem
            .as_ref()
            .map(|problem| failure("not-saved", problem, Vec::new(), theme));
        let body = body
            .children(problem)
            .child(rows_of(
                fields.all().map(|field| field.clone().into_any_element()),
                theme,
            ))
            .children(working.then(|| loading("saving-key", &tr!("Saving the key"), theme)));
        let save = Button::new("confirm", label).kind(Kind::Primary);
        (body, guarded(save, why.as_deref()))
    }
}
