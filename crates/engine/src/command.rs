//! The typed command interface: what a command implements, and the context it runs in.

use std::sync::{Arc, OnceLock};

use firecraft_model::{Category, Error, FactValue, StaticText, error_code};
use firecraft_ports::{BoxFuture, Clock, Logger, MaybeSend, MaybeSync, Spawner};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::dispatch;
use crate::given::{Given, StatedChange};
use crate::invocation::{Emitter, Kept, PartialResult, Progress};
use crate::local::{Held, Local, Slot};
use crate::safety::{Caller, NamedResource};
use crate::spec::{CommandMeta, StoreNeed};

/// A command: a type with typed parameters and output and an asynchronous `run`.
///
/// The parameters arrive already checked: [`Engine::invoke`](crate::Engine::invoke) turns JSON
/// into [`Command::Params`] before the command runs, and refuses what does not fit. The JSON
/// Schemas that `commands list` shows are generated from the same two types, so the description
/// cannot drift from the code.
///
/// `run` is called on a task of the `Spawner` port, never on the caller's thread (ARC-040). It
/// may report progress and partial results through the [`Context`]. Cancellation drops the
/// future at its next `await`, so a command stops between two steps without doing anything
/// itself; one that loops over CPU-bound work yields with [`Context::yield_now`] so that it can
/// be stopped, and so that the browser can render meanwhile (ARC-042).
pub trait Command: MaybeSend + MaybeSync + 'static {
    /// The parameters. Usually a struct with `#[serde(deny_unknown_fields)]`, so that a
    /// misspelt parameter is refused instead of ignored. Without `#[serde(alias)]`, which the
    /// generated schema would not show.
    type Params: DeserializeOwned + JsonSchema + MaybeSend + MaybeSync + 'static;
    /// The result.
    type Output: Serialize + JsonSchema + MaybeSend + 'static;

    /// What the command declares about itself.
    const META: CommandMeta;

    /// Runs the command.
    fn run<'a>(
        &'a self,
        params: Self::Params,
        context: Context,
    ) -> BoxFuture<'a, Result<Self::Output, Error>>;

    /// The connection the invocation acts on, as its parameters name it, for the safety policy
    /// (ARC-033). A command of scope `connection` or `resource` names it; the default names
    /// none.
    fn connection(_params: &Self::Params) -> Option<&str> {
        None
    }

    /// The resource of that connection the invocation acts on, as its parameters alone name it
    /// (ARC-032), for the read-only marks of SEC-110: a command that writes to a Firestore
    /// database, a Realtime Database instance or a bucket names it here, the instance by its
    /// name and never a host, and the safety policy refuses a `write` or `destructive`
    /// invocation on a marked resource before anything is sent. The default names none.
    fn resource(_params: &Self::Params) -> Option<NamedResource<'_>> {
        None
    }

    /// The refusal of an invocation on a connection that is not saved, where the policy's own
    /// `refusal` does not say it: the undo of a change made through a connection removed since
    /// (JOB-140). The default is the policy's.
    fn unknown_connection(refusal: Error) -> Error {
        refusal
    }

    /// What the caller must confirm before the command runs; the engine compares it with what
    /// the caller gave and refuses the invocation unless they are equal (SEC-124). It runs on the
    /// command's task before its body, and may read the store to say what would be lost. A
    /// command whose [`CommandMeta::confirm`] is `required` always names one, and the engine
    /// refuses it when it names none; any other command may name one when its parameters call
    /// for it, as replacing a credential of another principal does (CON-101). The default asks
    /// for nothing.
    fn confirmation<'a>(
        &'a self,
        _params: &'a Self::Params,
        _context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async { Ok(None) })
    }

    /// Everything the caller must confirm, for a command that can ask for more than one
    /// confirmation in an invocation, as a reset of every setting does (SEC-131): each is given
    /// on its own, and the refusal lists those still missing in this order. The default is the
    /// one of [`Command::confirmation`], which every other command implements.
    fn confirmations<'a>(
        &'a self,
        params: &'a Self::Params,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Vec<Confirmation>, Error>> {
        Box::pin(async move {
            Ok(self
                .confirmation(params, context)
                .await?
                .into_iter()
                .collect())
        })
    }
}

/// What a caller must confirm: the exact text to give, and facts that the statement shown to
/// the user is built from, such as how many Google sign-ins would be deleted without being
/// revoked (LOC-002, SEC-092).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirmation {
    /// The text the caller must give: `--confirm <text>` in the CLI, typed in the interface.
    pub text: ConfirmText,
    /// What the statement says, as facts of the refusal.
    pub facts: Vec<(StaticText, FactValue)>,
}

