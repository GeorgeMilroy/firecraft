//! The saved connections as the interface knows them (UX-360): read with `connections.list`
//! when the store opens and whenever the engine says that one appeared, changed or went, or
//! that the whole set was read again.
//!
//! Nothing here waits (ARC-040): a listing is asked for and taken in when it has ended, in a
//! later frame. While a new listing is on its way the last one stays shown, so that a change
//! does not make the list blink. While the store is not open there is no list at all: Home then
//! shows the store's state, never an empty list.

use std::collections::BTreeSet;

use firecraft_engine::commands::connections::{List, ListOutput, ListParams};
use firecraft_engine::connections::view::{
    ConnectionState, ConnectionView, CredentialNeed, MethodName, ResourceKindName, ResourceView,
    Tag,
};
use firecraft_engine::{Changes, Invocation, Invoker, STORE_UNAVAILABLE, StoreState};
use firecraft_i18n::tr;
use firecraft_model::{Category, UtcTime};

use super::following::ended;
use super::view::{self, Load};
use crate::dates;
use crate::status::{Environment, Status};
use crate::tokens::data::LISTED_CHARACTERS;
use crate::wire;

/// The saved connections, and the listing on its way.
#[derive(Default)]
pub struct Connections {
    /// The last listing; `None` while the store is not open.
    load: Option<Load<Listed>>,
    reading: Option<Invocation<ListOutput>>,
    /// The listing must be asked for again.
    stale: bool,
    /// Those that the last listing may only have been unable to read, as they were last listed.
    lost: Vec<ConnectionView>,
    /// Those that were removed: a listing that is still to come does not bring them back.
    removed: BTreeSet<String>,
}

/// What a listing gave.
#[derive(Clone, Debug, Default)]
pub struct Listed {
    /// Every saved connection, in the user's order.
    pub connections: Vec<ConnectionView>,
    /// How many saved connections cannot be read (LOC-015).
    pub unreadable: u64,
    /// The running emulators discovery found, not saved (CON-030, CON-123).
    pub found: Vec<firecraft_engine::connections::emulators::FoundView>,
}

impl Connections {
    /// Takes in this frame's store `state` and `changes`, asks for a listing when the list is
    /// stale, and takes in a listing that has ended.
    pub fn follow(
        &mut self,
        engine: &Invoker,
        state: &StoreState,
        changes: &Changes,
        previous: &StoreState,
    ) {
        if changes.erased {
            self.load = None;
            self.lost.clear();
        }
        self.note_removed(&changes.connections.appeared, &changes.connections.went);
        if !state.is_open() {
            self.replace(None);
            self.reading = None;
            self.stale = false;
            return;
        }
        if self.load.is_none()
            || state != previous
            || !changes.connections.is_empty()
            || changes.erased
            || !changes.cleared.is_empty()
        {
            self.stale = true;
        }
        if let Some(reading) = &mut self.reading
            && let Some(result) = ended(reading)
        {
            self.reading = None;
            match result {
                Ok(output) => {
                    self.note_listed(&output.connections);
                    self.replace(Some(Load::Ready(Listed {
                        connections: output.connections,
                        unreadable: output.unreadable,
                        found: output.found_emulators,
                    })));
                }
                // The store closed meanwhile: its state says why, and the next opening reads
                // again.
                Err(error) if error.code() == STORE_UNAVAILABLE => self.stale = true,
                Err(error) => {
                    self.replace(Some(Load::Failed(view::report(
                        &error,
                        &tr!("Your saved connections could not be read."),
                    ))));
                }
            }
        }
        if self.stale && self.reading.is_none() {
            self.stale = false;
            self.reading = Some(engine.call::<List>(ListParams {}));
            if self.load.is_none() {
                self.load = Some(Load::Loading);
            }
        }
    }

    /// Those that `went` were removed. The listing that leaves them out is still to come.
    fn note_removed(&mut self, appeared: &BTreeSet<String>, went: &BTreeSet<String>) {
        self.removed.retain(|id| !appeared.contains(id));
        self.removed.extend(went.iter().cloned());
        self.lost.retain(|view| !self.removed.contains(&view.id));
    }

    /// Those that are `listed` are there, though one of them was removed and saved again at once. A
    /// listing that was asked for before the last change does not tell.
    fn note_listed(&mut self, listed: &[ConnectionView]) {
        if !self.stale {
            for view in listed {
                self.removed.remove(&view.id);
            }
        }
    }

    /// Takes in `load`. What was listed before and is not now is remembered, until a listing
    /// without anything unreadable tells that it was removed, or the engine did.
    fn replace(&mut self, load: Option<Load<Listed>>) {
        if let Some(Load::Ready(before)) = std::mem::replace(&mut self.load, load) {
            let listed =
                |view: &ConnectionView| before.connections.iter().any(|it| it.id == view.id);
            self.lost.retain(|view| !listed(view));
            let left = before.connections.into_iter();
            self.lost
                .extend(left.filter(|view| !self.removed.contains(&view.id)));
        }
        if let Some(Load::Ready(now)) = &self.load {
            let gone = now.unreadable == 0;
            let listed = |view: &ConnectionView| now.connections.iter().any(|it| it.id == view.id);
            self.lost.retain(|view| !gone && !listed(view));
        }
    }

    /// The listing, or `None` while the store is not open.
    pub const fn load(&self) -> Option<&Load<Listed>> {
        self.load.as_ref()
    }

    /// The saved connections, once listed.
    pub fn listed(&self) -> &[ConnectionView] {
        match &self.load {
            Some(Load::Ready(listed)) => &listed.connections,
            _ => &[],
        }
    }

    /// Whether some of the saved connections cannot be read (LOC-015).
    pub fn has_unreadable(&self) -> bool {
        matches!(&self.load, Some(Load::Ready(listed)) if listed.unreadable > 0)
    }

    /// Whether it is known that a saved connection may not be listed, since it cannot be read
    /// (LOC-015).
    pub fn misses_some(&self) -> bool {
        self.has_unreadable() || matches!(self.load, Some(Load::Failed(_)))
    }

    /// Whether every saved connection is listed, so that their number is known.
    pub fn is_whole(&self) -> bool {
        matches!(&self.load, Some(Load::Ready(listed)) if listed.unreadable == 0)
    }

    /// The emulators discovery found, once listed (CON-030).
    pub fn found(&self) -> &[firecraft_engine::connections::emulators::FoundView] {
        match &self.load {
            Some(Load::Ready(listed)) => &listed.found,
            _ => &[],
        }
    }

    /// The saved connection `id`, once listed.
    pub fn get(&self, id: &str) -> Option<&ConnectionView> {
        self.listed().iter().find(|view| view.id == id)
    }

