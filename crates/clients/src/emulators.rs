//! The Firebase Local Emulator Suite: finding the emulators that run (CON-030, CON-117 to
//! CON-120), testing an emulator connection (CON-002), what a request to an emulator may carry
//! (CON-032), and the address of an emulator that the user types (CON-031, CON-035, CON-121,
//! CON-122).
//!
//! Every request this module can send is in [`requests::EmulatorRequest`]: a `GET` of the
//! emulator class (SEC-054) to a constant path of the emulator probe table of spec 005, which
//! names no project, database, namespace or bucket, so that none is created (KC-312, KC-313,
//! KC-319, KC-321). No request carries a header from here; the engine's transport adds the admin
//! token where [`admin`] says and checks the request with [`admin::check_emulator_request`].
//!
//! - [`address`]: an address the user types, and whether a host found in an answer or a file may
//!   be used (CON-030);
//! - [`answers`]: the hub's answers, the Emulator UI's configuration and a locator file read into
//!   values (KC-018, KC-019, KC-176, KC-308, KC-310);
//! - [`discovery`]: what runs, by the hub, the locator files and the service probes;
//! - [`check`]: the connection test of an emulator connection;
//! - [`admin`]: the admin token (KC-020, KC-020a, KC-315).

pub mod address;
pub mod admin;
pub mod answers;
pub mod check;
pub mod discovery;
pub mod requests;
#[cfg(test)]
mod stand_in;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{BoxFuture, MaybeSend, MaybeSync};

/// A service of an emulator connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EmulatorService {
    /// The Cloud Firestore emulator.
    Firestore,
    /// The Authentication emulator.
    Authentication,
    /// The Realtime Database emulator.
    RealtimeDatabase,
    /// The Cloud Storage for Firebase emulator.
    CloudStorage,
}

impl EmulatorService {
    /// Every service, in the order of the emulator probe table's rows.
    pub const ALL: [Self; 4] = [
        Self::Firestore,
        Self::Authentication,
        Self::RealtimeDatabase,
        Self::CloudStorage,
    ];

    /// The service's default port (KC-017).
    #[must_use]
    pub const fn default_port(self) -> u16 {
        match self {
            Self::Firestore => 8080,
            Self::Authentication => 9099,
            Self::RealtimeDatabase => 9000,
            Self::CloudStorage => 9199,
        }
    }

    /// The emulator's name in the hub's answer (KC-018) and in the Emulator UI's (KC-176).
    #[must_use]
    pub const fn hub_name(self) -> &'static str {
        match self {
            Self::Firestore => "firestore",
            Self::Authentication => "auth",
            Self::RealtimeDatabase => "database",
            Self::CloudStorage => "storage",
        }
    }

    /// The service of a name in the hub's answer; `None` for every other emulator, which is not
    /// offered as a service.
    #[must_use]
    pub fn from_hub_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|service| service.hub_name() == name)
    }
}

/// The default port of the Emulator Hub (KC-017: it appears in the examples, not the table).
pub const HUB_DEFAULT_PORT: u16 = 4400;
/// The default port of the Emulator UI (KC-017).
pub const UI_DEFAULT_PORT: u16 = 4000;

/// The ports on loopback that discovery asks: settings of the user (CON-118), the defaults of
/// KC-017 unless changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmulatorPorts {
    /// The Emulator Hub.
    pub hub: u16,
    /// The Emulator UI.
    pub ui: u16,
    /// The Cloud Firestore emulator, probed when no hub answers (CON-119).
    pub firestore: u16,
    /// The Authentication emulator, probed when no hub answers.
    pub authentication: u16,
    /// The Realtime Database emulator, probed when no hub answers.
    pub realtime_database: u16,
    /// The Cloud Storage emulator, probed when no hub answers.
    pub cloud_storage: u16,
}

impl EmulatorPorts {
    /// The ports of KC-017.
    pub const DEFAULT: Self = Self {
        hub: HUB_DEFAULT_PORT,
        ui: UI_DEFAULT_PORT,
        firestore: EmulatorService::Firestore.default_port(),
        authentication: EmulatorService::Authentication.default_port(),
        realtime_database: EmulatorService::RealtimeDatabase.default_port(),
        cloud_storage: EmulatorService::CloudStorage.default_port(),
    };

    /// The port of `service`.
    #[must_use]
    pub const fn of(&self, service: EmulatorService) -> u16 {
        match service {
            EmulatorService::Firestore => self.firestore,
            EmulatorService::Authentication => self.authentication,
            EmulatorService::RealtimeDatabase => self.realtime_database,
            EmulatorService::CloudStorage => self.cloud_storage,
        }
    }
}

impl Default for EmulatorPorts {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The time limit of one request: each call starts a new limit, a future that completes when
/// the limit is reached. The caller makes it with its own timer, since the ports have none yet
/// (ARC-052 brings one); a request still waiting when it completes is given up.
pub trait TimeLimit: MaybeSend + MaybeSync {
    /// A new limit, starting now.
    fn start(&self) -> BoxFuture<'static, ()>;
}

impl<F> TimeLimit for F
where
    F: Fn() -> BoxFuture<'static, ()> + MaybeSend + MaybeSync,
{
    fn start(&self) -> BoxFuture<'static, ()> {
        self()
    }
}

/// Whether the user cancelled (ARC-037): asked before each request, so that no request starts
/// after it says yes.
pub trait Cancellation: MaybeSend + MaybeSync {
    /// Whether the work is cancelled.
    fn cancelled(&self) -> bool;
}

impl<F> Cancellation for F
where
    F: Fn() -> bool + MaybeSend + MaybeSync,
{
    fn cancelled(&self) -> bool {
        self()
    }
}

/// The error of work the user cancelled.
pub(crate) fn cancelled() -> Error {
    Error::new(
        Category::Cancelled,
        error_code!("clients.emulators_cancelled"),
    )
}

#[cfg(test)]
mod tests {
    use super::{EmulatorPorts, EmulatorService};
    use firecraft_testkit::covers;

    #[test]
    fn the_default_ports_are_those_of_the_register() {
        covers!("CON-118");
        // KC-017.
        assert_eq!(
            EmulatorPorts::DEFAULT,
            EmulatorPorts {
                hub: 4400,
                ui: 4000,
                firestore: 8080,
                authentication: 9099,
                realtime_database: 9000,
                cloud_storage: 9199,
            }
        );
        for service in EmulatorService::ALL {
            assert_eq!(EmulatorPorts::DEFAULT.of(service), service.default_port());
            assert_eq!(
                EmulatorService::from_hub_name(service.hub_name()),
                Some(service)
            );
        }
        for other in ["hub", "ui", "logging", "functions", "Firestore", ""] {
            assert_eq!(EmulatorService::from_hub_name(other), None, "{other}");
        }
    }
}
