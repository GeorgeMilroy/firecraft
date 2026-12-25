//! What Home says of an action on a connection: what removing it would do, why one failed, and
//! why nothing can be changed (UX-360, CON-054).

use firecraft_engine::commands::connections::{OldKey, RemoveCredentialOutput};
use firecraft_engine::{CONFIRMATION_REQUIRED, StoreState};
use firecraft_i18n::tr;
use firecraft_model::{Error, FactValue};
use firecraft_ports::PlatformKind;

use super::confirming::overtaken;
use super::old_key::joined;
use super::view::{self, ErrorReport};
use crate::wire;

/// What the engine said removing a connection would do (CON-054, SEC-007).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    /// The credential is destroyed with the connection.
    pub destroyed: bool,
    /// How many other connections use the credential, which stays.
    pub others: u64,
    /// The key stays only because a saved connection that cannot be read may use it (LOC-015).
    pub unreadable: bool,
    /// A pasted token is discarded.
    pub token: bool,
    /// A Google sign-in stays until it is signed out.
    pub sign_in_stays: bool,
    /// What becomes of its service account key, which the confirmation states.
    pub key: Option<OldKey>,
    pub saved: SavedWith,
}

/// What was saved for connections and goes with them (CON-136, LOC-073).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SavedWith {
    /// How many changes can no longer be undone.
    pub undo_lost: u64,
    /// The copy kept before a migration is deleted too.
    pub copy: bool,
    /// How many other connections have the same key saved by themselves, which stays.
    pub key_copies: u64,
    /// How many other connections have a key saved that may be the same one.
    pub key_perhaps: u64,
}

impl SavedWith {
    /// The facts of the engine's refusal of a removal sent without its confirmation.
    #[must_use]
    pub fn of(error: &Error) -> Option<Self> {
        if error.code() != CONFIRMATION_REQUIRED {
            return None;
        }
        let count = |name: &str| match error.fact(name) {
            Some(FactValue::Unsigned(count)) => count,
            _ => 0,
        };
        Some(Self {
            undo_lost: count(wire!("undo_lost")),
            key_copies: count(wire!("other_copies")),
            key_perhaps: count(wire!("perhaps_copies")),
            copy: matches!(
                error.fact(wire!("deletes_premigration_copy")),
                Some(FactValue::Flag(true))
            ),
        })
    }

    /// What goes, and which key stays, a sentence each.
    #[must_use]
    pub fn sentences(self) -> Vec<String> {
        let key = key_stays(self.key_copies, self.key_perhaps);
        let undo = (self.undo_lost > 0).then(|| {
            tr!(
                one: "{count} change made with FireCraft can no longer be undone.",
                other: "{count} changes made with FireCraft can no longer be undone.",
                count = self.undo_lost,
            )
        });
        let copy = self.copy.then(|| {
            tr!(
                "The copy of your saved data kept before its last upgrade is deleted too, so an \
                 upgrade that has not finished can no longer go back to it."
            )
        });
        key.into_iter().chain(undo).chain(copy).collect()
    }

    /// Whether the same key stays saved here, or may.
    #[must_use]
    pub const fn key_stays(self) -> bool {
        self.key_copies > 0 || self.key_perhaps > 0
    }
}

/// That the same key is still saved here for `copies` other connections, or may be for `perhaps`:
/// whoever removes one that leaked is not told that it is gone (SEC-007).
#[must_use]
pub fn key_stays(copies: u64, perhaps: u64) -> Option<String> {
    let may_stay = (perhaps > 0).then(|| {
        tr!(
            one: "{count} other connection has a key of the same service account saved here. It \
                  may be the same key.",
            other: "{count} other connections have a key of the same service account saved here. \
                    It may be the same key.",
            count = perhaps,
        )
    });
    let stays = (copies > 0).then(|| {
        tr!(
            one: "The same key stays saved here for {count} other connection, which was given it \
                  separately.",
            other: "The same key stays saved here for {count} other connections, which were given \
                    it separately.",
            count = copies,
        )
    });
    joined(stays, may_stay)
}

/// That a credential was removed with the connections `names`, and whether the key stays here.
#[must_use]
pub fn removed_with(output: &RemoveCredentialOutput, names: String) -> String {
    let count = output.removed.len();
    match key_stays(output.others, output.perhaps) {
        Some(stays) => {
            let removed = tr!(
                one: "The credential was removed, with {count} connection: {names}.",
                other: "The credential was removed, with {count} connections: {names}.",
                count = count,
                names = names,
            );
            format!("{removed} {stays}")
        }
        None => tr!(
            one: "The credential was destroyed, with {count} connection: {names}.",
            other: "The credential was destroyed, with {count} connections: {names}.",
            count = count,
            names = names,
        ),
    }
}