    /// The connection `id` as it is, or as it was last listed while it cannot be read (LOC-015):
    /// for what names it and tells its environment (UX-004), and never for what may be done.
    pub fn known(&self, id: &str) -> Option<&ConnectionView> {
        self.get(id)
            .or_else(|| self.lost.iter().find(|view| view.id == id))
    }

    /// Why the connection `id` cannot be read now, though it may still be saved (LOC-015).
    pub fn unread(&self, id: &str) -> Option<String> {
        let fails = matches!(self.load, Some(Load::Failed(_))) || self.has_unreadable();
        self.view(id)
            .err()
            .filter(|_| fails && !self.removed.contains(id))
    }

    /// Whether the connection `id` was removed, as far as that is known.
    pub fn is_removed(&self, id: &str) -> bool {
        self.get(id).is_none() && (self.is_whole() || self.removed.contains(id))
    }

    /// The saved connection `id`.
    ///
    /// # Errors
    ///
    /// Why it is not there, as far as that is known: a list that could not be read does not tell
    /// that it was removed, nor does one of which a part cannot be read (LOC-015).
    pub fn view(&self, id: &str) -> Result<&ConnectionView, String> {
        self.get(id).ok_or_else(|| match &self.load {
            _ if self.removed.contains(id) => tr!("The connection is not saved any more."),
            Some(Load::Ready(listed)) if listed.unreadable == 0 => {
                tr!("The connection is not saved any more.")
            }
            Some(Load::Ready(_)) => tr!(
                "The connection cannot be read, or it is not saved any more: some of the saved \
                 connections cannot be read."
            ),
            Some(Load::Failed(_)) => tr!("Your saved connections could not be read."),
            Some(Load::Loading) => tr!("Your saved connections are still being read."),
            None => tr!("The saved data is not open."),
        })
    }

    /// The next listing gave `listed`. For tests alone.
    #[cfg(test)]
    pub fn give(&mut self, listed: Listed) {
        self.replace(Some(Load::Ready(listed)));
    }

    /// From now on the list cannot be read, or with `whole` false each connection of it. For
    /// tests alone.
    #[cfg(any(test, feature = "probe"))]
    pub fn lose(&mut self, whole: bool) {
        use firecraft_model::{Category, Error, error_code};
        let count = u64::try_from(self.listed().len()).unwrap_or(u64::MAX);
        self.replace(Some(if whole {
            let error = Error::new(Category::Internal, error_code!("test.broken"));
            Load::Failed(view::report(&error, ""))
        } else {
            Load::Ready(Listed {
                unreadable: count,
                ..Listed::default()
            })
        }));
    }

    /// The list is as while the saved data is not open, until it is read again. For tests alone.
    #[cfg(any(test, feature = "probe"))]
    pub fn close(&mut self) {
        self.replace(None);
    }

    /// From now on the connection `id` alone cannot be read. For tests alone.
    #[cfg(any(test, feature = "probe"))]
    pub fn lose_one(&mut self, id: &str) {
        let others = self.listed().iter().filter(|view| view.id != id);
        self.replace(Some(Load::Ready(Listed {
            connections: others.cloned().collect(),
            unreadable: 1,
            found: self.found().to_vec(),
        })));
    }
}

/// The connections of `listed` in the user's groups and order (CON-061): each group where its
/// first connection is in the order, with its connections in their order; a connection in no
/// group is a section of its own, without a heading.
pub fn sections(listed: &[&ConnectionView]) -> Vec<(Option<String>, Vec<usize>)> {
    let mut sections: Vec<(Option<String>, Vec<usize>)> = Vec::new();
    for (index, view) in listed.iter().enumerate() {
        match &view.group {
            Some(group) => {
                if let Some((_, members)) = sections
                    .iter_mut()
                    .find(|(name, _)| name.as_deref() == Some(group.as_str()))
                {
                    members.push(index);
                } else {
                    sections.push((Some(group.clone()), vec![index]));
                }
            }
            None => match sections.last_mut() {
                Some((None, members)) => members.push(index),
                _ => sections.push((None, vec![index])),
            },
        }
    }
    sections
}

// ----- a connection in words ---------------------------------------------------------------

/// The environment tag of `view`, as the chips draw it (SEC-051).
pub const fn environment(view: &ConnectionView) -> Environment {
    environment_of(view.environment)
}

/// The same of the tag alone.
pub const fn environment_of(tag: Tag) -> Environment {
    match tag {
        Tag::Production => Environment::Production,
        Tag::Staging => Environment::Staging,
        Tag::Development => Environment::Development,
        Tag::Local => Environment::Local,
    }
}

/// Who the connection acts as (UX-360, CON-029), as every screen names it: the principal of its
/// credential, cleaned as the engine gives it (SEC-128); for a pasted token, "Unknown (pasted
/// token)", or the label the user typed after words that say it is a pasted token and was not
/// checked: a long label cannot push them out of sight. The label never counts as a principal
/// (CON-101): it is only shown.
pub fn principal(view: &ConnectionView) -> String {
    if let Some(principal) = &view.principal {
        return principal.shown.clone();
    }
    match (view.method, &view.principal_label) {
        (MethodName::Emulator, _) => tr!("Emulator"),
        (MethodName::PastedToken, Some(label)) => {
            tr!("Pasted token, not checked: {label}", label = label.as_str())
        }
        (MethodName::PastedToken, None) => tr!("Unknown (pasted token)"),
        _ => tr!("Account not known"),
    }
}

/// What a state that is not ready says (UX-360, CON-053, CON-127): how serious it is, what it
/// is, and the next step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub status: Status,
    /// The state in a few words, as the entry shows it after the connection's details.
    pub state: String,
    /// The reason and the next step, in a sentence or two.
    pub next_step: String,
}

/// Why a service was not tested for a Google sign-in that was not given its scope (CON-105):
/// nothing was sent, and the test did not fail.
pub fn not_granted() -> String {
    tr!(
        "This Google account was not asked for access to this service, so nothing was sent. \
         Grant the service to the account to use it with this connection."
    )
}

/// The category named `name`, as the engine gives it on the wire.
pub fn category_of(name: &str) -> Option<Category> {
    [
        Category::Auth,
        Category::Permission,
        Category::NotFound,
        Category::Conflict,
        Category::Quota,
        Category::Network,
        Category::InvalidInput,
        Category::Unsupported,
        Category::Cancelled,
        Category::Internal,
    ]
    .into_iter()
    .find(|category| category.as_str() == name)
}

/// That the connection `name` names `account` though it never used a credential here: for an imported
/// one that is what its file claims, and FireCraft knows nothing of it (CON-101, SEC-065).
#[must_use]
pub fn claim(name: &str, account: &str) -> String {
    tr!(
        "{name} never used a credential on this device. It names {account}, which for an imported \
         connection is only what its file says.",
        name = name,
        account = account
    )
}

