//! A sign-in that ends with an account FireCraft already holds, or with one it does not (CON-132,
//! CON-135, KC-370, KC-388).
//!
//! The sign-in itself saves nothing. It says whether the account is new to FireCraft, so that the
//! user is asked whether to keep it before anything is listed or saved (CON-132); and, for an
//! account FireCraft holds with the same client, whether the new grant can replace the held one
//! or would take scopes away, so that the engine can ask (CON-135). One credential per account
//! and client (KC-370): a second sign-in never makes a second credential.
//!
//! Declining a new account, and keeping the earlier grant, both drop the new refresh token
//! without revoking it, because revoking would end the account's other grants to the same Google
//! Cloud project (KC-388): see [`super::revocation::revocation_decision`].

use super::exchange::Subject;
use super::scopes::{GrantedScopes, SignInService};

/// A credential FireCraft holds for the client of the sign-in: its account and its scopes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldGrant {
    /// The account.
    pub sub: Subject,
    /// The scopes it was granted.
    pub scopes: GrantedScopes,
}

/// What to do with a new grant for an account FireCraft already holds with the same client.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum HeldGrantDecision {
    /// The new grant covers every scope held: it replaces the credential's refresh token and
    /// scopes, and the credential keeps its connections (CON-135, CON-105).
    Replace,
    /// The new grant lacks scopes the credential has: FireCraft says that the account is already
    /// signed in, names these services, and asks whether to replace the grant or keep the held
    /// one (CON-135).
    WouldNarrow {
        /// The services that would lose their scope, in the order of the scope table.
        losing: Vec<SignInService>,
    },
}

/// Decides for an account FireCraft holds with `held` scopes, given the `new` grant (CON-135).
#[must_use]
pub fn decide_for_held(held: &GrantedScopes, new: &GrantedScopes) -> HeldGrantDecision {
    if new.includes(held) {
        return HeldGrantDecision::Replace;
    }
    let losing: Vec<SignInService> = SignInService::ALL
        .into_iter()
        .filter(|service| held.covers(*service) && !new.covers(*service))
        .collect();
    HeldGrantDecision::WouldNarrow { losing }
}

/// Whether the account that signed in is new to FireCraft, for this client.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AccountStanding {
    /// FireCraft holds no credential of this account with this client: the user is asked whether
    /// to keep it before anything is listed or saved (CON-132).
    New,
    /// FireCraft holds one: what to do with the new grant.
    Held(HeldGrantDecision),
}

/// The standing of `account` among the credentials FireCraft holds for the client.
#[must_use]
pub fn standing_of(account: &Subject, held: &[HeldGrant], new: &GrantedScopes) -> AccountStanding {
    held.iter()
        .find(|grant| grant.sub.same_account(account))
        .map_or(AccountStanding::New, |grant| {
            AccountStanding::Held(decide_for_held(&grant.scopes, new))
        })
}

#[cfg(test)]
mod tests {
    use super::{AccountStanding, HeldGrant, HeldGrantDecision, decide_for_held, standing_of};
    use crate::google::exchange::Subject;
    use crate::google::scopes::{GrantedScopes, SignInService};
    use crate::scopes::{DATASTORE, FIREBASE, FIREBASE_READONLY};
    use firecraft_testkit::covers;

    fn granted(scopes: &[&str]) -> GrantedScopes {
        GrantedScopes::from_stored(scopes.iter().copied())
    }

    #[test]
    fn a_grant_that_covers_every_held_scope_replaces_and_a_narrower_one_names_what_it_loses() {
        covers!("CON-135", "CON-105");
        let held = granted(&["openid", FIREBASE_READONLY, DATASTORE, FIREBASE]);
        assert_eq!(
            decide_for_held(
                &held,
                &granted(&["openid", FIREBASE_READONLY, DATASTORE, FIREBASE])
            ),
            HeldGrantDecision::Replace
        );
        assert_eq!(
            decide_for_held(&granted(&[FIREBASE_READONLY]), &held),
            HeldGrantDecision::Replace
        );
        assert_eq!(
            decide_for_held(&held, &granted(&["openid", FIREBASE_READONLY])),
            HeldGrantDecision::WouldNarrow {
                losing: vec![
                    SignInService::Firestore,
                    SignInService::Authentication,
                    SignInService::StorageBuckets
                ]
            }
        );
    }

    #[test]
    fn an_account_is_new_unless_a_credential_of_the_same_sub_is_held() {
        covers!("CON-132", "CON-135");
        let held = [HeldGrant {
            sub: Subject::new("111").unwrap(),
            scopes: granted(&[FIREBASE_READONLY]),
        }];
        let new = granted(&[FIREBASE_READONLY]);
        assert_eq!(
            standing_of(&Subject::new("222").unwrap(), &held, &new),
            AccountStanding::New
        );
        assert_eq!(
            standing_of(&Subject::new("111").unwrap(), &held, &new),
            AccountStanding::Held(HeldGrantDecision::Replace)
        );
        assert_eq!(
            standing_of(&Subject::new("111").unwrap(), &[], &new),
            AccountStanding::New
        );
    }
}
