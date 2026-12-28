//! Telling the interface that a connection or a Google account came to need attention, or is well
//! again (CON-053, CON-130), whatever found it out: a command, an ordinary request, or a renewal
//! that ended after the request that began it.
//!
//! The token driver reports each change of what it knows ([`Watcher`]). What the interface shows is
//! made of several entries of the driver, and some entries are never shown, such as that of an
//! account being tried. So a report has a task look at the saved connections and the accounts, and
//! announce those whose state is another than when it last looked. One look serves every report made
//! before it begins.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use firecraft_auth::driver::Watcher;
use firecraft_model::Error;
use firecraft_store::records::{Method, RecordId};

use super::google::attention_of;
use super::view::record_access;
use crate::local::Local;

/// What the last look found.
#[derive(Debug, Default)]
pub(crate) struct Standings {
    /// A look is on its way, and has not begun.
    asked: AtomicBool,
    /// Why each connection or account needs attention; one that is well is not in it.
    last: Mutex<BTreeMap<RecordId, Error>>,
}

impl Standings {
    /// Forgets what was found: the entries it is about went with the store. A need for attention
    /// that is found again is then another one, and is announced.
    pub(crate) fn forget(&self) {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

/// The driver's [`Watcher`], for the instance whose driver it is.
pub(crate) struct StandingWatch(pub(crate) Weak<Local>);

impl Watcher for StandingWatch {
    fn attention_changed(&self) {
        let Some(local) = self.0.upgrade() else {
            return;
        };
        let net = local.net();
        if net.standings.asked.swap(true, Ordering::SeqCst) {
            return;
        }
        let watched = Weak::clone(&self.0);
        let look = Box::pin(async move {
            if let Some(local) = watched.upgrade() {
                look(&local).await;
            }
        });
        if net.spawner.spawn(look).is_err() {
            // The next report tries again; until then a listing says it.
            net.standings.asked.store(false, Ordering::SeqCst);
        }
    }
}

/// Announces what stands otherwise than at the last look. A store that is closed announces nothing:
/// the connections are read again when it opens.
async fn look(local: &Local) {
    let net = local.net();
    let Some(slot) = net.slot.as_ref().map(Arc::clone) else {
        return;
    };
    let mut slot = slot.lock().await;
    net.standings.asked.store(false, Ordering::SeqCst);
    let Ok((_, _, book)) = slot.connections() else {
        return;
    };
    let mut accounts: BTreeMap<RecordId, Vec<RecordId>> = net
        .google
        .attached()
        .into_iter()
        .map(|account| (account, Vec::new()))
        .collect();
    let mut connections = BTreeMap::new();
    for (id, held) in &book.entries {
        let access = record_access(&held.record);
        connections.insert(id.clone(), net.needs_attention(id, access));
        if let (Method::GoogleSignIn, Some(account)) = (held.record.method, &held.record.credential)
        {
            accounts
                .entry(account.clone())
                .or_default()
                .push(id.clone());
        }
    }
    let accounts: BTreeMap<_, _> = accounts
        .into_iter()
        .map(|(account, users)| {
            let attention = attention_of(net, &account, &users);
            (account, attention)
        })
        .collect();
    let (connections, accounts) = {
        let mut last = net
            .standings
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let changed = |now: &BTreeMap<RecordId, Option<Error>>| -> Vec<String> {
            now.iter()
                .filter(|(id, attention)| last.get(*id) != attention.as_ref())
                .map(|(id, _)| id.as_str().to_owned())
                .collect()
        };
        let found = (changed(&connections), changed(&accounts));
        *last = connections
            .into_iter()
            .chain(accounts)
            .filter_map(|(id, attention)| Some((id, attention?)))
            .collect();
        found
    };
    drop(slot);
    if connections.is_empty() && accounts.is_empty() {
        return;
    }
    local.changed(|changes| {
        changes.connections.changed.extend(connections);
        changes.connections.accounts.extend(accounts);
    });
}
