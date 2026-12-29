//! The connections of a running engine: the one place where a connection exists (spec 005).
//!
//! - The saved connections, as read from the store ([`Book`]), are held beside the store in the
//!   engine's slot, so that one command at a time changes them, and each change is written to
//!   the store through the [`Keeper`] before it is visible.
//! - The [`TokenDriver`] holds a token source for each connection that has one
//!   ([`Net::attach`]); a pasted token lives in the driver alone and is never written anywhere
//!   (CON-026, CON-027).
//! - The safety policy's [`ConnectionMarks`] are set from each connection's read-only setting
//!   whenever the set changes (SEC-050).
//! - A change is recorded in [`ConnectionChanges`], which the interface reads with
//!   [`Engine::take_changes`](crate::Engine::take_changes).
//!
//! The clients reach a connection's project through [`join::Joined`], the one adapter that asks
//! the driver for a token of the scopes a request needs and sends.
//!
//! How a later package adds a connection of another kind: the record's [`Method`] already names
//! it; [`Net::source_for`] gains an arm that builds its [`TokenSource`] (from the ports it needs,
//! added to [`NetworkPorts`]), and a connection without a credential (an emulator) gets an arm
//! that attaches no source, with its own requests made through its own adapter rather than
//! [`join::Joined`].

pub(crate) mod carry;
pub mod emulators;
pub mod gcloud;
pub mod google;
pub(crate) mod join;
pub(crate) mod limit;
pub mod removal;
pub(crate) mod resources;
pub(crate) mod standing;
pub mod texts;
pub mod transfer;
pub(crate) mod uses;
pub mod view;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use firecraft_auth::driver::TokenDriver;
use firecraft_auth::source::{PastedSource, ServiceAccountSource, TokenSource};
use firecraft_auth::{Access, ScopeNeed, ScopeSet, scopes_for};
use firecraft_model::{Error, StaticText, text};
use firecraft_ports::{Clock, EgressPolicy, HttpClient, Logger, Signer, Spawner, shared};
use firecraft_store::Store;
use firecraft_store::keeping::Keeper;
use firecraft_store::records::{ConnectionRecord, Connections, CredentialRecord, Method, RecordId};

use self::carry::Carried;
use crate::local::{AsyncLock, Slot};
use crate::safety::{ConnectionMarks, Marks};

/// The ports a connection's requests need, as the composition root gives them to the engine. A
/// program given none (the desktop app's self-test, a test of something else) keeps its saved
/// connections and refuses to reach a project, with
/// [`NETWORK_UNAVAILABLE`](view::NETWORK_UNAVAILABLE).
#[derive(Clone)]
pub struct NetworkPorts {
    /// Sends the requests, under the egress policy it enforces.
    pub http: Arc<dyn HttpClient>,
    /// Imports and signs with service account keys (CON-012).
    pub signer: Arc<dyn Signer>,
    /// The policy the HTTP adapter enforces, which judges the redirects the driver follows
    /// (SEC-023).
    pub policy: EgressPolicy,
    /// What a Google sign-in needs besides the network; `None` where it arrives later (the web).
    pub google: Option<google::GooglePorts>,
    /// What a `gcloud` sign-in needs besides the network; `None` where no program can be run
    /// (the web).
    pub gcloud: Option<gcloud::GcloudPorts>,
    /// What finding and reaching emulators needs besides the network (CON-030, CON-035).
    pub emulators: emulators::EmulatorReach,
}

impl std::fmt::Debug for NetworkPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkPorts")
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

/// What changed among the connections since the interface last asked. Each part is a set of
/// connection IDs, a level and not a history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionChanges {
    /// Connections saved for the first time.
    pub appeared: BTreeSet<String>,
    /// Connections whose settings, credential or state changed.
    pub changed: BTreeSet<String>,
    /// Connections removed.
    pub went: BTreeSet<String>,
    /// The whole set was read again from the store, or forgotten with it: read the list again.
    pub reloaded: bool,
    /// The emulators found by discovery changed, or whether one runs (CON-123, CON-034): read
    /// `connections.list` again.
    pub emulators: bool,
    /// Signed-in Google accounts, by credential ID, that were kept, signed out, signed in again,
    /// given their client again, or whose state changed, whatever found it out (they need
    /// attention, or are well again): read `connections.google_account.list` again (CON-130,
    /// CON-132, UX-363).
    pub accounts: BTreeSet<String>,
}

