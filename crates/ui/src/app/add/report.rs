//! The connection test's report, service by service (CON-002, CON-029, CON-103).
//!
//! What came from outside FireCraft (a permission, an API, a project as an answer named them) is
//! shown as the engine cleaned it, cut where it is long, with the whole cleaned value under
//! **Details** (SEC-128). A refusal says what is missing, for which principal, the smallest
//! role that grants it, the steps in the console, the `gcloud` command as text to copy, which
//! FireCraft never runs, and the enable link when the engine passes one on.

use egui::{RichText, Ui};
use firecraft_engine::connections::view::{
    Outcome, RemedyReport, ServiceName, ServiceReport, Shown, TestReport,
};
use firecraft_i18n::tr;

use super::links::{self, Links};
use super::{DATA, SECONDARY, TEXT};
use crate::components::Button;
use crate::components::chip::{Status, Tone, chip};
use crate::components::feedback::disclosure_icon;
use crate::dates;
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::Palette;
use crate::tokens::space;
use crate::wire;

/// A service's name.
pub(crate) fn service_name(service: ServiceName) -> String {
    match service {
        ServiceName::Firestore => tr!("Cloud Firestore"),
        ServiceName::Authentication => tr!("Authentication"),
        ServiceName::CloudStorage => tr!("Cloud Storage"),
        ServiceName::RealtimeDatabase => tr!("Realtime Database"),
    }
}

/// What a probe found, in a word or two, and how serious it is.
fn outcome(service: &ServiceReport) -> (Status, String) {
    match service.outcome {
        Outcome::Reachable => (Status::Success, tr!("Reachable")),
        Outcome::ListingWorksDataUnknown => (Status::Info, tr!("Listing works")),
        Outcome::Refused => (Status::Danger, tr!("Refused")),
        Outcome::NotGranted => (Status::Info, tr!("Not granted")),
        Outcome::Failed => (Status::Warning, tr!("Failed")),
    }
}

/// Draws `test` for a connection whose principal is `principal` in words, on `project`, with
/// its times as `formatting` shows a time.
pub(crate) fn show(
    ui: &mut Ui,
    links: &Links,
    test: &TestReport,
    principal: &str,
    project: &str,
    formatting: dates::Formatting<'_>,
) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(
        Type::Body
            .wrapped(tr!("The test of each service"))
            .family(fonts::bold())
            .color(TEXT.color(&palette)),
    );
    for (index, service) in test.services.iter().enumerate() {
        ui.add_space(space::S);
        ui.push_id(index, |ui| {
            service_row(ui, links, service, principal, project, formatting);
        });
    }
    // An emulator connection's test lists its emulators instead (CON-002).
    crate::app::emulators::report(ui, &test.emulators, TEXT, SECONDARY);
}

fn service_row(
    ui: &mut Ui,
    links: &Links,
    service: &ServiceReport,
    principal: &str,
    project: &str,
    formatting: dates::Formatting<'_>,
) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let (status, word) = outcome(service);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            Type::Body
                .wrapped(service_name(service.service))
                .color(TEXT.color(&palette)),
        );
        let _ = chip(ui, &word, Some(status.icon()), Tone::Status(status));
    });
    let say = |ui: &mut Ui, text: String| {
        ui.label(Type::Small.wrapped(text).color(SECONDARY.color(&palette)));
    };
    match service.outcome {
        Outcome::Reachable => {}
        Outcome::ListingWorksDataUnknown => say(
            ui,
            tr!(
                "The instance listing works. Whether this token can read the data is not known \
                 yet; it is not denied."
            ),
        ),
        Outcome::Failed => say(
            ui,
            tr!(
                "No usable answer: {category}, code {code}.",
                category = category(service),
                code = service.code.unwrap_or_default()
            ),
        ),
        Outcome::NotGranted => say(ui, crate::app::connections::not_granted()),
        Outcome::Refused => refused(ui, links, service, principal, project),
    }
    // CON-015: a result the device's clock may have caused carries this computer's time and,
    // where Google's answer gave one, Google's; they read as on the overview's rows.
    if let Some(times) =
        crate::app::connections::clock_times(service.device_time, service.google_time, formatting)
    {
        say(ui, times);
    }
}

/// The category of a service's error, in words.
fn category(service: &ServiceReport) -> String {
    service
        .category
        .map(|category| {
            firecraft_model::Category::ALL
                .into_iter()
                .find(|known| known.as_str() == category)
                .map_or_else(|| category.to_owned(), crate::app::view::category_name)
                .to_lowercase()
        })
        .unwrap_or_default()
}

