//! `gcloud` in the engine (CON-020 to CON-024, CON-050 to CON-053, CON-101, CON-125, CON-126,
//! SEC-010, SEC-011, SEC-117 to SEC-121, SEC-126): the port a `gcloud` sign-in needs, the token
//! source of each `gcloud` connection, the location the user confirmed as the device keeps it,
//! and the one decision of an adding that waits for the user.
//!
//! - **Ports.** A `gcloud` sign-in needs the `Process` port ([`GcloudPorts`], part of
//!   [`NetworkPorts`](super::NetworkPorts)) besides the network. The desktop app and the CLI
//!   give the native adapter; the web app gives none, and every `gcloud` command refuses there
//!   with [`NEEDS_DESKTOP`].
//! - **The confirmed location** is kept as a [`GcloudLocationRecord`] in the credentials family,
//!   which is never written to a settings file, never set by an import, cleared with the
//!   credentials and with all data, and sealed like them; it holds no credential of `gcloud`
//!   (SEC-010), only the paths and the file's fingerprint (CON-125, SEC-126). Each `gcloud`
//!   connection names it as its credential, so that it goes with its last connection, and every
//!   connection that names it gets the location confirmed again. A connection that has none here,
//!   as an imported one, is given a record of its own, once the user confirmed the location and
//!   the account (CON-101, LOC-041).
//! - **Tokens** come from `firecraft_auth::source::GcloudSource`: a run of the remembered
//!   location for each renewal, inside the driver's single flight and pause (CON-050, CON-051),
//!   then the one token-information call whose account decides whether the token is used
//!   (CON-021). The token lives in the driver's cache and nowhere else (SEC-010). The engine
//!   keeps a handle on each connection's source, so that what the source learned (an address to
//!   confirm as the principal, or two addresses that differ) can be shown.
//! - **The waiting decision** ([`Pending`]): the location examined, waiting for the user to
//!   confirm it, and then the account shown, waiting for the user to keep it with a project and
//!   an environment tag. One waits at a time, in memory only; it ends with its answer, with the
//!   next adding, with the store, or after [`DECISION_LIFETIME`]. Nothing is saved before the
//!   account is kept. The token printed while adding is not kept by the decision: it goes to
//!   the decision's own source in the driver, so that the first listing of the account's
//!   projects uses it instead of starting `gcloud` again (CON-024), and is erased with the
//!   decision.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use firecraft_auth::ScopeSet;
use firecraft_auth::cache::{Renewal, RenewalFailure, Renewed};
use firecraft_auth::gcloud::outcome::GcloudFailure;
use firecraft_auth::gcloud::run::{ConfirmedLocation, Examined};
use firecraft_auth::source::{GcloudSource, Obtained, TokenSource};
use firecraft_auth::token_info::{Account, CredentialKind, Principal, is_service_account};
use firecraft_model::{Category, Error, ErrorCode, MonotonicTime, StaticText, error_code, text};
use firecraft_ports::system::process::{Fingerprint, HostSystem};
use firecraft_ports::{BoxFuture, Clock, Process, shared};
use firecraft_store::records::{ConnectionRecord, GcloudLocationRecord, Method, RecordId};
use schemars::JsonSchema;
use serde::Serialize;

use super::view::Shown;
use super::{Held, Holding, Net, NetworkPorts};

