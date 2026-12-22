//! Diagnostics: the bundle that Settings → About → **Copy diagnostics** gives (ARC-082), and
//! verbose logging for the session (SEC-041).
//!
//! The bundle is text made from facts that name nothing of the user's: the version and build,
//! the platform and renderer, what the platform can do, whether verbose logging is on, and the
//! errors shown in this session by category and code. Those facts are all it is given, so no
//! project ID, path, document value or credential can reach it, whatever a screen's message
//! said: an error is counted by its category and code, never by its message or detail.
//!
//! Verbose logging keeps every record, down to the debug level, for as long as the process
//! runs: the switch is the engine's logger's own, in memory, and nothing saves it. While it is
//! on, the status bar says so.

use firecraft_i18n::tr;
use firecraft_model::{Category, ErrorCode};
use firecraft_ports::{CapabilityReport, PlatformKind, Support};

use super::capability;
use super::view;

/// What About keeps of the diagnostics between frames.
#[derive(Debug, Default)]
pub struct Diagnostics {
    /// Whether the bundle is shown, to select and copy.
    pub shown: bool,
}

/// The family of operating systems the interface runs on, as far as its host can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemFamily {
    Windows,
    Mac,
    /// Linux or another Unix.
    Nix,
    Android,
    Ios,
    Unknown,
}

/// The facts a bundle is made of.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    /// The version, once `app.info` has answered.
    pub version: Option<&'a str>,
    /// The commit the app was built from, once `app.info` has answered.
    pub commit: Option<&'a str>,
    pub platform: PlatformKind,
    /// The operating system the interface runs on, by its family.
    pub system: SystemFamily,
    /// What draws the window, when the host says.
    pub renderer: Option<&'a str>,
    pub capabilities: &'a CapabilityReport,
    /// Whether verbose logging is on.
    pub verbose: bool,
    /// The errors shown in this session, the most recent first.
    pub errors: &'a [(Category, ErrorCode)],
}

