//! **Save on this device**: keeping the service account key of one connection in the browser,
//! under the passphrase (SEC-076, SEC-078).
//!
//! FireCraft holds the key only as one that it cannot read, so the user gives it again. The key
//! and the passphrase are here only on their way: the view takes them from their fields, a file
//! goes from the picker to the engine, and each buffer erases itself. No text made here holds
//! either.

use std::sync::Arc;

use firecraft_engine::commands::connections::save::{
    OTHER_PRINCIPAL, SaveCredential, SaveCredentialOutput, SaveCredentialParams,
};
use firecraft_engine::commands::vault::VaultStatus;
use firecraft_engine::connections::view::{ConnectionView, MethodName};
use firecraft_engine::{Given, Invocation, Invoker, LeadsTo, Notify, StoreState};
use firecraft_i18n::tr;
use firecraft_model::{Category, Error, SecretBytes};
use firecraft_ports::{FilePicker, PlatformKind, Spawner, vault};

use super::Front;
use super::firestore::away::nothing_done;
use super::home::Outcome;
use crate::app::add::file::{self, Mailbox, Read};
use crate::app::add::secret::parameter;
use crate::app::add::words::key_refusal;
use crate::app::confirming::{leads_elsewhere, overtaken};
use crate::app::connections::Connections;
use crate::app::following::ended_after;
use crate::app::vault::why_not;
use crate::app::view::{self, ErrorReport, Load};
use crate::wire;

/// The key file that is being chosen, with the passphrase it is saved under.
struct Picking {
    file: Mailbox<Result<Option<Read>, Error>>,
    passphrase: SecretBytes,
}

/// A key on its way to the engine.
struct Running {
    /// The connection it is of.
    of: ConnectionView,
    invocation: Invocation<SaveCredentialOutput>,
    /// It is being written, which nothing stops any more.
    writes: bool,
    /// The user cancelled it.
    left: bool,
}

/// See the module documentation.
#[derive(Default)]
pub struct Saving {
    /// The connection whose key is asked for.
    pub target: Option<ConnectionView>,
    /// The connection that is asked about as soon as it is listed: the user chose it while adding.
    awaited: Option<String>,
    picking: Option<Picking>,
    running: Option<Running>,
    /// Why the last attempt failed.
    pub problem: Option<ErrorReport>,
    /// How many attempts failed: the view clears its fields after each.
    pub failures: u64,
    pub outcomes: Vec<Outcome>,
}

impl Saving {
    pub(super) fn ask(&mut self, view: &ConnectionView) {
        self.outcomes.clear();
        self.problem = None;
        self.target = Some(view.clone());
    }

    /// The user cancels. What runs is stopped before anything is written, and the question closes
    /// once the engine said that it was; while the key is being written, nothing is done.
    pub fn cancel(&mut self) {
        match &mut self.running {
            Some(running) if running.writes => {}
            Some(running) => {
                running.left = true;
                running.invocation.cancel();
            }
            None => self.close(),
        }
    }

    /// Closes the question when its connection leads elsewhere now, and gives back the name it had.
    /// A key on its way ends by itself: the engine refuses it.
    pub(super) fn close_elsewhere(&mut self, connections: &Connections) -> Option<String> {
        let target = self.target.as_ref().filter(|_| self.running.is_none())?;
        let now = connections.get(&target.id)?;
        if !leads_elsewhere(target, now) {
            return None;
        }
        let name = target.name.clone();
        self.close();
        Some(name)
    }

    /// Closes the question. A file that is chosen after that is dropped unread.
    fn close(&mut self) {
        self.target = None;
        self.picking = None;
        self.problem = None;
    }

    /// Why it cannot be cancelled now.
    #[must_use]
    pub fn cannot_cancel(&self) -> Option<String> {
        let running = self.running.as_ref()?;
        if running.writes {
            Some(tr!("The key is being written."))
        } else {
            running.left.then(|| tr!("It is being cancelled."))
        }
    }

    /// Whether a key was given and its saving has not ended, or its file is being chosen.
    #[must_use]
    pub const fn is_working(&self) -> bool {
        self.picking.is_some() || self.running.is_some()
    }