impl Removal {
    /// The facts of the engine's refusal of a removal sent without its confirmation.
    pub fn of(error: &Error) -> Option<Self> {
        if error.code() != CONFIRMATION_REQUIRED {
            return None;
        }
        let flag = |name: &str| matches!(error.fact(name), Some(FactValue::Flag(true)));
        let others = match error.fact(wire!("other_connections")) {
            Some(FactValue::Unsigned(count)) => count,
            _ => 0,
        };
        Some(Self {
            destroyed: flag(wire!("credential_destroyed")),
            others,
            token: flag(wire!("token_discarded")),
            unreadable: flag(wire!("kept_for_unreadable")),
            sign_in_stays: flag(wire!("google_sign_in_stays")),
            key: OldKey::asked(error),
            saved: SavedWith::of(error)?,
        })
    }

    /// What happens to the credential, in a sentence.
    pub fn sentence(&self) -> String {
        if self.token {
            tr!("Its pasted token is discarded with it.")
        } else if self.destroyed && self.saved.key_stays() {
            tr!("Its credential is removed with it.")
        } else if self.destroyed {
            tr!("Its service account key is destroyed with it: no other connection uses it.")
        } else if self.others > 0 {
            tr!(
                one: "Its credential is kept, because {count} other connection uses it.",
                other: "Its credential is kept, because {count} other connections use it.",
                count = self.others,
            )
        } else if self.unreadable {
            tr!(
                "Its service account key is kept, because a saved connection that cannot be read \
                 may still use it. Settings → Data lists what cannot be read."
            )
        } else if self.sign_in_stays {
            tr!("The Google sign-in it uses stays until you sign the account out.")
        } else {
            tr!("No credential is removed with it.")
        }
    }
}

/// What a failed action says.
pub fn failure(error: &Error) -> ErrorReport {
    if let Some(overtaken) = overtaken(error) {
        return view::stated_alone(error, overtaken);
    }
    view::stated(
        error,
        tr!(
            "This did not work: {problem}, code {code}.",
            problem = view::category_name(error.category()).to_lowercase(),
            code = error.code().as_str()
        ),
    )
}

/// Why nothing can be added or changed now, or `None` when the store keeps changes.
pub fn unchangeable(state: &StoreState, platform: PlatformKind) -> Option<String> {
    match state {
        StoreState::Ready { .. } => None,
        StoreState::Absent => Some(match platform {
            PlatformKind::Web => {
                tr!("FireCraft keeps nothing in this browser, so it cannot save a project.")
            }
            PlatformKind::Desktop => {
                tr!("This copy of FireCraft keeps no saved data, so it cannot save a project.")
            }
        }),
        StoreState::Closed | StoreState::Opening => Some(tr!("Your saved data is being opened.")),
        _ => Some(tr!(
            "Your saved data cannot be changed now; the notice above says why."
        )),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "a test reports a failed unwrap as its failure"
)]
mod tests {
    use firecraft_engine::CONFIRMATION_REQUIRED;
    use firecraft_model::{Category, Error, error_code, text};
    use firecraft_testkit::covers;

    use super::{Removal, SavedWith};

    #[test]
    fn a_removal_says_that_undo_and_the_copy_of_an_upgrade_go_too() {
        covers!("CON-136", "LOC-073");
        let asked = |undo: u64| {
            Error::new(Category::InvalidInput, CONFIRMATION_REQUIRED)
                .with_fact(text!("undo_lost"), undo)
        };
        let nothing = Removal::of(&asked(0)).unwrap();
        assert!(nothing.saved.sentences().is_empty());
        let one = Removal::of(&asked(1)).unwrap().saved.sentences();
        assert_eq!(
            one,
            ["1 change made with FireCraft can no longer be undone."]
        );
        let copy = asked(2).with_fact(text!("deletes_premigration_copy"), true);
        let said = SavedWith::of(&copy).unwrap().sentences();
        assert_eq!(said.len(), 2);
        assert!(said[1].contains("is deleted too"), "{}", said[1]);
        let other = Error::new(Category::Network, error_code!("fake.other"));
        assert_eq!(SavedWith::of(&other), None);
    }
}
