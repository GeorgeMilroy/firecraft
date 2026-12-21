//! The store's adapters for the engine: the folder and keychain of this build
//! ([`StoreSetup`]), made only when a command needs them (LOC-017).

use std::sync::Arc;

use firecraft_engine::connections::gcloud::GcloudPorts;
use firecraft_engine::connections::google::GooglePorts;
use firecraft_engine::{CredentialHome, Fencing, NetworkPorts, StorePorts, StoreSource};
use firecraft_model::Error;
use firecraft_platform_native::{
    DesktopSigner, NativeHttpClient, NativeLocalListener, NativeOpener, NativeProcess, OsRandom,
    StoreSetup, SystemClock,
};
use firecraft_ports::{
    BoxFuture, EgressPolicy, InstanceGuard, InstanceLock, KeyProtector, KvStore, Logger,
};

/// The desktop store as the engine opens it.
struct DesktopStore {
    setup: StoreSetup,
    logger: Logger,
}

impl StoreSource for DesktopStore {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        let lock = self.setup.instance_lock(self.logger.clone());
        Box::pin(async move { lock?.try_acquire().await })
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        let open = self.setup.open_kv(self.logger.clone());
        Box::pin(async move { Ok(Arc::new(open.await?) as Arc<dyn KvStore>) })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        self.setup.key_protector(Arc::new(OsRandom))
    }
}

/// The store's ports for this build. Nothing is opened, read or created here.
pub fn ports(logger: Logger) -> StorePorts {
    StorePorts {
        source: Arc::new(DesktopStore {
            setup: StoreSetup::for_this_build(),
            logger,
        }),
        random: Arc::new(OsRandom),
        clock: Arc::new(SystemClock::new()),
        fencing: Fencing::Exclusive,
        // The desktop has a vault: credentials are sealed in the store (SEC-001).
        credentials: CredentialHome::Vault,
    }
}

/// The ports a connection's requests need: the HTTP adapter under the fixed egress policy,
/// logging each exchange (SEC-042), the signer of service account keys (CON-012), and the
/// listener and browser of a Google sign-in (CON-080), and the `Process` port that finds and runs
/// `gcloud` (SEC-011). `None`
/// when the HTTP adapter cannot be set up, which leaves the saved connections listed and every
/// request refused.
pub fn network(logger: &Logger) -> Option<NetworkPorts> {
    let http = NativeHttpClient::new(EgressPolicy::fixed())
        .ok()?
        .with_logger(logger.clone());
    Some(NetworkPorts {
        http: Arc::new(http),
        signer: Arc::new(DesktopSigner::new()),
        policy: EgressPolicy::fixed(),
        // Google sign-in: the loopback listener and the system browser (SEC-011, SEC-127).
        google: Some(GooglePorts {
            listener: Arc::new(NativeLocalListener::new()),
            opener: Arc::new(NativeOpener::new()),
        }),
        // `gcloud`: found by this machine's `PATH`, run only from a location the user confirmed
        // (SEC-011, SEC-126).
        gcloud: Some(GcloudPorts {
            process: Arc::new(NativeProcess::new()),
            system: firecraft_platform_native::process::host_system(),
        }),
    })
}
