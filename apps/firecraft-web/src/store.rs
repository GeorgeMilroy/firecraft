//! The store's and the network's adapters for the engine, in the browser: the store in the
//! page's IndexedDB under the Web Lock, its keys as WebCrypto keys that script cannot read, and
//! requests through `fetch` under the fixed egress policy.
//!
//! Nothing here decides anything: whether the page can keep data at all is decided before these
//! are made, from the capability report ([`firecraft_platform_web::session_only`], SEC-125).

use std::sync::Arc;

use firecraft_engine::connections::emulators::EmulatorReach;
use firecraft_engine::{CredentialHome, Fencing, NetworkPorts, StorePorts, StoreSource};
use firecraft_model::Error;
use firecraft_platform_web::storage::{self, Persistence as Answer};
use firecraft_platform_web::{
    BrowserClock, BrowserRandom, IndexedDbStore, WebHttpClient, WebInstanceLock, WebKeyProtector,
    WebSigner,
};
use firecraft_ports::{
    BoxFuture, EgressPolicy, InstanceGuard, KeyProtector, KvStore, Logger, PlatformKind, shared,
};
use firecraft_ui::app::{Persistence, PersistentStorage};

/// The browser's store as the engine opens it. The key protector is made once and kept for the
/// page's life: it opens its own connection to the database at its first call, and closes it
/// when another connection deletes or upgrades the database (`versionchange`), as **Erase all
/// data** does; its next call opens the new one.
struct BrowserStore {
    keys: Arc<dyn KeyProtector>,
}

impl StoreSource for BrowserStore {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        Box::pin(async move {
            let guard = WebInstanceLock::new().acquire().await?;
            Ok(guard.map(|guard| Box::new(guard) as Box<dyn InstanceGuard>))
        })
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        Box::pin(async move {
            let store = IndexedDbStore::open().await?;
            Ok(shared(store) as Arc<dyn KvStore>)
        })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        Ok(Arc::clone(&self.keys))
    }
}

/// The store's ports in the browser. Nothing is opened here: the engine opens the store on a
/// task. Two tabs are kept apart by the store's epoch (ARC-045), and credentials are held for the
/// session only, never written to the store (SEC-076, until SEC-078).
pub fn ports() -> StorePorts {
    StorePorts {
        source: shared(BrowserStore {
            keys: shared(WebKeyProtector::new()),
        }),
        random: Arc::new(BrowserRandom),
        clock: Arc::new(BrowserClock),
        fencing: Fencing::Epoch,
        credentials: CredentialHome::Session,
    }
}

/// The ports a connection's requests need in the browser: `fetch` under the policy fixed when
/// the app was built (SEC-070), logging how many headers it dropped; the signer of service
/// account keys, one for the page's life, which holds each key for the session only (SEC-076);
/// no Google sign-in (M11) and no `gcloud` (a page runs no program); and emulators on loopback,
/// asked on their ports alone, since a page reads no locator file (CON-030, SEC-070).
pub fn network(logger: &Logger) -> NetworkPorts {
    let policy = EgressPolicy::fixed();
    NetworkPorts {
        http: shared(WebHttpClient::new(policy.clone()).with_logger(logger.clone())),
        signer: shared(WebSigner::new()),
        policy,
        google: None,
        gcloud: None,
        emulators: EmulatorReach::without_locators(PlatformKind::Web),
    }
}

/// The browser's persistent storage, for the interface (SEC-077).
pub struct BrowserStorage;

/// The adapter's answer, as the interface names it.
const fn persistence(answer: Answer) -> Persistence {
    match answer {
        Answer::Granted => Persistence::Granted,
        Answer::NotGranted => Persistence::NotGranted,
        Answer::NotOffered => Persistence::NotOffered,
    }
}

impl PersistentStorage for BrowserStorage {
    fn request(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
        Box::pin(async { storage::request_persistence().await.map(persistence) })
    }

    fn state(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
        Box::pin(async { storage::persisted().await.map(persistence) })
    }

    fn deletes_after_seven_days(&self) -> bool {
        storage::deletes_after_seven_days(&storage::user_agent())
    }
}
