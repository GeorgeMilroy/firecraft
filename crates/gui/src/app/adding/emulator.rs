//! Connecting to the Firebase emulators (CON-030 to CON-036, CON-120 to CON-126).

use firecraft_engine::connections::emulators::FoundView;
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;
use firecraft_ui_core::app::add::Form;
use firecraft_ui_core::app::add::emulator::{SERVICES, web_hosts};
use firecraft_ui_core::app::capability::{
    can_reach_loopback, hub_and_database_unreached_notice, local_network_notice,
    loopback_blocked_notice,
};
use firecraft_ui_core::app::emulators::{
    Ran, address_text, hub_and_database_unreached, none_found, not_encrypted_warning, service_name,
    typed_address,
};
use firecraft_ui_core::app::front::Front;
use firecraft_ui_core::app::front::adding::Field;
use firecraft_ui_core::app::front::adding::emulator::{Flow, Stage};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::status::{Environment, Status};
use gpui::prelude::*;
use gpui::{Context, Div, div, px};

use super::{Inputs, Main, any, column, marks, note, rule, text};
use crate::app::AppView;
use crate::app::parts::{
    banner, environment_tag, facts, failure, heading, id_of, loading, rows_of, titled,
};
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::toggle::Toggle;
use crate::text::Type;
use crate::theme::Theme;

pub(super) fn main(flow: &Flow, blocked: Option<String>) -> Option<Main> {
    match flow.stage() {
        Stage::Form => Some(Main::new(
            tr!("Add and test"),
            blocked.or_else(|| flow.missing()),
        )),
        Stage::Warn => Some(Main::new(tr!("Add without encryption"), blocked).look(Look::Danger)),
        Stage::Running | Stage::Result => None,
    }
}

/// Does what the main button says.
pub(super) fn confirm(flow: &mut Flow, form: &Form, front: &Front) {
    match flow.stage() {
        Stage::Form => flow.add(form, front),
        Stage::Warn => flow.accept(form, front),
        Stage::Running | Stage::Result => {}
    }
}

/// The warning that `addresses` are reached in clear, when there are any (CON-035).
fn unencrypted(addresses: &[String], theme: &Theme) -> Option<gpui::Stateful<Div>> {
    (!addresses.is_empty()).then(|| {
        banner(
            "not-encrypted",
            Status::Warning,
            &not_encrypted_warning(&addresses.join(", ")),
            Vec::new(),
            theme,
        )
    })
}

impl AppView {
    /// The button beside the main one.
    pub(super) fn emulator_beside(&self, flow: &Flow, cx: &mut Context<Self>) -> Option<Button> {
        (flow.stage() == Stage::Warn).then(|| {
            Button::new("back", tr!("Back"))
                .on_click(self.adds(|adding, _| adding.on_emulators(|flow, _| flow.back()), cx))
        })
    }

    pub(super) fn emulator_step(
        &self,
        body: Div,
        flow: &Flow,
        form: &Form,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let body = body.children(
            flow.problem()
                .map(|problem| failure("emulator-problem", problem, Vec::new(), theme)),
        );
        match flow.stage() {
            Stage::Form => self.emulator_form(body, flow, form, inputs, theme, cx),
            Stage::Warn => body
                .children(unencrypted(&flow.unencrypted(form), theme))
                .child(text(
                    &tr!(
                        "Nothing is saved yet. Add without encryption saves the connection with a \
                         Not encrypted marker that it keeps wherever it is shown."
                    ),
                    theme,
                )),
            Stage::Running => body
                .child(loading(
                    "adding",
                    &tr!("Adding the connection and testing each emulator"),
                    theme,
                ))
                .child(note(
                    &tr!(
                        "The connection is saved first, so that an emulator that is stopped can \
                         be added too; then each emulator is asked whether it runs."
                    ),
                    theme,
                )),
            Stage::Result => self.emulator_result(body, flow, theme, cx),
        }
    }

