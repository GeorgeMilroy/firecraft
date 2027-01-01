//! Persistent storage in the browser (SEC-077, LOC-034): the app asks the browser to keep its
//! data when the user first saves something in this page, says what the browser answered, and
//! **Settings → Data** shows the state with the warning the row asks for.
//!
//! The host gives a [`PersistentStorage`] where there is such a thing (the web); the desktop
//! gives none, and nothing of this is shown there.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use firecraft_engine::Notify;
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

/// What the browser answered, or that the call failed.
type Answer = Result<Persistence, ()>;

/// What is known of the browser so far.
#[derive(Default)]
struct Heard {
    /// The answer to the request, once it arrived.
    answered: Option<Answer>,
    /// The state Settings → Data shows, once there is one; read again each time Data opens.
    state: Option<Answer>,
    /// A read is under way.
    reading: bool,
    /// How many requests were answered. A read that began before the last answer is older than
    /// it, and is dropped; one that ends while the request still waits, as for the user, is not.
    answers: u32,
}

/// [`Heard`], shared with the tasks that wait for the browser.
type Shared = Arc<Mutex<Heard>>;

fn lock(heard: &Shared) -> MutexGuard<'_, Heard> {
    heard.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The request made at the first save, and the state read for Settings → Data.
#[derive(Default)]
pub struct Persist {
    port: Option<Arc<dyn PersistentStorage>>,
    /// The request was made in this page.
    asked: bool,
    heard: Shared,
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

    /// Asks the browser once, the first time the user saves something in this page (SEC-077), and
    /// wakes the interface with `wake` when it answered.
    pub fn saved(&mut self, spawner: &Arc<dyn Spawner>, wake: &Arc<dyn Notify>) {
        let Some(port) = &self.port else {
            return;
        };
        if self.asked {
            return;
        }
        let (shared, wake) = (Arc::clone(&self.heard), Arc::clone(wake));
        let request = port.request();
        let spawned = spawner.spawn(Box::pin(async move {
            let answer = request.await.map_err(|_| ());
            {
                let mut heard = lock(&shared);
                heard.answers = heard.answers.wrapping_add(1);
                heard.answered = Some(answer);
                // The answer is also the state Settings → Data shows from then on.
                heard.state = Some(answer);
            }
            wake.notify();
        }));
        // A request that never began asked nothing: the next save makes it.
        self.asked = spawned.is_ok();
        if spawned.is_err() {
            let mut heard = lock(&self.heard);
            // A read under way still says what it finds.
            if !heard.reading {
                let _ = heard.state.get_or_insert(Err(()));
            }
        }
    }

    /// The sentence that says what the browser answered to the request, once it has.
    pub fn answer(&self) -> Option<String> {
        let answer = lock(&self.heard).answered;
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

    /// Reads the state again, for Settings → Data: called when it opens, and not while it is
    /// drawn. Nothing is read while another read is under way. `wake` wakes the interface when the
    /// browser answered.
    pub fn read_again(&self, spawner: &Arc<dyn Spawner>, wake: &Arc<dyn Notify>) {
        let Some(port) = &self.port else {
            return;
        };
        let answers = {
            let mut heard = lock(&self.heard);
            if heard.reading {
                return;
            }
            heard.reading = true;
            heard.answers
        };
        let (shared, woken) = (Arc::clone(&self.heard), Arc::clone(wake));
        let state = port.state();
        let spawned = spawner.spawn(Box::pin(async move {
            let answer = state.await.map_err(|_| ());
            {
                let mut heard = lock(&shared);
                heard.reading = false;
                // A request answered meanwhile has the newer answer.
                if heard.answers == answers {
                    heard.state = Some(answer);
                }
            }
            woken.notify();
        }));
        if spawned.is_err() {
            {
                let mut heard = lock(&self.heard);
                heard.state = Some(Err(()));
                heard.reading = false;
            }
            wake.notify();
        }
    }

    /// What Settings → Data says: the state, once read, and the warnings; empty where the host
    /// keeps no data in a browser.
    pub fn sentences(&self) -> Vec<String> {
        let Some(port) = &self.port else {
            return Vec::new();
        };
        let state = lock(&self.heard).state;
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use firecraft_engine::Notify;
    use firecraft_model::{Category, Error, error_code};
    use firecraft_ports::fakes::FakeSpawner;
    use firecraft_ports::{BoxFuture, Spawner};
    use firecraft_testkit::covers;

    use super::{Persist, Persistence, PersistentStorage, sentences};

    const READING: &str = "Reading whether the browser keeps FireCraft's data.";
    const KEPT: &str = "The browser keeps FireCraft's data even when it runs short of space.";
    const NOT_KEPT: &str =
        "The browser has not agreed to keep FireCraft's data when it runs short of space.";
    const UNKNOWN: &str = "The browser does not say whether it keeps FireCraft's data.";

    /// A browser that does not keep the data until it is asked to, or the user changes it there.
    struct Browser {
        keeps: Arc<Mutex<Persistence>>,
        requests: AtomicUsize,
    }

    impl Browser {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                keeps: Arc::new(Mutex::new(Persistence::NotGranted)),
                requests: AtomicUsize::new(0),
            })
        }