fn refused(ui: &mut Ui, links: &Links, service: &ServiceReport, principal: &str, project: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let say = |ui: &mut Ui, text: String| {
        ui.label(Type::Small.wrapped(text).color(SECONDARY.color(&palette)));
    };
    let missing = match (&service.permission, &service.api, service.request) {
        (Some(permission), _, _) => tr!(
            "Google refused it: the permission {permission} is missing.",
            permission = permission.shown.as_str()
        ),
        (None, Some(api), _) => tr!(
            "Google refused it: the API {api} is not enabled for this project.",
            api = api.shown.as_str()
        ),
        (None, None, Some(request)) => tr!(
            "Google refused the request {request}; the answer names no permission.",
            request = request
        ),
        (None, None, None) => tr!(
            "Google refused it: {category}, code {code}.",
            category = category(service),
            code = service.code.unwrap_or_default()
        ),
    };
    say(ui, missing);
    say(ui, tr!("Principal: {principal}", principal = principal));
    if let Some(remedy) = &service.remedy {
        remedy_steps(ui, links, remedy, service, principal, project);
    }
    details(ui, service);
}

fn remedy_steps(
    ui: &mut Ui,
    links: &Links,
    remedy: &RemedyReport,
    service: &ServiceReport,
    principal: &str,
    project: &str,
) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let say = |ui: &mut Ui, text: String| {
        ui.label(Type::Small.wrapped(text).color(TEXT.color(&palette)));
    };
    if let Some(role) = remedy.role {
        say(
            ui,
            tr!(
                "The smallest predefined role that grants it: {role}",
                role = role
            ),
        );
    }
    let api = service
        .api
        .as_ref()
        .map(|api| api.shown.clone())
        .unwrap_or_default();
    let kind = remedy.kind;
    let steps = if kind == wire!("grant_role") || kind == wire!("grant_service_usage_consumer") {
        Some(tr!(
            "In the Google Cloud console, open IAM & Admin, then IAM, for the project {project}; \
             choose Grant access, enter {principal}, and give it the role {role}.",
            project = project,
            principal = principal,
            role = remedy.role.unwrap_or_default()
        ))
    } else if kind == wire!("no_known_role") || kind == wire!("name_the_request") {
        Some(tr!(
            "No predefined role is known to grant exactly this. In the Google Cloud console, \
             open IAM & Admin, then IAM, for the project {project}, and give {principal} a role \
             that allows it.",
            project = project,
            principal = principal
        ))
    } else if kind == wire!("enable_service") {
        Some(tr!(
            "In the Google Cloud console, open APIs & Services for the project {project}, find \
             {api} and choose Enable.",
            project = project,
            api = api
        ))
    } else if kind == wire!("grant_scope") {
        Some(tr!(
            "The token was not granted the access this service needs. Get a token that has it \
             and supply it again."
        ))
    } else {
        None
    };
    if let Some(steps) = steps {
        say(ui, steps);
    }
    if remedy.offer_no_header_first {
        say(
            ui,
            tr!("Or send no quota project with this connection's requests, in its settings."),
        );
    }
    if let Some(command) = &remedy.command {
        say(
            ui,
            tr!("Or run this command yourself; FireCraft never runs it for you:"),
        );
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(command.as_str())
                        .text_style(Type::Mono.style())
                        .color(DATA.color(&palette)),
                )
                .selectable(true),
            );
            if Button::quiet(tr!("Copy the command"))
                .icon(Icon::Copy)
                .show(ui)
                .clicked()
            {
                ui.ctx().copy_text(command.clone());
            }
        });
    }
    if let Some(link) = &remedy.enable_link {
        say(ui, tr!("The page where the API is enabled:"));
        links::address(ui, links, link, DATA);
    }
}

/// The error's code and the whole cleaned values, folded away.
fn details(ui: &mut Ui, service: &ServiceReport) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    egui::CollapsingHeader::new(tr!("Details"))
        .id_salt(crate::ident!("add-service-details"))
        .icon(disclosure_icon)
        .show(ui, |ui| {
            let line = |ui: &mut Ui, text: String| {
                ui.add(
                    egui::Label::new(
                        RichText::new(text)
                            .text_style(Type::MonoSmall.style())
                            .color(DATA.color(&palette)),
                    )
                    .selectable(true),
                );
            };
            if let Some(code) = service.code {
                line(ui, tr!("Code: {code}", code = code));
            }
            if let Some(request) = service.request {
                line(ui, tr!("Request: {request}", request = request));
            }
            let whole = |ui: &mut Ui, shown: &Option<Shown>, name: String| {
                if let Some(shown) = shown {
                    line(
                        ui,
                        tr!(
                            "{name}: {value}",
                            name = name,
                            value = shown.details.as_str()
                        ),
                    );
                }
            };
            whole(ui, &service.permission, tr!("Permission"));
            whole(ui, &service.api, tr!("API"));
            whole(ui, &service.project, tr!("Project"));
        });
}
