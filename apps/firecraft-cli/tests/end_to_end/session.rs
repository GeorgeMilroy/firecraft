//! A session of the desktop app on a machine's store, for the one step of a Google sign-in that a
//! CLI run cannot take: answering the decision a sign-in leaves (CON-132, CON-135). That decision
//! lives in the memory of the program that signed in, and a CLI run ends with its command, so the
//! next run finds none (`connections.google.no_decision`).
//!
//! The session is an engine made as the desktop app's composition root makes it, in this test's
//! process: the store in the machine's `data` folder with the test build's file key, the HTTP
//! adapter routed to the same stand-ins as the machine's CLI runs, the real loopback listener, and
//! the test kit's stand-in browser as the opener. It signs in and keeps the account; everything
//! before and after goes through the CLI. Its requests are held to the same egress check as the
//! CLI's when it ends.

use std::ffi::OsString;
use std::sync::Arc;

use firecraft_engine::connections::emulators::EmulatorReach;
use firecraft_engine::connections::google::GooglePorts;
use firecraft_engine::{
    About, BuildInfo, Caller, CredentialHome, Engine, Fencing, NetworkPorts, Options, Ports,
    StorePorts, StoreSource, commands,
};
use firecraft_model::Error;
use firecraft_platform_native::store_setup::TEST_DATA_VARIABLE;
use firecraft_platform_native::{
    DesktopSigner, NativeHttpClient, NativeLocalListener, OsRandom, PLATFORM, StoreSetup,
    SystemClock, TokioSpawner, capabilities, enable_drivers,
};
use firecraft_ports::routing::EgressRecord;
use firecraft_ports::{
    BoxFuture, ConditionalHosts, EgressPolicy, InstanceGuard, InstanceLock, KeyProtector, KvStore,
    Logger, PlatformKind, RingBufferSink,
};
use firecraft_testkit::standins::browser::StandInBrowser;
use serde_json::{Value, json};

use crate::end_to_end::{Google, Machine, check_egress};

/// The desktop store in the machine's folder, as the CLI's test build opens it.
struct Folder {
    setup: StoreSetup,
    logger: Logger,
}

impl StoreSource for Folder {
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

/// The app's session (see the module documentation). Dropping it closes the store.
pub struct AppSession {
    engine: Option<Engine>,
    runtime: tokio::runtime::Runtime,
    record: EgressRecord,
    policy: EgressPolicy,
}

impl AppSession {
    /// A session on `machine`'s store, whose requests go to `google` and whose browser is the
    /// stand-in that consents on `google`'s page.
    pub fn start(machine: &Machine, google: &Google) -> Self {
        let runtime = enable_drivers(&mut tokio::runtime::Builder::new_current_thread())
            .build()
            .unwrap();
        let data: OsString = machine.data().into_os_string();
        let setup =
            StoreSetup::from_environment(|name| (name == TEST_DATA_VARIABLE).then(|| data.clone()));
        let policy = EgressPolicy::with_conditional(ConditionalHosts::fillable());
        let (http, record) = NativeHttpClient::routed(policy.clone(), google.routing()).unwrap();
        let engine = {
            let _inside = runtime.enter();
            let clock = Arc::new(SystemClock::new());
            let logger = Logger::new(Arc::new(RingBufferSink::default()), clock.clone());
            let ports = Ports {
                spawner: Arc::new(TokioSpawner::current().unwrap()),
                clock: clock.clone(),
                logger: logger.clone(),
            };
            let store = StorePorts {
                source: Arc::new(Folder { setup, logger }),
                random: Arc::new(OsRandom),
                clock,
                fencing: Fencing::Exclusive,
                credentials: CredentialHome::Vault,
            };
            let network = NetworkPorts {
                http: Arc::new(http),
                signer: Arc::new(DesktopSigner::new()),
                policy: policy.clone(),
                google: Some(GooglePorts {
                    listener: Arc::new(NativeLocalListener::new()),
                    opener: Arc::new(StandInBrowser::new(google.oauth.sign_in())),
                }),
                gcloud: None,
                emulators: EmulatorReach::without_locators(PlatformKind::Desktop),
            };
            let registry = commands::registry(About {
                build: BuildInfo::this_build(),
                platform: PLATFORM,
                capabilities: capabilities(),
            })
            .unwrap();
            Engine::with_network(registry, ports, Some(store), Some(network), None)
        };
        Self {
            engine: Some(engine),
            runtime,
            record,
            policy,
        }
    }

    /// Runs `id` as the interface does.
    pub fn run(&self, id: &str, params: &Value) -> Result<Value, Error> {
        let engine = self.engine.as_ref().unwrap();
        self.runtime.block_on(
            engine
                .by(Caller::Interface)
                .invoke_with(id, params, Options { confirm: None })
                .outcome(),
        )
    }

    /// Signs an account in with the only client saved, asking for `services`, and keeps it, as
    /// the user does when the app asks (CON-132). Returns the account as the answer shows it.
    pub fn keep_account(&self, services: &[&str]) -> Value {
        let signed = self
            .run("connections.add_google", &json!({ "services": services }))
            .unwrap();
        assert_eq!(signed["outcome"], "decision_needed", "{signed}");
        let kept = self
            .run(
                "connections.answer_sign_in",
                &json!({ "decision": signed["decision"]["id"], "answer": "keep" }),
            )
            .unwrap();
        assert_eq!(kept["outcome"], "kept", "{kept}");
        kept["account"].clone()
    }
}

impl Drop for AppSession {
    fn drop(&mut self) {
        {
            let _inside = self.runtime.enter();
            drop(self.engine.take());
        }
        if !std::thread::panicking() {
            check_egress(&self.policy, &self.record.entries());
        }
    }
}