impl ConnectionChanges {
    /// Whether nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// How a saved connection holds its credential in this run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holding {
    /// Its source is in the driver; for a service account key, with the end of the key's ID.
    Source {
        /// The last characters of the key's ID, where the key file named one.
        key: Option<KeyEnding>,
    },
    /// A pasted-token connection; `token` once a token was given in this run (CON-028).
    Pasted {
        /// The identity of the token it holds, `None` until one is given.
        token: Option<PastedToken>,
    },
    /// The record names a credential that is not kept: the session ended (SEC-076), the record
    /// cannot be read, or it was never there (LOC-041).
    Missing,
    /// This build cannot use it yet, for the reason given.
    Unavailable(StaticText),
    /// An emulator connection: no source in the driver, its requests carry the emulators' admin
    /// token alone (CON-032).
    Emulator,
}

/// The last four characters of a service account key's ID (`private_key_id`): what tells two
/// keys of one service account apart in the switcher (CON-108). Never more of the ID, and
/// nothing of the key itself.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyEnding([char; 4]);

impl KeyEnding {
    /// The ending of the key ID `id`; `None` for an ID of fewer than four characters.
    pub(crate) fn of(id: &str) -> Option<Self> {
        let mut ending: Vec<char> = id.chars().rev().take(4).collect();
        ending.reverse();
        <[char; 4]>::try_from(ending).ok().map(Self)
    }

    /// How the view gives it.
    pub(crate) fn shown(self) -> String {
        self.0.iter().collect()
    }
}

impl std::fmt::Debug for KeyEnding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Like the key ID in the auth crate's own `Debug`, it is not written to a log.
        f.write_str("KeyEnding(<identifier>)")
    }
}

/// The identity of a pasted token in this run: made when the token is pasted, and shared by the
/// connections it is copied to (CON-109). It is never stored and says nothing of the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PastedToken(u64);

impl PastedToken {
    /// How the view names it: the switcher groups by it as by a credential's ID (CON-108).
    pub(crate) fn shown(self) -> String {
        format!("pasted-{}", self.0)
    }
}

/// A saved connection as the engine holds it.
#[derive(Clone, Debug)]
pub(crate) struct Held {
    /// The record, as stored, with its texts in the form they are kept in ([`texts`]).
    pub(crate) record: ConnectionRecord,
    /// Its credential in this run.
    pub(crate) holding: Holding,
    /// The last project listing of its credential no longer named its project (CON-110).
    pub(crate) project_gone: bool,
    /// The last connection test in this run (UX-361): kept in memory only, and forgotten with
    /// the connection or when its credential is replaced.
    pub(crate) last_test: Option<view::LastTest>,
    /// When its credential was last used to send a request: a connection test or a listing of
    /// its projects, in this run or as the record keeps it (SEC-009). The record is written as
    /// [`uses`] says; the requests of this run add theirs through [`Net::uses`].
    pub(crate) last_used: Option<firecraft_model::UtcTime>,
}

/// The saved connections, as read from the store.
#[derive(Debug, Default)]
pub(crate) struct Book {
    pub(crate) entries: BTreeMap<RecordId, Held>,
    /// How many connection records cannot be read (LOC-015).
    pub(crate) unreadable: u64,
}

impl Book {
    /// The connection `id`, if it is saved.
    pub(crate) fn get(&self, id: &RecordId) -> Option<&Held> {
        self.entries.get(id)
    }

    /// The next place at the end of the user's order (CON-061).
    pub(crate) fn next_position(&self) -> u32 {
        self.entries
            .values()
            .map(|held| held.record.position)
            .max()
            .map_or(0, |last| last.saturating_add(1))
    }