/// The text that confirms an invocation (SEC-124).
#[derive(Clone, PartialEq, Eq)]
pub enum ConfirmText {
    /// A word fixed in the source, such as `erase` or a record family's name: the refusal names
    /// it in its fact `confirm`.
    Fixed(StaticText),
    /// The name of the connection the command acts on. An error holds no text met at run time,
    /// so the refusal says only `confirm_with: connection_name`; the interface and the CLI show
    /// the name from `connections.list`.
    ConnectionName(String),
    /// Another text met at run time, such as an OAuth client's name or a signed-in account's
    /// address: the refusal says `confirm_with: <kind>`, and the interface and the CLI show the
    /// text from the listing that names `kind`.
    Typed {
        /// What the text is, such as `client_name` or `account_address`.
        kind: StaticText,
        /// The text.
        text: String,
    },
    /// A number of items not less than this one: the confirmation of a large read, the one
    /// compared as a number (PRD-015, SEC-059). The refusal holds the number in its fact
    /// `confirm`; the body reads the number given from [`Context::confirmed_items`].
    AtLeast(u64),
    /// Exactly this number of items, in decimal digits: the count confirmation of a change
    /// (SEC-052, JOB-130, SEC-059). The refusal holds the number in its fact `confirm`.
    Count(u64),
}

impl ConfirmText {
    /// Whether `given` is this text, exactly, or a number that confirms a large read.
    #[must_use]
    pub fn is(&self, given: &str) -> bool {
        match self {
            Self::Fixed(text) => text.as_str() == given,
            Self::ConnectionName(name) | Self::Typed { text: name, .. } => name == given,
            Self::AtLeast(_) => self.number(given).is_some(),
            Self::Count(items) => items.to_string() == given,
        }
    }

    /// The number of items `given` confirms, when this asks for one.
    pub(crate) fn number(&self, given: &str) -> Option<u64> {
        match self {
            Self::AtLeast(least) => {
                crate::firestore::queries::large_read_confirmation(given, *least)
            }
            Self::Fixed(_) | Self::ConnectionName(_) | Self::Typed { .. } | Self::Count(_) => None,
        }
    }
}

/// A connection's name, a client's name and an address are the user's text: not shown in a `Debug` form (SEC-041).
impl std::fmt::Debug for ConfirmText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fixed(text) => write!(f, "Fixed({text:?})"),
            Self::ConnectionName(_) => f.write_str("ConnectionName(<name>)"),
            Self::Typed { kind, .. } => write!(f, "Typed({kind:?}, <text>)"),
            Self::AtLeast(least) => write!(f, "AtLeast({least})"),
            Self::Count(items) => write!(f, "Count({items})"),
        }
    }
}

/// The ports that commands may use. More are added as the commands that need them arrive.
#[derive(Clone)]
pub struct Ports {
    /// Starts tasks and yields.
    pub spawner: Arc<dyn Spawner>,
    /// The time.
    pub clock: Arc<dyn Clock>,
    /// The log.
    pub logger: Logger,
}

impl std::fmt::Debug for Ports {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ports")
            .field("logger", &self.logger)
            .finish_non_exhaustive()
    }
}

/// What a running command receives: the ports, the local store, a way to report, and the
/// cancellation signal. Only the engine makes one, so a command's body runs only when the engine
/// dispatches it, after the safety policy (ARC-033).
#[derive(Clone)]
pub struct Context {
    ports: Ports,
    events: Arc<dyn Emitter>,
    local: Arc<Local>,
    caller: Caller,
    /// The tab the invocation came from, when the interface named one (PRD-050).
    tab: Option<crate::meter::Tab>,
    /// What the invocation confirms (SEC-124, SEC-131).
    given: Arc<Given>,
    /// The number of items the caller confirmed for a large read, when it had to (PRD-015).
    confirmed_items: Option<u64>,
    /// The changes the confirmation was judged on before the body ran, when the command said them.
    judged_on: Arc<OnceLock<Vec<StatedChange>>>,
}

impl Context {
    /// The context of an invocation by `caller`.
    pub(crate) fn new(
        ports: Ports,
        events: Arc<dyn Emitter>,
        local: Arc<Local>,
        caller: Caller,
    ) -> Self {
        Self {
            ports,
            events,
            local,
            caller,
            tab: None,
            given: Arc::default(),
            confirmed_items: None,
            judged_on: Arc::default(),
        }
    }

    /// The same context, for an invocation that confirms `given`.
    pub(crate) fn confirmed_with(mut self, given: Given) -> Self {
        self.given = Arc::new(given);
        self
    }

    /// What the invocation confirms.
    pub(crate) fn given(&self) -> &Given {
        &self.given
    }

    /// Judges the invocation's confirmation again, against the records as they are now (SEC-131).
    ///
    /// The engine judges a command's confirmations before its body runs and lets the store go in
    /// between, so another invocation may change a record meanwhile. A command that can weaken a
    /// protection therefore calls this in its body, holding the store, with the confirmations the
    /// change needs and the changes it weakens a protection by, both made from the records just
    /// read, and writes before it lets the store go. An error means that nothing may be written.
    ///
    /// # Errors
    ///
    /// [`CONFIRMATION_REQUIRED`](crate::CONFIRMATION_REQUIRED), as before the body.
    pub(crate) fn still_confirmed(
        &self,
        wanted: Vec<Confirmation>,
        changes: &[StatedChange],
    ) -> Result<(), Error> {
        dispatch::judge_change(wanted, changes, &self.given)
    }

