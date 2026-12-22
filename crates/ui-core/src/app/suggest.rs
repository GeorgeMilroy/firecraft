//! The sign-ins found on this device, offered as suggestions (CON-126): the Google Cloud CLI
//! with its Application Default Credentials, and the key file `GOOGLE_APPLICATION_CREDENTIALS`
//! names. Add connection's method chooser and first run show them, on desktop only.
//!
//! Finding them is `connections.detect_gcloud`, which looks by path only: it runs no program,
//! contacts no host and reads no file's contents. Choosing a suggestion leads to its method
//! with the path shown, and nothing is run or read before the user confirms there: the Google
//! Cloud CLI's location is confirmed by its full path (SEC-126), and the key file is read only
//! when the user asks for it, then judged as any key (CON-010, SEC-006).

use firecraft_engine::Invocation;
use firecraft_engine::commands::gcloud::{DetectGcloud, DetectOutput, DetectParams};

use super::following::ended;

/// What the user chose among the suggestions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chosen {
    /// The Google Cloud CLI's sign-in: its method, which examines the location found.
    Gcloud,
    /// The key file at this path, cleaned as the engine gives it: the key method, which reads
    /// it only when the user asks.
    KeyFile(String),
}

/// The suggestions, and the search for them.
#[derive(Default)]
pub struct Suggestions {
    looking: Option<Invocation<DetectOutput>>,
    found: Option<DetectOutput>,
}

impl Suggestions {
    /// Looks again for what the device holds, where suggestions are offered: on desktop, where
    /// the Google Cloud CLI can be run. What was found before stays shown until the answer.
    pub fn look(&mut self, screens_engine: &firecraft_engine::Invoker, offered: bool) {
        if !offered {
            self.found = None;
            return;
        }
        if let Some(looking) = self.looking.take() {
            looking.cancel();
        }
        self.looking = Some(screens_engine.call::<DetectGcloud>(DetectParams {}));
    }

    /// Takes in the search's answer. A search that failed offers nothing: the methods are
    /// there all the same.
    pub fn follow(&mut self) {
        if let Some(looking) = &mut self.looking
            && let Some(result) = ended(looking)
        {
            self.looking = None;
            self.found = result.ok();
        }
    }

    /// The Google Cloud CLI's location, when it was found with its Application Default
    /// Credentials.
    pub fn gcloud(&self) -> Option<&str> {
        let found = self.found.as_ref()?;
        if !found.application_default_credentials {
            return None;
        }
        found
            .found
            .as_ref()
            .map(|location| location.details.as_str())
    }

    /// The key file `GOOGLE_APPLICATION_CREDENTIALS` names, when a file is there.
    pub fn key_file(&self) -> Option<&str> {
        let file = self.found.as_ref()?.credentials_file.as_ref()?;
        file.exists.then_some(file.path.details.as_str())
    }

    /// Whether there is anything to suggest.
    pub fn any(&self) -> bool {
        self.gcloud().is_some() || self.key_file().is_some()
    }
}
