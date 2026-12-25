//! What a session holds and the store does not, carried over the reopening of the store in the same
//! tab (ARC-045): the credentials kept for the session only (SEC-076), pasted tokens (CON-026) and
//! the decision of a Google sign-in that waits for its answer (CON-132).
//!
//! The epoch can refuse a change of the tab that rightly holds the store. That tab closes the store
//! and asks for the lock anew ([`Local::follow_fence`](crate::local::Local::follow_fence)), and the
//! session has not ended by it. What it held waits in the [`Slot`] until the connections are read
//! again. Without the lock it goes, as at any other loss of the store.
//!
//! Another tab may have changed or removed a connection meanwhile: a connection gets back what it
//! had only if it is still the same account at the same place ([`same_account_and_place`]).
//! Everything else is dropped, and the signer lets go of its keys.

use std::collections::BTreeMap;

use firecraft_model::SecretBytes;
use firecraft_store::keeping::Keeper;
use firecraft_store::records::{ConnectionRecord, RecordId};

use super::google::Pending;
use super::{Holding, Net, PastedToken};
use crate::commands::connections::add::pasted_token;
use crate::local::Slot;

/// A connection that had its credential when the store was closed.
pub(super) struct Before {
    record: ConnectionRecord,
    /// Its pasted token, if that is what it had.
    pub(super) pasted: Option<(PastedToken, SecretBytes)>,
}

/// What the session held as the store was closed to be opened anew.
pub(crate) struct Carried {
    /// The keeper with the session's credentials. Dropped, it lets the signer go of the keys that
    /// nobody took from it.
    pub(super) keeper: Keeper,
    connections: BTreeMap<RecordId, Before>,
    pub(super) decision: Option<Pending>,
}

impl Carried {
    /// Takes what the session holds out of `slot` and `net`; `None` when no store was open.
    pub(crate) async fn take(net: &Net, slot: &mut Slot) -> Option<Self> {
        let keeper = slot.keeper.take()?;
        let mut connections = BTreeMap::new();
        for held in slot.book.iter().flat_map(|book| book.entries.values()) {
            let pasted = match held.holding {
                Holding::Source { .. } => None,
                Holding::Pasted { token: Some(token) } => {
                    let Some(text) = pasted_token(net, &held.record.id).await else {
                        continue;
                    };
                    Some((token, text))
                }
                _ => continue,
            };
            let record = held.record.clone();
            connections.insert(record.id.clone(), Before { record, pasted });
        }
        Some(Self {
            keeper,
            connections,
            decision: net.google.withdraw(),
        })
    }

    /// Takes what `now` had before, if it had anything and is still the same account at the same
    /// place.
    pub(super) fn of(&mut self, now: &ConnectionRecord) -> Option<Before> {
        self.connections
            .remove(&now.id)
            .filter(|before| same_account_and_place(&before.record, now))
    }
}

/// Whether a credential given to `before` fits `now`: the same project, reached in the same way with
/// the same credential, as the same principal. A project number read since is no change; another
/// label of a pasted token is one, since the label is all that names its account (CON-029).
fn same_account_and_place(before: &ConnectionRecord, now: &ConnectionRecord) -> bool {
    before.project_id == now.project_id
        && (before.project_number.is_none() || before.project_number == now.project_number)
        && before.method == now.method
        && before.credential == now.credential
        && before.principal == now.principal
        && before.principal_label == now.principal_label
        && before.emulators == now.emulators
}