/// The program has no `Process` port: connecting through `gcloud` needs the desktop app, since
/// a browser cannot run programs (spec 002 section 8).
pub const NEEDS_DESKTOP: ErrorCode = error_code!("connections.gcloud.needs_desktop");
/// No decision waits under the ID given: it was answered, replaced by another adding, ended with
/// the store, or never made.
pub const NO_DECISION: ErrorCode = error_code!("connections.gcloud.no_decision");
/// The decision waited longer than [`DECISION_LIFETIME`]: the user starts the adding again.
pub const DECISION_EXPIRED: ErrorCode = error_code!("connections.gcloud.decision_expired");
/// The answer does not fit the decision's step: the location is confirmed first, then the
/// account is kept or declined.
pub const ANSWER_INVALID: ErrorCode = error_code!("connections.gcloud.answer_invalid");
/// The address given is not the one the connection's token-information answer offered as its
/// principal, or none is offered (CON-021).
pub const NO_PRINCIPAL_OFFERED: ErrorCode = error_code!("connections.gcloud.no_principal_offered");
/// No switch of principal is offered for the connection (CON-021): its principal is unknown
/// (`connections.confirm_principal` sets it), its token names its principal or no account, or
/// the addresses given are not its principal and the account its token names now.
pub const NO_SWITCH_OFFERED: ErrorCode = error_code!("connections.gcloud.no_switch_offered");

/// How long a decision waits for the user's answer, as a Google sign-in's does.
pub const DECISION_LIFETIME: Duration = Duration::from_secs(10 * 60);

/// Why a `gcloud` connection cannot be used: its remembered location no longer passes the rules
/// of this system, and must be confirmed again (SEC-126).
pub(crate) const LOCATION_UNREADABLE: StaticText = text!("location_unreadable");
/// Why a `gcloud` connection cannot be used: this program cannot run programs (the web app).
pub(crate) const NO_PROCESS: StaticText = text!("method_not_available");

/// What a `gcloud` sign-in needs of the host besides the network: the `Process` port, and the
/// system whose path rules apply to the locations it is given. The desktop app and the CLI give
/// the native adapter and the system they were built for; the web app gives none.
#[derive(Clone)]
pub struct GcloudPorts {
    /// Finds, examines and runs `gcloud` (SEC-011).
    pub process: Arc<dyn Process>,
    /// The system the program runs on.
    pub system: HostSystem,
}

impl std::fmt::Debug for GcloudPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GcloudPorts")
            .field("system", &self.system)
            .finish_non_exhaustive()
    }
}

// ----- the confirmed location as the device keeps it -------------------------------------------

/// The record that remembers `confirmed` under `id`.
pub(crate) fn record_of(id: RecordId, confirmed: &ConfirmedLocation) -> GcloudLocationRecord {
    GcloudLocationRecord {
        id,
        location: confirmed.location.as_str().to_owned(),
        real_path: confirmed.real_path.as_str().to_owned(),
        owner: confirmed.fingerprint.owner,
        mode: confirmed.fingerprint.mode,
        size: confirmed.fingerprint.size,
        modified: confirmed
            .fingerprint
            .modified
            .map(|nanoseconds| nanoseconds.to_string()),
    }
}

/// The location `record` remembers, if its paths still pass the rules of `system` and its
/// fingerprint can be read.
pub(crate) fn confirmed_of(
    system: HostSystem,
    record: &GcloudLocationRecord,
) -> Option<ConfirmedLocation> {
    let modified = match &record.modified {
        Some(text) => Some(text.parse::<i128>().ok()?),
        None => None,
    };
    Some(ConfirmedLocation {
        location: firecraft_ports::ProgramLocation::new(system, &record.location).ok()?,
        real_path: firecraft_ports::ProgramLocation::new(system, &record.real_path).ok()?,
        fingerprint: Fingerprint {
            owner: record.owner,
            mode: record.mode,
            size: record.size,
            modified,
        },
    })
}

/// The principal a connection's record names (CON-021).
pub(crate) fn principal_of(record: &ConnectionRecord) -> Principal {
    record
        .principal
        .clone()
        .map_or(Principal::Unknown, Principal::Known)
}

// ----- the waiting decision --------------------------------------------------------------------

/// Where an adding stands.
#[derive(Clone, Debug)]
pub(crate) enum Stage {
    /// The location was examined; the user confirms it (SEC-126).
    Location {
        /// What was examined.
        examined: Examined,
    },
    /// `gcloud` printed a token and token information named its account, which is shown; the
    /// user keeps it with a project and a tag, or declines (CON-020, CON-003).
    Account {
        /// The location confirmed and checked.
        confirmed: ConfirmedLocation,
        /// Whose token it was.
        account: Account,
    },
}

