//! The start of the page, in the order the crate documentation gives, up to what an interface is
//! made from. It draws nothing and names no interface library.

use std::sync::Arc;

use firecraft_engine::{
    About, BuildInfo, Engine, NetworkPorts, Notify, Place, Ports, StorePorts, commands,
};
use firecraft_model::Error;
use firecraft_platform_web::canonical::{self, Canonical};
use firecraft_platform_web::page::{self, Framing, Preferences};
use firecraft_platform_web::{
    BrowserClock, BrowserSpawner, BrowserTimeFormat, PLATFORM, TakeOver, WebFilePicker, WebOpener,
    WebSigner, agent, capabilities_here, leaving, session_only,
};
use firecraft_ports::{
    CapabilityReport, Clock, FilePicker, LocalTimeFormat, Logger, Opener, RingBufferSink, Spawner,
    install_crash_hook, shared,
};
use firecraft_ui_core::app::capability::{Browser, NotCanonical};
use firecraft_ui_core::app::persist::PersistentStorage;
use firecraft_ui_core::app::{System, page as texts};
use firecraft_ui_core::appearance::{Motion, Pointer};

use crate::store;

/// A page that may run the app: nothing was asked of the network yet, and nothing opened.
pub struct Opened {
    logger: Logger,
    clock: Arc<BrowserClock>,
    /// What the page offers of what keeping data needs.
    report: CapabilityReport,
    signer: Arc<WebSigner>,
    network: NetworkPorts,
}

/// Steps 1 to 3 of the start. A toolkit that installs a panic hook of its own must have done so
/// before: the crash hook installed here replaces it, so that no panic's message is printed or
/// kept (SEC-043).
///
/// `None` inside a frame of another origin: the page says why, and the host does nothing more
/// (SEC-075).
#[must_use]
pub fn open() -> Option<Opened> {
    let sink = Arc::new(RingBufferSink::default());
    let clock = Arc::new(BrowserClock);
    install_crash_hook(
        sink.clone(),
        clock.clone(),
        firecraft_model::package_version!(),
        PLATFORM,
        Box::new(|_| page::crashed(&texts::crashed())),
    );

    // A page shown again out of the browser's back/forward cache had its store closed and its
    // lock let go when it was left (LOC-069): it loads again, and opens the store as any start.
    leaving::web::reload_when_shown_again();

    if page::framing() == Framing::OtherOrigin {
        page::refuse(&texts::framed_refusal());
        return None;
    }
    page::describe(&texts::accessibility_notice());
    // The release this origin serves, readable from the page (REL-031).
    page::mark_version(env!("CARGO_PKG_VERSION"));

    let logger = Logger::new(sink, clock.clone());
    // What the page offers of what keeping data needs, read once before anything is opened: a
    // page that lacks any of it starts in session-only mode, with no store, and the interface
    // names what is missing from this report (SEC-125).
    let report = capabilities_here();
    let signer = store::signer();
    let network = store::network(&logger, Arc::clone(&signer));
    Some(Opened {
        logger,
        clock,
        report,
        signer,
        network,
    })
}

impl Opened {
    /// Step 4: whether this origin is the deployment's canonical one, which decides whether the
    /// page keeps anything (REL-034). `None` when the page goes to the canonical origin instead:
    /// the host does nothing more.
    pub async fn settle(self) -> Option<Settled> {
        // At an origin that is not the deployment's canonical one the page reads and saves no
        // local data, and sends the user to the canonical origin; it decides before anything is
        // opened (REL-034). Without the deployment's file, this origin is canonical.
        // The interface says which of the two reasons kept it from saving (REL-034).
        let mut asked = true;
        let not_canonical = match canonical::check().await {
            (Canonical::Here, _) => None,
            // No secure context: the file was not asked for (SEC-021). The page keeps nothing, and
            // the interface says so with the reason of the report (SEC-125).
            (Canonical::NotAsked, _) => {
                asked = false;
                None
            }
            (Canonical::Elsewhere(origin), path) => {
                page::mark_not_canonical("elsewhere");
                if page::go_to(&canonical::target(&origin, &path)).is_ok() {
                    return None;
                }
                Some(NotCanonical::Elsewhere)
            }
            (Canonical::Unreadable, _) => {
                page::mark_not_canonical("unreadable");
                Some(NotCanonical::Unreadable)
            }
        };
        let take_over = TakeOver::new();
        let keeps_data = asked && not_canonical.is_none();
        let store = (keeps_data && session_only(&self.report).is_none())
            .then(|| store::ports(&self.signer, &take_over));
        // Whether this browser lets an HTTPS page reach this computer's emulators (CON-030):
        // read from what the browser says of itself, and decided by the interface.
        let (kind, secure) = agent::here();
        let browser = match kind {
            agent::Kind::Safari => Browser::Safari,
            agent::Kind::AsksOrAllows => Browser::AsksOrAllows,
        };
        Some(Settled {
            logger: self.logger,
            clock: self.clock,
            report: self.report,
            network: self.network,
            store,
            take_over,
            browser: (browser, secure),
            not_canonical,
        })
    }
}

