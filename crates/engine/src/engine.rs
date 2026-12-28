//! The engine: invokes registered commands as tasks on the `Spawner` port and hands back an
//! [`Invocation`] at once (ARC-036, ARC-040).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use firecraft_model::{Category, Effect, Error, Level, Record, error_code, text};
use firecraft_ports::{BoxFuture, MaybeSend, shared};
use serde_json::Value;

use crate::command::{Command, Context, Ports};
use crate::connections::standing::StandingWatch;
use crate::connections::{Net, NetworkPorts};
use crate::dispatch::{self, Options};
use crate::given::Given;
use crate::invocation::{Channel, Emitter, Event, Invocation, Notify, Run, RunLog, Stop};
use crate::local::{Changes, Local, StorePorts, StoreState};
use crate::meter::Tab;
use crate::registry::Registry;
use crate::safety::{Caller, ConnectionMarks};
use crate::spec::CommandMeta;

/// The code of the error for a command ID that is not registered.
pub const NOT_FOUND: firecraft_model::ErrorCode = error_code!("command.not_found");

/// The engine. Cheap to clone; clones share everything.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    registry: Registry,
    ports: Ports,
    notify: Option<Arc<dyn Notify>>,
    local: Arc<Local>,
    /// See [`Engine::reached_out`].
    reached_out: AtomicU64,
}

impl Engine {
    /// An engine that runs the commands of `registry` with `ports`. `notify`, when given, is
    /// called when an invocation has events to read after having none, and when it ends, so that
    /// the interface repaints on demand and never while idle (ARC-043); see [`Notify`] for when
    /// it runs and what it may do.
    ///
    /// The engine has no local store: every command that needs one fails with
    /// [`STORE_UNAVAILABLE`](crate::STORE_UNAVAILABLE). [`Engine::with_store`] gives it one.
    #[must_use]
    pub fn new(registry: Registry, ports: Ports, notify: Option<Arc<dyn Notify>>) -> Self {
        Self::with_store(registry, ports, None, notify)
    }

    /// An engine as [`Engine::new`] makes it, with the ports of the local store when `store`
    /// gives them. Nothing is opened here: the store is opened by [`Engine::open_store`] or by
    /// the first command that needs it (LOC-017).
    #[must_use]
    pub fn with_store(
        registry: Registry,
        ports: Ports,
        store: Option<StorePorts>,
        notify: Option<Arc<dyn Notify>>,
    ) -> Self {
        Self::with_network(registry, ports, store, None, notify)
    }

    /// An engine as [`Engine::with_store`] makes it, whose connections reach their projects
    /// through `network` when it is given. Without it the saved connections are listed and
    /// changed, and every command that would send a request fails with
    /// [`NETWORK_UNAVAILABLE`](crate::connections::view::NETWORK_UNAVAILABLE).
    #[must_use]
    pub fn with_network(
        registry: Registry,
        ports: Ports,
        store: Option<StorePorts>,
        network: Option<NetworkPorts>,
        notify: Option<Arc<dyn Notify>>,
    ) -> Self {
        let net = Net::new(
            Arc::clone(&ports.clock),
            Arc::clone(&ports.spawner),
            network,
        );
        Self::with_net(registry, ports, store, net, notify)
    }

    /// An engine as [`Engine::with_network`] makes it without network ports, for a program
    /// whose network could not be set up, such as an HTTP adapter whose trust store cannot be
    /// read. The program logs why. The saved connections are listed as unavailable with the
    /// reason `network_setup_failed` rather than `no_network`, which says that the build has no
    /// network, and a command that would send a request fails with
    /// [`NETWORK_UNAVAILABLE`](crate::connections::view::NETWORK_UNAVAILABLE) and the fact
    /// `reason: network_setup_failed`.
    #[must_use]
    pub fn with_network_failure(
        registry: Registry,
        ports: Ports,
        store: Option<StorePorts>,
        notify: Option<Arc<dyn Notify>>,
    ) -> Self {
        let mut net = Net::new(Arc::clone(&ports.clock), Arc::clone(&ports.spawner), None);
        net.without_network = crate::connections::NETWORK_SETUP_FAILED;
        Self::with_net(registry, ports, store, net, notify)
    }