    /// The other connections that use the credential `credential`.
    pub(crate) fn users_of(&self, credential: &RecordId) -> Vec<RecordId> {
        self.entries
            .iter()
            .filter(|(_, held)| held.record.credential.as_ref() == Some(credential))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// The connections that hold the pasted token `token` (CON-109).
    pub(crate) fn holders_of(&self, token: PastedToken) -> Vec<RecordId> {
        self.entries
            .iter()
            .filter(|(_, held)| held.holding == Holding::Pasted { token: Some(token) })
            .map(|(id, _)| id.clone())
            .collect()
    }
}

/// The engine's part of connections that lives outside the slot: the token driver, the safety
/// policy's marks and the network ports.
pub(crate) struct Net {
    pub(crate) driver: Arc<TokenDriver<RecordId>>,
    pub(crate) marks: Arc<Marks>,
    pub(crate) network: Option<NetworkPorts>,
    pub(crate) clock: Arc<dyn Clock>,
    /// The store's slot, which a Google sign-in's renewal reads and writes its credential in.
    pub(crate) slot: Option<Arc<AsyncLock<Slot>>>,
    /// Google sign-in's state outside the store.
    pub(crate) google: Arc<google::Google>,
    /// The `gcloud` sign-in's state outside the store.
    pub(crate) gcloud: Arc<gcloud::Gcloud>,
    /// The identity the next pasted token gets.
    pasted: AtomicU64,
    /// The emulators found and seen in this run (CON-123).
    pub(crate) emulators: emulators::Emulators,
    /// How many requests of each connection may be in flight at once (ARC-044).
    pub(crate) gates: limit::Gates,
    /// Why there are no network ports, when there are none: [`NO_NETWORK`], or
    /// [`NETWORK_SETUP_FAILED`].
    pub(crate) without_network: StaticText,
    /// The last use of each connection, and its writes to the store (SEC-009).
    pub(crate) uses: Arc<uses::Uses>,
    /// Runs the writes of [`Net::uses`].
    pub(crate) spawner: Arc<dyn Spawner>,
    /// Where a write of [`Net::uses`] that failed is logged.
    pub(crate) logger: Option<Logger>,
    /// The session meter (PRD-016).
    pub(crate) meter: Arc<crate::meter::Meter>,
    /// What the Firestore database listings of this session told (CON-111, FS-003).
    pub(crate) firestore: crate::firestore::Session,
    /// Which connections and accounts were last seen to need attention.
    pub(crate) standings: standing::Standings,
}

/// Why a connection cannot be used by this build.
pub(crate) const NO_NETWORK: StaticText = text!("no_network");
/// Why a connection cannot be used in this run: the program's network could not be set up, such
/// as a trust store that cannot be read. Unlike [`NO_NETWORK`], this build has a network.
pub(crate) const NETWORK_SETUP_FAILED: StaticText = text!("network_setup_failed");
/// A credential of another kind than the connection's method.
pub(crate) const CREDENTIAL_OF_ANOTHER_KIND: StaticText = text!("credential_of_another_kind");

impl Net {
    pub(crate) fn new(
        clock: Arc<dyn Clock>,
        spawner: Arc<dyn Spawner>,
        network: Option<NetworkPorts>,
    ) -> Self {
        let policy = network
            .as_ref()
            .map_or_else(EgressPolicy::fixed, |network| network.policy.clone());
        Self {
            driver: shared(TokenDriver::new(
                Arc::clone(&clock),
                Arc::clone(&spawner),
                policy,
            )),
            marks: Arc::new(Marks::default()),
            network,
            clock,
            slot: None,
            google: shared(google::Google::default()),
            gcloud: shared(gcloud::Gcloud::default()),
            pasted: AtomicU64::new(1),
            emulators: emulators::Emulators::default(),
            gates: limit::Gates::default(),
            without_network: NO_NETWORK,
            uses: shared(uses::Uses::default()),
            spawner,
            logger: None,
            meter: Arc::default(),
            firestore: crate::firestore::Session::default(),
            standings: standing::Standings::default(),
        }
    }

    /// A new identity, for a token just pasted (CON-109).
    pub(crate) fn pasted(&self) -> PastedToken {
        PastedToken(self.pasted.fetch_add(1, Ordering::Relaxed))
    }