/// `names` for a sentence: as many as leave room for its other words, the first always, and how
/// many more there are.
#[must_use]
pub fn some_of(names: &[String]) -> String {
    first_of(names, names.len())
}

/// As [`some_of`], of `count` names of which `names` are the first: at least as many as could fit.
pub(super) fn first_of(names: &[String], count: usize) -> String {
    let mut length = 0_usize;
    let fitting = names
        .iter()
        .take_while(|name| {
            length = length.saturating_add(name.chars().count());
            length <= LISTED_CHARACTERS
        })
        .count()
        .max(1);
    let listed: Vec<&str> = names.iter().take(fitting).map(String::as_str).collect();
    let listed = listed.join(", ");
    match count.saturating_sub(fitting) {
        0 => listed,
        more => tr!(
            one: "{names} and {count} more",
            other: "{names} and {count} more",
            count = more,
            names = listed,
        ),
    }
}

/// The account that `view` used before, in a sentence, or that it only claims; `None` when it names
/// none.
#[must_use]
pub fn account_before(view: &ConnectionView) -> Option<String> {
    let account = view.principal.as_ref()?.shown.as_str();
    Some(if view.credential.is_none() && view.last_used.is_none() {
        claim(&view.name, account)
    } else {
        tr!("It used {account} before.", account = account)
    })
}

/// The state of `view` in words, or `None` when it is ready.
pub fn said(view: &ConnectionView) -> Option<Said> {
    Some(match &view.state {
        ConnectionState::Ready => return None,
        ConnectionState::NeedsAttention {
            category,
            code,
            next,
            ..
        } => Said {
            status: Status::Danger,
            state: tr!("Needs attention"),
            next_step: attention(view, category, code, *next),
        },
        ConnectionState::CredentialNeeded { reason } => Said {
            status: Status::Warning,
            state: tr!("Credential needed"),
            next_step: match reason {
                CredentialNeed::PasteToken => tr!(
                    "A pasted token is kept only while FireCraft runs. Paste the token again, \
                     from its menu."
                ),
                CredentialNeed::SessionEnded => tr!(
                    "Its credential was kept for the session only, and the session ended. Give \
                     it again with Replace credential, from its menu."
                ),
                // After an import, or when its credential cannot be read (LOC-041, LOC-015):
                // the action is the one its kind of credential is given with.
                CredentialNeed::Missing => match view.method {
                    MethodName::GoogleSignIn => tr!(
                        "Its Google sign-in is not on this device. Give it an account with Sign \
                         in, from its menu or its overview."
                    ),
                    MethodName::Gcloud => tr!(
                        "The Google Cloud CLI it runs is not confirmed on this device. Confirm \
                         the program's location, from its overview."
                    ),
                    _ => tr!(
                        "Its credential is not on this device. Give it with Replace credential, \
                         from its menu."
                    ),
                },
            },
        },
        ConnectionState::Unavailable { reason } => Said {
            status: Status::Info,
            state: tr!("Unavailable"),
            next_step: if *reason == wire!("method_not_available") {
                tr!(
                    "This version of FireCraft cannot use this kind of connection yet; a later \
                     version adds it. Its settings are kept."
                )
            } else if *reason == wire!("no_network") {
                tr!("This copy of FireCraft cannot reach the network, so it cannot use it.")
            } else if *reason == wire!("credential_of_another_kind") {
                tr!(
                    "Its saved credential is of another kind than the connection. Replace the \
                     credential, from its menu."
                )
            } else {
                tr!(
                    "This version cannot use it (reason {reason}).",
                    reason = *reason
                )
            },
        },
    })
}

/// Why the credential of `view` stopped working, in words, and the next step (CON-053): the one
/// the engine names in `next` where it names one for a key (CON-015), otherwise the step of its
/// kind of credential: supply the key again, sign in again, run the Google Cloud CLI's sign-in or
/// paste a new token. Its settings stay whatever the step.
fn attention(view: &ConnectionView, category: &str, code: &str, next: Option<&str>) -> String {
    let reason = if code == wire!("auth.token.credential_refused") {
        tr!("Google no longer accepts it: it was revoked, deleted or disabled")
    } else if code == wire!("auth.token.rejected_twice") {
        tr!("Google refused its token twice in a row")
    } else if code == wire!("auth.token.clock_or_key") {
        tr!("Google refused it: the key was deleted, or this computer's clock is wrong")
    } else if code == wire!("auth.token.clock_wrong") {
        tr!("this computer's clock is too far from Google's")
    } else if code == wire!("auth.gcloud.not_signed_in") {
        tr!("the Google Cloud CLI is not signed in")
    } else if code == wire!("auth.gcloud.no_token") {
        tr!("the Google Cloud CLI printed no token")
    } else if code == wire!("auth.gcloud.not_found") {
        tr!("the Google Cloud CLI is no longer where it was confirmed")
    } else if code == wire!("auth.gcloud.location_changed") {
        tr!("the Google Cloud CLI program changed since you confirmed it")
    } else if code == wire!("auth.gcloud.account_not_confirmed") {
        tr!("the account of the Google Cloud CLI's token could not be confirmed")
    } else if code == wire!("auth.gcloud.account_mismatch") {
        tr!("the Google Cloud CLI is signed in to another account")
    } else {
        let problem = category_of(category).map_or_else(
            || category.to_owned(),
            |category| view::category_name(category).to_lowercase(),
        );
        tr!("{problem}, code {code}", problem = problem, code = code)
    };
    if view.method == MethodName::ServiceAccountKey
        && let Some(step) = next.and_then(key_step)
    {
        return tr!(
            "Its credential stopped working ({reason}). Its settings are kept: {step}",
            reason = reason,
            step = step
        );
    }
    match view.method {
        MethodName::PastedToken => tr!(
            "Its token stopped working ({reason}). Paste a new token, from its menu.",
            reason = reason
        ),
        MethodName::GoogleSignIn => tr!(
            "Google ended or refused its sign-in ({reason}). Its settings are kept: sign in \
             again, from its menu or its overview.",
            reason = reason
        ),
        MethodName::Gcloud if code == wire!("auth.gcloud.location_changed") => tr!(
            "Its credential stopped working ({reason}). Its settings are kept: confirm the \
             program's location again, from its overview.",
            reason = reason
        ),
        MethodName::Gcloud if code == wire!("auth.gcloud.account_mismatch") => tr!(
            "Its credential stopped working ({reason}). Its settings are kept: its overview names \
             both accounts; sign the Google Cloud CLI in to the connection's account again.",
            reason = reason
        ),
        MethodName::Gcloud => tr!(
            "Its credential stopped working ({reason}). Its settings are kept: run the Google \
             Cloud CLI's sign-in, gcloud auth application-default login, in your own terminal, \
             then test it again.",
            reason = reason
        ),
        MethodName::ServiceAccountKey => tr!(
            "Its credential stopped working ({reason}). Its settings are kept: supply the key \
             again, or a new key of the service account, with Replace credential, from its menu.",
            reason = reason
        ),
        MethodName::Emulator => tr!(
            "It stopped working ({reason}). Its settings are kept: test it again once the \
             emulators run.",
            reason = reason
        ),
    }
}

