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
    } else if code == reasons::PAGE_NOT_SECURE {
        tr!(
            "this page was not opened over a secure connection, so the browser withholds what \
             keeps data safe"
        )
    } else if code == reasons::BROWSER_WITHOUT_INDEXEDDB {
        tr!("this browser does not let the page keep a database")
    } else if code == reasons::BROWSER_WITHOUT_WEBCRYPTO {
        tr!("this browser does not offer the page its protected keys")
    } else if code == reasons::BROWSER_WITHOUT_WEB_LOCKS {
        tr!("this browser cannot tell the page whether another tab is using your saved data")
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

/// The ports without which the store cannot be opened: the database, its keys and the lock.
const STORE_PORTS: [PortKind; 3] = [
    PortKind::KvStore,
    PortKind::KeyProtector,
    PortKind::InstanceLock,
];

/// What the web app says when it runs in session-only mode (SEC-125): why it saves nothing, in
/// words, from the reason the report gives for the first port the store needs that is absent,
/// and the offer of the desktop app. `None` when the report gives every such port.
///
/// Where the page keeps nothing because of its address (REL-034), `not_canonical` says why, and
/// that is what is said: the report then lacks nothing.
#[must_use]
pub fn session_only_notice(
    report: &CapabilityReport,
    not_canonical: Option<NotCanonical>,
) -> Option<String> {
    if let Some(why) = not_canonical {
        return Some(not_canonical_notice(why));
    }
    let reason = STORE_PORTS
        .iter()
        .find_map(|port| why_not(report, *port, None))?;
    Some(tr!(
        "FireCraft saves nothing in this browser: {reason}. What you change lasts until the \
         tab closes. The desktop app for Windows and macOS keeps your projects and settings \
         on your computer.",
        reason = reason
    ))
}

/// Why the web app keeps nothing at the address it was opened at (REL-034), as the browser host
/// found when it started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotCanonical {
    /// The site names another address as its main one: the page takes the user there.
    Elsewhere,
    /// The site's file that names its main address could not be read.
    Unreadable,
}

/// What the web app says, where it says why it saves nothing, when the reason is its address
/// (REL-034).
#[must_use]
pub fn not_canonical_notice(why: NotCanonical) -> String {
    match why {
        NotCanonical::Elsewhere => tr!(
            "FireCraft saves nothing here: this address is not the site's main address, and \
             FireCraft is taking you there."
        ),
        NotCanonical::Unreadable => tr!(
            "FireCraft saves nothing here: it could not read which address is the site's main \
             one, and data saved at another address would not be found at the main one. \
             Reloading the page tries again."
        ),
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

// ----- the web's own warnings ------------------------------------------------------------------

/// What the web app says on first use and whenever a credential is added (SEC-074): the page is
/// only as trustworthy as the server that delivered it, so the desktop app or a copy the user
/// hosts is the safer place for production credentials.
#[must_use]
pub fn safer_choice() -> String {
    tr!(
        "For production credentials, the desktop app or a copy of FireCraft that you host \
         yourself is the safer choice: this page is only as trustworthy as the server that \
         delivered it."
    )
}

/// Shows [`safer_choice`] as a notice when the app runs on the web, and nothing on desktop.
/// Returns whether it showed it. First run and **Add connection** call it where a credential is
/// about to be added; Home shows it in its notices.
pub fn safer_choice_notice(ui: &mut Ui, platform: firecraft_ports::PlatformKind) -> bool {
    if platform != firecraft_ports::PlatformKind::Web {
        return false;
    }
    feedback::banner(ui, Status::Info, &safer_choice(), None);
    true
}

/// What the web app says before it looks for emulators (CON-030): the browser may ask for
/// permission to reach this computer's local network (KC-302, KC-304).
#[must_use]
pub fn local_network_notice() -> String {
    tr!(
        "To look for emulators, this page sends requests to this computer. Your browser may ask \
         whether the page may reach devices on your local network: allow it to find emulators, \
         or add one by its address instead."
    )
}

/// The browsers that the web build tells apart for loopback requests from an HTTPS page. The
/// browser host says which one it runs in; the interface decides from that alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    /// A browser that asks the user before a page reaches loopback (Chrome from version 142,
    /// Firefox from version 153: KC-302, KC-304), or lets it.
    AsksOrAllows,
    /// Safari, which blocks a request from an HTTPS page to loopback as mixed content and has
    /// no permission to ask for (KC-305).
    Safari,
}

/// Whether the web app, served from a page that is `secure` (HTTPS) or not, can reach an
/// emulator on loopback in `browser` (CON-030).
///
/// This rests on KC-305, which the knowledge register holds as Inferred: that Safari blocks a
/// request from an HTTPS page to `http://127.0.0.1` and `http://localhost` and offers no
/// permission to allow it. Until a Safari web test settles it, every decision about Safari goes
/// through this one function.
#[must_use]
pub const fn can_reach_loopback(browser: Browser, secure: bool) -> bool {
    !(secure && matches!(browser, Browser::Safari))
}

/// What the web app says, in place of looking for emulators, in a browser that cannot reach
/// loopback from this page (CON-030): why, and the desktop app.
#[must_use]
pub fn loopback_blocked_notice() -> String {
    tr!(
        "This browser does not let a page served over HTTPS reach this computer, so it cannot \
         find or reach emulators running here. The desktop app for Windows and macOS can."
    )
}

/// What the web app says when a discovery run reached the Firestore emulator but neither the
/// Emulator Hub nor the Realtime Database emulator (CON-030): this browser may be the cause,
/// and the desktop app is not held back by a browser. It states no browser's behaviour, which
/// the knowledge register does not settle yet (KC-306).
#[must_use]
pub fn hub_and_database_unreached_notice() -> String {
    tr!(
        "The Firestore emulator answered this page, but the Emulator Hub and the Realtime \
         Database emulator did not. This browser may not let a web page reach them. If they \
         run, the desktop app for Windows and macOS can reach them."
    )
}

#[cfg(test)]
mod tests {
    use super::{Browser, can_reach_loopback, local_network_notice, safer_choice};

    #[test]
    fn safari_on_an_https_page_cannot_reach_loopback_and_the_others_can_once_allowed() {
        firecraft_testkit::covers!("CON-030");
        // The assumption of KC-305 (Inferred): Safari blocks loopback from an HTTPS page.
        assert!(!can_reach_loopback(Browser::Safari, true));
        // Over plain HTTP the request is not mixed content.
        assert!(can_reach_loopback(Browser::Safari, false));
        // Chrome and Firefox ask the user first (KC-302, KC-304).
        assert!(can_reach_loopback(Browser::AsksOrAllows, true));
        assert!(can_reach_loopback(Browser::AsksOrAllows, false));
        let asked = local_network_notice();
        assert!(
            asked.contains("may ask") && asked.contains("local network"),
            "{asked}"
        );
    }

    #[test]
    fn the_safer_choice_names_the_desktop_app_and_a_copy_hosted_by_the_user() {
        firecraft_testkit::covers!("SEC-074");
        let said = safer_choice();
        for words in [
            "production credentials",
            "desktop app",
            "host yourself",
            "safer",
        ] {
            assert!(said.contains(words), "{words}: {said}");
        }
    }
}
