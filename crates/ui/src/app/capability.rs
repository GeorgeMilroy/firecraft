//! What the interface shows when a capability is absent on this platform (ARC-022, PRD-003). The
//! words are [`firecraft_ui_core::app::capability`]'s: a screen whose feature needs a port asks
//! [`why_not`] and, when it gets a reason, shows [`notice`] in place of the feature, or lists the
//! whole report with [`report_list`].

use egui::accesskit::Role;
use egui::{Ui, UiBuilder};
use firecraft_i18n::tr;
use firecraft_ports::{CapabilityReport, PortKind, Support};

use crate::components::chip::Status;
use crate::components::feedback;
use crate::fonts::Type;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{Ink, PANELS};
use crate::tokens::space;

pub use firecraft_ui_core::app::capability::*;

/// The colors of the capability list (UX-064).
pub const INKS: &[Ink] = &[NAME, REASON];

pub const NAME: Ink = Ink::text(Token::Text, PANELS);

pub const REASON: Ink = Ink::text(Token::TextSecondary, PANELS);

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