/// The step the engine names for a refused key (CON-015, CON-053), in words; `None` for a step
/// this version does not know, whose connection then gets the step of its kind of credential.
/// Google answers a deleted key and a deleted service account alike (KC-263, KC-265), so the
/// step for that answer names both.
pub fn key_step(next: &str) -> Option<String> {
    Some(if next == wire!("set_clock") {
        tr!("set this computer's clock to the right time, with its time zone, then test it again.")
    } else if next == wire!("set_clock_or_replace_key") {
        tr!(
            "check this computer's clock and set it if it is wrong, then test it again; if the \
             clock is right, the key was deleted: replace it with a new key, with Replace \
             credential, from its menu."
        )
    } else if next == wire!("replace_key_or_account") {
        tr!(
            "the key, or its service account, was deleted. Replace the key with a new key of the \
             service account, or with a key of another service account if the account itself is \
             gone, with Replace credential, from its menu."
        )
    } else if next == wire!("enable_or_replace_key") {
        tr!(
            "enable the service account in the Google Cloud console, then test it again, or \
             replace the key with one of another service account, with Replace credential, from \
             its menu."
        )
    } else {
        return None;
    })
}

/// The times of a refusal the device's clock may have caused (CON-015), in words: this
/// computer's time when Google answered and, where its answer gave one that could be read,
/// Google's. Both go through the one date module, so that they follow the user's time zone and
/// clock (ARC-072). `None` without the device's time, which every such refusal carries.
pub fn clock_times(
    device: Option<UtcTime>,
    google: Option<UtcTime>,
    formatting: dates::Formatting<'_>,
) -> Option<String> {
    let device = dates::date_time(device?, formatting);
    Some(match google {
        Some(google) => tr!(
            "This computer's clock: {device}. Google's clock: {google}.",
            device = device,
            google = dates::date_time(google, formatting)
        ),
        None => tr!(
            "This computer's clock: {device}. Google's time could not be read from its answer.",
            device = device
        ),
    })
}

/// The times of `view`'s state, in words, when it needs attention for a refusal the device's
/// clock may have caused (CON-015).
pub fn state_clock_times(
    view: &ConnectionView,
    formatting: dates::Formatting<'_>,
) -> Option<String> {
    match &view.state {
        ConnectionState::NeedsAttention {
            device_time,
            google_time,
            ..
        } => clock_times(*device_time, *google_time, formatting),
        _ => None,
    }
}

/// Whether a request can be sent for `view` now: the engine refuses a test of a connection
/// that has no credential to use or that this build cannot use.
pub const fn usable(view: &ConnectionView) -> bool {
    matches!(
        view.state,
        ConnectionState::Ready | ConnectionState::NeedsAttention { .. }
    )
}

/// The accessible name of an entry (UX-120, UX-364): its name first, as shown, then the project
/// ID, the tag, the lock and the state.
pub fn accessible_name(view: &ConnectionView) -> String {
    let mut name = tr!(
        "{name}, project {project}, {tag}",
        name = view.name.as_str(),
        project = view.project_id.as_str(),
        tag = environment(view).name()
    );
    if view.read_only {
        name = tr!("{before}, read-only", before = name);
    }
    if super::emulators::not_encrypted(view) {
        name = tr!("{before}, not encrypted", before = name);
    }
    if let Some(said) = said(view) {
        name = tr!("{before}, {state}", before = name, state = said.state);
    }
    name
}

/// Whether changes are refused in a database of a connection: because they are refused everywhere
/// (SEC-050), or in this database alone (SEC-110).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    None,
    Database,
    Connection,
}

/// The lock of `view` and of its default database.
#[must_use]
pub fn lock(view: &ConnectionView) -> Lock {
    lock_in(view, &view.default_database)
}

/// The lock of `view` and of its database `database`.
#[must_use]
pub fn lock_in(view: &ConnectionView, database: &str) -> Lock {
    let marked = |one: &ResourceView| {
        one.read_only && one.kind == ResourceKindName::FirestoreDatabase && one.name == database
    };
    if view.read_only {
        Lock::Connection
    } else if view.resources.iter().any(marked) {
        Lock::Database
    } else {
        Lock::None
    }
}

/// The connections that one tab shows documents of, when there are several (UX-004). Whatever names
/// one connection says how many there are, and has the tone of the one that asks for most care.
pub struct Mixed<'a> {
    views: Vec<&'a ConnectionView>,
    /// How many there are, those among them that were not listed in this session.
    all: usize,
    /// How many of them cannot be read now (LOC-015).
    unread: usize,
    /// Every one of them is listed now.
    listed: bool,
}

impl<'a> Mixed<'a> {
    /// Those with these `ids`, each named once; none of fewer than two, or when nothing is known
    /// of any.
    #[must_use]
    pub fn of(ids: &[&str], connections: &'a Connections) -> Option<Self> {
        let views: Vec<_> = ids.iter().filter_map(|id| connections.known(id)).collect();
        let unread = ids.iter().filter(|id| connections.unread(id).is_some());
        (ids.len() > 1 && !views.is_empty()).then(|| Self {
            views,
            all: ids.len(),
            unread: unread.count(),
            listed: ids.iter().all(|id| connections.get(id).is_some()),
        })
    }

    /// That some of them cannot be read now; none when each can.
    #[must_use]
    pub fn unread(&self) -> Option<String> {
        Some(match self.unread {
            0 => return None,
            1 => tr!("one of them cannot be read"),
            count if count == self.all => tr!("none of them can be read"),
            _ => tr!("some of them cannot be read"),
        })
    }

    /// Whether nothing is known of one of them.
    #[must_use]
    pub const fn has_unknown(&self) -> bool {
        self.views.len() < self.all
    }

    #[must_use]
    pub fn views(&self) -> &[&'a ConnectionView] {
        &self.views
    }

    /// How many they are.
    #[must_use]
    pub fn count(&self) -> String {
        tr!(
            one: "{count} connection",
            other: "{count} connections",
            count = self.all
        )
    }

    /// The environment of the one that asks for most care, of those that are known.
    #[must_use]
    pub fn environment(&self) -> Environment {
        let has = |tag: &Environment| self.views.iter().any(|view| environment(view) == *tag);
        // They are listed from the one that asks for most.
        let mut all = Environment::ALL.into_iter();
        all.find(has).unwrap_or(Environment::Production)
    }