/// What a location is confirmed for.
#[derive(Clone, Debug)]
pub(crate) enum Purpose {
    /// A new connection.
    New,
    /// The location record that is confirmed again, for the connections that name it
    /// (`auth.gcloud.location_changed`).
    Again(RecordId),
    /// A saved connection that has no location on this device, as an imported one (LOC-041): its
    /// record as it was when the location was examined. It is given the location only while all
    /// that the user is told of it is still so.
    Give(Box<ConnectionRecord>),
}

/// An adding that waits for the user. It holds no token and no secret.
#[derive(Clone, Debug)]
pub(crate) struct Pending {
    /// Its ID.
    pub(crate) id: RecordId,
    /// What the location is confirmed for.
    pub(crate) purpose: Purpose,
    /// Where it stands.
    pub(crate) stage: Stage,
    /// When it stops waiting.
    pub(crate) until: MonotonicTime,
}

/// A connection's source, with the location it runs, as the engine shows it.
#[derive(Clone)]
struct Kept {
    source: Arc<GcloudSource>,
    location: String,
}

#[derive(Default)]
struct State {
    /// The source of each `gcloud` connection, by connection ID.
    sources: BTreeMap<RecordId, Kept>,
    /// The one decision that waits, if any.
    pending: Option<Pending>,
    /// The last question whose time passed, so that a late answer is told why it is gone. A
    /// decision asks two questions under one ID, each with its own time.
    expired: Option<(RecordId, MonotonicTime)>,
}

impl State {
    /// Why the decision `id`, which does not wait, cannot be answered.
    fn gone(&self, id: &RecordId) -> Error {
        if self
            .expired
            .as_ref()
            .is_some_and(|(expired, _)| expired == id)
        {
            Error::new(Category::InvalidInput, DECISION_EXPIRED)
        } else {
            Error::new(Category::NotFound, NO_DECISION)
        }
    }
}

/// The engine's `gcloud` state outside the store.
#[derive(Default)]
pub(crate) struct Gcloud {
    state: Mutex<State>,
}

impl Gcloud {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The decision that waits, if it is `id`, still waiting at `now`.
    ///
    /// # Errors
    ///
    /// [`NO_DECISION`] or [`DECISION_EXPIRED`].
    pub(crate) fn peek(&self, id: &RecordId, now: MonotonicTime) -> Result<Pending, Error> {
        let state = self.lock();
        let pending = state
            .pending
            .as_ref()
            .filter(|pending| pending.id == *id)
            .ok_or_else(|| state.gone(id))?;
        if now > pending.until {
            return Err(Error::new(Category::InvalidInput, DECISION_EXPIRED));
        }
        Ok(pending.clone())
    }

    /// Takes the decision `id` for its answer.
    ///
    /// # Errors
    ///
    /// [`NO_DECISION`] when none waits under `id`; [`DECISION_EXPIRED`] when it waited past
    /// its time, and it is dropped.
    pub(crate) fn take(&self, id: &RecordId, now: MonotonicTime) -> Result<Pending, Error> {
        let mut state = self.lock();
        let Some(pending) = state.pending.take_if(|pending| pending.id == *id) else {
            return Err(state.gone(id));
        };
        drop(state);
        if now > pending.until {
            return Err(Error::new(Category::InvalidInput, DECISION_EXPIRED));
        }
        Ok(pending)
    }

    /// Holds `pending` until it is answered, and gives back the one that waited before.
    fn hold(&self, pending: Pending) -> Option<Pending> {
        self.lock().pending.replace(pending)
    }

