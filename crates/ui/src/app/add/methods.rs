//! The methods Add connection offers (CON-001, UX-362), and whether each is available here.
//!
//! [`availability`] is the one place that decides: a later package switches a method on there,
//! and nowhere else.

use firecraft_i18n::tr;
use firecraft_ports::{CapabilityReport, PlatformKind, PortKind};

use crate::app::capability;

/// A way to connect (spec 005 section 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    /// A service account key file (CON-010).
    ServiceAccountKey,
    /// A pasted access token (CON-026).
    PastedToken,
    /// Signing in with a Google account, with an OAuth client of the user's (CON-080).
    GoogleAccount,
    /// The Google Cloud CLI's sign-in (CON-020).
    Gcloud,
    /// The emulators on this machine (CON-030).
    Emulator,
}

impl Method {
    /// Every method, in the order the chooser lists them.
    pub(crate) const ALL: [Self; 5] = [
        Self::ServiceAccountKey,
        Self::GoogleAccount,
        Self::Gcloud,
        Self::PastedToken,
        Self::Emulator,
    ];

    /// The method's name, which its button carries.
    pub(crate) fn name(self) -> String {
        match self {
            Self::ServiceAccountKey => tr!("Service account key"),
            Self::PastedToken => tr!("Pasted access token"),
            Self::GoogleAccount => tr!("Google account"),
            Self::Gcloud => tr!("Google Cloud CLI sign-in"),
            Self::Emulator => tr!("Emulators on this computer"),
        }
    }

    /// What the method needs, in one sentence (CON-001).
    pub(crate) fn needs(self) -> String {
        match self {
            Self::ServiceAccountKey => tr!(
                "Needs a key file of a service account, which you create in the Google Cloud \
                 console."
            ),
            Self::PastedToken => tr!(
                "Needs an access token you obtained yourself, for example from the Google Cloud \
                 CLI; it lasts about an hour and is never saved."
            ),
            Self::GoogleAccount => tr!(
                "Needs your Google account and an OAuth client that you create once in a Google \
                 Cloud project of your own."
            ),
            Self::Gcloud => {
                tr!("Needs the Google Cloud CLI on this computer, signed in to your account.")
            }
            Self::Emulator => tr!("Needs the Firebase emulators running on this computer."),
        }
    }
}

/// Whether a method can be used here, and if not, why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Available,
    /// This build of the desktop app does not have it yet.
    NotInThisBuild,
    /// This platform gets it in a later release (CON-001: said to arrive later, not to be
    /// impossible).
    ArrivesLater,
    /// This platform cannot have it, for the reason given in words.
    CannotHere(String),
}

impl Availability {
    /// Why the method cannot be used, in one sentence; `None` when it can.
    pub(crate) fn reason(&self) -> Option<String> {
        match self {
            Self::Available => None,
            Self::NotInThisBuild => Some(tr!(
                "This build of FireCraft does not have this method yet."
            )),
            Self::ArrivesLater => Some(tr!(
                "This method arrives in the web version in a later release."
            )),
            Self::CannotHere(reason) => Some(tr!("Not available here: {reason}.", reason = reason)),
        }
    }
}

/// Whether `method` is available on `platform`, whose adapters report `capabilities`.
pub(crate) fn availability(
    method: Method,
    platform: PlatformKind,
    capabilities: &CapabilityReport,
) -> Availability {
    match (method, platform) {
        (Method::ServiceAccountKey | Method::PastedToken, _) => Availability::Available,
        // Google sign-in needs the loopback listener and the system browser (CON-080): a desktop
        // build whose adapters have both offers it.
        (Method::GoogleAccount, PlatformKind::Desktop) => {
            let has = |port| {
                capabilities.support(port, None) == Some(firecraft_ports::Support::Supported)
            };
            if has(PortKind::LocalListener) && has(PortKind::Opener) {
                Availability::Available
            } else {
                Availability::NotInThisBuild
            }
        }
        // The emulators on this computer, on either platform; another host on desktop only, which
        // the method itself says (CON-035).
        (Method::Emulator, _) => Availability::Available,
        // The desktop runs the Google Cloud CLI where its adapters can start a program.
        (Method::Gcloud, PlatformKind::Desktop) => {
            if capabilities.support(PortKind::Process, None)
                == Some(firecraft_ports::Support::Supported)
            {
                Availability::Available
            } else {
                Availability::NotInThisBuild
            }
        }
        // Google sign-in reaches the web in M11 (spec 005 section 3).
        (Method::GoogleAccount, PlatformKind::Web) => Availability::ArrivesLater,
        // A web page cannot start the Google Cloud CLI: the browser's report says why.
        (Method::Gcloud, PlatformKind::Web) => {
            capability::why_not(capabilities, PortKind::Process, None)
                .map_or(Availability::ArrivesLater, Availability::CannotHere)
        }
    }
}