    /// How many they are, that environment, and whether some cannot be read.
    #[must_use]
    pub fn name(&self) -> String {
        let mut named = tr!(
            "{connections}, {tag} among them",
            connections = self.count(),
            tag = self.environment().name()
        );
        if let Some(unread) = self.unread() {
            named = tr!("{before} · {state}", before = named, state = unread);
        }
        if self.is_open() {
            tr!("{before} · not encrypted", before = named)
        } else {
            named
        }
    }

    /// Whether the traffic of one is not encrypted.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.views
            .iter()
            .any(|view| super::emulators::not_encrypted(view))
    }

    /// The lock that all of them have; none where one of them is not listed now, so that nothing is
    /// known of what may be changed.
    #[must_use]
    pub fn lock(&self) -> Option<Lock> {
        self.listed.then(|| {
            if self.views.iter().all(|view| view.read_only) {
                Lock::Connection
            } else {
                Lock::None
            }
        })
    }
}

/// What the switcher and the rail call a connection: its name and tag, and its lock.
pub fn short_name(view: &ConnectionView) -> String {
    guarded(
        tr!(
            "{name} · {tag}",
            name = view.name.as_str(),
            tag = environment(view).name()
        ),
        view,
    )
}

/// `named` with the lock of `view`, and the word that its traffic is not encrypted.
#[must_use]
pub fn guarded(named: String, view: &ConnectionView) -> String {
    guarded_in(named, view, &view.default_database)
}

/// As [`guarded`], where `database` is the one shown.
#[must_use]
pub fn guarded_in(named: String, view: &ConnectionView, database: &str) -> String {
    let named = match lock_in(view, database) {
        Lock::Connection => tr!("{before} · read-only", before = named),
        Lock::Database => tr!("{before} · database read-only", before = named),
        Lock::None => named,
    };
    // The persistent marker of CON-035 and SEC-022, wherever the connection is named.
    if super::emulators::not_encrypted(view) {
        tr!("{before} · not encrypted", before = named)
    } else {
        named
    }
}

/// Whether `view` matches the search `text` (UX-364, CON-061, SEC-128): in its name, project
/// ID, tag or account, as they are shown, whatever the case.
pub fn matches(view: &ConnectionView, text: &str) -> bool {
    let wanted = text.trim().to_lowercase();
    wanted.is_empty()
        || [
            view.name.clone(),
            view.project_id.clone(),
            environment(view).name(),
            principal(view),
        ]
        .iter()
        .any(|shown| shown.to_lowercase().contains(&wanted))
}

/// A state of its own for a list that holds only connections that cannot be used as they are
/// (CON-127): every one waits for a credential that was kept for the session only, or every one
/// needs attention. `None` otherwise, and for an empty list.
pub fn whole_list_state(listed: &[ConnectionView]) -> Option<Said> {
    if listed.is_empty() {
        return None;
    }
    let session_ended = |view: &ConnectionView| {
        matches!(
            view.state,
            ConnectionState::CredentialNeeded {
                reason: CredentialNeed::SessionEnded
            }
        )
    };
    if listed.iter().all(session_ended) {
        return Some(Said {
            status: Status::Warning,
            state: tr!("Every connection needs its credential again"),
            next_step: tr!(
                "Their credentials were kept for the session only, and it ended: nothing of them \
                 was saved on this device. Give each its credential again with Replace \
                 credential, from its menu; their settings are kept."
            ),
        });
    }
    let attention = |view: &ConnectionView| !matches!(view.state, ConnectionState::Ready);
    if listed.iter().all(attention) {
        return Some(Said {
            status: Status::Danger,
            state: tr!("No connection can be used as it is"),
            next_step: tr!(
                "Every connection needs attention or its credential. Each entry says why and \
                 what to do; open one to test it again."
            ),
        });
    }
    None
}

/// The switcher's list in sections by credential (CON-108), in the order of each section's first
/// connection: each credential's connections under its principal; every pasted-token connection
/// under "Pasted tokens", whatever its token (CON-029); every emulator connection under
/// "Emulators". Any other connection without a credential to share is a section of its own,
/// under its principal.
///
/// Two credentials of one principal, such as two keys of one service account or one Google
/// account signed in with two OAuth clients, would be two sections under the same heading: each
/// of them then adds what tells them apart, as `apart` says. `client_of` names the OAuth client
/// of a Google sign-in's connection, where it is known. A heading that is alone keeps the
/// principal alone.
pub fn by_credential(
    listed: &[&ConnectionView],
    client_of: impl Fn(&ConnectionView) -> Option<String>,
) -> Vec<(Option<String>, Vec<usize>)> {
    /// What puts connections in one section.
    #[derive(PartialEq, Eq)]
    enum Shared {
        Credential(String),
        PastedTokens,
        Emulators,
    }
    let mut sections: Vec<(Option<Shared>, String, Vec<usize>)> = Vec::new();
    for (index, view) in listed.iter().enumerate() {
        let shared = match view.method {
            MethodName::PastedToken => Some(Shared::PastedTokens),
            MethodName::Emulator => Some(Shared::Emulators),
            _ => view.credential.clone().map(Shared::Credential),
        };
        let found = shared.as_ref().and_then(|shared| {
            sections
                .iter_mut()
                .find(|(key, _, _)| key.as_ref() == Some(shared))
        });
        if let Some((_, _, members)) = found {
            members.push(index);
            continue;
        }
        let heading = match shared {
            Some(Shared::PastedTokens) => tr!("Pasted tokens"),
            Some(Shared::Emulators) => tr!("Emulators"),
            Some(Shared::Credential(_)) | None => principal(view),
        };
        sections.push((shared, heading, vec![index]));
    }
    // The credentials' sections, by the heading they would carry.
    let mut alike: Vec<(String, Vec<usize>)> = Vec::new();
    for (place, (shared, heading, _)) in sections.iter().enumerate() {
        if !matches!(shared, Some(Shared::Credential(_))) {
            continue;
        }
        match alike.iter_mut().find(|(named, _)| named == heading) {
            Some((_, places)) => places.push(place),
            None => alike.push((heading.clone(), vec![place])),
        }
    }
    let mut headings: Vec<String> = sections
        .iter()
        .map(|(_, heading, _)| heading.clone())
        .collect();
    for (principal, places) in alike.into_iter().filter(|(_, places)| places.len() > 1) {
        let first = |place: usize| {
            sections
                .get(place)
                .and_then(|(_, _, members)| members.first())
                .and_then(|index| listed.get(*index))
                .copied()
        };
        let views: Vec<Option<&ConnectionView>> =
            places.iter().map(|place| first(*place)).collect();
        for (place, words) in places.iter().zip(apart(&views, &client_of)) {
            if let Some(heading) = headings.get_mut(*place) {
                *heading = tr!(
                    "{principal} · {apart}",
                    principal = principal.as_str(),
                    apart = words
                );
            }
        }
    }
    sections
        .into_iter()
        .zip(headings)
        .map(|((_, _, members), heading)| (Some(heading), members))
        .collect()
}