    fn with_net(
        registry: Registry,
        ports: Ports,
        store: Option<StorePorts>,
        mut net: Net,
        notify: Option<Arc<dyn Notify>>,
    ) -> Self {
        net.logger = Some(ports.logger.clone());
        let local = shared(Local::new(store, net, notify.clone()));
        local.known_as(&local);
        let watch = StandingWatch(Arc::downgrade(&local));
        local.net().driver.watch(shared(watch));
        Self {
            inner: shared(Inner {
                registry,
                ports,
                notify,
                local,
                reached_out: AtomicU64::new(0),
            }),
        }
    }

    /// How many invocations that may read or change remote data were started so far. The interface
    /// compares it before and after a press, to know whether that began something.
    #[must_use]
    pub fn reached_out(&self) -> u64 {
        self.inner.reached_out.load(Ordering::Relaxed)
    }

    /// The state of the local store, as the interface shows it.
    #[must_use]
    pub fn store_state(&self) -> StoreState {
        self.inner.local.state()
    }

    /// Opens the local store, or tries again after it could not be opened (LOC-016: the user
    /// may retry). An open store is left as it is. The desktop app runs this on a task when its
    /// window starts; the CLI never does, so that only a command that needs the store opens it.
    /// The interface is told when the state changes ([`Engine::take_changes`]).
    pub fn open_store(&self) -> BoxFuture<'static, StoreState> {
        let local = Arc::clone(&self.inner.local);
        Box::pin(async move { local.open().await })
    }

    /// What changed since the last call: settings, the store's state, cleared families, an
    /// erasure. The engine's [`Notify`] is called when something is recorded here.
    #[must_use]
    pub fn take_changes(&self) -> Changes {
        self.inner.local.take_changes()
    }

    /// Records what the safety policy knows of the connection `id`, or forgets it with `None`.
    /// The connection commands keep this current; tests set it directly.
    pub fn set_connection_marks(&self, id: &str, marks: Option<ConnectionMarks>) {
        self.inner.local.net().marks.set(id, marks);
    }

    /// The engine's part of the store and the connections, for the engine's own tests.
    #[cfg(test)]
    pub(crate) fn local(&self) -> &Local {
        &self.inner.local
    }

    /// The counts the session meter added since the last take, for the usage history (PRD-051):
    /// by connection, database, service, source and path, the emulators' apart (FS-144). The
    /// history's writer takes them once a minute and when the program ends; the next take starts
    /// from nothing.
    #[must_use]
    pub fn take_usage(&self) -> Vec<crate::meter::Taken> {
        self.inner.local.net().meter.take()
    }

    /// Tells the engine how the system shows times (ARC-072): the usage history counts its days
    /// in the system's time zone when `appearance.time_zone` says so. Without it those days are
    /// UTC's, as a time is shown where the system reports no time zone.
    pub fn set_time_format(&self, port: Arc<dyn firecraft_ports::LocalTimeFormat>) {
        self.inner.local.background.set_time_format(port);
    }

    /// What the program does as it ends (PRD-051): lets the writes of known names on their way
    /// end, and writes the usage history's counts taken since its last write. The desktop app
    /// calls it when it closes, the CLI when its run ends. A program that does not hold the
    /// store writes nothing.
    #[must_use]
    pub fn finish(&self) -> BoxFuture<'static, ()> {
        let local = Arc::clone(&self.inner.local);
        Box::pin(async move {
            // An opening whose command was cancelled may wait for a keychain that does not answer.
            if !local.works_alone() {
                local.background.settle().await;
            }
        })
    }

    /// The engine's part of the store, for the methods of the vault (SEC-129).
    pub(crate) fn local_shared(&self) -> &Arc<Local> {
        &self.inner.local
    }

    /// What runs retention (LOC-032), for its own methods of the engine.
    pub(crate) fn runner(&self) -> &crate::local::retention::Runner {
        &self.inner.local.runner
    }

    /// The logger the engine's commands log through, for the interface's session switch of
    /// verbose logging (SEC-041): [`set_verbose`](firecraft_ports::Logger::set_verbose) on it
    /// changes what every command logs. The interface sends no command for it, since it changes
    /// nothing saved (ARC-030).
    #[must_use]
    pub fn logger(&self) -> &firecraft_ports::Logger {
        &self.inner.ports.logger
    }

    /// The registered commands.
    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.inner.registry
    }

    /// The engine as `caller` invokes it: the only way to run a command. Every invocation says
    /// who makes it, because a command that only the user may run is refused to every other
    /// caller (ARC-039); nothing picks a caller for code that does not name one.
    #[must_use]
    pub fn by(&self, caller: Caller) -> Invoker {
        Invoker {
            engine: self.clone(),
            caller,
            tab: None,
        }
    }

    fn invoke_as(
        &self,
        caller: Caller,
        tab: Option<Tab>,
        id: &str,
        params: &Value,
        given: Given,
    ) -> Invocation<Value> {
        let channel = shared(Channel::new(self.inner.notify.clone()));
        let Some(entry) = self.inner.registry.get(id) else {
            self.refuse(&channel, None, Error::new(Category::NotFound, NOT_FOUND));
            return Invocation::new(channel);
        };
        let meta = *entry.meta();
        let context = self.context(&channel, caller).in_tab(tab);
        match entry.start_json(params, context, given, &self.inner.local.net().marks) {
            Ok(work) => self.spawn(&channel, work, &meta),
            Err(error) => self.refuse(&channel, Some(&meta), error),
        }
        Invocation::new(channel)
    }

    fn call_as<C: Command>(
        &self,
        caller: Caller,
        tab: Option<Tab>,
        params: C::Params,
        given: Given,
    ) -> Invocation<C::Output> {
        let channel = shared(Channel::new(self.inner.notify.clone()));
        let Some(command) = self.inner.registry.typed::<C>() else {
            self.refuse(&channel, None, Error::new(Category::NotFound, NOT_FOUND));
            return Invocation::new(channel);
        };
        let context = self.context(&channel, caller).in_tab(tab);
        match dispatch::admit(
            command,
            params,
            context,
            given,
            &self.inner.local.net().marks,
        ) {
            Ok(work) => self.spawn(&channel, work, &C::META),
            Err(error) => self.refuse(&channel, Some(&C::META), error),
        }
        Invocation::new(channel)
    }

    fn context<T: MaybeSend + 'static>(
        &self,
        channel: &Arc<Channel<T>>,
        caller: Caller,
    ) -> Context {
        let events: Arc<dyn Emitter> = channel.clone();
        Context::new(
            self.inner.ports.clone(),
            events,
            Arc::clone(&self.inner.local),
            caller,
        )
    }

    fn spawn<T: MaybeSend + 'static>(
        &self,
        channel: &Arc<Channel<T>>,
        work: BoxFuture<'static, Result<T, Error>>,
        meta: &CommandMeta,
    ) {
        let ports = &self.inner.ports;
        if meta.effect >= Effect::Read {
            self.inner.reached_out.fetch_add(1, Ordering::Relaxed);
        }
        if meta.effect >= Effect::Write {
            let running: Arc<dyn Stop> = channel.clone();
            self.inner.local.changes_remote_data(&running);
        }
        let run = Run {
            channel: Arc::clone(channel),
            work: Some(work),
            log: RunLog {
                logger: ports.logger.clone(),
                clock: Arc::clone(&ports.clock),
                command: meta.id,
                effect: meta.effect,
                started: None,
            },
        };
        if let Err(error) = ports.spawner.spawn(Box::pin(run)) {
            // The task was dropped unrun, which has already ended the invocation with
            // `command.abandoned`; the spawner's reason is logged beside it.
            ports.logger.log(
                Record::new(Level::Error, text!("command could not be spawned"))
                    .with_command(meta.id)
                    .with_code(error.code())
                    .with_fact(text!("category"), error.category().text()),
            );
        }
    }

    fn refuse<T>(&self, channel: &Channel<T>, meta: Option<&CommandMeta>, error: Error) {
        let mut record = Record::new(Level::Warn, text!("command refused"))
            .with_code(error.code())
            .with_fact(text!("category"), error.category().text());
        if let Some(meta) = meta {
            record = record
                .with_command(meta.id)
                .with_fact(text!("effect"), meta.effect.text());
        }
        self.inner.ports.logger.log(record);
        channel.push(Event::Failed(error));
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("registry", &self.inner.registry)
            .finish_non_exhaustive()
    }
}