    fn send(&mut self, engine: &Invoker, key: &SecretBytes, passphrase: &SecretBytes) {
        let Some(target) = &self.target else {
            return;
        };
        let params = SaveCredentialParams {
            connection: target.id.clone(),
            key: parameter(key),
            passphrase: parameter(passphrase),
        };
        self.running = Some(Running {
            of: target.clone(),
            invocation: engine.call_confirming::<SaveCredential>(
                params,
                Given::default().prepared_for(LeadsTo::of(target)),
            ),
            writes: false,
            left: false,
        });
    }

    /// Saves `key`, the text of the key file, under `passphrase`.
    pub fn save(&mut self, engine: &Invoker, key: &SecretBytes, passphrase: &SecretBytes) {
        if !self.is_working() {
            self.problem = None;
            self.send(engine, key, passphrase);
        }
    }

    /// Asks for the key file, and saves its key under `passphrase` as soon as it is read.
    fn save_file(
        &mut self,
        picker: Arc<dyn FilePicker>,
        spawner: &Arc<dyn Spawner>,
        wake: &Arc<dyn Notify>,
        passphrase: SecretBytes,
    ) {
        if self.is_working() || self.target.is_none() {
            return;
        }
        self.problem = None;
        let file = Mailbox::new();
        let (answer, wake) = (file.clone(), Arc::clone(wake));
        let spawned = spawner.spawn(Box::pin(async move {
            answer.put(file::pick(picker).await);
            wake.notify();
        }));
        match spawned {
            Ok(_) => self.picking = Some(Picking { file, passphrase }),
            Err(error) => self.failed(refusal(&error)),
        }
    }

    fn failed(&mut self, problem: ErrorReport) {
        self.failures = self.failures.saturating_add(1);
        self.problem = Some(problem);
    }

    /// Takes in what has ended.
    pub(super) fn follow(&mut self, engine: &Invoker, connections: &Connections) {
        let listed = |id: &mut String| connections.get(id).is_some();
        if let Some(id) = self.awaited.take_if(listed)
            && let Some(view) = connections.get(&id)
        {
            self.ask(view);
        }
        // While it only cannot be read, what was typed stays (LOC-015).
        let gone = |target: &mut ConnectionView| {
            connections.get(&target.id).is_none() && connections.unread(&target.id).is_none()
        };
        if self.target.take_if(gone).is_some() {
            self.close();
        }
        let picked = self.picking.as_ref().and_then(|it| it.file.take());
        if let Some(result) = picked
            && let Some(picking) = self.picking.take()
        {
            match result {
                Ok(Some(read)) => self.send(engine, &read.bytes, &picking.passphrase),
                Ok(None) => self.failed(view::said(tr!("No key file was chosen."))),
                Err(error) => self.failed(refusal(&error)),
            }
        }
        let Some(running) = &mut self.running else {
            return;
        };
        let writes = &mut running.writes;
        let result = ended_after(&mut running.invocation, |told| *writes = told.done > 0);
        let Some(result) = result else {
            return;
        };
        let Some(Running { of, left, .. }) = self.running.take() else {
            return;
        };
        // The question may have closed meanwhile, or the user turned away from it.
        let asked = !left && self.target.as_ref().is_some_and(|it| it.id == of.id);
        if !asked && !matches!(result, Err(ref error) if error.category() == Category::Cancelled) {
            self.outcomes.push(late(&of.name, &result, left));
        }
        match result {
            Ok(_) if asked => {
                self.outcomes.push(Outcome::Done(tr!(
                    "The key of {name} is saved in this browser, protected by your passphrase.",
                    name = of.name
                )));
                self.close();
            }
            Err(error) if asked => self.failed(refusal(&error)),
            _ if left => self.close(),
            _ => {}
        }
    }
}

/// How the saving of the key of `name` ended that nothing on the screen tells of any more, since
/// the user `left` it or its connection went.
fn late(name: &str, result: &Result<SaveCredentialOutput, Error>, left: bool) -> Outcome {
    match result {
        Ok(_) if left => Outcome::Done(tr!(
            "The key of {name} was already being written when you cancelled, so it is saved in \
             this browser, protected by your passphrase.",
            name = name
        )),
        Ok(_) => Outcome::Done(tr!(
            "The key of {name} is saved in this browser, protected by your passphrase.",
            name = name
        )),
        Err(error) => {
            let why = refusal(error);
            Outcome::Failed(ErrorReport {
                message: tr!(
                    "The key of {name} was not saved. {reason}",
                    name = name,
                    reason = why.message
                ),
                ..why
            })
        }
    }
}

