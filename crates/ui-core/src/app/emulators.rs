//! Finding the emulators on this computer, and what is said of them (CON-030 to CON-035).

use firecraft_engine::commands::connections::{DiscoverEmulators, DiscoverOutput, DiscoverParams};
use firecraft_engine::connections::emulators::{
    AddressView, EmulatorOutcome, EmulatorView, NamedEmulator, Running,
};
use firecraft_engine::connections::view::{ConnectionView, ServiceName};
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::Category;

use super::connections::some_of;
use super::following::ended;
use super::view::{self, ErrorReport};
use crate::status::Status;

/// A discovery run started from a screen, and how the last one ended.
#[derive(Default)]
pub struct Discovery {
    pub running: Option<Invocation<DiscoverOutput>>,
    pub last: Option<Ran>,
}

/// How a discovery run ended.
#[derive(Clone, Debug)]
pub enum Ran {
    Found(Box<DiscoverOutput>),
    Cancelled,
    Failed(ErrorReport),
}

/// What the emulator screens keep between frames.
#[derive(Default)]
pub struct Emulators {
    pub discovery: Discovery,
    /// The emulator connection whose overview was drawn, and the frame it was last drawn in: a
    /// gap means the user came back to it, and its emulators are checked again (CON-034).
    pub seen: Option<(String, u64)>,
}

impl Emulators {
    /// Takes in a discovery run that has ended.
    pub fn follow(&mut self) {
        if let Some(running) = &mut self.discovery.running
            && let Some(result) = ended(running)
        {
            self.discovery.running = None;
            self.discovery.last = Some(match result {
                Ok(output) => Ran::Found(Box::new(output)),
                Err(error) if error.category() == Category::Cancelled => Ran::Cancelled,
                Err(error) => Ran::Failed(view::report(
                    &error,
                    &tr!("Looking for emulators did not finish."),
                )),
            });
        }
    }
}

impl Discovery {
    /// Starts a run, unless one runs (CON-030): it asks the Emulator Hub, the locator files and
    /// the emulators' own ports, and adds nothing.
    pub fn start(&mut self, engine: &Invoker) {
        if self.running.is_some() {
            return;
        }
        self.last = None;
        self.running = Some(engine.call::<DiscoverEmulators>(DiscoverParams { at_start: false }));
    }

    /// Whether a run started here has run or runs, in this session.
    pub const fn asked(&self) -> bool {
        self.running.is_some() || self.last.is_some()
    }

    /// How the last run ended.
    pub const fn last(&self) -> Option<&Ran> {
        self.last.as_ref()
    }

    /// Stops the run that goes on, if one does.
    pub fn stop(&self) {
        if let Some(running) = &self.running {
            running.cancel();
        }
    }

