//! What the tests of the application share: an engine over the ports' fakes, which a test drives
//! by hand, a network that answers as Google's endpoints and the emulators do and remembers what
//! it was asked, and the application mounted over them as a host mounts it.
//!
//! Every key, client, address and project here is made up.

#![allow(
    dead_code,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "test helpers: each test file uses some of them, and the counts are small and fixed"
)]

#[path = "../../../../ui-core/tests/parity/mod.rs"]
pub mod parity;

pub mod browser;
pub mod key;
pub mod network;

use std::cell::RefCell;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use firecraft_engine::commands::connections::{
    AddAccessToken, AddAccessTokenParams, AddEmulator, AddEmulatorParams, AddServiceAccount,
    AddServiceAccountParams, Arrange, ArrangeParams, List, ListParams, Placement,
};
use firecraft_engine::commands::data::{Clear, ClearParams, DataFamily};
use firecraft_engine::commands::google::{
    AddGoogle, AddGoogleParams, Answer as Decide, AnswerParams, AnswerSignIn, ListAccounts,
    ListAccountsParams, SetClient, SetClientParams, SignInOutput,
};
use firecraft_engine::commands::settings::{
    Choice, ConnectionChoice, Export, ExportParams, FileSection, Get, GetParams, Import,
    ImportParams, Set, SetParams,
};
use firecraft_engine::commands::store::{Open, OpenParams};
use firecraft_engine::connections::emulators::EmulatorReach;
use firecraft_engine::connections::gcloud::GcloudPorts;
use firecraft_engine::connections::google::{AccountView, GooglePorts};
use firecraft_engine::connections::view::{ConnectionView, Tag};
use firecraft_engine::{
    About, BuildInfo, Caller, Command, CredentialHome, Engine, Fencing, NetworkPorts, Place, Ports,
    SecretText, StorePorts, StoreSource, commands,
};
use firecraft_gui::app::{AppView, Wake};
use firecraft_gui::theme::Mode;
use firecraft_model::{Error, UtcTime};
use firecraft_ports::capability::reasons;
use firecraft_ports::fakes::{
    FakeClock, FakeFilePicker, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink,
    FakeOpener, FakeProcess, FakeRandom, FakeSigner, FakeSpawner, FakeTimeFormat, FakeVault,
    block_on,
};
use firecraft_ports::system::process::{
    EntryFacts, Fingerprint, LocationFacts, Owner, PRINT_TOKEN_ARGS, ProgramLocation, SearchInputs,
    VERSION_ARGS,
};
use firecraft_ports::{
    BoxFuture, CapabilityReport, HostSystem, InstanceGuard, InstanceLock as _, KeyProtector,
    KvStore, Logger, PlatformKind, PortKind, Spawner as _, Support,
};
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::app::System;
use firecraft_ui_core::app::capability::{self, NotCanonical};
use firecraft_ui_core::app::front::{Action, Host};
use firecraft_ui_core::app::persist::PersistentStorage;
use firecraft_ui_core::appearance::Motion;

use self::browser::Browser;
use self::network::Network;

pub const PROJECT: &str = "demo-project";
pub const OTHER_PROJECT: &str = "demo-other";
/// The display name of [`PROJECT`].
pub const PROJECT_NAME: &str = "Demo project";
/// The address of the Google account that signs in.
pub const ADDRESS: &str = "someone@example.com";
/// The service account of the keys made here.
pub const ACCOUNT: &str = "fc-test@demo-project.iam.gserviceaccount.com";
pub const CLIENT_ID: &str = "1234-synthetic.apps.googleusercontent.com";
/// The full path of the made-up `gcloud`.
pub const GCLOUD: &str = "/home/someone/google-cloud-sdk/bin/gcloud";

/// The saved data of a device, as the store's fake adapters hold it: what an app built over
/// it opens, and what a second app built over it finds again, as after a restart.
#[derive(Clone)]
pub struct Saved {
    pub kv: FakeKvStore,
    pub keys: FakeKeyProtector,
    pub lock: FakeInstanceLock,
    /// The error the next opening of the key-value store fails with, once.
    pub open_fails: Arc<Mutex<Option<Error>>>,
    /// While held, opening the key-value store waits, as a slow disk or keychain prompt does.
    pub gate: Gate,
    /// Whether this is a browser's storage, which a passphrase can lock.
    pub browser: bool,
    /// The keys of the tab that is open on it.
    pub vault: Option<FakeVault>,
}