    /// Puts back a decision taken for an answer that did not end it.
    fn put_back(&self, pending: Pending) -> bool {
        let mut state = self.lock();
        let over = (state.expired.as_ref())
            .is_some_and(|(id, until)| *id == pending.id && *until == pending.until);
        if state.pending.is_none() && !over {
            state.pending = Some(pending);
            true
        } else {
            false
        }
    }

    /// Drops the decision `id` if it still asks what it could be asked until `until`, which has
    /// passed, and says whether it did. A question that is being answered now is not put back
    /// afterwards.
    fn expire(&self, id: &RecordId, until: MonotonicTime) -> bool {
        let mut state = self.lock();
        state.expired = Some((id.clone(), until));
        state
            .pending
            .take_if(|pending| pending.id == *id && pending.until == until)
            .is_some()
    }

    fn take_any(&self) -> Option<Pending> {
        self.lock().pending.take()
    }

    fn register(&self, id: RecordId, kept: Kept) {
        self.lock().sources.insert(id, kept);
    }

    pub(crate) fn forget(&self, id: &RecordId) {
        self.lock().sources.remove(id);
    }

    fn kept(&self, id: &RecordId) -> Option<Kept> {
        self.lock().sources.get(id).cloned()
    }
}

impl Net {
    /// The network and the `Process` port, or why a `gcloud` command cannot run here.
    ///
    /// # Errors
    ///
    /// [`NEEDS_DESKTOP`] in a program without the `Process` port; the network's refusal in one
    /// without a network.
    pub(crate) fn gcloud_ports(&self) -> Result<(NetworkPorts, GcloudPorts), Error> {
        let network = self
            .network
            .clone()
            .ok_or_else(|| Error::new(Category::Unsupported, super::view::NETWORK_UNAVAILABLE))?;
        let gcloud = network
            .gcloud
            .clone()
            .ok_or_else(|| Error::new(Category::Unsupported, NEEDS_DESKTOP))?;
        Ok((network, gcloud))
    }

    /// The source of the `gcloud` connection `record`, which runs the location `location`
    /// remembers, or why it has none. The engine keeps a handle on it (see the module).
    pub(crate) fn gcloud_source(
        &self,
        record: &ConnectionRecord,
        location: &GcloudLocationRecord,
    ) -> Result<Arc<dyn TokenSource>, Holding> {
        self.gcloud.forget(&record.id);
        let Some(network) = &self.network else {
            return Err(Holding::Unavailable(self.without_network));
        };
        let Some(ports) = &network.gcloud else {
            return Err(Holding::Unavailable(NO_PROCESS));
        };
        let confirmed = confirmed_of(ports.system, location)
            .ok_or(Holding::Unavailable(LOCATION_UNREADABLE))?;
        let source = shared(GcloudSource::new(
            Arc::clone(&ports.process),
            Arc::clone(&self.clock),
            Arc::clone(&network.http),
            confirmed,
            principal_of(record),
        ));
        self.gcloud.register(
            record.id.clone(),
            Kept {
                source: Arc::clone(&source),
                location: location.location.clone(),
            },
        );
        Ok(source)
    }

    /// The source the engine keeps for the `gcloud` connection `id`, if it has one.
    pub(crate) fn gcloud_source_of(&self, id: &RecordId) -> Option<Arc<GcloudSource>> {
        self.gcloud.kept(id).map(|kept| kept.source)
    }

    /// Holds `pending`, ending the decision that waited before and its entry in the driver. It
    /// waits [`DECISION_LIFETIME`] at most.
    pub(crate) fn hold_gcloud(&self, pending: Pending) {
        let (id, until) = (pending.id.clone(), pending.until);
        if let Some(earlier) = self.gcloud.hold(pending) {
            self.driver.remove(&earlier.id);
        }
        let gcloud = Arc::downgrade(&self.gcloud);
        let driver = Arc::downgrade(&self.driver);
        self.after_decision_time(move || {
            if gcloud
                .upgrade()
                .is_some_and(|gcloud| gcloud.expire(&id, until))
                && let Some(driver) = driver.upgrade()
            {
                driver.remove(&id);
            }
        });
    }