    /// The token source of a connection with `record` and its credential, or why it has none.
    /// The one place that knows which kind of source goes with which method.
    pub(crate) fn source_for(
        &self,
        record: &ConnectionRecord,
        credential: Option<&CredentialRecord>,
    ) -> Result<Arc<dyn TokenSource>, Holding> {
        match record.method {
            Method::ServiceAccountKey => {
                let Some(network) = &self.network else {
                    return Err(Holding::Unavailable(self.without_network));
                };
                match credential {
                    Some(CredentialRecord::ServiceAccountKey(key)) => {
                        // `shared`, not `Arc::new`: in the browser a source is neither `Send`
                        // nor `Sync`, and the ports' one helper says so for every such value.
                        Ok(shared(ServiceAccountSource::new(
                            key.key(),
                            Arc::clone(&network.signer),
                            Arc::clone(&self.clock),
                            Arc::clone(&network.http),
                        )))
                    }
                    Some(_) => Err(Holding::Unavailable(CREDENTIAL_OF_ANOTHER_KIND)),
                    None => Err(Holding::Missing),
                }
            }
            Method::PastedToken => Ok(Arc::new(PastedSource)),
            Method::GoogleSignIn => match (credential, &record.credential) {
                (Some(CredentialRecord::GoogleSignIn(_)), Some(id)) => self
                    .google_source(id)
                    .map(|source| shared(source) as Arc<dyn TokenSource>)
                    .ok_or(Holding::Unavailable(self.without_network)),
                (Some(_), _) => Err(Holding::Unavailable(CREDENTIAL_OF_ANOTHER_KIND)),
                (None, _) => Err(Holding::Missing),
            },
            Method::Gcloud => match credential {
                Some(CredentialRecord::GcloudLocation(location)) => {
                    self.gcloud_source(record, location)
                }
                Some(_) => Err(Holding::Unavailable(CREDENTIAL_OF_ANOTHER_KIND)),
                None => Err(Holding::Missing),
            },
            // The admin token is attached by the connection's own transport (CON-032).
            Method::Emulator => Err(Holding::Emulator),
        }
    }

    /// Gives the connection `record` its source in the driver and its marks in the safety
    /// policy, and says how it holds its credential. A connection that had a source gets the new
    /// one with an empty cache (CON-101).
    pub(crate) fn attach(
        &self,
        record: &ConnectionRecord,
        credential: Option<&CredentialRecord>,
    ) -> Holding {
        self.mark(record);
        match self.source_for(record, credential) {
            Ok(source) => {
                let pasted = record.method == Method::PastedToken;
                self.driver.add(record.id.clone(), source);
                if pasted {
                    Holding::Pasted { token: None }
                } else {
                    let key = match credential {
                        Some(CredentialRecord::ServiceAccountKey(key)) => {
                            key.key_id.as_deref().and_then(KeyEnding::of)
                        }
                        _ => None,
                    };
                    Holding::Source { key }
                }
            }
            Err(holding) => {
                self.driver.remove(&record.id);
                holding
            }
        }
    }

    /// [`Net::attach`] for a connection whose credential is replaced: once the new source is in
    /// place, what was used before is no use of it (see [`uses`]). In this order, since a request
    /// that took the old source in between would otherwise count for the new credential.
    pub(crate) fn replace(
        &self,
        record: &ConnectionRecord,
        credential: Option<&CredentialRecord>,
    ) -> Holding {
        let holding = self.attach(record, credential);
        self.uses.forget(&record.id);
        holding
    }

    /// Sets the safety policy's marks from the record: the connection's (SEC-050) and its
    /// resources' (SEC-110).
    pub(crate) fn mark(&self, record: &ConnectionRecord) {
        self.marks.set_resources(
            record.id.as_str(),
            Some(record.read_only_resources.iter().cloned().collect()),
        );
        self.marks.set(
            record.id.as_str(),
            Some(ConnectionMarks {
                read_only: record.read_only,
            }),
        );
    }