/// Why the key was not saved.
fn refusal(error: &Error) -> ErrorReport {
    let code = error.code();
    if let Some(overtaken) = overtaken(error) {
        view::stated_alone(error, overtaken)
    } else if code == OTHER_PRINCIPAL {
        view::stated_alone(
            error,
            tr!(
                "This is the key of another service account than the one the connection uses. \
                 Nothing was saved."
            ),
        )
    } else if code == vault::NOT_SET {
        view::stated_alone(error, no_passphrase())
    } else if code == vault::NOT_AT_ROOT {
        view::stated_alone(error, below_root())
    } else if code.as_str().starts_with(wire!("auth.key_file")) {
        view::stated_alone(error, key_refusal(error, &tr!("The key")))
    } else if code.as_str().starts_with(wire!("vault")) {
        why_not(error)
    } else {
        view::report(error, &tr!("The key was not saved."))
    }
}

fn no_passphrase() -> String {
    tr!("Saving a key needs a passphrase. Set one in Settings, Data.")
}

fn below_root() -> String {
    tr!(
        "A key can be saved only where FireCraft runs at the root of its site, not in a folder of \
         it."
    )
}

/// Whether the key of a connection can be saved on this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Keeping {
    /// It is saved already.
    Saved,
    Offered,
    /// Not now, and why.
    Not(String),
}

impl Front {
    /// Why no key can be saved in this browser now, or `None` when one can.
    #[must_use]
    pub fn cannot_save_keys(&self) -> Option<String> {
        if !matches!(self.store_state(), StoreState::Ready { .. }) {
            return Some(self.blocked().unwrap_or_else(session_only));
        }
        let status: &VaultStatus = match self.vault.status() {
            Some(Load::Ready(status)) => status,
            Some(Load::Failed(_)) => {
                return Some(tr!(
                    "Whether a passphrase is set could not be read. Settings, Data says why."
                ));
            }
            None | Some(Load::Loading) => {
                return Some(tr!("FireCraft is reading whether a passphrase is set."));
            }
        };
        if status.can_save_credentials {
            None
        } else if status.below_root {
            Some(below_root())
        } else if status.state == wire!("no_passphrase") {
            Some(no_passphrase())
        } else {
            Some(session_only())
        }
    }

    /// Whether the key of `view` can be saved; `None` where that is not offered at all: outside
    /// the web app, and for another kind of credential (SEC-076).
    #[must_use]
    pub fn keeping(&self, view: &ConnectionView) -> Option<Keeping> {
        if self.platform != PlatformKind::Web || view.method != MethodName::ServiceAccountKey {
            return None;
        }
        if let Some(Load::Ready(status)) = self.vault.status() {
            let mut saved = status.saved_credentials.iter();
            if saved.any(|saved| saved.connection == view.id) {
                return Some(Keeping::Saved);
            }
        }
        Some(
            self.cannot_save_keys()
                .map_or(Keeping::Offered, Keeping::Not),
        )
    }

    pub(super) fn ask_to_save(&mut self, id: &str) {
        if let Some(view) = self.connections.get(id)
            && self.keeping(view) == Some(Keeping::Offered)
        {
            self.saving.ask(view);
        }
    }

    /// Asks about the connection `id` once it is listed, as the user chose while adding it.
    pub(super) fn save_once_added(&mut self, id: &str) {
        self.saving.awaited = Some(id.to_owned());
        // It may be listed already, and then nothing else tells.
        self.wake.notify();
    }

    /// Saves the key: `key` when its text was given, and otherwise that of a file the user
    /// chooses next.
    pub fn save_key(&mut self, key: Option<&SecretBytes>, passphrase: SecretBytes) {
        let target = self.saving.target.as_ref();
        if let Some(why) = target.and_then(|it| self.connections.view(&it.id).err()) {
            self.saving.failed(view::said(nothing_done(&why)));
            return;
        }
        match (key, self.files.clone()) {
            (Some(key), _) => self.saving.save(&self.engine, key, &passphrase),
            (None, Some(picker)) => {
                self.saving
                    .save_file(picker, &self.spawner, &self.wake, passphrase);
            }
            (None, None) => {}
        }
    }
}

fn session_only() -> String {
    tr!("This tab saves nothing now, so no key either.")
}
