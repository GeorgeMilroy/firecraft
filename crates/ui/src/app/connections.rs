//! The saved connections as the interface knows them (UX-360): read with `connections.list`
//! when the store opens and whenever the engine says that one appeared, changed or went, or
//! that the whole set was read again.
//!
//! Nothing here waits (ARC-040): a listing is asked for and taken in when it has ended, in a
//! later frame. While a new listing is on its way the last one stays shown, so that a change
//! does not make the list blink. While the store is not open there is no list at all: Home then
//! shows the store's state, never an empty list.

use firecraft_engine::commands::connections::{List, ListOutput, ListParams};
use firecraft_engine::connections::view::{
    ConnectionState, ConnectionView, CredentialNeed, MethodName, Tag,
};
use firecraft_engine::{Changes, Invocation, Invoker, STORE_UNAVAILABLE, StoreState};
use firecraft_i18n::tr;
use firecraft_model::Category;

use super::kept::ended;
use super::view::{self, Load};
use crate::components::chip::{Environment, Status};
use crate::wire;

/// The saved connections, and the listing on its way.
#[derive(Default)]
pub(crate) struct Connections {
    /// The last listing; `None` while the store is not open.
    load: Option<Load<Listed>>,
    reading: Option<Invocation<ListOutput>>,
    /// The listing must be asked for again.
    stale: bool,
}

/// What a listing gave.
#[derive(Clone, Debug, Default)]
pub(crate) struct Listed {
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
    pub(crate) fn follow(
        &mut self,
        engine: &Invoker,
        state: &StoreState,
        changes: &Changes,
        previous: &StoreState,
    ) {
        if !state.is_open() {
            self.load = None;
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
                    self.load = Some(Load::Ready(Listed {
                        connections: output.connections,
                        unreadable: output.unreadable,
                        found: output.found_emulators,
                    }));
                }
                // The store closed meanwhile: its state says why, and the next opening reads
                // again.
                Err(error) if error.code() == STORE_UNAVAILABLE => self.stale = true,
                Err(error) => {
                    self.load = Some(Load::Failed(view::report(
                        &error,
                        &tr!("Your saved connections could not be read."),
                    )));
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

    /// The listing, or `None` while the store is not open.
    pub(crate) const fn load(&self) -> Option<&Load<Listed>> {
        self.load.as_ref()
    }

    /// The saved connections, once listed.
    pub(crate) fn listed(&self) -> &[ConnectionView] {
        match &self.load {
            Some(Load::Ready(listed)) => &listed.connections,
            _ => &[],
        }
    }

    /// The emulators discovery found, once listed (CON-030).
    pub(crate) fn found(&self) -> &[firecraft_engine::connections::emulators::FoundView] {
        match &self.load {
            Some(Load::Ready(listed)) => &listed.found,
            _ => &[],
        }
    }

    /// The saved connection `id`, once listed.
    pub(crate) fn get(&self, id: &str) -> Option<&ConnectionView> {
        self.listed().iter().find(|view| view.id == id)
    }
}

/// The connections of `listed` in the user's groups and order (CON-061): each group where its
/// first connection is in the order, with its connections in their order; a connection in no
/// group is a section of its own, without a heading.
pub(crate) fn sections(listed: &[&ConnectionView]) -> Vec<(Option<String>, Vec<usize>)> {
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
pub(crate) const fn environment(view: &ConnectionView) -> Environment {
    match view.environment {
        Tag::Production => Environment::Production,
        Tag::Staging => Environment::Staging,
        Tag::Development => Environment::Development,
        Tag::Local => Environment::Local,
    }
}

/// Who the connection acts as (UX-360): the principal of its credential, cleaned as the engine
/// gives it (SEC-128), the label typed for a pasted token, or that it is not known.
pub(crate) fn principal(view: &ConnectionView) -> String {
    if let Some(principal) = &view.principal {
        return principal.shown.clone();
    }
    match (view.method, &view.principal_label) {
        (MethodName::Emulator, _) => tr!("Emulator"),
        (MethodName::PastedToken, Some(label)) => {
            tr!("{label}, as you named it", label = label.as_str())
        }
        _ => tr!("Account not known"),
    }
}

/// What a state that is not ready says (UX-360, CON-053, CON-127): how serious it is, what it
/// is, and the next step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Said {
    pub status: Status,
    /// The state in a few words, as the entry shows it after the connection's details.
    pub state: String,
    /// The reason and the next step, in a sentence or two.
    pub next_step: String,
}

/// Why a service was not tested for a Google sign-in that was not given its scope (CON-105):
/// nothing was sent, and the test did not fail.
pub(crate) fn not_granted() -> String {
    tr!(
        "This Google account was not asked for access to this service, so nothing was sent. \
         Grant the service to the account to use it with this connection."
    )
}

/// The category named `name`, as the engine gives it on the wire.
pub(crate) fn category_of(name: &str) -> Option<Category> {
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

/// The state of `view` in words, or `None` when it is ready.
pub(crate) fn said(view: &ConnectionView) -> Option<Said> {
    let pasted = view.method == MethodName::PastedToken;
    Some(match &view.state {
        ConnectionState::Ready => return None,
        ConnectionState::NeedsAttention { category, .. } => {
            let problem = category_of(category).map_or_else(
                || (*category).to_owned(),
                |category| view::category_name(category).to_lowercase(),
            );
            Said {
                status: Status::Danger,
                state: tr!("Needs attention"),
                next_step: if pasted {
                    tr!(
                        "Its token stopped working ({problem}). Paste a new token, from its menu.",
                        problem = problem
                    )
                } else if view.method == MethodName::GoogleSignIn {
                    tr!(
                        "Google ended or refused its sign-in ({problem}). Its settings are kept: \
                         sign in again, from its menu or its overview.",
                        problem = problem
                    )
                } else {
                    tr!(
                        "Its credential stopped working ({problem}). Test it again once it is \
                         mended, or replace the credential, from its menu.",
                        problem = problem
                    )
                },
            }
        }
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
                CredentialNeed::Missing => tr!(
                    "Its credential is not on this device. Give it with Replace credential, \
                     from its menu."
                ),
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

/// Whether a request can be sent for `view` now: the engine refuses a test of a connection
/// that has no credential to use or that this build cannot use.
pub(crate) const fn usable(view: &ConnectionView) -> bool {
    matches!(
        view.state,
        ConnectionState::Ready | ConnectionState::NeedsAttention { .. }
    )
}

/// The accessible name of an entry (UX-120, UX-364): its name first, as shown, then the project
/// ID, the tag, the lock and the state.
pub(crate) fn accessible_name(view: &ConnectionView) -> String {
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

/// What the switcher and the rail call a connection: its name and tag, and its lock.
pub(crate) fn short_name(view: &ConnectionView) -> String {
    let named = tr!(
        "{name} · {tag}",
        name = view.name.as_str(),
        tag = environment(view).name()
    );
    let named = if view.read_only {
        tr!("{before} · read-only", before = named)
    } else {
        named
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
pub(crate) fn matches(view: &ConnectionView, text: &str) -> bool {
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
pub(crate) fn whole_list_state(listed: &[ConnectionView]) -> Option<Said> {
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