/// A wait that a test ends: futures that pass it stay pending while it is held.
#[derive(Clone, Default)]
pub struct Gate(Arc<Mutex<(bool, Vec<std::task::Waker>)>>);

impl Gate {
    /// Holds every future that reaches the gate from now on.
    pub fn hold(&self) {
        self.0.lock().unwrap().0 = true;
    }

    /// Lets every waiting future go on.
    pub fn release(&self) {
        let wakers = {
            let mut state = self.0.lock().unwrap();
            state.0 = false;
            std::mem::take(&mut state.1)
        };
        for waker in wakers {
            waker.wake();
        }
    }

    /// Waits until the gate is not held.
    pub fn pass(&self) -> impl Future<Output = ()> + Send + 'static {
        let gate = self.clone();
        std::future::poll_fn(move |context| {
            let mut state = gate.0.lock().unwrap();
            if state.0 {
                state.1.push(context.waker().clone());
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(())
            }
        })
    }
}

impl Saved {
    /// A device where nothing is saved yet.
    pub fn new() -> Self {
        Self {
            kv: FakeKvStore::new(),
            keys: FakeKeyProtector::new().deriving(),
            lock: FakeInstanceLock::new(),
            open_fails: Arc::new(Mutex::new(None)),
            gate: Gate::default(),
            browser: false,
            vault: None,
        }
    }

    /// A browser where nothing is saved yet.
    pub fn in_browser() -> Self {
        Self {
            kv: FakeKvStore::whole_store(),
            browser: true,
            ..Self::new()
        }
    }

    /// This saved data as a page just loaded finds it: with `signer`, and no key read yet.
    fn loaded(&self, signer: &FakeSigner) -> Self {
        if !self.browser {
            return self.clone();
        }
        signer.forget_all();
        Self {
            vault: Some(FakeVault::new(&self.kv, signer)),
            ..self.clone()
        }
    }

    /// The same saved data, as another process finds it: the lock is its own, since the
    /// process that held it has ended.
    pub fn after_restart(&self) -> Self {
        Self {
            lock: FakeInstanceLock::new(),
            ..self.clone()
        }
    }

    /// The store's ports over this saved data, as a host gives them to the engine.
    pub fn ports(&self) -> StorePorts {
        StorePorts {
            source: Arc::new(self.clone()),
            // Every tab draws other numbers, as a browser's generator does.
            random: Arc::new(FakeRandom::with_seed(
                11 + u64::try_from(self.kv.committed()).unwrap(),
            )),
            clock: Arc::new(FakeClock::default()),
            fencing: if self.browser {
                Fencing::Epoch
            } else {
                Fencing::Exclusive
            },
            credentials: if self.browser {
                CredentialHome::Passphrase
            } else {
                CredentialHome::Vault
            },
        }
    }
}

impl StoreSource for Saved {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        self.lock.try_acquire()
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        let failure = self.open_fails.lock().unwrap().take();
        let kv: Arc<dyn KvStore> = Arc::new(self.kv.clone());
        let gate = self.gate.pass();
        Box::pin(async move {
            gate.await;
            match failure {
                Some(error) => Err(error),
                None => Ok(kv),
            }
        })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        Ok(match &self.vault {
            Some(vault) => Arc::new(vault.clone()),
            None => Arc::new(self.keys.clone()),
        })
    }

    fn has_vault(&self) -> bool {
        self.browser
    }
}

/// A report of what the platform offers: a desktop with every port, or a browser.
fn capabilities(platform: PlatformKind) -> CapabilityReport {
    PortKind::ALL
        .into_iter()
        .fold(CapabilityReport::new(), |report, port| {
            let support = match (platform, port) {
                (PlatformKind::Web, PortKind::Process) => {
                    Support::Unsupported(reasons::BROWSER_CANNOT_RUN_PROGRAMS)
                }
                (PlatformKind::Web, PortKind::LocalListener) => {
                    Support::Unsupported(reasons::BROWSER_CANNOT_LISTEN)
                }
                _ => Support::Supported,
            };
            report.with(port, None, support)
        })
}