/// The diagnostics bundle (ARC-082): one fact a line, in the interface's language.
#[must_use]
pub fn bundle(facts: &Facts<'_>) -> String {
    let unknown = || tr!("not known yet");
    let mut lines = vec![
        tr!("FireCraft diagnostics"),
        tr!(
            "Version: {version}",
            version = facts.version.map_or_else(unknown, str::to_owned)
        ),
        tr!(
            "Build: {build}",
            build = facts.commit.map_or_else(unknown, super::about::build_name)
        ),
        tr!(
            "Platform: {platform}, {system}",
            platform = platform_name(facts.platform),
            system = system_name(facts.system)
        ),
        tr!(
            "Renderer: {renderer}",
            renderer = facts
                .renderer
                .map_or_else(|| tr!("not reported by this host"), str::to_owned)
        ),
        tr!(
            "Verbose logging: {state}",
            state = if facts.verbose { tr!("on") } else { tr!("off") }
        ),
        tr!("Capabilities:"),
    ];
    for entry in facts.capabilities.entries() {
        let name = match entry.operation {
            None => capability::capability_name(entry.port),
            Some(operation) => capability::operation_name(entry.port, operation),
        };
        lines.push(match entry.support {
            Support::Supported => tr!("- {name}: available", name = name),
            Support::Unsupported(code) => tr!(
                "- {name}: not available, {reason}",
                name = name,
                reason = capability::reason_text(code)
            ),
        });
    }
    lines.push(tr!("Recent errors by category:"));
    if facts.errors.is_empty() {
        lines.push(tr!("- none"));
    }
    for category in Category::ALL {
        let codes: Vec<&str> = facts
            .errors
            .iter()
            .filter(|(kept, _)| *kept == category)
            .map(|(_, code)| code.as_str())
            .collect();
        if !codes.is_empty() {
            lines.push(tr!(
                one: "- {category}: {count}, code {codes}",
                other: "- {category}: {count}, codes {codes}",
                count = codes.len(),
                category = view::category_name(category),
                codes = codes.join(", "),
            ));
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn platform_name(platform: PlatformKind) -> String {
    match platform {
        PlatformKind::Desktop => tr!("Desktop"),
        PlatformKind::Web => tr!("Web"),
    }
}

fn system_name(system: SystemFamily) -> String {
    match system {
        SystemFamily::Windows => tr!("Windows"),
        SystemFamily::Mac => tr!("macOS"),
        SystemFamily::Nix => tr!("Linux or another Unix"),
        SystemFamily::Android => tr!("Android"),
        SystemFamily::Ios => tr!("iOS"),
        SystemFamily::Unknown => tr!("an unknown system"),
    }
}

/// What the status bar says while verbose logging is on (SEC-041).
#[must_use]
pub fn verbose_indicator() -> String {
    tr!("Verbose logging is on")
}

#[cfg(test)]
mod tests {
    use firecraft_model::{Category, Error, error_code};
    use firecraft_ports::capability::reasons;
    use firecraft_ports::{CapabilityReport, PlatformKind, PortKind, Support};

    use super::{Facts, SystemFamily, bundle};
    use crate::app::view;

    /// Identifiers a screen's error messages could hold: a project ID, a resource path, an
    /// e-mail address, a user ID, a file path and a document value.
    const IDENTIFIERS: [&str; 6] = [
        "demo-project-4821",
        "users/alice-0042/orders/7",
        "alice@example.com",
        "uid-9f2c1d7e",
        "C:/Users/alice/key.json",
        "secret-value-of-a-document",
    ];

    #[test]
    fn the_bundle_holds_the_facts_and_no_identifier_from_any_error() {
        firecraft_testkit::covers!("ARC-082", "SEC-041");
        // Errors whose messages and details name everything a bundle must not hold.
        let named = IDENTIFIERS.join(" ");
        let mut errors = Vec::new();
        for (category, code) in [
            (Category::Permission, error_code!("demo.denied")),
            (Category::Network, error_code!("demo.unreachable")),
            (Category::Permission, error_code!("demo.other_denied")),
        ] {
            let mut report = view::report(&Error::new(category, code), &named);
            report.detail = format!("{} {named}", report.detail);
            assert!(report.message.contains("alice@example.com"));
            errors.extend(report.source);
        }
        let capabilities = CapabilityReport::new()
            .with(PortKind::HttpClient, None, Support::Supported)
            .with(
                PortKind::Process,
                None,
                Support::Unsupported(reasons::BROWSER_CANNOT_RUN_PROGRAMS),
            );
        for verbose in [false, true] {
            let text = bundle(&Facts {
                version: Some("9.8.7"),
                commit: Some("0123456789abcdef"),
                platform: PlatformKind::Web,
                system: SystemFamily::Mac,
                renderer: Some("wgpu, WebGPU"),
                capabilities: &capabilities,
                verbose,
                errors: &errors,
            });
            for fact in [
                "Version: 9.8.7",
                "Build: 0123456",
                "Platform: Web, macOS",
                "Renderer: wgpu, WebGPU",
                "- Network requests: available",
                "- Running programs: not available, a web page cannot start programs",
                "- Permission problem: 2, codes demo.denied, demo.other_denied",
                "- Network problem: 1, code demo.unreachable",
            ] {
                assert!(text.contains(fact), "{fact} missing from:\n{text}");
            }
            // Verbose logging changes what the log keeps, never what the bundle holds.
            for identifier in IDENTIFIERS {
                assert!(!text.contains(identifier), "{identifier} in:\n{text}");
            }
            assert_eq!(
                text.contains("Verbose logging: on"),
                verbose,
                "the bundle says whether verbose logging is on"
            );
        }
    }

    #[test]
    fn a_bundle_before_the_version_is_read_and_without_errors_says_so() {
        firecraft_testkit::covers!("ARC-082");
        let text = bundle(&Facts {
            version: None,
            commit: None,
            platform: PlatformKind::Desktop,
            system: SystemFamily::Windows,
            renderer: None,
            capabilities: &CapabilityReport::new(),
            verbose: false,
            errors: &[],
        });
        assert!(text.contains("Version: not known yet"), "{text}");
        assert!(
            text.contains("Renderer: not reported by this host"),
            "{text}"
        );
        assert!(
            text.contains("Recent errors by category:\n- none"),
            "{text}"
        );
    }
}
