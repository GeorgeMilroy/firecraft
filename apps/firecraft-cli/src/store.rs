//! The store's adapters for the engine: the folder and keychain of this build
//! ([`StoreSetup`]), made only when a command needs them (LOC-017).

use std::sync::Arc;

use firecraft_engine::connections::emulators::EmulatorReach;
use firecraft_engine::connections::gcloud::GcloudPorts;
use firecraft_engine::connections::google::GooglePorts;
use firecraft_engine::{CredentialHome, Fencing, NetworkPorts, StorePorts, StoreSource};
use firecraft_model::{Error, Level, Record, text};
#[cfg(not(feature = "testkit"))]
use firecraft_platform_native::NativeOpener;
use firecraft_platform_native::{
    DesktopSigner, NativeHttpClient, NativeHubLocators, NativeLocalListener, NativeProcess,
    OsRandom, StoreSetup, SystemClock,
};
use firecraft_ports::{
    BoxFuture, ConditionalHosts, EgressPolicy, InstanceGuard, InstanceLock, KeyProtector, KvStore,
    Logger, Opener, PlatformKind,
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

/// The system browser, which opens Google's page for a sign-in (SEC-011).
#[cfg(not(feature = "testkit"))]
fn opener() -> Arc<dyn Opener> {
    Arc::new(NativeOpener::new())
}

/// In a test build, the test kit's stand-in browser in place of the system's, so that no test
/// opens a browser and an end-to-end test can sign in through the CLI (QA-057, ARC-091).
#[cfg(feature = "testkit")]
fn opener() -> Arc<dyn Opener> {
    Arc::new(firecraft_platform_native::test_browser::TestBrowser::from_environment())
}

/// The ports a connection's requests need: the HTTP adapter under the egress policy, whose
/// emulator hosts the engine fills from the saved emulator connections (CON-035), logging each
/// exchange (SEC-042), the signer of service account keys (CON-012), the listener and browser of
/// a Google sign-in (CON-080), the `Process` port that finds and runs `gcloud` (SEC-011), and the
/// hub locator files of emulator discovery (CON-030).
///
/// # Errors
///
/// The HTTP adapter's, when it cannot be set up (such as a trust store that cannot be read),
/// which is logged here; the program then gives the engine no network and says why
/// ([`firecraft_engine::Engine::with_network_failure`]), so that the saved connections are
/// listed with that reason and every request is refused.
pub fn network(logger: &Logger) -> Result<NetworkPorts, Error> {
    // One policy for the adapter and the engine: the hosts the engine sets, the adapter admits.
    let policy = EgressPolicy::with_conditional(ConditionalHosts::fillable());
    let http = NativeHttpClient::new(policy.clone())
        .inspect_err(|error| {
            logger.log(
                Record::new(Level::Error, text!("the network could not be set up"))
                    .with_error(error),
            );
        })?
        .with_logger(logger.clone());
    Ok(NetworkPorts {
        http: Arc::new(http),
        signer: Arc::new(DesktopSigner::new()),
        policy,
        // Google sign-in: the loopback listener and the system browser (SEC-011, SEC-127).
        google: Some(GooglePorts {
            listener: Arc::new(NativeLocalListener::new()),
            opener: opener(),
        }),
        // `gcloud`: found by this machine's `PATH`, run only from a location the user confirmed
        // (SEC-011, SEC-126).
        gcloud: Some(GcloudPorts {
            process: Arc::new(NativeProcess::new()),
            system: firecraft_platform_native::process::host_system(),
        }),
        emulators: EmulatorReach {
            platform: PlatformKind::Desktop,
            locators: Some(Arc::new(NativeHubLocators::system())),
        },
    })
}