/// What a build can do beyond its store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Build {
    Whole,
    /// Neither programs nor other programs' connections, so neither Google's sign-in nor the
    /// Google Cloud CLI.
    WithoutSignIn,
    /// The same without a network.
    WithoutNetwork,
}

/// The secret of [`client_file`].
pub const CLIENT_SECRET: &str = "synthetic-client-secret";

/// An OAuth client file of a desktop app, made up.
pub fn client_file() -> String {
    let secret = ["client", "secret"].join("_");
    format!(
        r#"{{"installed":{{"client_id":"{CLIENT_ID}","project_id":"{PROJECT}","auth_uri":"https://accounts.google.com/o/oauth2/auth","token_uri":"https://oauth2.googleapis.com/token","{secret}":"{CLIENT_SECRET}","redirect_uris":["http://localhost"]}}}}"#
    )
}

/// The application's parts, as a host puts them together.
pub struct Rig {
    pub spawner: FakeSpawner,
    pub platform: PlatformKind,
    pub saved: Saved,
    mounted: std::cell::Cell<bool>,
    pub network: Network,
    pub browser: Browser,
    pub process: FakeProcess,
    pub picker: FakeFilePicker,
    pub opener: FakeOpener,
    pub clock: FakeClock,
    /// What the engine wrote to its log since [`Rig::settle`] looked at it last.
    log: FakeLogSink,
    /// The parts of it that belong to the commands of the test itself.
    own: RefCell<Vec<Range<usize>>>,
    /// What the button of a dialog sends, not an action.
    of_dialogs: RefCell<Vec<&'static str>>,
    /// What was done and what was sent since the last call of [`Rig::take_heard`].
    heard: RefCell<(Vec<Action>, Vec<&'static str>)>,
    pub engine: Engine,
    pub system: System,
    /// Where the page was served from, in a browser.
    pub origin: Option<String>,
    /// Which browser this is, and whether the page came over HTTPS, in a browser that says so.
    pub page: Option<(capability::Browser, bool)>,
    /// What the platform offers, as the host tells the interface.
    pub capabilities: CapabilityReport,
    /// What is asked to keep the saved data, in a browser.
    pub storage: Option<Arc<dyn PersistentStorage>>,
    /// Why the address of the page is not the site's own, when it is not.
    pub not_canonical: Option<NotCanonical>,
    /// The system's time zone and clock.
    pub time_format: FakeTimeFormat,
    /// The lock of another tab, which lets go of it when the saved data is taken over.
    pub other_tab: Arc<Mutex<Option<Box<dyn InstanceGuard>>>>,
    wake: Wake,
}

impl Rig {
    /// A desktop where nothing is saved yet.
    pub fn new() -> Self {
        Self::over(PlatformKind::Desktop, Some(&Saved::new()))
    }

    /// The application on `platform` over `saved`, or without a store.
    pub fn over(platform: PlatformKind, saved: Option<&Saved>) -> Self {
        Self::built(platform, saved, Build::Whole)
    }

    /// A desktop build that can neither sign in with Google nor run programs, over `saved`.
    pub fn without_sign_in(saved: &Saved) -> Self {
        Self::built(PlatformKind::Desktop, Some(saved), Build::WithoutSignIn)
    }

    /// A desktop build that cannot reach the network, over `saved`.
    pub fn without_network(saved: &Saved) -> Self {
        Self::built(PlatformKind::Desktop, Some(saved), Build::WithoutNetwork)
    }