    /// Takes the decision `id` for its answer.
    ///
    /// # Errors
    ///
    /// As [`Gcloud::take`].
    pub(crate) fn take_gcloud(&self, id: &RecordId, now: MonotonicTime) -> Result<Pending, Error> {
        self.gcloud.take(id, now).inspect_err(|_| {
            self.driver.remove(id);
        })
    }

    /// Puts back a decision whose answer did not end it, unless another adding began meanwhile;
    /// a decision not put back loses its entry in the driver.
    pub(crate) fn put_back_gcloud(&self, pending: Pending) {
        let id = pending.id.clone();
        if !self.gcloud.put_back(pending) {
            self.driver.remove(&id);
        }
    }

    /// Ends the decision `pending` with its entry in the driver.
    pub(crate) fn end_gcloud(&self, pending: &Pending) {
        self.driver.remove(&pending.id);
    }

    /// Gives the decision `pending`, whose account is shown, an entry of its own in the driver,
    /// through which the account's projects are listed before any of them is a connection
    /// (CON-024). Its source checks each token's account against the one shown, as a
    /// connection's does (CON-021).
    ///
    /// `first` is the token the confirmation printed, whose account token information has just
    /// named: the decision's first listing uses it while it has not expired, so that listing the
    /// projects does not start `gcloud` again. It is held by the decision's source in the driver
    /// alone, handed to the driver's cache by the first request, and erased when the decision
    /// ends (SEC-010).
    pub(crate) fn attach_gcloud_decision(
        &self,
        pending: &Pending,
        first: Option<Renewed>,
    ) -> Result<(), Error> {
        let Stage::Account { confirmed, account } = &pending.stage else {
            return Err(Error::new(Category::InvalidInput, ANSWER_INVALID));
        };
        let (network, ports) = self.gcloud_ports()?;
        let principal = match account {
            Account::Known(address) => Principal::Known(address.clone()),
            Account::Unknown => Principal::Unknown,
        };
        let source = GcloudSource::new(
            Arc::clone(&ports.process),
            Arc::clone(&self.clock),
            Arc::clone(&network.http),
            confirmed.clone(),
            principal,
        );
        self.driver.add(
            pending.id.clone(),
            shared(Primed {
                first: Mutex::new(first),
                account: account.clone(),
                clock: Arc::clone(&self.clock),
                source,
            }),
        );
        Ok(())
    }

    /// Forgets the decision that waits and its entry in the driver, as the store closes.
    pub(crate) fn forget_gcloud(&self) {
        if let Some(pending) = self.gcloud.take_any() {
            self.driver.remove(&pending.id);
        }
    }
}

/// The source of a waiting decision's entry in the driver: the token the confirmation printed
/// first, while it has not expired, then `gcloud` itself for every later token (CON-024,
/// CON-050). The first token's account is the one the decision shows, which token information
/// named for it a moment before, so it passes the check a later token passes (CON-021).
struct Primed {
    /// The token the confirmation printed, until the first request takes it.
    first: Mutex<Option<Renewed>>,
    /// The account the decision shows.
    account: Account,
    clock: Arc<dyn Clock>,
    source: GcloudSource,
}

impl Primed {
    /// The first token, once, if it is still good at this moment.
    fn take_first(&self) -> Option<Renewed> {
        let first = self
            .first
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        (first.deadline > self.clock.monotonic()).then_some(first)
    }
}

impl TokenSource for Primed {
    fn renewal(&self) -> Renewal {
        self.source.renewal()
    }

    fn kind(&self) -> CredentialKind {
        self.source.kind()
    }

    fn account(&self) -> Account {
        match self.source.account() {
            Account::Unknown => self.account.clone(),
            learned @ Account::Known(_) => learned,
        }
    }

