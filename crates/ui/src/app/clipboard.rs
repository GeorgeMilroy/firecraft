//! Emptying the clipboard when the user accepts the offer of SEC-033, after a pasted key
//! (CON-010) or a pasted OAuth client (CON-129).
//!
//! The web host gives a [`ClipboardWriter`]: the browser may refuse the write, and only its
//! answer says whether the clipboard was emptied, so the interface waits for it and says what
//! happened. The desktop gives none: the toolkit writes the system clipboard (KC-412).

use std::sync::{Arc, Mutex, PoisonError};

use egui::Ui;
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::{BoxFuture, MaybeSend, MaybeSync};

use super::screens::Screens;
use crate::components::chip::Status;
use crate::components::feedback;
use crate::tokens::space;

/// The browser's clipboard, as the host reaches it (`navigator.clipboard`).
pub trait ClipboardWriter: MaybeSend + MaybeSync {
    /// Writes `text` to the clipboard (`writeText`); fails when the browser refuses.
    fn write_text(&self, text: String) -> BoxFuture<'static, Result<(), Error>>;
}

/// Whether a write has been answered: `Some(true)` once it was done, `Some(false)` once it was
/// refused.
type Answer = Arc<Mutex<Option<bool>>>;

/// Where the offer to empty the clipboard is.
#[derive(Clone, Debug, Default)]
pub(crate) enum Emptying {
    /// No offer.
    #[default]
    None,
    /// The offer is shown.
    Offered,
    /// The user accepted it, and the browser has not answered yet.
    Writing(Answer),
    /// The clipboard was emptied.
    Emptied,
    /// The browser refused to write it.
    Refused,
}

/// The words of the offer and of what became of it, for what was pasted.
pub(crate) struct Words {
    /// The offer, beside **Clear the clipboard**.
    pub offer: String,
    /// The clipboard was emptied.
    pub emptied: String,
    /// The browser refused to empty it.
    pub refused: String,
}

impl Emptying {
    /// Shows the offer, or what became of it, in `words`. Accepting it writes empty text: through
    /// the host's [`ClipboardWriter`] where there is one, whose answer decides what is said, and
    /// through the toolkit otherwise.
    pub(crate) fn show(&mut self, ui: &mut Ui, screens: &Screens, words: &Words) {
        if let Self::Writing(answer) = self {
            let answered = *answer.lock().unwrap_or_else(PoisonError::into_inner);
            match answered {
                Some(true) => *self = Self::Emptied,
                Some(false) => *self = Self::Refused,
                None => ui.ctx().request_repaint(),
            }
        }
        match self {
            Self::None | Self::Writing(_) => return,
            Self::Offered => {
                let clear = feedback::banner(
                    ui,
                    Status::Warning,
                    &words.offer,
                    Some(&tr!("Clear the clipboard")),
                );
                if clear {
                    *self = empty(ui, screens);
                }
            }
            Self::Emptied => {
                feedback::banner(ui, Status::Info, &words.emptied, None);
            }
            Self::Refused => {
                feedback::banner(ui, Status::Warning, &words.refused, None);
            }
        }
        ui.add_space(space::S);
    }
}

/// Writes empty text to the clipboard, and where that stands.
fn empty(ui: &Ui, screens: &Screens) -> Emptying {
    let Some(port) = &screens.clipboard else {
        // Copying nothing is the one way the toolkit writes the clipboard.
        ui.ctx().copy_text(String::new());
        return Emptying::Emptied;
    };
    let answer: Answer = Arc::default();
    let slot = Arc::clone(&answer);
    let ctx = ui.ctx().clone();
    let write = port.write_text(String::new());
    let _ = screens.spawner.spawn(Box::pin(async move {
        let done = write.await.is_ok();
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(done);
        ctx.request_repaint();
    }));
    Emptying::Writing(answer)
}