    fn built(platform: PlatformKind, saved: Option<&Saved>, build: Build) -> Self {
        let mut capabilities = capabilities(platform);
        if build != Build::Whole {
            for port in [PortKind::Process, PortKind::LocalListener] {
                let missing = Support::Unsupported(reasons::NOT_BUILT_YET);
                capabilities = capabilities.with(port, None, missing);
            }
        }
        let spawner = FakeSpawner::new();
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
        let log = FakeLogSink::new();
        let network = Network::new();
        let browser = Browser::new();
        let process = FakeProcess::new();
        let wake = Wake::new();
        let registry = commands::registry(About {
            build: BuildInfo {
                version: "9.8.7",
                commit: "0123456789abcdef0123456789abcdef01234567",
                date: "2026-12-19",
            },
            platform,
            capabilities: capabilities.clone(),
        })
        .unwrap();
        let ports = Ports {
            spawner: Arc::new(spawner.clone()),
            clock: Arc::new(clock.clone()),
            logger: Logger::new(Arc::new(log.clone()), Arc::new(clock.clone())),
        };
        let desktop = platform == PlatformKind::Desktop;
        let signs_in = desktop && build == Build::Whole;
        let signer = FakeSigner::new();
        let saved = saved.map(|saved| saved.loaded(&signer));
        let engine = Engine::with_network(
            registry,
            ports,
            saved.as_ref().map(|saved| StorePorts {
                clock: Arc::new(clock.clone()),
                ..saved.ports()
            }),
            (build != Build::WithoutNetwork).then(|| NetworkPorts {
                http: Arc::new(network.clone()),
                signer: Arc::new(signer),
                policy: network.policy.clone(),
                google: signs_in.then(|| GooglePorts {
                    listener: Arc::new(browser.clone()),
                    opener: Arc::new(browser.clone()),
                }),
                gcloud: signs_in.then(|| GcloudPorts {
                    process: Arc::new(process.clone()),
                    system: HostSystem::Linux,
                }),
                emulators: EmulatorReach::without_locators(platform),
            }),
            Some(wake.notify()),
        );
        if !desktop {
            engine.set_place(Place::Root);
        }
        Self {
            spawner,
            platform,
            saved: saved.unwrap_or_else(Saved::new),
            mounted: std::cell::Cell::new(false),
            network,
            browser,
            process,
            picker: FakeFilePicker::new(),
            opener: FakeOpener::new(),
            clock,
            time_format: FakeTimeFormat::default(),
            capabilities,
            log,
            own: RefCell::default(),
            of_dialogs: RefCell::default(),
            heard: RefCell::default(),
            engine,
            system: System {
                motion: Some(Motion::Reduced),
                ..System::default()
            },
            origin: None,
            page: None,
            storage: None,
            not_canonical: None,
            other_tab: Arc::default(),
            wake,
        }
    }

    /// The same with the store open, the first start left and no emulators looked for at start,
    /// for a test that saves something before it mounts the view, or counts what is sent.
    pub fn open() -> Self {
        let rig = Self::new();
        rig.call::<Open>(OpenParams {}).unwrap();
        rig.set("behavior.first_run_completed", true);
        rig.set("behavior.find_emulators_at_start", false);
        rig
    }

    /// Runs the command `C` as the interface to its end.
    pub fn call<C: Command>(&self, params: C::Params) -> Result<C::Output, Error> {
        self.by_the_test(|| {
            let mut invocation = self.engine.by(Caller::Interface).call::<C>(params);
            self.spawner.run_until_stalled();
            block_on(invocation.outcome()).expect("the command ended")
        })
    }

    /// Runs the command `C` as [`Rig::call`] does, confirmed with `text`.
    pub fn call_confirming<C: Command>(
        &self,
        params: C::Params,
        text: &str,
    ) -> Result<C::Output, Error> {
        self.by_the_test(|| {
            let engine = self.engine.by(Caller::Interface);
            let mut invocation = engine.call_confirming::<C>(params, vec![text.to_owned()]);
            self.spawner.run_until_stalled();
            block_on(invocation.outcome()).expect("the command ended")
        })
    }

    /// Runs the command `C`, which changes documents, as another program does: the interface has to
    /// say what it read a change of documents from.
    pub fn call_elsewhere<C: Command>(
        &self,
        params: C::Params,
        text: &str,
    ) -> Result<C::Output, Error> {
        self.by_the_test(|| {
            let engine = self.engine.by(Caller::Cli);
            let mut invocation = engine.call_confirming::<C>(params, vec![text.to_owned()]);
            self.spawner.run_until_stalled();
            block_on(invocation.outcome()).expect("the command ended")
        })
    }

    /// Changes the setting `key`, confirmed with its name, as raising a limit asks for.
    pub fn set(&self, key: &str, value: impl Into<serde_json::Value>) {
        let params = SetParams {
            key: key.to_owned(),
            value: value.into(),
        };
        self.call_confirming::<Set>(params, key).unwrap();
    }