    /// The same context, once the caller confirmed a large read of `number` items, if it did.
    pub(crate) fn with_confirmed_items(mut self, number: Option<u64>) -> Self {
        self.confirmed_items = number;
        self
    }

    /// The number of items the caller confirmed for a large read (PRD-015); `None` when none was
    /// asked for.
    pub(crate) const fn confirmed_items(&self) -> Option<u64> {
        self.confirmed_items
    }

    /// Keeps `changes`, which the confirmation is being judged on, for
    /// [`Context::judged_the_same`]. Called once, by the command's confirmation.
    pub(crate) fn judged_on(&self, changes: Vec<StatedChange>) {
        // A second call would be of the same invocation: the first reading stands.
        let _ = self.judged_on.set(changes);
    }

    /// Whether the confirmation was judged on exactly `changes`. A caller that gives a text alone
    /// does not say what the user was shown; this at least refuses a change other than the one
    /// there was when the text was accepted.
    pub(crate) fn judged_the_same(&self, changes: &[StatedChange]) -> bool {
        self.judged_on.get().is_some_and(|judged| judged == changes)
    }

    /// The same context, for an invocation from `tab`.
    pub(crate) fn in_tab(mut self, tab: Option<crate::meter::Tab>) -> Self {
        self.tab = tab;
        self
    }

    /// The tab the invocation came from, when the interface named one: the meter counts its
    /// requests for that tab too (PRD-050).
    #[must_use]
    pub const fn tab(&self) -> Option<&crate::meter::Tab> {
        self.tab.as_ref()
    }

    /// Who called the command.
    #[must_use]
    pub const fn caller(&self) -> Caller {
        self.caller
    }

    /// The local store, held by this command alone until the guard is dropped.
    pub(crate) async fn hold(&self, need: StoreNeed) -> Result<Held<Slot>, Error> {
        self.local.hold(need).await
    }

    pub(crate) fn local(&self) -> &Local {
        &self.local
    }

    /// Where the invocation says which entry of the query history it became.
    pub(crate) fn history(&self) -> &crate::recorded::RunRecord {
        self.events.history()
    }

    /// Keeps this work running through a cancel while the value returned lives: around work that
    /// must not be dropped once it has begun, such as a change of remote data (ARC-037) or the
    /// erasure of all data (SEC-092). The documentation of [`crate::invocation`] lists it.
    ///
    /// # Errors
    ///
    /// `Cancelled` when the cancel came first: nothing may be sent.
    pub(crate) fn keep(&self) -> Result<Kept, Error> {
        Kept::new(&self.events)
            .ok_or_else(|| Error::new(Category::Cancelled, crate::invocation::CANCELLED))
    }

    /// Whether the invocation was stopped because this instance lost the store to another
    /// (ARC-045): nothing more is sent, no answer is waited for, and no outcome is written.
    pub(crate) fn is_store_lost(&self) -> bool {
        self.events.is_store_lost()
    }

    /// The ports.
    #[must_use]
    pub const fn ports(&self) -> &Ports {
        &self.ports
    }

    /// Reports progress, which the caller receives as [`Event::Progress`](crate::Event). Never
    /// waits: an unread progress value is replaced by the newer one. Ignored once the invocation
    /// is cancelled or has ended.
    pub fn progress(&self, progress: Progress) {
        self.events.progress(progress);
    }

    /// Reports a partial result, which the caller receives as
    /// [`Event::PartialResult`](crate::Event), for example a page of documents while the query
    /// continues (ARC-036). The value is turned into JSON at once; the future then waits until
    /// the invocation's queue has room ([`PARTIAL_RESULTS_CAPACITY`](crate::PARTIAL_RESULTS_CAPACITY)
    /// unread results), so a slow consumer slows the command down instead of filling memory.
    ///
    /// # Errors
    ///
    /// `Internal` with code `command.partial.not_serializable` if `value` cannot be turned into
    /// JSON, and `Cancelled` with code [`CANCELLED`](crate::CANCELLED) once the invocation is
    /// cancelled; a command that returns that error ends as cancelled. When the handle has been
    /// dropped, the value is discarded and the future resolves at once with `Ok`, since nobody
    /// can read it.
    ///
    /// Several of these futures may wait at once, from clones of the context; each is woken
    /// when room appears (see the [`invocation` module](crate::Invocation)).
    pub fn partial_result<T: Serialize + ?Sized>(&self, value: &T) -> PartialResult {
        let value = serde_json::to_value(value).map(Some).map_err(|_| {
            Some(Error::new(
                Category::Internal,
                error_code!("command.partial.not_serializable"),
            ))
        });
        PartialResult {
            events: Arc::clone(&self.events),
            value,
            waiter: None,
        }
    }

    /// Whether the caller has asked to stop. A command rarely needs this: cancellation drops its
    /// future at the next `await`.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.events.is_cancelled()
    }

    /// Gives other tasks and, in the browser, rendering a turn (ARC-042).
    #[must_use]
    pub fn yield_now(&self) -> BoxFuture<'static, ()> {
        self.ports.spawner.yield_now()
    }
}

impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}