/// A page that knows whether it keeps data. Nothing is opened yet.
pub struct Settled {
    logger: Logger,
    clock: Arc<BrowserClock>,
    report: CapabilityReport,
    network: NetworkPorts,
    store: Option<StorePorts>,
    take_over: TakeOver,
    browser: (Browser, bool),
    not_canonical: Option<NotCanonical>,
}

impl Settled {
    /// Step 5: the engine, and the store opened on a task. `notify` asks the interface for a
    /// frame.
    ///
    /// # Errors
    ///
    /// When the engine's commands cannot be registered.
    pub fn run(self, notify: Arc<dyn Notify>) -> Result<Running, Error> {
        let registry = commands::registry(About {
            build: BuildInfo::this_build(),
            platform: PLATFORM,
            capabilities: self.report.clone(),
        })?;
        let ports = Ports {
            spawner: Arc::new(BrowserSpawner),
            clock: self.clock.clone(),
            logger: self.logger,
        };
        let opens_store = self.store.is_some();
        let engine = Engine::with_network(
            registry,
            ports,
            self.store,
            Some(self.network),
            Some(notify),
        );
        // Whether this page is at the root of its origin: below it, nothing that other content of
        // the origin could use is saved or read (SEC-079).
        engine.set_place(if canonical::at_root(&page::path()) {
            Place::Root
        } else {
            Place::BelowRoot
        });
        // The days of the usage history follow the browser's time zone (ARC-072); told before the
        // store opens, since the history's writer starts with it.
        engine.set_time_format(shared(BrowserTimeFormat));
        if opens_store {
            // Opened on a task, as on desktop: the interface reads the state it ends in from the
            // engine. The web never looks for emulators at start (CON-117).
            let open = engine.open_store();
            let _ = BrowserSpawner.spawn(Box::pin(async move {
                let _ = open.await;
            }));
        }
        Ok(Running {
            engine,
            capabilities: self.report,
            spawner: Arc::new(BrowserSpawner),
            files: Arc::new(WebFilePicker),
            // An address opens in a new tab only from the user's own click; when the browser
            // blocks it, the address stays shown to copy (CON-100, SEC-011).
            opener: shared(WebOpener::new()),
            // Asked to keep the data at the first save, and shown in Settings → Data (SEC-077); a
            // page that keeps nothing has nothing to ask about.
            storage: opens_store
                .then(|| shared(store::BrowserStorage) as Arc<dyn PersistentStorage>),
            clock: self.clock,
            // The browser's time zone and clock (ARC-072).
            time_format: shared(BrowserTimeFormat),
            browser: self.browser,
            not_canonical: self.not_canonical,
            // What About and the diagnostics bundle say of this page (SEC-073, ARC-082).
            origin: page::origin(),
            take_over: self.take_over,
        })
    }
}

/// What an interface in the page is made from: everything its host needs that is not of its
/// toolkit.
pub struct Running {
    pub engine: Engine,
    pub capabilities: CapabilityReport,
    pub spawner: Arc<dyn Spawner>,
    pub files: Arc<dyn FilePicker>,
    pub opener: Arc<dyn Opener>,
    /// `None` on a page that keeps nothing.
    pub storage: Option<Arc<dyn PersistentStorage>>,
    pub clock: Arc<dyn Clock>,
    pub time_format: Arc<dyn LocalTimeFormat>,
    /// The browser, and whether the page came over a secure connection.
    pub browser: (Browser, bool),
    /// Why this origin keeps nothing, when it is not the deployment's canonical one.
    pub not_canonical: Option<NotCanonical>,
    pub origin: Option<String>,
    /// The engine's opening of the store takes it from another tab during the asking of this
    /// (ARC-045), which only the user's own choice may start.
    pub take_over: TakeOver,
}

impl Running {
    /// What an interface calls when the user chooses to take the saved data from the tab that has
    /// it (ARC-045): the engine opens the store again, and this one opening takes it.
    #[must_use]
    pub fn takes_over(&self) -> Arc<dyn Notify> {
        let (engine, take_over) = (self.engine.clone(), self.take_over.clone());
        shared(move || {
            let (open, take_over) = (engine.open_store(), take_over.clone());
            let _ = BrowserSpawner.spawn(Box::pin(async move {
                let _ = take_over.during(open).await;
            }));
        })
    }
}

/// What the browser reports of the user's preferences now, as the interface takes it. A browser
/// without `matchMedia` cannot say whether motion is to be reduced, and Settings then says what
/// following the system means.
#[must_use]
pub fn system(preferences: &Preferences) -> System {
    System {
        motion: preferences.reduced_motion().map(|reduced| {
            if reduced {
                Motion::Reduced
            } else {
                Motion::Full
            }
        }),
        pointer: if preferences.coarse_pointer() {
            Pointer::Coarse
        } else {
            Pointer::Fine
        },
    }
}
