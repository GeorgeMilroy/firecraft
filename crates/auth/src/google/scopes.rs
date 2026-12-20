//! The services the user chooses when signing in, the scopes asked for, and those Google granted
//! (CON-105, CON-135, SEC-008, KC-174, KC-390).
//!
//! A Google sign-in asks, in one grant for the account, for `openid` and `email` (who signed in,
//! CON-131) and for the scope of each service the user chose, from the scope table of section 4
//! of spec 005 ([`crate::scopes::SCOPE_TABLE`]). The scope that lists the account's projects is
//! always among them. In M1 the services need `firebase.readonly`, `datastore` and `firebase`;
//! Cloud Storage objects and Realtime Database data are not offered.
//!
//! Google's page lets the user refuse any scope (KC-390), so what was granted is read from the
//! `scope` member of the token answer, never assumed from what was asked, and never from the
//! `scope` of the redirect's query (SEC-127).

use std::collections::BTreeSet;

use crate::scopes::{Access, ScopeNeed, scopes_for};

/// `openid`: the ID token of the answer names the account's `sub` (KC-375).
pub const OPENID: &str = "openid";
/// `email`: the ID token names the account's address (KC-375).
pub const EMAIL: &str = "email";
/// The full form Google may write `email` in when it lists the scopes granted (KC-366).
pub const USERINFO_EMAIL: &str = crate::scopes::USERINFO_EMAIL;

/// A service a Google sign-in can be granted, as M1 offers them: those whose probe (CON-002) or
/// screen exists at the release (CON-105).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SignInService {
    /// The listing of the account's Firebase projects and `projects.get`: always asked for.
    Projects,
    /// Cloud Firestore: databases and data.
    Firestore,
    /// Authentication: `accounts:batchGet` and `accounts:query`.
    Authentication,
    /// Realtime Database: the instance listing.
    RealtimeDatabaseInstances,
    /// Cloud Storage: the buckets linked to Firebase.
    StorageBuckets,
}

impl SignInService {
    /// Every service M1 offers, in the order of the scope table.
    pub const ALL: [Self; 5] = [
        Self::Projects,
        Self::Firestore,
        Self::Authentication,
        Self::RealtimeDatabaseInstances,
        Self::StorageBuckets,
    ];

    /// The row of the scope table the service is.
    #[must_use]
    pub const fn need(self) -> ScopeNeed {
        match self {
            Self::Projects => ScopeNeed::FirebaseProjects,
            Self::Firestore => ScopeNeed::Firestore,
            Self::Authentication => ScopeNeed::Authentication,
            Self::RealtimeDatabaseInstances => ScopeNeed::RealtimeDatabaseInstances,
            Self::StorageBuckets => ScopeNeed::StorageBuckets,
        }
    }

    /// The scopes the service needs, as the scope table lists them. A Google sign-in's grant
    /// belongs to the account, so read-only connections are enforced by the engine (SEC-008):
    /// the table's scopes for a connection that may write are asked for.
    #[must_use]
    pub fn scopes(self) -> &'static [&'static str] {
        scopes_for(self.need(), Access::ReadWrite).scopes()
    }
}

/// The services the user chose: never without [`SignInService::Projects`] (CON-105).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServiceSelection(BTreeSet<SignInService>);

impl ServiceSelection {
    /// The listing of projects alone.
    #[must_use]
    pub fn projects_only() -> Self {
        Self(BTreeSet::from([SignInService::Projects]))
    }

    /// `services` and the listing of projects.
    #[must_use]
    pub fn of(services: &[SignInService]) -> Self {
        let mut chosen = Self::projects_only();
        chosen.0.extend(services.iter().copied());
        chosen
    }

    /// What is selected when the list opens for a new sign-in: the listing of projects, and each
    /// service whose screen exists at this release (CON-105). A service that only the connection
    /// test uses starts unselected. In M1 no service has a screen, so this is the listing alone.
    #[must_use]
    pub fn starting(with_a_screen: &[SignInService]) -> Self {
        Self::of(with_a_screen)
    }

    /// What is selected when the list opens for **Sign in again** or **Grant access**: the
    /// services the credential's scopes cover (CON-135, CON-105).
    #[must_use]
    pub fn of_credential(granted: &GrantedScopes) -> Self {
        let covered: Vec<SignInService> = SignInService::ALL
            .into_iter()
            .filter(|service| granted.covers(*service))
            .collect();
        Self::of(&covered)
    }

    /// Adds `service`.
    pub fn select(&mut self, service: SignInService) {
        self.0.insert(service);
    }

    /// Removes `service`, unless it is the listing of projects, which is always asked for.
    pub fn deselect(&mut self, service: SignInService) {
        if service != SignInService::Projects {
            self.0.remove(&service);
        }
    }

    /// Whether `service` is selected.
    #[must_use]
    pub fn contains(&self, service: SignInService) -> bool {
        self.0.contains(&service)
    }