/// The engine as one caller invokes it, from [`Engine::by`]. Cheap to clone; clones share the
/// engine and keep the caller. There is no other way to build one, so every invocation names
/// its caller where the handle is made.
#[derive(Clone, Debug)]
pub struct Invoker {
    engine: Engine,
    caller: Caller,
    /// The tab every invocation through this handle comes from (PRD-050).
    tab: Option<Tab>,
}

impl Invoker {
    /// The caller every invocation through this handle is made by.
    #[must_use]
    pub const fn caller(&self) -> Caller {
        self.caller
    }

    /// The same handle, whose invocations come from the interface's tab `tab`: the meter counts
    /// their requests for that tab as well as for their connection (PRD-050). The engine reads
    /// nothing in the name; the interface keeps it unique among its tabs.
    #[must_use]
    pub fn in_tab(&self, tab: impl Into<String>) -> Self {
        Self {
            tab: Some(Tab::new(tab)),
            ..self.clone()
        }
    }

    /// The tab every invocation through this handle comes from, when it names one.
    #[must_use]
    pub const fn tab(&self) -> Option<&Tab> {
        self.tab.as_ref()
    }

    /// The engine behind this handle, for what is not an invocation: the store's state, the
    /// changes to show, the registry.
    #[must_use]
    pub const fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Invokes the command `id` with JSON parameters, as the CLI and automation clients do.
    ///
    /// Returns at once. The parameters are checked first; the command then runs as a task on the
    /// `Spawner` port, and its events arrive through the handle. A refusal is the handle's only
    /// event, [`Event::Failed`]: `NotFound` with code [`NOT_FOUND`] for an unknown ID,
    /// `InvalidInput` with code `command.params.invalid` and the path of the offending field for
    /// parameters that do not fit (see [`params`](crate::params)), `Permission` with code
    /// `command.interactive_only` when the command is interactive-only and this handle's caller
    /// is not interactive (ARC-039), or the safety policy's refusal (ARC-033). A command whose
    /// confirmation was not given exactly fails with
    /// [`CONFIRMATION_REQUIRED`](crate::CONFIRMATION_REQUIRED) after `Started`, before its body
    /// runs; [`Invoker::invoke_with`] gives one.
    ///
    /// The engine's [`Notify`] may run before this returns: a refusal queues its event, and
    /// notifies, on the caller's thread inside this call. The events of a running command notify
    /// from the spawner's thread. See [`Notify`] for what the callback may do.
    #[must_use]
    pub fn invoke(&self, id: &str, params: &Value) -> Invocation<Value> {
        self.invoke_with(id, params, Options::default())
    }