    /// The value of the setting `key`.
    pub fn setting(&self, key: &str) -> serde_json::Value {
        let known = self.call::<Get>(GetParams::default()).unwrap().settings;
        let known = serde_json::to_value(known).unwrap();
        let of_key = |setting: &&serde_json::Value| setting["key"] == key;
        known.as_array().unwrap().iter().find(of_key).unwrap()["value"].clone()
    }

    /// Saves a connection with a made-up key and returns its ID.
    pub fn add_key(&self, name: &str, tag: Tag, project: &str) -> String {
        let seed = u8::try_from(name.len() % 200).unwrap();
        let added = self
            .call::<AddServiceAccount>(AddServiceAccountParams {
                key: SecretText::new(key::key_file_in(ACCOUNT, seed, project)),
                project_id: None,
                name: Some(name.to_owned()),
                environment: Some(tag),
                read_only: false,
                pasted: false,
            })
            .unwrap();
        self.network.forget_sent();
        added.connection.unwrap().id
    }

    /// Saves a read-only connection with a pasted token and returns its ID.
    pub fn add_token(&self, name: &str) -> String {
        let added = self
            .call::<AddAccessToken>(AddAccessTokenParams {
                token: SecretText::new(String::from("synthetic-pasted-token")),
                project_id: PROJECT.to_owned(),
                name: Some(name.to_owned()),
                label: None,
                environment: Some(Tag::Staging),
                read_only: true,
            })
            .unwrap();
        self.network.forget_sent();
        added.connection.unwrap().id
    }

    /// Gives the only connection the name `name` through a settings file, which can hold one that
    /// nobody can type, and returns the name as it is kept.
    pub fn rename_by_file(&self, name: &str) -> String {
        let id = self.connections().remove(0).id;
        let sections = || vec![FileSection::Connections];
        let exported = self.call::<Export>(ExportParams {
            sections: Some(sections()),
        });
        let mut file: serde_json::Value =
            serde_json::from_str(&exported.unwrap().contents).unwrap();
        file["connections"][0]["name"] = name.into();
        self.call::<Import>(ImportParams {
            contents: file.to_string(),
            sections: sections(),
            apply: true,
            confirmed: Vec::new(),
            connections: vec![ConnectionChoice {
                id,
                choice: Choice::Replace,
                name: None,
            }],
            queries: Default::default(),
        })
        .unwrap();
        self.connections().remove(0).name
    }

    /// Saves a connection to the Firestore emulator and returns its ID.
    pub fn add_emulator(&self, name: &str) -> String {
        let added = self
            .call::<AddEmulator>(AddEmulatorParams {
                project_id: Some(PROJECT.to_owned()),
                name: Some(name.to_owned()),
                firestore: Some(String::from("127.0.0.1:8080")),
                ..Default::default()
            })
            .unwrap();
        self.network.forget_sent();
        added.connection.unwrap().id
    }

    /// Places the connections `order` in that order, each in the group given.
    pub fn arrange(&self, order: &[(&str, Option<&str>)]) {
        let order = order
            .iter()
            .map(|(id, group)| Placement {
                connection: (*id).to_owned(),
                group: group.map(str::to_owned),
            })
            .collect();
        self.call::<Arrange>(ArrangeParams { order }).unwrap();
    }

    /// Saves the made-up OAuth client.
    pub fn save_client(&self) {
        self.call::<SetClient>(SetClientParams {
            name: String::from("My client"),
            file: Some(SecretText::new(client_file())),
            client_id: None,
            secret: None,
            client: None,
        })
        .unwrap();
    }

    /// Signs the Google account in and keeps it.
    pub fn sign_in(&self) -> AccountView {
        self.save_client();
        let signed = self
            .call::<AddGoogle>(AddGoogleParams {
                client: None,
                services: Vec::new(),
                account: None,
            })
            .unwrap();
        let SignInOutput::DecisionNeeded { decision, .. } = signed else {
            panic!("a new account waits for a decision")
        };
        self.call::<AnswerSignIn>(AnswerParams {
            decision: decision.id,
            answer: Decide::Keep,
        })
        .unwrap();
        self.network.forget_sent();
        self.accounts().remove(0)
    }

    pub fn accounts(&self) -> Vec<AccountView> {
        self.call::<ListAccounts>(ListAccountsParams {})
            .unwrap()
            .accounts
    }

