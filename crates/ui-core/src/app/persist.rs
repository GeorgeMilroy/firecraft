//! Persistent storage in the browser (SEC-077, LOC-034): the app asks the browser to keep its
//! data when the user first saves something in this page, says what the browser answered, and
//! **Settings → Data** shows the state with the warning the row asks for.
//!
//! The host gives a [`PersistentStorage`] where there is such a thing (the web); the desktop
//! gives none, and nothing of this is shown there.

use std::sync::{Arc, Mutex, PoisonError};

use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::{BoxFuture, MaybeSend, MaybeSync, Spawner};

/// What the browser answered about keeping the app's data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Persistence {
    /// The data is kept under storage pressure.
    Granted,
    /// It is not: the browser may clear it.
    NotGranted,
    /// The browser offers no such request.
    NotOffered,
}

/// The browser's persistent storage, as the host reaches it (`navigator.storage`).
pub trait PersistentStorage: MaybeSend + MaybeSync {
    /// Asks the browser to keep the data (`persist()`), which may ask the user (KC-339).
    fn request(&self) -> BoxFuture<'static, Result<Persistence, Error>>;
    /// Reads whether it does (`persisted()`), asking nothing.
    fn state(&self) -> BoxFuture<'static, Result<Persistence, Error>>;
    /// Whether this browser deletes a site's saved data after seven days of use without an
    /// interaction with the site, as Safari does (KC-340).
    fn deletes_after_seven_days(&self) -> bool;
}

/// An answer that has arrived, or the failure of the call.
type Slot = Arc<Mutex<Option<Result<Persistence, ()>>>>;

/// The request made at the first save, and the state read for Settings → Data.
#[derive(Default)]
pub struct Persist {
    port: Option<Arc<dyn PersistentStorage>>,
    /// The request was made in this page.
    asked: bool,
    /// Its answer, once it arrived.
    answered: Slot,
    /// The state read for Settings → Data, once read; read again each time Data opens.
    read: Slot,
    reading: bool,
}

impl Persist {
    pub fn new(port: Option<Arc<dyn PersistentStorage>>) -> Self {
        Self {
            port,
            ..Self::default()
        }
    }

    /// Whether the host keeps data in a browser that can be asked.
    pub fn offered(&self) -> bool {
        self.port.is_some()
    }

    /// Asks the browser once, the first time the user saves something in this page (SEC-077).
    pub fn saved(&mut self, spawner: &Arc<dyn Spawner>) {
        let Some(port) = &self.port else {
            return;
        };
        if self.asked {
            return;
        }
        self.asked = true;
        let slot = Arc::clone(&self.answered);
        // The answer is also the state Settings → Data shows from then on.
        let read = Arc::clone(&self.read);
        self.reading = true;
        let request = port.request();
        let _ = spawner.spawn(Box::pin(async move {
            let answer = request.await.map_err(|_| ());
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
            *read.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
        }));
    }

    /// The sentence that says what the browser answered to the request, once it has.
    pub fn answer(&self) -> Option<String> {
        let answer = *self.answered.lock().unwrap_or_else(PoisonError::into_inner);
        answer.map(|answer| match answer {
            Ok(Persistence::Granted) => {
                tr!("The browser agreed to keep FireCraft's data when it runs short of space.")
            }
            Ok(Persistence::NotGranted) => tr!(
                "The browser did not agree to keep FireCraft's data: it may clear it when it runs \
                 short of space. Settings → Data says what to do."
            ),
            Ok(Persistence::NotOffered) | Err(()) => tr!(
                "The browser could not say whether it keeps FireCraft's data. Settings → Data \
                 says what to do."
            ),
        })
    }

    /// Reads the state again, for Settings → Data.
    pub fn read_again(&mut self, spawner: &Arc<dyn Spawner>) {
        let Some(port) = &self.port else {
            return;
        };
        if self.reading {
            return;
        }
        self.reading = true;
        let slot = Arc::clone(&self.read);
        let state = port.state();
        let _ = spawner.spawn(Box::pin(async move {
            let answer = state.await.map_err(|_| ());
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
        }));
    }

    /// What Settings → Data says: the state, once read, and the warnings; empty where the host
    /// keeps no data in a browser.
    pub fn sentences(&self) -> Vec<String> {
        let Some(port) = &self.port else {
            return Vec::new();
        };
        let state = *self.read.lock().unwrap_or_else(PoisonError::into_inner);
        sentences(state, port.deletes_after_seven_days())
    }
}

/// What Settings → Data says for `state` (`None` while it is being read), with the warning of
/// SEC-077 when the data is not kept for certain, and the sentence about seven days whenever
/// `seven_days`, granted or not, until KC-341 settles whether persistence exempts the site.
#[must_use]
pub fn sentences(state: Option<Result<Persistence, ()>>, seven_days: bool) -> Vec<String> {
    let mut sentences = Vec::new();
    let kept = match state {
        None => {
            sentences.push(tr!("Reading whether the browser keeps FireCraft's data."));
            false
        }
        Some(Ok(Persistence::Granted)) => {
            sentences.push(tr!(
                "The browser keeps FireCraft's data even when it runs short of space."
            ));
            true
        }
        Some(Ok(Persistence::NotGranted)) => {
            sentences.push(tr!(
                "The browser has not agreed to keep FireCraft's data when it runs short of space."
            ));
            false
        }
        Some(Ok(Persistence::NotOffered) | Err(())) => {
            sentences.push(tr!(
                "The browser does not say whether it keeps FireCraft's data."
            ));
            false
        }
    };
    if !kept {
        sentences.push(tr!(
            "The browser may clear what FireCraft saved here. Export your settings to keep a copy."
        ));
    }
    if seven_days {
        sentences.push(tr!(
            "Safari deletes a site's saved data after seven days of use in which you did not open \
             the site, so open FireCraft at least once a week or export your settings."
        ));
    }
    sentences
}

#[cfg(test)]
mod tests {
    use super::{Persistence, sentences};
    use firecraft_testkit::covers;

    /// Whether persistence exempts a site is not settled (KC-341), so no answer of the browser
    /// takes the sentence away.
    #[test]
    fn safari_s_seven_days_are_said_whatever_the_browser_answered() {
        covers!("SEC-077");
        let warns = "The browser may clear what FireCraft saved here.";
        let days = "Safari deletes a site's saved data after seven days of use";
        for (state, is_kept) in [
            (None, false),
            (Some(Ok(Persistence::Granted)), true),
            (Some(Ok(Persistence::NotGranted)), false),
            (Some(Ok(Persistence::NotOffered)), false),
            (Some(Err(())), false),
        ] {
            for seven_days in [true, false] {
                let said = sentences(state, seven_days);
                let says = |text| said.iter().any(|it| it.starts_with(text));
                assert_eq!(says(days), seven_days, "{state:?}: {said:?}");
                assert_eq!(says(warns), !is_kept, "{state:?}: {said:?}");
            }
        }
    }
}