    /// Invokes the command `id` as [`Invoker::invoke`] does, with the confirmation of `options`.
    #[must_use]
    pub fn invoke_with(&self, id: &str, params: &Value, options: Options) -> Invocation<Value> {
        self.invoke_confirming(id, params, Given::from(options))
    }

    /// Invokes the command `id` as [`Invoker::invoke`] does, with every confirmation of
    /// `given`, in any order: an invocation that changes several settings can need more than one
    /// (SEC-131). A [`Given`] can also say which changes the user was shown; when they are no
    /// longer the ones the command would make, it is refused as unconfirmed.
    #[must_use]
    pub fn invoke_confirming(
        &self,
        id: &str,
        params: &Value,
        given: impl Into<Given>,
    ) -> Invocation<Value> {
        self.engine
            .invoke_as(self.caller, self.tab.clone(), id, params, given.into())
    }

    /// Invokes the command `C` with typed parameters, for Rust callers such as the interface.
    /// Behaves as [`Invoker::invoke`] does, without going through JSON, and may likewise call
    /// [`Notify`] before it returns.
    #[must_use]
    pub fn call<C: Command>(&self, params: C::Params) -> Invocation<C::Output> {
        self.call_with::<C>(params, Options::default())
    }

    /// Invokes the command `C` as [`Invoker::call`] does, with the confirmation of `options`.
    #[must_use]
    pub fn call_with<C: Command>(
        &self,
        params: C::Params,
        options: Options,
    ) -> Invocation<C::Output> {
        self.call_confirming::<C>(params, Given::from(options))
    }

    /// Invokes the command `C` as [`Invoker::call`] does, with every confirmation of `given`, as
    /// [`Invoker::invoke_confirming`] takes them.
    #[must_use]
    pub fn call_confirming<C: Command>(
        &self,
        params: C::Params,
        given: impl Into<Given>,
    ) -> Invocation<C::Output> {
        self.engine
            .call_as::<C>(self.caller, self.tab.clone(), params, given.into())
    }
}