    /// Forgets the connection `id`: its tokens are discarded at once (CON-054), and the safety
    /// policy no longer knows it, so that a write to it is refused as unknown. What its listings
    /// told goes too (CON-111, FS-003).
    pub(crate) fn detach(&self, id: &RecordId) {
        self.driver.remove(id);
        self.gates.forget(id);
        self.gcloud.forget(id);
        self.uses.forget(id);
        self.firestore.forget(id);
        self.marks.set(id.as_str(), None);
        self.marks.set_resources(id.as_str(), None);
    }

    /// The error that put the connection's tokens into "needs attention", for any scope set its
    /// requests use (CON-053).
    pub(crate) fn needs_attention(&self, id: &RecordId, access: Access) -> Option<Error> {
        scope_sets(access)
            .into_iter()
            .find_map(|scopes| self.driver.needs_attention(id, scopes))
    }
}

/// Every scope set that the requests of a connection with `access` use.
fn scope_sets(access: Access) -> BTreeSet<ScopeSet> {
    ScopeNeed::ALL
        .iter()
        .map(|need| scopes_for(*need, access))
        .chain([ScopeSet::NONE])
        .collect()
}

/// The access of a connection's tokens (CON-013, SEC-008).
pub(crate) const fn access(record: &ConnectionRecord) -> Access {
    if record.read_only {
        Access::ReadOnly
    } else {
        Access::ReadWrite
    }
}

/// Reads every saved connection and its credential, and attaches each to `net`. Its texts are taken
/// in the form they are kept in, whatever the store holds (SEC-128, [`texts::as_kept`]). What `carried`
/// brings over a reopening of the store goes back to the connections it still fits, and the rest of
/// it is dropped ([`carry`]).
///
/// # Errors
///
/// The store's error; `carried` is then as it was.
pub(crate) async fn load(
    store: &Store,
    keeper: &Keeper,
    net: &Net,
    carried: &mut Option<Carried>,
) -> Result<Book, Error> {
    let listing = store.list::<Connections>().await?;
    let mut read = Vec::with_capacity(listing.records.len());
    for listed in listing.records {
        let record = texts::as_kept(listed.record);
        let credential = match &record.credential {
            Some(id) => keeper.credential(store, id).await?,
            None => None,
        };
        read.push((record, credential));
    }
    let decides = match carried
        .as_ref()
        .and_then(|carried| carried.decision.as_ref())
    {
        Some(pending) => pending.still_asks(&keeper.credentials(store).await?),
        None => false,
    };
    // Nothing fails from here on.
    let mut carried = carried.take();
    if let Some(decision) = carried
        .as_mut()
        .and_then(|carried| carried.decision.take())
        .filter(|_| decides)
    {
        net.google.put_back(decision);
    }
    let mut entries = BTreeMap::new();
    for (record, saved) in read {
        let before = carried.as_mut().and_then(|carried| carried.of(&record));
        // What the store holds goes before what the session held.
        let credential = match (saved, &before, &carried, &record.credential) {
            (None, Some(_), Some(carried), Some(id)) => keeper.take_from(&carried.keeper, id),
            (saved, ..) => saved,
        };
        // A credential the session held is gone with it (SEC-076): the connection is then
        // `Missing`, as one whose credential record cannot be read.
        let mut holding = net.attach(&record, credential.as_ref());
        if let Some((token, text)) = before.and_then(|before| before.pasted)
            && net.driver.supply_pasted(&record.id, text).is_ok()
        {
            holding = Holding::Pasted { token: Some(token) };
        }
        // The last use the record keeps (SEC-009); the hour before the next write counts from it.
        let last_used = record
            .last_used
            .map(firecraft_model::UtcTime::from_millis_since_epoch);
        net.uses.loaded(&record.id, last_used);
        entries.insert(
            record.id.clone(),
            Held {
                record,
                holding,
                project_gone: false,
                last_test: None,
                last_used,
            },
        );
    }
    let book = Book {
        entries,
        unreadable: u64::try_from(listing.unreadable.len()).unwrap_or(u64::MAX),
    };
    emulators::sync_hosts(net, Some(&book));
    Ok(book)
}

#[cfg(test)]
mod tests;