    fn emulator_form(
        &self,
        body: Div,
        flow: &Flow,
        form: &Form,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let project = flow.checked(form).and_then(|check| {
            let found = check.project.as_ref()?;
            Some(if check.project_differs {
                banner(
                    "differs",
                    Status::Warning,
                    &tr!(
                        "These emulators run for the project {found}, not {typed}: adding saves \
                         nothing. Leave the project ID empty to use {found}, or start the \
                         emulators for {typed}.",
                        found = found.shown.as_str(),
                        typed = form.project.trim()
                    ),
                    Vec::new(),
                    theme,
                )
                .into_any_element()
            } else {
                facts(
                    &[(
                        tr!("The emulators run for the project"),
                        found.shown.clone(),
                        Type::MonoSmall,
                    )],
                    self.class == LayoutClass::Compact,
                    theme,
                )
                .into_any_element()
            })
        });
        let services = SERVICES.into_iter().enumerate().map(|(at, service)| {
            let stacked = self.class == LayoutClass::Compact;
            div()
                .w_full()
                .flex()
                .gap(theme.space.m)
                .map(|el| {
                    if stacked {
                        el.flex_col()
                    } else {
                        el.items_center()
                    }
                })
                .child(
                    div().flex_none().w(px(theme.widths.label)).child(
                        Toggle::checkbox(("use", at), service_name(service), flow.is_on(service))
                            .on_change(cx.processor(
                                move |this: &mut Self, on: bool, window, cx| {
                                    this.on_adding(
                                        |adding, _| {
                                            adding.on_emulators(|flow, _| flow.turn(service, on));
                                        },
                                        window,
                                        cx,
                                    );
                                },
                            )),
                    ),
                )
                .children(
                    inputs
                        .text(Field::Address(service))
                        .map(|address| div().flex_1().min_w_0().child(address)),
                )
                .into_any_element()
        });
        let services: Vec<gpui::AnyElement> = services.collect();
        body.child(text(
            &tr!(
                "Connects to the Firebase emulators. Choose the emulators to use and their \
                 addresses; each is optional."
            ),
            theme,
        ))
        .child(self.found_here(theme, cx))
        .child(rule(theme))
        .child(titled(&tr!("Emulators"), rows_of(services, theme), theme))
        .children(unencrypted(&flow.unencrypted(form), theme))
        .child(note(
            &match self.front.platform {
                PlatformKind::Desktop => tr!(
                    "An address is host:port. It may name another computer or a container, and \
                     may use https://host:port for an emulator behind a TLS proxy."
                ),
                PlatformKind::Web => web_hosts(),
            },
            theme,
        ))
        .child(titled(
            &tr!("Connection"),
            rows_of(
                any(inputs
                    .text(Field::Project)
                    .into_iter()
                    .chain(inputs.text(Field::Name)))
                .into_iter()
                .chain([self.read_only(form.read_only, cx).into_any_element()]),
                theme,
            ),
            theme,
        ))
        .children(project)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme.space.s)
                .child(environment_tag(Environment::Local))
                .child(note(
                    &tr!(
                        "An emulator connection is always tagged Local, and the tag cannot be \
                         changed."
                    ),
                    theme,
                )),
        )
    }

    /// The emulators that were found, and the search for them.
    fn found_here(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let front = &self.front;
        let part = column(theme).gap(theme.space.s).child(heading(
            &tr!("Emulators found on this computer"),
            Type::Button,
            theme,
        ));
        let web = front.platform == PlatformKind::Web;
        let info = |id: &'static str, sentence: String| {
            banner(id, Status::Info, &sentence, Vec::new(), theme)
        };
        let reaches = !web
            || front
                .browser
                .is_none_or(|(browser, secure)| can_reach_loopback(browser, secure));
        if !reaches {
            return part.child(info("loopback", loopback_blocked_notice()));
        }
        let ran = match front.emulators.discovery.last() {
            Some(Ran::Found(output)) => Some(output),
            _ => None,
        };
        let found = front.connections.found();
        let asks = web && !front.emulators.discovery.asked();
        part.when(asks, |el| {
            el.child(info("local-network", local_network_notice()))
        })
        .children(
            found
                .iter()
                .enumerate()
                .map(|(at, emulator)| self.found_one(at, emulator, theme, cx))
                .collect::<Vec<_>>(),
        )
        .child(self.discovery_controls(theme, cx))
        .when(
            web && ran.is_some_and(|output| hub_and_database_unreached(output)),
            |el| el.child(info("hub", hub_and_database_unreached_notice())),
        )
        .when(found.is_empty() && ran.is_some(), |el| {
            let (title, next) = none_found();
            el.child(info(
                "none-found",
                tr!("{title}. {next}", title = title, next = next),
            ))
        })
    }

    fn found_one(
        &self,
        at: usize,
        emulator: &FoundView,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let address = address_text(&emulator.address);
        let service = service_name(emulator.service);
        let project = emulator
            .project
            .as_ref()
            .map_or_else(|| tr!("project not named"), |project| project.shown.clone());
        let (which, typed) = (emulator.service, typed_address(&emulator.address));
        let label = tr!(
            "Use {service} at {address}",
            service = service.as_str(),
            address = address.as_str()
        );
        div()
            .id(id_of("found", &label))
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(theme.space.s)
            .child(text(
                &tr!(
                    "{service} at {address}, {project}",
                    service = service.as_str(),
                    address = address.as_str(),
                    project = project.as_str()
                ),
                theme,
            ))
            .child(
                Button::new(("use-found", at), label)
                    .height(Height::Compact)
                    .on_click(self.adds(
                        move |adding, _| {
                            adding.on_emulators(|flow, _| flow.use_address(which, typed.clone()));
                        },
                        cx,
                    )),
            )
    }

    fn emulator_result(
        &self,
        body: Div,
        flow: &Flow,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(added) = flow.added() else {
            return body;
        };
        let Some(view) = &added.connection else {
            return body;
        };
        let addresses: Vec<String> = view
            .emulators
            .iter()
            .filter(|emulator| emulator.address.not_encrypted)
            .map(|emulator| address_text(&emulator.address))
            .collect();
        body.child(banner(
            "saved",
            Status::Success,
            &tr!(
                "Connection saved: {name}. It is tagged Local.",
                name = view.name.as_str()
            ),
            Vec::new(),
            theme,
        ))
        .child(facts(
            &[(tr!("Project"), view.project_id.clone(), Type::MonoSmall)],
            self.class == LayoutClass::Compact,
            theme,
        ))
        .child(marks(view, theme))
        .children(unencrypted(&addresses, theme))
        .children(
            added
                .test
                .as_ref()
                .map(|test| self.report(test, &tr!("Emulator"), &view.project_id, theme, cx)),
        )
    }
}