    pub fn connections(&self) -> Vec<ConnectionView> {
        self.call::<List>(ListParams {}).unwrap().connections
    }

    /// The Google Cloud CLI is on `PATH`; with `signed_in`, its next runs check the version and
    /// print a token.
    pub fn with_gcloud(&self, signed_in: bool) {
        self.process.set_inputs(SearchInputs {
            system: HostSystem::Linux,
            path: Some(String::from("/home/someone/google-cloud-sdk/bin")),
            home: None,
        });
        self.gcloud_at(GCLOUD, false, 4096);
        if signed_in {
            self.gcloud_tells_its_version();
            for _ in 0..4 {
                self.gcloud_prints();
            }
        }
    }

    /// The program at `path` is a Google Cloud CLI of `size` bytes, whose folder a group of others
    /// can write to with `by_group`.
    pub fn gcloud_at(&self, path: &str, by_group: bool, size: u64) {
        let entry = |owner, writable_by_group| EntryFacts {
            owner,
            writable_by_everyone: false,
            writable_by_group,
        };
        self.process.put_file(
            path,
            LocationFacts {
                real_path: ProgramLocation::new(HostSystem::Linux, path).unwrap(),
                ownership: Some((
                    entry(Owner::User, false),
                    vec![
                        entry(Owner::User, by_group),
                        entry(Owner::User, false),
                        entry(Owner::User, false),
                        entry(Owner::Root, false),
                        entry(Owner::Root, false),
                    ],
                )),
                fingerprint: Fingerprint {
                    owner: Some(1000),
                    mode: 0o755,
                    size,
                    modified: Some(1_766_102_400_000_000_123),
                },
            },
        );
    }

    /// The next run of the Google Cloud CLI that asks for its version is answered.
    pub fn gcloud_tells_its_version(&self) {
        let version = br#"{"Google Cloud SDK": "500.0.0"}"#;
        self.process.script(VERSION_ARGS, Some(0), version, b"");
    }

    /// One more run of the Google Cloud CLI prints a token.
    pub fn gcloud_prints(&self) {
        let token = b"synthetic-printed-token\n";
        self.process.script(PRINT_TOKEN_ARGS, Some(0), token, b"");
    }

    /// One more run of the Google Cloud CLI prints no token, since it is not signed in, and
    /// writes `said`.
    pub fn gcloud_refuses(&self, said: &str) {
        let said = said.as_bytes();
        self.process.script(PRINT_TOKEN_ARGS, Some(1), b"", said);
    }

    /// Mounts the application as `setup` says and runs the engine until it has nothing to do.
    /// What was open in one that was mounted before is forgotten first.
    pub fn mount(&self, setup: Setup) -> Stage<AppView> {
        if self.mounted.replace(true) {
            let family = DataFamily::WorkspaceSession;
            // Where the store is not open there is nothing to forget.
            let _ = self.call_confirming::<Clear>(ClearParams { family }, "workspace_session");
        }
        self.mount_again(setup)
    }

    /// The same, with the tabs that were saved.
    pub fn mount_again(&self, setup: Setup) -> Stage<AppView> {
        let mut stage = self.mount_waiting(setup);
        self.settle(&mut stage);
        stage
    }

    /// Mounts the application before the engine has run.
    pub fn mount_waiting(&self, setup: Setup) -> Stage<AppView> {
        let (other, engine) = (Arc::clone(&self.other_tab), self.engine.clone());
        let spawner = self.spawner.clone();
        let take_over = move || {
            drop(other.lock().unwrap().take());
            let open = engine.open_store();
            let _ = spawner.spawn(Box::pin(async move {
                let _ = open.await;
            }));
        };
        let web = self.platform == PlatformKind::Web;
        let host = Host {
            platform: self.platform,
            capabilities: self.capabilities.clone(),
            engine: self.engine.by(Caller::Interface),
            spawner: Arc::new(self.spawner.clone()),
            files: Some(Arc::new(self.picker.clone())),
            opener: Some(Arc::new(self.opener.clone())),
            storage: self.storage.clone(),
            clock: Arc::new(self.clock.clone()),
            time_format: Arc::new(self.time_format.clone()),
            browser: self.page,
            not_canonical: self.not_canonical,
            origin: self.origin.clone(),
            take_over: web.then(|| Arc::new(take_over) as Arc<dyn firecraft_engine::Notify>),
        };
        let system = System {
            pointer: setup.pointer,
            ..self.system
        };
        let (wake, mode) = (self.wake.clone(), setup.mode);
        let mut stage = setup.mount(|window, cx| AppView::new(host, wake, system, window, cx));
        // The stand-in for a window is always light.
        stage.change(|view, _, cx| view.set_system_mode(mode, cx));
        stage
    }