    /// Whether a run goes on.
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

/// The one run at the start of the app, when **Find emulators at start** is on (CON-117). What it
/// finds is among the connections' found emulators, and nothing else is said of it.
pub fn find_at_start(engine: &Invoker) {
    let _ = engine.call::<DiscoverEmulators>(DiscoverParams { at_start: true });
}

/// What a run found and what it skipped, one sentence each (CON-030, CON-119).
pub fn summary(output: &DiscoverOutput) -> Vec<String> {
    let mut lines = vec![tr!(
        one: "This run found {count} running emulator.",
        other: "This run found {count} running emulators.",
        count = output.emulators.len(),
    )];
    if output.probed {
        lines.push(tr!(
            "No Emulator Hub answered, so each emulator was asked at its default port."
        ));
    }
    if output.other_emulators > 0 {
        lines.push(tr!(
            one: "{count} emulator of another kind, such as Functions or Hosting, was skipped: FireCraft does not connect to it.",
            other: "{count} emulators of other kinds, such as Functions or Hosting, were skipped: FireCraft does not connect to them.",
            count = output.other_emulators,
        ));
    }
    if output.dropped_hosts > 0 {
        lines.push(tr!(
            one: "{count} address was skipped: it names another computer that you have not added, or is not of the documented form.",
            other: "{count} addresses were skipped: they name another computer that you have not added, or are not of the documented form.",
            count = output.dropped_hosts,
        ));
    }
    if output.unusable_locators > 0 {
        lines.push(tr!(
            one: "{count} locator file was skipped: its name or content is not of the documented form.",
            other: "{count} locator files were skipped: their name or content is not of the documented form.",
            count = output.unusable_locators,
        ));
    }
    if output.stale_locators > 0 {
        lines.push(tr!(
            one: "{count} locator file was skipped: no Emulator Hub answers for it, so emulators that have stopped left it behind.",
            other: "{count} locator files were skipped: no Emulator Hub answers for them, so emulators that have stopped left them behind.",
            count = output.stale_locators,
        ));
    }
    if output.locators_unread {
        lines.push(tr!(
            "The emulators' locator files could not be read, so only the Emulator Hub port was \
             asked."
        ));
    }
    lines
}

/// Whether a run reached the Firestore emulator but neither an Emulator Hub nor the Realtime
/// Database emulator (CON-030). The hub and the Realtime Database emulator do not grant the
/// private network on a preflight, and the Firestore emulator does (KC-022, KC-318), so on the
/// web a browser that requires that grant would show exactly this. Which browsers require it is
/// not known yet (KC-306), and they may as well not run: the web app says what it found and what
/// may be the cause, nothing more.
pub fn hub_and_database_unreached(output: &DiscoverOutput) -> bool {
    let found = |service: ServiceName| {
        output
            .emulators
            .iter()
            .any(|emulator| emulator.service == service)
    };
    output.hubs == 0 && found(ServiceName::Firestore) && !found(ServiceName::RealtimeDatabase)
}

/// What to do when discovery found nothing (CON-127).
pub fn none_found() -> (String, String) {
    (
        tr!("No running emulator found"),
        tr!(
            "Start the emulators in your Firebase project's folder with firebase emulators:start, then choose \
             Find emulators again. If they use other ports than the defaults, set the Emulator \
             Hub port in Settings, or type their addresses."
        ),
    )
}

/// A service's name.
pub fn service_name(service: ServiceName) -> String {
    match service {
        ServiceName::Firestore => tr!("Cloud Firestore"),
        ServiceName::Authentication => tr!("Authentication"),
        ServiceName::CloudStorage => tr!("Cloud Storage"),
        ServiceName::RealtimeDatabase => tr!("Realtime Database"),
    }
}

/// An address as the user reads and types it: always with its scheme (CON-122).
pub fn address_text(address: &AddressView) -> String {
    format!("{}://{}:{}", address.scheme, address.host, address.port)
}

/// An address as Add connection prefills it: with its scheme only when it is `https`.
pub fn typed_address(address: &AddressView) -> String {
    if address.scheme == crate::wire!("https") {
        address_text(address)
    } else {
        format!("{}:{}", address.host, address.port)
    }
}

/// The warning of CON-035 and SEC-022, naming the addresses: as many as leave its own words their
/// place (SEC-128).
pub fn not_encrypted_warning(addresses: &[String]) -> String {
    tr!(
        "Not encrypted: requests to {addresses} travel over the network in clear. Anyone on that \
         network can read and change them, the emulators' admin token included. Use this only on \
         a network you trust, or put the emulators behind a TLS proxy and use https.",
        addresses = some_of(addresses)
    )
}

/// The emulators a connection of a settings file names, a line each, before it is added (CON-035).
#[must_use]
pub fn named_lines(emulators: &[NamedEmulator]) -> Vec<String> {
    let name = |emulator: &NamedEmulator| {
        tr!(
            "{service}: {address}",
            service = service_name(emulator.service),
            address = address_text(&emulator.address)
        )
    };
    emulators.iter().map(name).collect()
}

/// The warning about those of them that are reached without encryption on another machine.
#[must_use]
pub fn named_warning(emulators: &[NamedEmulator]) -> Option<String> {
    let open: Vec<String> = emulators
        .iter()
        .filter(|emulator| emulator.address.not_encrypted)
        .map(|emulator| address_text(&emulator.address))
        .collect();
    (!open.is_empty()).then(|| not_encrypted_warning(&open))
}

/// Whether any emulator of `view` is reached without encryption on another machine (SEC-022).
pub fn not_encrypted(view: &ConnectionView) -> bool {
    view.emulators
        .iter()
        .any(|emulator| emulator.address.not_encrypted)
}

/// Whether an emulator runs, in a word or two, and how serious it is (CON-034).
pub fn running_word(running: Running) -> (Status, String) {
    match running {
        Running::Running => (Status::Success, tr!("Running")),
        Running::Stopped => (Status::Warning, tr!("Stopped")),
        Running::SomethingElse => (Status::Danger, tr!("Something else answers")),
        Running::Failed => (Status::Warning, tr!("No usable answer")),
        Running::Unknown => (Status::Info, tr!("Not checked yet")),
    }
}

/// What an emulator's state means and what to do (CON-034).
pub fn running_sentence(emulator: &EmulatorView) -> Option<String> {
    let address = address_text(&emulator.address);
    let service = service_name(emulator.service);
    match emulator.running {
        Running::Running => None,
        Running::Stopped => Some(tr!(
            "Nothing answers at {address}. Start the emulators in your Firebase project's folder \
             with firebase emulators:start; this connection works again as soon as the emulator answers.",
            address = address
        )),
        Running::SomethingElse => Some(tr!(
            "Another program answers at {address}, not the {service} emulator. Check the port in \
             the project's firebase.json, or stop the other program.",
            address = address,
            service = service
        )),
        Running::Failed => Some(tr!(
            "The emulator at {address} gave no usable answer (code {code}). Test again once it \
             has started.",
            address = address,
            code = emulator.code.unwrap_or_default()
        )),
        Running::Unknown => Some(tr!(
            "Not checked in this session: Test again asks it whether it runs."
        )),
    }
}

/// One emulator's result in a connection test (CON-002), in a word or two.
pub fn outcome_word(outcome: EmulatorOutcome) -> (Status, String) {
    match outcome {
        EmulatorOutcome::Reachable => (Status::Success, tr!("Reachable")),
        EmulatorOutcome::NotRunning => (Status::Warning, tr!("Not running")),
        EmulatorOutcome::SomethingElse => (Status::Danger, tr!("Something else answers")),
        EmulatorOutcome::Failed => (Status::Warning, tr!("Failed")),
    }
}

#[cfg(test)]
mod tests {
    use super::not_encrypted_warning;

    /// Four hosts, each as long as a host may be, take no word of the warning out of what is drawn
    /// of a sentence (SEC-128, CON-035).
    #[test]
    fn the_warning_keeps_its_words_whatever_the_addresses_are() {
        firecraft_testkit::covers!("SEC-128");
        let host = format!("http://{}example.com:8080", "a.".repeat(117));
        let warning = not_encrypted_warning(&vec![host.clone(); 4]);
        assert!(warning.contains(&format!(
            "{host} and 3 more travel over the network in clear"
        )));
        assert!(warning.ends_with("and use https."), "{warning}");
        let drawn = crate::tokens::data::SHOWN_CHARACTERS;
        assert!(warning.chars().count() < drawn, "{warning}");
    }
}