        fn set(&self, keeps: Persistence) {
            *self.keeps.lock().unwrap() = keeps;
        }
    }

    impl PersistentStorage for Browser {
        fn request(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
            self.requests.fetch_add(1, Ordering::SeqCst);
            let keeps = Arc::clone(&self.keeps);
            Box::pin(async move {
                *keeps.lock().unwrap() = Persistence::Granted;
                Ok(Persistence::Granted)
            })
        }

        fn state(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
            let keeps = *self.keeps.lock().unwrap();
            Box::pin(async move { Ok(keeps) })
        }

        fn deletes_after_seven_days(&self) -> bool {
            false
        }
    }

    /// What is asked of a browser, on a spawner whose tasks run when the test says so.
    struct Page {
        persist: Persist,
        tasks: FakeSpawner,
        wakes: Arc<AtomicUsize>,
        wake: Arc<dyn Notify>,
    }

    impl Page {
        fn over(browser: &Arc<Browser>) -> Self {
            let persist = Persist::new(Some(browser.clone()));
            let wakes = Arc::new(AtomicUsize::new(0));
            let (counted, heard) = (Arc::clone(&wakes), Arc::clone(&persist.heard));
            let wake = Arc::new(move || {
                // What is woken may look at once.
                assert!(heard.try_lock().is_ok(), "it is woken under the lock");
                counted.fetch_add(1, Ordering::SeqCst);
            });
            Self {
                persist,
                tasks: FakeSpawner::new(),
                wakes,
                wake,
            }
        }

        /// Data opens, and the task of the read is `tasks`'.
        fn opens_on(&self, tasks: &FakeSpawner) {
            let spawner: Arc<dyn Spawner> = Arc::new(tasks.clone());
            self.persist.read_again(&spawner, &self.wake);
        }

        fn opens(&self) {
            self.opens_on(&self.tasks);
        }

        /// The user saves something.
        fn saves(&mut self) {
            let spawner: Arc<dyn Spawner> = Arc::new(self.tasks.clone());
            self.persist.saved(&spawner, &self.wake);
        }

        /// The browser answers everything that it was asked through the page's own tasks.
        fn answers(&self) {
            self.tasks.run_until_stalled();
        }

        /// The task that is spawned next is refused.
        fn refuses(&self) {
            let error = Error::new(Category::Internal, error_code!("tests.no_task"));
            self.tasks.faults().fail_next(FakeSpawner::SPAWN, error);
        }

        /// The first sentence, which says the state.
        fn says(&self) -> String {
            self.persist.sentences().remove(0)
        }

        fn woken(&self) -> usize {
            self.wakes.load(Ordering::SeqCst)
        }
    }

    #[test]
    fn the_state_is_read_each_time_data_opens_and_not_while_a_read_is_under_way() {
        covers!("SEC-077");
        let browser = Browser::new();
        let page = Page::over(&browser);
        page.opens();
        page.opens();
        assert_eq!(page.tasks.pending(), 1, "one read at a time");
        assert_eq!(page.says(), READING);
        page.answers();
        assert_eq!(page.says(), NOT_KEPT);
        // The user lets the browser keep the data, and opens Data again.
        browser.set(Persistence::Granted);
        page.opens();
        assert_eq!(page.says(), NOT_KEPT, "what is known stays until then");
        page.answers();
        assert_eq!(page.says(), KEPT);
    }

    #[test]
    fn a_read_that_cannot_start_says_so_and_the_next_one_is_made() {
        covers!("SEC-077");
        let page = Page::over(&Browser::new());
        page.refuses();
        page.opens();
        assert_eq!(page.says(), UNKNOWN);
        assert_eq!(page.woken(), 1);
        page.opens();
        page.answers();
        assert_eq!(page.says(), NOT_KEPT);
    }

    #[test]
    fn a_read_that_began_before_the_answer_to_the_request_does_not_replace_it() {
        covers!("SEC-077");
        let browser = Browser::new();
        let mut page = Page::over(&browser);
        // The read's task is another spawner's, so that it can end last.
        let slow = FakeSpawner::new();
        page.opens_on(&slow);
        page.saves();
        page.answers();
        assert_eq!(page.says(), KEPT);
        assert_eq!(slow.run_until_stalled(), 1);
        assert_eq!(page.says(), KEPT, "the older read came last");
        // It has ended all the same, and a read that begins after the answer counts.
        browser.set(Persistence::NotGranted);
        page.opens();
        page.answers();
        assert_eq!(page.says(), NOT_KEPT);
    }

    /// The browser may ask the user, who may let it wait: until then Data says what a read says,
    /// whether it began before the request or after it.
    #[test]
    fn the_state_is_read_while_the_request_waits_for_the_user() {
        covers!("SEC-077");
        for opens_first in [true, false] {
            let mut page = Page::over(&Browser::new());
            let reads = FakeSpawner::new();
            if opens_first {
                page.opens_on(&reads);
                page.saves();
            } else {
                page.saves();
                page.opens_on(&reads);
            }
            assert_eq!(reads.run_until_stalled(), 1);
            assert_eq!(page.says(), NOT_KEPT, "opens first: {opens_first}");
            page.opens_on(&reads);
            assert_eq!(reads.pending(), 1, "and is read again");
            // The user agrees while that read is on its way.
            page.answers();
            assert_eq!(page.says(), KEPT);
            reads.run_until_stalled();
            assert_eq!(page.says(), KEPT);
        }
    }

    #[test]
    fn each_answer_of_the_browser_wakes_the_interface_once() {
        covers!("SEC-077", "ARC-040");
        let mut page = Page::over(&Browser::new());
        page.opens();
        assert_eq!(page.woken(), 0);
        page.answers();
        assert_eq!(page.woken(), 1);
        page.saves();
        assert_eq!(page.woken(), 1);
        page.answers();
        assert_eq!(page.woken(), 2);
        page.saves();
        page.answers();
        assert_eq!(page.woken(), 2, "nothing was asked");
    }

    #[test]
    fn a_request_that_cannot_start_is_made_at_the_next_save_and_then_never_again() {
        covers!("SEC-077");
        let browser = Browser::new();
        let mut page = Page::over(&browser);
        page.refuses();
        page.saves();
        assert_eq!(page.says(), UNKNOWN);
        assert_eq!(page.persist.answer(), None, "nothing was asked");
        page.saves();
        page.answers();
        assert!(page.persist.answer().is_some());
        assert_eq!(page.says(), KEPT);
        let asked = browser.requests.load(Ordering::SeqCst);
        page.saves();
        assert_eq!(browser.requests.load(Ordering::SeqCst), asked);
    }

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