    /// Gives the window of `stage` the size, the theme and the pointer of `setup`, as a user does
    /// who resizes it or whose system changes. What the window shows stays.
    pub fn adapt(&self, stage: &mut Stage<AppView>, setup: Setup) {
        let system = System {
            pointer: setup.pointer,
            ..self.system
        };
        stage.change(|view, _, cx| {
            view.set_system(system, cx);
            view.set_system_mode(setup.mode, cx);
        });
        stage.resize(setup.width, setup.height);
    }

    /// Runs the engine and the view until neither has more to do.
    pub fn settle(&self, stage: &mut Stage<AppView>) {
        self.follow(stage);
        // What waits for a pause in typing or for more changes is let through.
        use firecraft_ui_core::tokens::data::{ACTIVITY_CHANGES, ACTIVITY_TYPING};
        // The last is what is left of the longer one once the shorter one is over.
        let between = ACTIVITY_TYPING.saturating_sub(ACTIVITY_CHANGES);
        let pauses = [ACTIVITY_TYPING, ACTIVITY_CHANGES, between];
        let next = || self.clock.nearest_sleeper();
        // So is the pause before the open tabs are saved.
        let is_due = |stage: &mut Stage<AppView>, left: &std::time::Duration| {
            stage.change(|view, _, _| {
                let front = view.front();
                front.session.due_in(front.now()) == Some(*left)
            })
        };
        while let Some(left) = next().filter(|left| pauses.contains(left) || is_due(stage, left)) {
            self.clock.advance(left);
            self.follow(stage);
        }
        self.compare(stage);
    }

    /// Compares the commands that were sent since the last time with the rows that the actions
    /// asked for since then have in the table of ARC-034. Without an action there is nothing to
    /// compare: the buttons of some dialogs ask the engine themselves.
    fn compare(&self, stage: &mut Stage<AppView>) {
        let asked = stage.read(|view| view.front().take_performed());
        let own = self.own.take();
        let of_dialogs = self.of_dialogs.take();
        let sent: Vec<&'static str> = (self.log.records().iter().enumerate())
            .filter(|(at, _)| !own.iter().any(|own| own.contains(at)))
            .filter(|(_, record)| record.message().as_str() == "command started")
            .filter_map(|(_, record)| record.command())
            .map(|id| id.as_str())
            .collect();
        self.log.clear();
        let mut heard = self.heard.borrow_mut();
        heard.0.extend(asked.iter().cloned());
        heard.1.extend(&sent);
        drop(heard);
        let sent = sent.into_iter().filter(|id| !of_dialogs.contains(id));
        if !asked.is_empty() {
            let unnamed = parity::unnamed(&asked, sent);
            assert_eq!(
                unnamed,
                Vec::<&str>::new(),
                "no row of {asked:?} names them"
            );
        }
    }

    /// The next settling also does what the button of a dialog asked for: `command`.
    pub fn by_a_dialog(&self, command: &'static str) {
        self.of_dialogs.borrow_mut().push(command);
    }

    /// The actions that were asked for since the last call, and the commands that were sent, those
    /// of the buttons of dialogs among them.
    pub fn take_heard(&self) -> (Vec<Action>, Vec<&'static str>) {
        self.heard.take()
    }

    /// Runs `work`, whose commands are the test's own.
    fn by_the_test<T>(&self, work: impl FnOnce() -> T) -> T {
        let from = self.log.records().len();
        let done = work();
        let own = from..self.log.records().len();
        self.own.borrow_mut().push(own);
        done
    }

    /// Everything that needs no time.
    pub fn follow(&self, stage: &mut Stage<AppView>) {
        // Over once two rounds have finished nothing and drawn only the frame that they force.
        let mut quiet = 0_u8;
        for _ in 0..8 {
            let before = stage.drawn();
            let finished = self.spawner.run_until_stalled();
            stage.settle();
            let is_quiet = finished == 0 && stage.drawn() <= before.saturating_add(1);
            quiet = if is_quiet { quiet.saturating_add(1) } else { 0 };
            if quiet == 2 {
                break;
            }
        }
    }