/// What tells apart credentials of one principal, given by a connection of each (CON-108): for
/// a key, the end of its ID ("key …a1b2"); for a Google sign-in, its OAuth client's name. Where
/// one of them has no such words, or two have the same, each is numbered in the order of the
/// list instead ("key 1", "key 2"; "credential 1" for another kind), so that no two headings are
/// ever the same.
fn apart(
    views: &[Option<&ConnectionView>],
    client_of: &impl Fn(&ConnectionView) -> Option<String>,
) -> Vec<String> {
    let named: Vec<Option<String>> = views
        .iter()
        .map(|view| {
            let view = (*view)?;
            match view.method {
                MethodName::ServiceAccountKey => view
                    .key_ending
                    .as_deref()
                    .map(|ending| tr!("key …{ending}", ending = ending)),
                MethodName::GoogleSignIn => {
                    client_of(view).map(|client| tr!("client {client}", client = client.as_str()))
                }
                MethodName::Gcloud | MethodName::PastedToken | MethodName::Emulator => None,
            }
        })
        .collect();
    let distinct = named.iter().enumerate().all(|(at, words)| {
        words.as_ref().is_some_and(|words| {
            !named
                .iter()
                .take(at)
                .any(|before| before.as_ref() == Some(words))
        })
    });
    if distinct {
        return named.into_iter().flatten().collect();
    }
    views
        .iter()
        .enumerate()
        .map(|(at, view)| {
            let number = at.saturating_add(1);
            match view.map(|view| view.method) {
                Some(MethodName::ServiceAccountKey) => tr!("key {number}", number = number),
                _ => tr!("credential {number}", number = number),
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use firecraft_engine::connections::view::QuotaProject;

    /// A list of names leaves the words around it their place in what is drawn of a sentence: it
    /// ends with how many more there are, and its first name is always whole (SEC-128).
    #[test]
    fn a_list_of_names_for_a_sentence_is_bounded_and_says_how_many_more_there_are() {
        firecraft_testkit::covers!("SEC-128");
        let short = |count: usize| vec!["Shop".to_owned(); count];
        assert_eq!(some_of(&[]), "");
        assert_eq!(some_of(&short(3)), "Shop, Shop, Shop");
        let longest = format!("{}…", "n".repeat(200));
        let long = |count: usize| vec![longest.clone(); count];
        assert_eq!(some_of(&long(1)), longest);
        assert_eq!(some_of(&long(2)), format!("{longest} and 1 more"));
        for many in [some_of(&long(1_000)), some_of(&short(1_000))] {
            assert!(many.chars().count() < 700, "{many}");
            assert!(many.ends_with(" more"), "{many}");
        }
    }

    /// A key connection that needs attention for `code`, with the step `next`.
    pub(crate) fn refused(code: &'static str, next: Option<&'static str>) -> ConnectionView {
        ConnectionView {
            id: "c1".to_owned(),
            name: "Alpha".to_owned(),
            project_id: "demo-project".to_owned(),
            method: MethodName::ServiceAccountKey,
            environment: Tag::Development,
            read_only: false,
            read_only_by: None,
            principal: None,
            principal_label: None,
            credential: None,
            key_ending: None,
            quota_project: QuotaProject::ConnectionProject,
            group: None,
            position: 0,
            colour: None,
            notes: String::new(),
            default_database: String::new(),
            request_concurrency: 1,
            automatic_counts: false,
            state: ConnectionState::NeedsAttention {
                category: "auth",
                code,
                next,
                device_time: None,
                google_time: None,
            },
            project_gone: false,
            last_test: None,
            gcloud: None,
            emulators: Vec::new(),
            added: None,
            last_used: None,
            project_number: None,
            resources: Vec::new(),
            resource_set: Vec::new(),
        }
    }

    fn step_of(view: &ConnectionView) -> String {
        said(view).map(|said| said.next_step).unwrap_or_default()
    }

    #[test]
    fn a_clock_too_far_from_googles_says_to_set_the_clock() {
        firecraft_testkit::covers!("CON-015", "CON-053");
        let step = step_of(&refused("auth.token.clock_wrong", Some("set_clock")));
        assert!(
            step.contains("this computer's clock is too far from Google's"),
            "{step}"
        );
        assert!(
            step.contains("set this computer's clock to the right time"),
            "{step}"
        );
        assert!(!step.contains("Replace credential"), "{step}");
    }

    #[test]
    fn a_step_this_version_does_not_know_gives_the_step_of_the_kind_of_credential() {
        firecraft_testkit::covers!("CON-053");
        let step = step_of(&refused(
            "auth.token.credential_refused",
            Some("unknown_step"),
        ));
        assert!(
            step.contains("supply the key again, or a new key of the service account"),
            "{step}"
        );
        let step = step_of(&refused("auth.token.credential_refused", None));
        assert!(
            step.contains("supply the key again, or a new key of the service account"),
            "{step}"
        );
    }

    /// A connection signed in as `method`, with `credential` to share and `label` typed for its
    /// principal.
    fn of(
        name: &str,
        method: MethodName,
        credential: Option<&str>,
        label: Option<&str>,
    ) -> ConnectionView {
        ConnectionView {
            name: name.to_owned(),
            method,
            credential: credential.map(str::to_owned),
            principal_label: label.map(str::to_owned),
            state: ConnectionState::Ready,
            ..refused("auth.token.credential_refused", None)
        }
    }

    #[test]
    fn a_pasted_tokens_principal_is_unknown_or_the_label_said_as_not_checked() {
        firecraft_testkit::covers!("CON-029");
        let unknown = of("Gamma", MethodName::PastedToken, None, None);
        assert_eq!(principal(&unknown), "Unknown (pasted token)");
        let labelled = of("Gamma", MethodName::PastedToken, None, Some("Ops laptop"));
        assert_eq!(
            principal(&labelled),
            "Pasted token, not checked: Ops laptop"
        );
        // What it says of a long label stands before it, where no row cuts it off (SEC-128).
        let long = of(
            "Gamma",
            MethodName::PastedToken,
            None,
            Some(&"n".repeat(200)),
        );
        assert!(principal(&long).starts_with("Pasted token, not checked: "));
        // A label typed for another kind is not shown as its principal (CON-101).
        let key = of(
            "Alpha",
            MethodName::ServiceAccountKey,
            None,
            Some("Ops laptop"),
        );
        assert_eq!(principal(&key), "Account not known");
        assert_eq!(
            principal(&of("Local", MethodName::Emulator, None, None)),
            "Emulator"
        );
    }

    #[test]
    fn by_credential_puts_pasted_tokens_and_emulators_each_in_one_section() {
        firecraft_testkit::covers!("CON-108", "CON-029");
        let views = [
            of("Gamma", MethodName::PastedToken, Some("pasted-1"), None),
            of("Alpha", MethodName::ServiceAccountKey, Some("key-1"), None),
            of("Local", MethodName::Emulator, None, None),
            of(
                "Delta",
                MethodName::PastedToken,
                Some("pasted-2"),
                Some("Ops"),
            ),
            of("Beta", MethodName::ServiceAccountKey, Some("key-1"), None),
            // No token given in this run: still with the pasted tokens.
            of("Epsilon", MethodName::PastedToken, None, None),
            of("Other local", MethodName::Emulator, None, None),
            // A key connection whose key is not on this device has none to share.
            of("Zeta", MethodName::ServiceAccountKey, None, None),
            of("Eta", MethodName::ServiceAccountKey, None, None),
        ];
        let listed: Vec<&ConnectionView> = views.iter().collect();
        let sections = super::by_credential(&listed, |_| None);
        assert_eq!(
            sections,
            [
                (Some("Pasted tokens".to_owned()), vec![0, 3, 5]),
                (Some("Account not known".to_owned()), vec![1, 4]),
                (Some("Emulators".to_owned()), vec![2, 6]),
                (Some("Account not known".to_owned()), vec![7]),
                (Some("Account not known".to_owned()), vec![8]),
            ]
        );
    }

    /// A key connection `name` of the service account `account`, using the key `credential`
    /// whose ID ends in `ending`.
    fn key_of(name: &str, account: &str, credential: &str, ending: Option<&str>) -> ConnectionView {
        ConnectionView {
            principal: Some(firecraft_engine::connections::view::Shown::of(account)),
            key_ending: ending.map(str::to_owned),
            ..of(name, MethodName::ServiceAccountKey, Some(credential), None)
        }
    }

    const ACCOUNT: &str = "fc-test@demo-project.iam.gserviceaccount.com";
    const OTHER: &str = "other@demo-project.iam.gserviceaccount.com";

    #[test]
    fn two_keys_of_one_service_account_are_told_apart_by_the_end_of_their_ids() {
        firecraft_testkit::covers!("CON-108");
        let views = [
            key_of("Alpha", ACCOUNT, "key-1", Some("a1b2")),
            key_of("Beta", ACCOUNT, "key-2", Some("c3d4")),
            key_of("Gamma", ACCOUNT, "key-1", Some("a1b2")),
        ];
        let listed: Vec<&ConnectionView> = views.iter().collect();
        assert_eq!(
            super::by_credential(&listed, |_| None),
            [
                (Some(format!("{ACCOUNT} · key …a1b2")), vec![0, 2]),
                (Some(format!("{ACCOUNT} · key …c3d4")), vec![1]),
            ]
        );
    }

    #[test]
    fn of_three_sections_only_the_two_that_share_a_principal_are_told_apart() {
        firecraft_testkit::covers!("CON-108");
        let views = [
            key_of("Alpha", ACCOUNT, "key-1", Some("a1b2")),
            key_of("Beta", OTHER, "key-2", Some("e5f6")),
            key_of("Gamma", ACCOUNT, "key-3", Some("c3d4")),
        ];
        let listed: Vec<&ConnectionView> = views.iter().collect();
        assert_eq!(
            super::by_credential(&listed, |_| None),
            [
                (Some(format!("{ACCOUNT} · key …a1b2")), vec![0]),
                (Some(OTHER.to_owned()), vec![1]),
                (Some(format!("{ACCOUNT} · key …c3d4")), vec![2]),
            ]
        );
        // A key whose ID is not known, or two IDs that end alike: numbered in the list's order.
        let unknown = [
            key_of("Alpha", ACCOUNT, "key-1", Some("a1b2")),
            key_of("Gamma", ACCOUNT, "key-3", None),
        ];
        let listed: Vec<&ConnectionView> = unknown.iter().collect();
        assert_eq!(
            super::by_credential(&listed, |_| None),
            [
                (Some(format!("{ACCOUNT} · key 1")), vec![0]),
                (Some(format!("{ACCOUNT} · key 2")), vec![1]),
            ]
        );
        let alike = [
            key_of("Alpha", ACCOUNT, "key-1", Some("a1b2")),
            key_of("Gamma", ACCOUNT, "key-3", Some("a1b2")),
        ];
        let listed: Vec<&ConnectionView> = alike.iter().collect();
        let headings: Vec<Option<String>> = super::by_credential(&listed, |_| None)
            .into_iter()
            .map(|(heading, _)| heading)
            .collect();
        assert_eq!(
            headings,
            [
                Some(format!("{ACCOUNT} · key 1")),
                Some(format!("{ACCOUNT} · key 2"))
            ]
        );
    }

    #[test]
    fn a_principal_with_one_credential_keeps_its_heading_alone() {
        firecraft_testkit::covers!("CON-108");
        let views = [
            key_of("Alpha", ACCOUNT, "key-1", Some("a1b2")),
            key_of("Beta", ACCOUNT, "key-1", Some("a1b2")),
            key_of("Gamma", OTHER, "key-2", Some("c3d4")),
        ];
        let listed: Vec<&ConnectionView> = views.iter().collect();
        assert_eq!(
            super::by_credential(&listed, |_| None),
            [
                (Some(ACCOUNT.to_owned()), vec![0, 1]),
                (Some(OTHER.to_owned()), vec![2]),
            ]
        );
    }

    #[test]
    fn one_google_account_signed_in_with_two_clients_is_told_apart_by_the_clients() {
        firecraft_testkit::covers!("CON-108");
        let address = "someone@example.com";
        let sign_in = |name: &str, credential: &str| ConnectionView {
            principal: Some(firecraft_engine::connections::view::Shown::of(address)),
            ..of(name, MethodName::GoogleSignIn, Some(credential), None)
        };
        let views = [sign_in("Alpha", "sign-in-1"), sign_in("Beta", "sign-in-2")];
        let listed: Vec<&ConnectionView> = views.iter().collect();
        let client_of = |view: &ConnectionView| match view.credential.as_deref() {
            Some("sign-in-1") => Some(String::from("Work laptop")),
            Some("sign-in-2") => Some(String::from("Team client")),
            _ => None,
        };
        assert_eq!(
            super::by_credential(&listed, client_of),
            [
                (Some(format!("{address} · client Work laptop")), vec![0]),
                (Some(format!("{address} · client Team client")), vec![1]),
            ]
        );
        // Clients not known yet: numbered.
        assert_eq!(
            super::by_credential(&listed, |_| None),
            [
                (Some(format!("{address} · credential 1")), vec![0]),
                (Some(format!("{address} · credential 2")), vec![1]),
            ]
        );
    }

    #[test]
    fn one_that_cannot_be_read_is_known_until_a_whole_list_leaves_it_out() {
        firecraft_testkit::covers!("LOC-015");
        let ready = |connections: &[ConnectionView], unreadable| {
            Some(Load::Ready(super::Listed {
                connections: connections.to_vec(),
                unreadable,
                ..super::Listed::default()
            }))
        };
        let mut one = of("Alpha", MethodName::Emulator, None, None);
        let mut listed = super::Connections::default();
        listed.replace(ready(std::slice::from_ref(&one), 0));
        assert_eq!(listed.unread("c1"), None);
        // The store closes, opens again, and the list cannot be read, or that one alone.
        listed.replace(None);
        assert_eq!(listed.unread("c1"), None);
        listed.replace(Some(Load::Loading));
        listed.lose(true);
        assert!(listed.get("c1").is_none() && listed.unread("c1").is_some());
        listed.replace(ready(&[], 1));
        assert!(listed.unread("c1").is_some());
        assert_eq!(listed.known("c1").unwrap().name, "Alpha");
        // Read again it is as it is now, also when it is lost once more.
        one.name = String::from("Beta");
        listed.replace(ready(&[one], 0));
        assert_eq!(listed.known("c1").unwrap().name, "Beta");
        listed.lose(false);
        assert_eq!(listed.known("c1").unwrap().name, "Beta");
        listed.replace(ready(&[], 0));
        assert!(listed.known("c1").is_none());
    }

    /// An open question about a removal is asked anew for what it shows or counts, and for nothing
    /// else.
    #[test]
    fn a_question_about_a_removal_says_nothing_of_connections_it_does_not_concern() {
        use crate::app::confirming::{Asked, Said};
        firecraft_testkit::covers!("CON-054", "CON-109", "CON-106", "SEC-076");
        let key = MethodName::ServiceAccountKey;
        let list = [
            ("shop", key, Some("k1")),
            ("copy", key, Some("k1")),
            ("other", key, Some("k2")),
            ("local", MethodName::Emulator, None),
            ("signed", MethodName::GoogleSignIn, Some("a1")),
            ("pasted", MethodName::PastedToken, None),
            ("pasted too", MethodName::PastedToken, None),
        ]
        .map(|(id, method, credential)| ConnectionView {
            id: id.to_owned(),
            environment: Tag::Development,
            ..of(id, method, credential, None)
        });
        let view = |id: &str| list.iter().find(|view| view.id == id);
        let removal = |id| Asked {
            removal: view(id),
            ..Asked::default()
        };
        let credential = |id| Asked {
            credential: view(id),
            ..Asked::default()
        };
        let account = Asked {
            account: Some("a1"),
            ..Asked::default()
        };
        // Each question, whose tag and name matter to it, and whose credential.
        for (asked, shows, counts) in [
            (removal("shop"), vec!["shop"], vec!["shop", "copy", "other"]),
            (removal("local"), vec!["local"], vec!["local"]),
            (
                credential("shop"),
                vec!["shop", "copy"],
                vec!["shop", "copy", "other"],
            ),
            (
                credential("pasted"),
                vec!["pasted", "pasted too"],
                vec!["pasted", "pasted too"],
            ),
            (account, vec!["signed"], vec!["signed"]),
        ] {
            let before = Said::of(asked, &list, false);
            assert!(before.is_other(&Said::of(asked, &list, true)));
            for at in 0..list.len() {
                let id = list[at].id.as_str();
                let with = |change: fn(&mut ConnectionView)| {
                    let mut now = list.clone();
                    change(&mut now[at]);
                    before.is_other(&Said::of(asked, &now, false))
                };
                let is_shown = shows.contains(&id);
                assert_eq!(
                    with(|it| it.environment = Tag::Production),
                    is_shown,
                    "{id}"
                );
                assert_eq!(with(|it| it.name.push('2')), is_shown, "{id}");
                let is_counted = counts.contains(&id);
                assert_eq!(
                    with(|it| it.credential = Some("k9".to_owned())),
                    is_counted,
                    "{id}"
                );
            }
            // Another question is no change of this one.
            assert!(!before.is_other(&Said::of(removal("other"), &list, false)));
        }
    }

    #[test]
    fn one_that_was_removed_is_not_known_though_another_cannot_be_read() {
        firecraft_testkit::covers!("LOC-015", "CON-136");
        let one = of("Alpha", MethodName::Emulator, None, None);
        let ids = |id: &str| std::collections::BTreeSet::from([id.to_owned()]);
        let ready = |connections: &[ConnectionView], unreadable| {
            Some(Load::Ready(super::Listed {
                connections: connections.to_vec(),
                unreadable,
                ..super::Listed::default()
            }))
        };
        let none = std::collections::BTreeSet::new();
        // The removal is told while it is still listed, and the new listing comes after it.
        let mut listed = super::Connections::default();
        listed.replace(ready(std::slice::from_ref(&one), 0));
        listed.note_removed(&none, &ids("c1"));
        listed.replace(ready(&[], 1));
        assert!(listed.known("c1").is_none());
        assert!(listed.is_removed("c1") && listed.unread("c1").is_none());
        let why = listed.view("c1").unwrap_err();
        assert_eq!(why, "The connection is not saved any more.");
        // Or it could not be read before, and is told to be removed then.
        let mut listed = super::Connections::default();
        listed.replace(ready(std::slice::from_ref(&one), 0));
        listed.replace(ready(&[], 1));
        assert!(!listed.is_removed("c1") && listed.known("c1").is_some());
        listed.note_removed(&none, &ids("c1"));
        assert!(listed.is_removed("c1") && listed.known("c1").is_none());
        // One that is saved again under the same ID is one that may be lost again.
        listed.note_removed(&ids("c1"), &none);
        listed.replace(ready(&[one], 1));
        listed.replace(ready(&[], 1));
        assert!(listed.unread("c1").is_some() && listed.known("c1").is_some());
    }

    #[test]
    fn one_that_was_removed_and_saved_again_at_once_is_there() {
        firecraft_testkit::covers!("LOC-015");
        let one = of("Alpha", MethodName::Emulator, None, None);
        let went = std::collections::BTreeSet::from(["c1".to_owned()]);
        let mut listed = super::Connections::default();
        listed.note_removed(&went, &went);
        // A listing from before that tells nothing, and the one after it does.
        listed.stale = true;
        listed.note_listed(std::slice::from_ref(&one));
        assert!(listed.is_removed("c1"));
        listed.stale = false;
        listed.note_listed(std::slice::from_ref(&one));
        listed.give(super::Listed {
            connections: vec![one],
            ..super::Listed::default()
        });
        listed.lose_one("c1");
        assert!(!listed.is_removed("c1"));
        assert!(listed.unread("c1").is_some() && listed.known("c1").is_some());
    }
}
