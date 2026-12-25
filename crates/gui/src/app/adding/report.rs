//! What a test found of each service, and what to do about a refusal (CON-002, CON-050).

use firecraft_engine::connections::emulators::{EmulatorOutcome, EmulatorReport};
use firecraft_engine::connections::view::{Outcome, RemedyReport, ServiceReport, TestReport};
use firecraft_i18n::tr;
use firecraft_ui_core::app::add::report::{category, outcome};
use firecraft_ui_core::app::emulators::{address_text, outcome_word, service_name};
use firecraft_ui_core::app::{connections, view};
use firecraft_ui_core::status::Status;
use firecraft_ui_core::wire;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, div};

use super::{column, data, note, text};
use crate::app::AppView;
use crate::app::overview::copy_button;
use crate::app::parts::{card, heading, id_of, line, say, tone};
use crate::components::button::{Button, Height, Kind};
use crate::components::tag::Tag;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

impl AppView {
    /// The test, one service after another.
    pub(super) fn report(
        &self,
        test: &TestReport,
        principal: &str,
        project: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let services = test.services.iter().map(|service| {
            let (status, word) = outcome(service);
            let said = self.service_said(service, principal, project, theme, cx);
            row(&service_name(service.service), status, word, said, theme)
        });
        let emulators = test.emulators.iter().map(|emulator| {
            let (status, word) = outcome_word(emulator.outcome);
            let said = std::iter::once(data(&address_text(&emulator.address), theme))
                .chain(emulator_said(emulator).map(|sentence| note(&sentence, theme)))
                .map(IntoElement::into_any_element)
                .collect();
            row(&service_name(emulator.service), status, word, said, theme)
        });
        let mut list = card(theme);
        for (at, row) in services.chain(emulators).enumerate() {
            list = list.when(at > 0, |el| el.child(line(theme))).child(row);
        }
        column(theme)
            .gap(theme.space.s)
            .child(heading(
                &tr!("The test of each service"),
                Type::Button,
                theme,
            ))
            .child(list)
    }

    fn service_said(
        &self,
        service: &ServiceReport,
        principal: &str,
        project: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut said: Vec<AnyElement> = match service.outcome {
            Outcome::Reachable => Vec::new(),
            Outcome::ListingWorksDataUnknown => vec![
                note(
                    &tr!(
                        "The instance listing works. Whether this token can read the data is not \
                         known yet; it is not denied."
                    ),
                    theme,
                )
                .into_any_element(),
            ],
            Outcome::Failed => vec![
                note(
                    &tr!(
                        "No usable answer: {category}, code {code}.",
                        category = category(service),
                        code = service.code.unwrap_or_default()
                    ),
                    theme,
                )
                .into_any_element(),
            ]
            .into_iter()
            .chain(
                service
                    .code
                    .and_then(view::proxy_hint)
                    .map(|hint| note(&hint, theme).into_any_element()),
            )
            .collect(),
            Outcome::NotGranted => {
                vec![note(&connections::not_granted(), theme).into_any_element()]
            }
            Outcome::Refused => self.refused(service, principal, project, theme, cx),
        };
        said.extend(
            connections::clock_times(
                service.device_time,
                service.google_time,
                self.front.formatting(),
            )
            .map(|times| note(&times, theme).into_any_element()),
        );
        said
    }

    fn refused(
        &self,
        service: &ServiceReport,
        principal: &str,
        project: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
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
        let mut said = vec![
            text(&missing, theme).into_any_element(),
            note(&tr!("Principal: {principal}", principal = principal), theme).into_any_element(),
        ];
        if let Some(remedy) = &service.remedy {
            said.extend(self.remedy(remedy, service, principal, project, theme, cx));
        }
        let which = service.service;
        let open = self
            .inputs()
            .is_some_and(|inputs| inputs.open.contains(&which));
        said.push(
            Button::new("details", tr!("Details"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .icon(if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                })
                .expanded(open)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(inputs) = this.inputs_mut() {
                        if inputs.open.contains(&which) {
                            inputs.open.retain(|shown| *shown != which);
                        } else {
                            inputs.open.push(which);
                        }
                        cx.notify();
                    }
                }))
                .into_any_element(),
        );
        if open {
            said.extend(
                details(service)
                    .iter()
                    .map(|line| data(line, theme).into_any_element()),
            );
        }
        said
    }

    /// What to do about a refusal, step by step (CON-050 to CON-055).
    fn remedy(
        &self,
        remedy: &RemedyReport,
        service: &ServiceReport,
        principal: &str,
        project: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut steps: Vec<String> = Vec::new();
        steps.extend(remedy.role.map(|role| {
            tr!(
                "The smallest predefined role that grants it: {role}",
                role = role
            )
        }));
        steps.extend(remedy_step(remedy, service, principal, project));
        if remedy.offer_no_header_first {
            steps.push(tr!(
                "Or send no quota project with this connection's requests, in its settings."
            ));
        }
        let mut said: Vec<AnyElement> = steps
            .iter()
            .map(|step| text(step, theme).into_any_element())
            .collect();
        said.extend(self.remedy_means(remedy, theme, cx));
        said
    }

    /// The command and the page of a remedy, for the user to run and to open (CON-103).
    pub(in crate::app) fn remedy_means(
        &self,
        remedy: &RemedyReport,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut said = Vec::new();
        if let Some(command) = &remedy.command {
            said.push(
                text(
                    &tr!("Or run this command yourself; FireCraft never runs it for you:"),
                    theme,
                )
                .into_any_element(),
            );
            said.push(data(command, theme).into_any_element());
            said.push(
                copy_button("copy-command", tr!("Copy the command"), command).into_any_element(),
            );
        }
        if let Some(link) = &remedy.enable_link {
            said.push(text(&tr!("The page where the API is enabled:"), theme).into_any_element());
            said.push(self.page(link, theme, cx));
        }
        said
    }
}