    /// The selected services, in the order of the scope table.
    pub fn services(&self) -> impl Iterator<Item = SignInService> + '_ {
        self.0.iter().copied()
    }

    /// The scopes a sign-in asks for: `openid`, `email`, and each scope of the selected services
    /// once, in the order of the scope table.
    #[must_use]
    pub fn requested(&self) -> RequestedScopes {
        let mut scopes = vec![OPENID.to_owned(), EMAIL.to_owned()];
        for service in self.services() {
            for scope in service.scopes() {
                if !scopes.iter().any(|known| known == scope) {
                    scopes.push((*scope).to_owned());
                }
            }
        }
        RequestedScopes(scopes)
    }
}

/// The scopes one sign-in asks for, in the order they are sent.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RequestedScopes(Vec<String>);

impl RequestedScopes {
    /// The scopes.
    #[must_use]
    pub fn as_list(&self) -> &[String] {
        &self.0
    }
}

/// Whether `scope` is one FireCraft ever asks a Google sign-in for.
fn is_known(scope: &str) -> bool {
    scope == OPENID
        || scope == EMAIL
        || scope == USERINFO_EMAIL
        || SignInService::ALL
            .iter()
            .any(|service| service.scopes().contains(&scope))
}

/// The scopes Google granted, as the `scope` member of a token answer lists them (KC-366,
/// KC-390). The engine keeps them with the credential (CON-135).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct GrantedScopes(BTreeSet<String>);

impl GrantedScopes {
    /// The longest scope kept, in bytes: Google's scopes are URLs of a few dozen bytes.
    const MAX_SCOPE_BYTES: usize = 256;

    /// Reads the `scope` member of a token answer: scopes separated by spaces. A scope that is
    /// not printable ASCII, or longer than 256 bytes, is not one Google writes and is left out.
    /// A missing member is read as nothing granted: a scope is never assumed (CON-105).
    #[must_use]
    pub fn from_answer(scope: Option<&str>) -> Self {
        Self(
            scope
                .unwrap_or_default()
                .split(' ')
                .filter(|scope| {
                    !scope.is_empty()
                        && scope.len() <= Self::MAX_SCOPE_BYTES
                        && scope.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
                })
                .map(str::to_owned)
                .collect(),
        )
    }

    /// The scopes as the store keeps them, in order.
    pub fn scopes(&self) -> impl Iterator<Item = &str> + '_ {
        self.0.iter().map(String::as_str)
    }

    /// Scopes as the store gives them back.
    #[must_use]
    pub fn from_stored<'a>(scopes: impl IntoIterator<Item = &'a str>) -> Self {
        Self::from_answer(Some(&scopes.into_iter().collect::<Vec<_>>().join(" ")))
    }

    /// Whether `scope` was granted.
    #[must_use]
    pub fn has(&self, scope: &str) -> bool {
        self.0.contains(scope)
    }

    /// Whether every scope `service` needs was granted.
    #[must_use]
    pub fn covers(&self, service: SignInService) -> bool {
        service.scopes().iter().all(|scope| self.has(scope))
    }

    /// Whether the account's projects can be listed: `firebase.readonly` was granted. When it
    /// was not, the projects are not listed, and FireCraft offers to type a project ID or to
    /// grant the scope (CON-105).
    #[must_use]
    pub fn lists_projects(&self) -> bool {
        self.covers(SignInService::Projects)
    }

    /// For each service M1 offers, whether its scope was granted: a service whose scope is
    /// missing shows "not granted" on its connections and in the connection test (CON-105).
    #[must_use]
    pub fn by_service(&self) -> Vec<(SignInService, bool)> {
        SignInService::ALL
            .into_iter()
            .map(|service| (service, self.covers(service)))
            .collect()
    }

    /// Whether every scope of `other` is granted here too.
    #[must_use]
    pub fn includes(&self, other: &Self) -> bool {
        other.0.is_subset(&self.0)
    }

    /// The scopes to ask for to grant `service` too: Google adds no scope to the grant of a
    /// desktop app (KC-174), so every scope already granted is asked for again together with the
    /// new ones, with `openid` and `email` (CON-105). Only scopes FireCraft itself asks for are
    /// asked again: a scope in the grant that FireCraft never asks for is not passed on.
    #[must_use]
    pub fn grant_one_more(&self, service: SignInService) -> RequestedScopes {
        let mut scopes = vec![OPENID.to_owned(), EMAIL.to_owned()];
        let granted =
            self.0.iter().map(String::as_str).filter(|scope| {
                is_known(scope) && !matches!(*scope, OPENID | EMAIL | USERINFO_EMAIL)
            });
        let new = service.scopes().iter().copied();
        for scope in granted
            .chain(SignInService::Projects.scopes().iter().copied())
            .chain(new)
        {
            if !scopes.iter().any(|known| known == scope) {
                scopes.push(scope.to_owned());
            }
        }
        RequestedScopes(scopes)
    }
}

#[cfg(test)]
mod tests;
