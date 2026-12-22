//! What Home says of an action on a connection: what removing it would do, why one failed, and
//! why nothing can be changed (UX-360, CON-054).

use firecraft_engine::{CONFIRMATION_REQUIRED, StoreState};
use firecraft_i18n::tr;
use firecraft_model::{Error, FactValue};
use firecraft_ports::PlatformKind;

use super::view::{self, ErrorReport};
use crate::wire;

/// What the engine said removing a connection would do (CON-054, SEC-007).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    /// The credential is destroyed with the connection.
    pub destroyed: bool,
    /// How many other connections use the credential, which stays.
    pub others: u64,
    /// A pasted token is discarded.
    pub token: bool,
    /// A Google sign-in stays until it is signed out.
    pub sign_in_stays: bool,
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
            sign_in_stays: flag(wire!("google_sign_in_stays")),
        })
    }

    /// What happens to the credential, in a sentence.
    pub fn sentence(&self) -> String {
        if self.token {
            tr!("Its pasted token is discarded with it.")
        } else if self.destroyed {
            tr!("Its service account key is destroyed with it: no other connection uses it.")
        } else if self.others > 0 {
            tr!(
                one: "Its credential is kept, because {count} other connection uses it.",
                other: "Its credential is kept, because {count} other connections use it.",
                count = self.others,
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
