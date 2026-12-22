//! The masked field where a key or a token is pasted (CON-010, CON-012, CON-026), and the
//! secret that Add connection keeps between its steps.
//!
//! The field's text is the one copy of a pasted secret that the interface owns: it is erased
//! when it is taken, when the field is emptied and when the field is dropped, and egui's own
//! memory of the field, which holds the cursor and an undo history of earlier values, is
//! removed at the same moments (CON-012). The field is egui's password field: it draws bullets,
//! gives assistive technology the bullets and never the text, refuses to copy or cut, and tells
//! the system's input method that a password is being typed.
//!
//! What cannot be erased, because egui makes it and frees it unerased: the copy of the text
//! that the field takes each frame to tell whether it changed, the text of a paste event, the
//! snapshots its undo history held before it was removed, and the buffers a growing text left
//! behind. The field's text is given room for the largest key file at once, so that typing or
//! pasting up to that size never moves it.

use egui::{Id, Response, RichText, TextEdit, Ui};
use firecraft_model::SecretBytes;
use firecraft_model::secret::erase;

use super::{FIELD_HINT, FIELD_LABEL, KEY_FILE_LIMIT};
use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::fonts::Type;
use crate::tokens;
use crate::tokens::color::Palette;

/// A masked single-line field holding a secret.
pub(crate) struct SecretField {
    id: Id,
    text: String,
}

impl SecretField {
    /// An empty field whose egui memory lives under `id`.
    pub(crate) fn new(id: Id) -> Self {
        Self {
            id,
            text: String::with_capacity(KEY_FILE_LIMIT.saturating_add(1)),
        }
    }

    /// Whether nothing but white space was pasted.
    pub(crate) fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Shows the field under `label`, with `hint` below it, disabled with its reason when
    /// `disabled` says why.
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        label: &str,
        hint: &str,
        disabled: Option<&str>,
    ) -> Response {
        let palette = *Palette::of(ui.visuals().dark_mode);
        let look = Look::of(ui.ctx());
        ui.vertical(|ui| {
            let label_response = ui.label(
                RichText::new(label)
                    .text_style(Type::Small.style())
                    .color(FIELD_LABEL.color(&palette)),
            );
            let response = crate::components::styled(ui, |ui| {
                crate::preview::settle(ui);
                let edit = TextEdit::singleline(&mut self.text)
                    .id(self.id)
                    .password(true)
                    .desired_width(tokens::text::FIELD_WIDTH.min(ui.available_width()).max(0.0))
                    .min_size(egui::vec2(look.min_target(), look.control_height()));
                ui.add_enabled(disabled.is_none(), edit)
            })
            .labelled_by(label_response.id);
            ui.label(
                Type::Caption
                    .wrapped(hint)
                    .color(FIELD_HINT.color(&palette)),
            );
            a11y::describe(&response, hint);
            match disabled {
                Some(reason) => a11y::explain_disabled(ui, &response, reason),
                None => response,
            }
        })
        .inner
    }

    /// Moves the text out as a secret, without a copy, and empties the field with its memory.
    pub(crate) fn take(&mut self, ctx: &egui::Context) -> SecretBytes {
        let text = std::mem::replace(
            &mut self.text,
            String::with_capacity(KEY_FILE_LIMIT.saturating_add(1)),
        );
        forget(ctx, self.id);
        SecretBytes::new(text.into_bytes())
    }

    /// Erases the text and egui's memory of the field: its cursor and its undo history.
    pub(crate) fn clear(&mut self, ctx: &egui::Context) {
        drop(self.take(ctx));
    }
}

impl Drop for SecretField {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.text).into_bytes();
        erase(&mut bytes);
    }
}

/// Removes what egui keeps of the field `id` between frames, the undo history among it.
fn forget(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|data| data.remove::<egui::text_edit::TextEditState>(id));
}

/// A copy of `secret` as the engine's secret parameter: the copy is made once into a buffer of
/// its exact size and moved into the parameter, which erases it when the engine drops it. Text
/// that is not UTF-8 is sent as what it decodes to, so that the engine refuses it as not JSON.
pub(crate) fn parameter(secret: &SecretBytes) -> firecraft_engine::SecretText {
    let bytes = secret.expose().to_vec();
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            let mut bytes = error.into_bytes();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            erase(&mut bytes);
            text
        }
    };
    firecraft_engine::SecretText::new(text)
}