    /// Lets the view look at the engine, as another event makes it do, while what was asked of the
    /// engine is still on its way.
    pub fn looks(&self, stage: &mut Stage<AppView>) {
        self.wake.notify().notify();
        stage.settle();
    }

    /// Runs the engine and the view while a key is derived, whose progress is drawn first.
    pub fn derive(&self, stage: &mut Stage<AppView>) {
        for _ in 0..12 {
            self.clock.advance(std::time::Duration::from_millis(50));
            self.settle(stage);
        }
    }

    /// Keeps a copy of what is saved, as an upgrade does before it begins (LOC-022).
    pub fn make_copy(&self) {
        use std::task::{Context, Poll, Waker};
        let mut making = self.saved.kv.make_backup(None);
        let mut context = Context::from_waker(Waker::noop());
        assert!(matches!(
            making.as_mut().poll(&mut context),
            Poll::Ready(Ok(()))
        ));
    }

    /// Opens the connection `name` from Home.
    pub fn open_project(&self, stage: &mut Stage<AppView>, name: &str) {
        let row = stage
            .tree()
            .starting("Button", &format!("{name}, project "));
        stage.click(&row);
        self.settle(stage);
    }

    /// Clicks the control of `role` named `name` and lets the engine do what it asks for.
    pub fn click(&self, stage: &mut Stage<AppView>, role: &str, name: &str) {
        self.read(stage);
        Self::comes(stage, name);
        stage.click_on(role, name);
        self.settle(stage);
    }

    /// Lets the time pass that a dialog takes before it takes a press that destroys something.
    pub fn read(&self, stage: &mut Stage<AppView>) {
        let tree = stage.tree();
        let mut nodes = tree.nodes.iter();
        if nodes.any(|node| node.role == "Dialog" || node.role == "AlertDialog") {
            stage.advance(std::time::Duration::from_millis(600));
        }
    }

    /// Lets the time pass in which a button takes no press that stops something, or that begins it
    /// again after it was busy, when `name` is one.
    pub fn comes(stage: &mut Stage<AppView>, name: &str) {
        let swaps = [
            "Stop",
            "Cancel the ",
            "Run",
            "Test again",
            "Test connection",
            "Find emulators",
            "Load more",
            "Load from a file",
            "Undo the change",
            "Import",
            "Unlock",
            "Refresh",
            "Calculate",
            "Edit the path",
            "Read the log again",
            "Try again",
            // One of these comes in the place of another.
            "Dismiss",
            "Previous",
            "Back to ",
        ];
        if swaps.iter().any(|begins| name.starts_with(begins)) {
            stage.advance(std::time::Duration::from_millis(600));
        }
    }

    /// Clicks the main button of the open dialog, which is its last.
    pub fn confirm(&self, stage: &mut Stage<AppView>) {
        self.read(stage);
        let tree = stage.tree();
        let dialog = tree
            .nodes
            .iter()
            .rfind(|node| node.role == "Dialog" || node.role == "AlertDialog")
            .expect("a dialog is open");
        let button = tree
            .nodes
            .iter()
            .rfind(|node| node.role == "Button" && tree.is_inside(node, dialog))
            .unwrap();
        stage.click(button);
        self.settle(stage);
    }

    /// Presses `keys` and lets the engine do what they ask for.
    ///
    /// An answer to a dialog comes after the moment in which it takes none; a test of that moment
    /// uses [`Self::press_at_once`].
    pub fn press(&self, stage: &mut Stage<AppView>, keys: &str) {
        if keys.split(' ').any(|key| key.ends_with("enter")) {
            self.read(stage);
        }
        self.press_at_once(stage, keys);
    }

    /// Presses `keys` with no time in between, and lets the engine do what they ask for.
    pub fn press_at_once(&self, stage: &mut Stage<AppView>, keys: &str) {
        stage.press(keys);
        self.settle(stage);
    }
}

/// A window of this size in the light or the dark theme.
pub fn window(width: f32, height: f32) -> Setup {
    Setup::new(width, height).mode(Mode::Light)
}
