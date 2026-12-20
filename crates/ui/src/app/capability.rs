//! What the interface says when a capability is absent on this platform (ARC-022, PRD-003).
//!
//! The host passes the adapters' [`CapabilityReport`]; a screen whose feature needs a port asks
//! [`why_not`] and, when it gets a reason, shows [`notice`] in place of the feature, or lists the
//! whole report with [`report_list`]. The reason is the adapter's own code, put into words here,
//! so the interface never claims a feature works where it does not, nor hides why.

use egui::accesskit::Role;
use egui::{Ui, UiBuilder};
use firecraft_i18n::tr;
use firecraft_model::ErrorCode;
use firecraft_ports::capability::{operations, reasons};
use firecraft_ports::{CapabilityReport, PortKind, Support};

use crate::components::chip::Status;
use crate::components::feedback;
use crate::fonts::Type;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{Ink, PANELS};
use crate::tokens::space;

/// The colors of the capability list (UX-064).
pub const INKS: &[Ink] = &[NAME, REASON];
const NAME: Ink = Ink::text(Token::Text, PANELS);
const REASON: Ink = Ink::text(Token::TextSecondary, PANELS);

/// The name of a port's capability, as a person would call it.
#[must_use]
pub fn capability_name(port: PortKind) -> String {
    match port {
        PortKind::HttpClient => tr!("Network requests"),
        PortKind::KeyProtector => tr!("Protecting keys on this device"),
        PortKind::Signer => tr!("Signing with protected keys"),
        PortKind::KvStore => tr!("Keeping data on this device"),
        PortKind::Clock => tr!("Clock"),
        PortKind::Random => tr!("Random numbers"),
        PortKind::Files => tr!("Reading and writing files"),
        PortKind::FilePicker => tr!("Choosing files"),
        PortKind::Opener => tr!("Opening files and links in other apps"),
        PortKind::Process => tr!("Running programs"),
        PortKind::LocalListener => tr!("Accepting connections from other programs"),
        PortKind::Spawner => tr!("Background work"),
        PortKind::InstanceLock => tr!("Telling a second copy of FireCraft apart"),
        PortKind::LogSink => tr!("Diagnostic log"),
        PortKind::HubLocators => tr!("Finding running emulators from the files they leave"),
    }
}

/// The name of one operation of a port that an adapter reports apart from the port, as a person
/// would call it. Every operation of [`operations::ALL`] has its own; one that the interface does
/// not know yet is named by its port, never by its code.
#[must_use]
pub fn operation_name(port: PortKind, operation: &str) -> String {
    if port == PortKind::HttpClient && operation == operations::REDIRECT_TARGET {
        tr!("Checking where a redirect leads before following it")
    } else {
        tr!("{capability}, in part", capability = capability_name(port))
    }
}

/// Why a capability is absent, in words, from the adapter's reason code.
#[must_use]
pub fn reason_text(code: ErrorCode) -> String {
    if code == reasons::NOT_BUILT_YET {
        tr!("this version of FireCraft does not have it yet")
    } else if code == reasons::BROWSER_CANNOT_RUN_PROGRAMS {
        tr!("a web page cannot start programs on your computer")
    } else if code == reasons::BROWSER_CANNOT_LISTEN {
        tr!("a web page cannot accept connections from other programs")
    } else if code == reasons::REDIRECT_HIDDEN_BY_BROWSER {
        tr!("the browser follows a redirect before a web page can see its target")
    } else if code == reasons::BROWSER_CANNOT_READ_TEMPORARY_FILES {
        tr!("a web page cannot read your computer's temporary files")
    } else {
        tr!(
            "this platform does not offer it (reason: {code})",
            code = code.as_str()
        )
    }
}

/// Why `port` (or one `operation` of it) is absent here, in words, or `None` when the report
/// says it works. A port the report says nothing about counts as absent: nothing is assumed to
/// work without the adapter saying so (ARC-022).
#[must_use]
pub fn why_not(
    report: &CapabilityReport,
    port: PortKind,
    operation: Option<&str>,
) -> Option<String> {
    match report.support(port, operation) {
        Some(Support::Supported) => None,
        Some(Support::Unsupported(code)) => Some(reason_text(code)),
        None => Some(tr!("this platform does not say that it offers it")),
    }
}

/// The sentence that says `feature` is not available, and why.
#[must_use]
pub fn unavailable(feature: &str, reason: &str) -> String {
    tr!(
        "{feature} is not available: {reason}.",
        feature = feature,
        reason = reason
    )
}

/// Shows that `feature` is not available, and why, when the report says `port` is absent.
/// Returns whether it showed the notice, that is whether the feature is absent.
pub fn notice(
    ui: &mut Ui,
    report: &CapabilityReport,
    port: PortKind,
    operation: Option<&str>,
    feature: &str,
) -> bool {
    let Some(reason) = why_not(report, port, operation) else {
        return false;
    };
    feedback::banner(ui, Status::Info, &unavailable(feature, &reason), None);
    true
}

/// The accessible name of the list [`report_list`] draws.
#[must_use]
pub fn list_name() -> String {
    tr!("What this platform cannot do")
}

/// Every capability the report says is absent, each with its reason; nothing when every one
/// works. Returns how many it listed.
pub fn report_list(ui: &mut Ui, report: &CapabilityReport) -> usize {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let absent = report
        .entries()
        .iter()
        .filter_map(|entry| match entry.support {
            Support::Supported => None,
            Support::Unsupported(code) => Some((entry.port, entry.operation, code)),
        })
        .collect::<Vec<_>>();
    ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::List)
            .accessibility_label(list_name()),
        |ui| {
            for (port, operation, code) in &absent {
                let name = match operation {
                    None => capability_name(*port),
                    Some(operation) => operation_name(*port, operation),
                };
                ui.label(
                    Type::Body
                        .wrapped(name.as_str())
                        .color(NAME.color(&palette)),
                );
                ui.label(
                    Type::Small
                        .wrapped(&tr!(
                            "Not available: {reason}.",
                            reason = reason_text(*code)
                        ))
                        .color(REASON.color(&palette)),
                );
                ui.add_space(space::XS);
            }
        },
    );
    absent.len()
}