    fn obtain(&self, scopes: ScopeSet) -> BoxFuture<'_, Result<Obtained, RenewalFailure>> {
        match self.take_first() {
            Some(first) => Box::pin(async move { Ok(Obtained::token(first)) }),
            None => self.source.obtain(scopes),
        }
    }
}

// ----- what the interface shows ----------------------------------------------------------------

/// The account a `gcloud` token belongs to, as the decision shows it (CON-020, CON-021).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AccountShown {
    /// The address token information named, cleaned (SEC-128); `None` when it is unknown, and
    /// the connection is then labelled "Unknown" (CON-021).
    pub address: Option<Shown>,
    /// The address is a service account's: requests carry no `x-goog-user-project` (CON-023).
    pub service_account: bool,
}

/// The account `account`, as shown.
pub(crate) fn account_shown(account: &Account) -> AccountShown {
    match account {
        Account::Known(address) => AccountShown {
            address: Some(Shown::of(address)),
            service_account: is_service_account(address),
        },
        Account::Unknown => AccountShown {
            address: None,
            service_account: false,
        },
    }
}

/// Two accounts that differ (CON-021, CON-101).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Mismatch {
    /// The connection's principal, cleaned.
    pub principal: Shown,
    /// The account of the token `gcloud` printed, cleaned.
    pub account: Shown,
}

/// What a `gcloud` connection shows besides its settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GcloudView {
    /// The confirmed location it runs, cleaned; `None` while its source is not attached.
    pub location: Option<Shown>,
    /// For a connection whose principal is unknown, the first address a token-information answer
    /// named, which becomes its principal once the user confirms it (`connections.confirm_principal`,
    /// CON-021).
    pub offered_principal: Option<Shown>,
    /// The last token belonged to another account than the principal: both are named, and the
    /// connection needs attention (CON-021, CON-101) until the user switches it to that account
    /// (`connections.switch_principal`) or the Google Cloud CLI names the principal again.
    pub mismatch: Option<Mismatch>,
    /// When `gcloud` was not found or printed no token, the exact command for the user to run in
    /// their own terminal (CON-022).
    pub command: Option<&'static str>,
}

/// The command CON-022 names for the error `code` of a run of `gcloud`, if it is one.
pub(crate) fn command_for(code: &str) -> Option<&'static str> {
    [
        GcloudFailure::NotFound,
        GcloudFailure::NotSignedIn,
        GcloudFailure::NoToken,
    ]
    .into_iter()
    .find(|failure| failure.to_error().code().as_str() == code)
    .map(GcloudFailure::command)
}

/// The error of a run of `gcloud` that gave no token, with the command for the user to run as
/// its fact `command` (CON-022): the message never shows what `gcloud` wrote (SEC-121).
pub(crate) fn failure_error(failure: GcloudFailure) -> Error {
    let command = match failure {
        GcloudFailure::NotFound | GcloudFailure::NotSignedIn => {
            text!("gcloud auth application-default login")
        }
        GcloudFailure::NoToken => text!("gcloud auth application-default print-access-token"),
    };
    failure.to_error().with_fact(text!("command"), command)
}

/// What `held`, a `gcloud` connection, shows besides its settings; `None` for any other.
pub(crate) fn gcloud_view(held: &Held, net: &Net, attention: Option<&Error>) -> Option<GcloudView> {
    if held.record.method != Method::Gcloud {
        return None;
    }
    let kept = net.gcloud.kept(&held.record.id);
    let source = kept.as_ref().map(|kept| &kept.source);
    Some(GcloudView {
        location: kept.as_ref().map(|kept| Shown::of(&kept.location)),
        offered_principal: source
            .and_then(|source| source.offered_principal())
            .map(|address| Shown::of(&address)),
        mismatch: source
            .and_then(|source| source.mismatch())
            .map(|(principal, account)| Mismatch {
                principal: Shown::of(&principal),
                account: Shown::of(&account),
            }),
        command: attention.and_then(|error| command_for(error.code().as_str())),
    })
}

#[cfg(test)]
mod tests;