fn remedy_step(
    remedy: &RemedyReport,
    service: &ServiceReport,
    principal: &str,
    project: &str,
) -> Option<String> {
    let kind = remedy.kind;
    if kind == wire!("grant_role") || kind == wire!("grant_service_usage_consumer") {
        Some(tr!(
            "In the Google Cloud console, open IAM & Admin, then IAM, for the project {project}; \
             choose Grant access, enter {principal}, and give it the role {role}.",
            project = project,
            principal = principal,
            role = remedy.role.unwrap_or_default()
        ))
    } else if kind == wire!("no_known_role") || kind == wire!("name_the_request") {
        Some(tr!(
            "No predefined role is known to grant exactly this. In the Google Cloud console, open \
             IAM & Admin, then IAM, for the project {project}, and give {principal} a role that \
             allows it.",
            project = project,
            principal = principal
        ))
    } else if kind == wire!("enable_service") {
        Some(tr!(
            "In the Google Cloud console, open APIs & Services for the project {project}, find \
             {api} and choose Enable.",
            project = project,
            api = service.api.as_ref().map_or("", |api| api.shown.as_str())
        ))
    } else if kind == wire!("grant_scope") {
        Some(tr!(
            "The token was not granted the access this service needs. Get a token that has it \
             and supply it again."
        ))
    } else {
        None
    }
}

/// The codes and names of a refusal, in full.
fn details(service: &ServiceReport) -> Vec<String> {
    let mut lines = Vec::new();
    lines.extend(service.code.map(|code| tr!("Code: {code}", code = code)));
    lines.extend(
        service
            .request
            .map(|request| tr!("Request: {request}", request = request)),
    );
    for (name, shown) in [
        (tr!("Permission"), &service.permission),
        (tr!("API"), &service.api),
        (tr!("Project"), &service.project),
    ] {
        lines.extend(shown.as_ref().map(|shown| {
            tr!(
                "{name}: {value}",
                name = name.as_str(),
                value = shown.details.as_str()
            )
        }));
    }
    lines
}

fn emulator_said(emulator: &EmulatorReport) -> Option<String> {
    match emulator.outcome {
        EmulatorOutcome::Reachable => None,
        EmulatorOutcome::NotRunning => Some(tr!(
            "Nothing answers there: the emulator is not running. The connection is saved all the \
             same, and works once you start it with firebase emulators:start."
        )),
        EmulatorOutcome::SomethingElse => Some(tr!(
            "Another program answers there, not this emulator. Check the address."
        )),
        EmulatorOutcome::Failed => Some(tr!(
            "No usable answer: {category}, code {code}.",
            category = emulator
                .category
                .and_then(connections::category_of)
                .map(view::category_name)
                .unwrap_or_default()
                .to_lowercase(),
            code = emulator.code.unwrap_or_default()
        )),
    }
}

/// One service: its name, how it did, and what to say of it.
fn row(
    name: &str,
    status: Status,
    word: String,
    said: Vec<AnyElement>,
    theme: &Theme,
) -> gpui::Stateful<Div> {
    div()
        .id(id_of("tested", name))
        .w_full()
        .flex()
        .flex_col()
        .items_start()
        .gap(theme.space.s)
        .px(theme.space.l)
        .py(theme.space.m)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(theme.space.m)
                .child(
                    say(name, Type::Button, theme.colors.text, theme)
                        .flex_1()
                        .min_w_0(),
                )
                .child(Tag::new("outcome", word).tone(tone(status))),
        )
        .children(said)
}
