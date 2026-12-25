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
    BrowserClock, BrowserRandom, HeldKeys, IndexedDbStore, TakeOver, WebHttpClient,
    WebInstanceLock, WebKeyProtector, WebSigner,
};
use firecraft_ports::{
    BoxFuture, EgressPolicy, InstanceGuard, KeyProtector, KvStore, Logger, PlatformKind, shared,
};
use firecraft_ui_core::app::persist::{Persistence, PersistentStorage};

/// The browser's store as the engine opens it. The key protector is made once and kept for the
/// page's life: it opens its own connection to the database at its first call, and closes it
/// when another connection deletes or upgrades the database (`versionchange`), as **Erase all
/// data** does; its next call opens the new one. While a passphrase is set it is also what holds the
/// keys the user unlocked, so a page loaded again is locked (SEC-129).
struct BrowserStore {
    keys: Arc<dyn KeyProtector>,
    /// The key objects the protector gives the store to write when a passphrase is removed.
    held: HeldKeys,
    /// Whether the opening that runs takes the store from the tab that has it (ARC-045).
    take_over: TakeOver,
}

impl StoreSource for BrowserStore {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        Box::pin(async move {
            let lock = WebInstanceLock::new();
            let guard = if self.take_over.is_asked() {
                Some(lock.take_over().await?)
            } else {
                lock.acquire().await?
            };
            Ok(guard.map(|guard| Box::new(guard) as Box<dyn InstanceGuard>))
        })
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        Box::pin(async move {
            let store = IndexedDbStore::open()
                .await?
                .with_held_keys(self.held.clone());
            Ok(shared(store) as Arc<dyn KvStore>)
        })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        Ok(Arc::clone(&self.keys))
    }

    fn has_vault(&self) -> bool {
        true
    }
}

/// The page's signer: one for its life, shared by the network, which signs with it, and the key
/// protector, which hands it the keys saved under the passphrase at every unlock (SEC-078).
#[must_use]
pub fn signer() -> Arc<WebSigner> {
    shared(WebSigner::new())
}

/// The store's ports in the browser. Nothing is opened here: the engine opens the store on a
/// task. Two tabs are kept apart by the store's epoch (ARC-045), and credentials are held for the
/// session only, unless the user saves one under a passphrase (SEC-076, SEC-078). An opening
/// during the asking of `take_over` takes the store from another tab.
#[must_use]
pub fn ports(signer: &Arc<WebSigner>, take_over: &TakeOver) -> StorePorts {
    let keys = WebKeyProtector::new().with_signer(Arc::clone(signer));
    StorePorts {
        source: shared(BrowserStore {
            held: keys.held_keys(),
            keys: shared(keys),
            take_over: take_over.clone(),
        }),
        random: Arc::new(BrowserRandom),
        clock: Arc::new(BrowserClock),
        fencing: Fencing::Epoch,
        credentials: CredentialHome::Passphrase,
    }
}

/// The ports a connection's requests need in the browser: `fetch` under the policy fixed when
/// the app was built (SEC-070), logging how many headers it dropped; the page's `signer` of service
/// account keys ([`signer`]);
/// no Google sign-in (M11) and no `gcloud` (a page runs no program); and emulators on loopback,
/// asked on their ports alone, since a page reads no locator file (CON-030, SEC-070).
#[must_use]
pub fn network(logger: &Logger, signer: Arc<WebSigner>) -> NetworkPorts {
    let policy = EgressPolicy::fixed();
    NetworkPorts {
        http: shared(WebHttpClient::new(policy.clone()).with_logger(logger.clone())),
        signer,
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
