//! Signing in with a Google account: its OAuth client, the services, the wait for the browser
//! and the decision about the account (spec 003, section 4).

use firecraft_engine::commands::google::{Answer, DecisionKind, DecisionView};
use firecraft_engine::connections::google::{MANUAL_REVOCATION_PAGE, ServiceGrant, ServiceName};
use firecraft_i18n::tr;
use firecraft_ui_core::app::add::google::{
    API_LIBRARY_PAGE, CLIENTS_PAGE, Ending, PERSONAL_MODE_PAGE, SERVICES, allows, scopes_of,
    service_name, shown_address,
};
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::front::Front;
use firecraft_ui_core::app::front::adding::google::{Answered, Flow, Purpose, Step, Supplied};
use firecraft_ui_core::app::front::adding::{Field, Secret};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{Context, Div, div};

use super::{Inputs, Main, any, column, data, named, note, rule, text};
use crate::app::AppView;
use crate::app::home::guarded;
use crate::app::parts::{banner, card, facts, labelled, line, loading, rows_of, say, tone};
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::components::tag::Tag;
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

pub(super) fn main(flow: &Flow, blocked: Option<String>) -> Option<Main> {
    match flow.step() {
        Step::Loading | Step::Supply | Step::Waiting | Step::Answered(_) => None,
        Step::Clients => Some(Main::new(
            tr!("Continue"),
            blocked.or_else(|| {
                flow.is_removing()
                    .then(|| tr!("Wait until the client is removed."))
            }),
        )),
        Step::Review(_) => Some(Main::new(
            tr!("Save the client"),
            blocked.or_else(|| {
                if flow.is_saving() {
                    Some(tr!("Wait until the client is saved."))
                } else {
                    flow.is_unnamed()
                        .then(|| tr!("Give the client a name first."))
                }
            }),
        )),
        Step::Services => {
            let missing = matches!(flow.purpose(), Purpose::Grant(_)) && flow.grant.is_none();
            Some(
                Main::new(
                    tr!("Continue in your browser"),
                    blocked.or_else(|| missing.then(|| tr!("Choose a service to grant first."))),
                )
                .icon(Icon::ExternalLink),
            )
        }
        Step::Ended(_) => Some(Main::new(tr!("Sign in again"), blocked)),
        Step::Decision(decision) => Some(Main::new(
            match decision.asks {
                DecisionKind::KeepNewAccount => tr!("Keep this account"),
                DecisionKind::ReplaceOrKeep => tr!("Use the new grant"),
            },
            answering(flow),
        )),
    }
}

fn answering(flow: &Flow) -> Option<String> {
    flow.is_answering()
        .then(|| tr!("Wait for the answer to be taken in."))
}

/// Does what the main button says.
pub(super) fn confirm(flow: &mut Flow, front: &Front) {
    match flow.step() {
        Step::Clients => flow.to_services(),
        Step::Review(_) => flow.save(front),
        Step::Services => flow.sign_in(front),
        Step::Ended(_) => flow.retry(front),
        Step::Decision(decision) => {
            let answer = match decision.asks {
                DecisionKind::KeepNewAccount => Answer::Keep,
                DecisionKind::ReplaceOrKeep => Answer::Replace,
            };
            flow.answer(answer, front);
        }
        Step::Loading | Step::Supply | Step::Waiting | Step::Answered(_) => {}
    }
}

/// Whether Google granted a service.
fn granted_tag(granted: bool) -> Tag {
    if granted {
        Tag::new("granted", tr!("Granted")).tone(tone(Status::Success))
    } else {
        Tag::new("granted", tr!("Not granted")).tone(tone(Status::Info))
    }
}

impl AppView {
    /// The button beside the main one.
    pub(super) fn google_beside(&self, flow: &Flow, cx: &mut Context<Self>) -> Option<Button> {
        match flow.step() {
            Step::Supply if flow.has_clients() => Some(
                Button::new("back", tr!("Back to the clients"))
                    .on_click(self.adds(|adding, _| adding.on_google(Flow::back_to_clients), cx)),
            ),
            Step::Review(_) => {
                let waits = flow
                    .is_saving()
                    .then(|| tr!("Wait until the client is saved."));
                Some(guarded(
                    Button::new("another", tr!("Use another client")).on_click(
                        self.adds(|adding, _| adding.on_google(Flow::another_client), cx),
                    ),
                    waits.as_deref(),
                ))
            }
            Step::Waiting => Some(
                Button::new("stop", tr!("Stop waiting"))
                    .stops()
                    .on_click(self.adds(|adding, _| adding.on_google(Flow::stop_waiting), cx)),
            ),
            Step::Decision(decision) => {
                let (label, answer) = match decision.asks {
                    DecisionKind::KeepNewAccount => (tr!("Don't keep"), Answer::Decline),
                    DecisionKind::ReplaceOrKeep => {
                        (tr!("Keep the earlier grant"), Answer::KeepHeld)
                    }
                };
                Some(guarded(
                    Button::new("decline", label).on_click(self.adds(
                        move |adding, front| {
                            adding.on_google(|flow| flow.answer(answer, front));
                        },
                        cx,
                    )),
                    answering(flow).as_deref(),
                ))
            }
            _ => None,
        }
    }

    pub(super) fn google_step(
        &self,
        body: Div,
        flow: &Flow,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        match flow.step() {
            Step::Loading => body.child(loading(
                "clients",
                &tr!("Reading the saved OAuth clients"),
                theme,
            )),
            Step::Clients => self.clients_step(body, flow, theme, cx),
            Step::Supply => self.supply_step(body, flow, inputs, theme, cx),
            Step::Review(supplied) => review_step(body, flow, supplied, inputs, theme),
            Step::Services => self.services_step(body, flow, theme, cx),
            Step::Waiting => body
                .child(loading(
                    "waiting",
                    &tr!("Waiting for your answer in the browser"),
                    theme,
                ))
                .child(note(
                    &if matches!(flow.purpose(), Purpose::Grant(_)) {
                        tr!(
                            "Google's page is open in your browser. Sign in there with the same \
                             account and allow the service; FireCraft waits up to five minutes."
                        )
                    } else {
                        tr!(
                            "Google's page is open in your browser. Sign in there and choose what \
                             to allow; FireCraft waits up to five minutes. Nothing is saved until \
                             you decide here."
                        )
                    },
                    theme,
                )),
            Step::Ended(ending) => self.ended_step(body, ending, theme, cx),
            Step::Decision(decision) => decision_step(body, decision, theme),
            Step::Answered(answered) => self.answered_step(body, answered, theme, cx),
        }
    }

    fn clients_step(&self, body: Div, flow: &Flow, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let items = flow
            .clients()
            .iter()
            .enumerate()
            .map(|(at, client)| {
                Item::new(
                    named("client", &client.id, at),
                    tr!(
                        "{name} ({start}…)",
                        name = client.name.as_str(),
                        start = client.chooser_label.as_str()
                    ),
                )
            })
            .collect();
        let body = body
            .child(text(
                &tr!("Choose the OAuth client to sign in with."),
                theme,
            ))
            .child(labelled(
                &tr!("OAuth client"),
                Choice::radios(
                    "client-choice",
                    tr!("OAuth client"),
                    items,
                    Some(flow.chosen()),
                )
                .on_choose(cx.processor(
                    |this: &mut Self, at: usize, window, cx| {
                        this.on_adding(
                            |adding, _| adding.on_google(|flow| flow.choose_client(at)),
                            window,
                            cx,
                        );
                    },
                )),
                self.class == LayoutClass::Compact,
                theme,
            ));
        let Some(client) = flow.client() else {
            return body;
        };
        let body = body.child(facts(
            &[(tr!("Client ID"), client.client_id.clone(), Type::MonoSmall)],
            self.class == LayoutClass::Compact,
            theme,
        ));
        let busy = flow.is_removing().then(|| tr!("Wait until it is removed."));
        if flow.asks_remove {
            let keep = Button::new("keep-client", tr!("Keep the client"))
                .height(Height::Compact)
                .on_click(self.adds(
                    |adding, _| adding.on_google(|flow| flow.asks_remove = false),
                    cx,
                ));
            let remove = Button::new("remove-client", tr!("Remove the client"))
                .kind(Look::Danger)
                .icon(Icon::Trash)
                .height(Height::Compact)
                .on_click(self.adds(
                    |adding, front| adding.on_google(|flow| flow.remove_client(front)),
                    cx,
                ));
            return body.child(banner(
                "remove",
                Status::Warning,
                &tr!(
                    "Remove the client {name} from this device? Its secret is destroyed. This \
                     cannot be undone.",
                    name = client.name.as_str()
                ),
                vec![
                    keep.into_any_element(),
                    guarded(remove, busy.as_deref()).into_any_element(),
                ],
                theme,
            ));
        }
        let in_use = (!client.accounts.is_empty()).then(|| {
            let accounts: Vec<String> = client
                .accounts
                .iter()
                .map(|account| shown_address(account.address.as_ref()))
                .collect();
            tr!(
                "The client {name} is used by {accounts}. Sign those accounts out first, from \
                 Home.",
                name = client.name.as_str(),
                accounts = connections::some_of(&accounts)
            )
        });
        body.child(
            div()
                .flex()
                .flex_wrap()
                .gap(theme.space.s)
                .child(
                    Button::new("another-client", tr!("Add another client"))
                        .icon(Icon::Plus)
                        .height(Height::Compact)
                        .on_click(
                            self.adds(|adding, _| adding.on_google(Flow::another_client), cx),
                        ),
                )
                .child(guarded(
                    Button::new("remove-this", tr!("Remove this client"))
                        .kind(Look::Quiet)
                        .icon(Icon::Trash)
                        .height(Height::Compact)
                        .on_click(self.adds(
                            |adding, _| adding.on_google(|flow| flow.asks_remove = true),
                            cx,
                        )),
                    in_use.as_deref().or(busy.as_deref()),
                )),
        )
        .children(in_use.as_ref().map(|in_use| note(in_use, theme)))
    }

    fn supply_step(
        &self,
        body: Div,
        flow: &Flow,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let wait = || {
            flow.is_reading()
                .then(|| tr!("Wait for the file being read."))
        };
        let id = inputs
            .text(Field::ClientId)
            .is_none_or(|field| field.read(cx).is_blank());
        let missing = if id {
            tr!("Type the client ID first.")
        } else {
            tr!("Type or paste the client secret first.")
        };
        let typed = self
            .front
            .adding_blocked()
            .or_else(wait)
            .or_else(|| (id || inputs.is_blank(Secret::ClientSecret, cx)).then_some(missing));
        body.child(text(
            &tr!(
                "FireCraft has no OAuth client of its own: you create one, once, in a Google \
                 Cloud project you control. A consent page that names FireCraft therefore shows a \
                 client that someone created."
            ),
            theme,
        ))
        .map(|el| {
            self.file_input(
                el,
                (tr!("Choose the client file"), tr!("Reading the client")),
                wait(),
                theme,
                cx,
            )
        })
        .child(note(
            &tr!("Or drop the client file on this window, or paste its text:"),
            theme,
        ))
        .children(self.paste(
            Secret::ClientFile,
            tr!("Use the pasted client file"),
            tr!("Paste the client file first."),
            wait(),
            inputs,
            theme,
            cx,
        ))
        .child(rule(theme))
        .child(note(
            &tr!("Or type the client ID and the client secret:"),
            theme,
        ))
        .child(rows_of(
            any(inputs
                .text(Field::ClientId)
                .into_iter()
                .chain(inputs.secret(Secret::ClientSecret))),
            theme,
        ))
        .child(guarded(
            Button::new("use-typed", tr!("Use this ID and secret")).on_click(
                cx.listener(|this, _, window, cx| this.supply(Secret::ClientSecret, window, cx)),
            ),
            typed.as_deref(),
        ))
        .child(rule(theme))
        .child(note(
            &tr!(
                "To create one: open Clients in the Google Auth Platform of the console; choose \
                 or create a project, and register the app if it asks you to; choose Create \
                 client, then Desktop app, give it a name and choose Create; then download its \
                 JSON file at once, because the secret is shown only then."
            ),
            theme,
        ))
        .child(self.page(CLIENTS_PAGE, theme, cx))
        .child(note(
            &tr!(
                "A client in Personal mode needs no review and shows no warning, but only the \
                 Google account that created it can sign in with it: each further account needs a \
                 client of its own."
            ),
            theme,
        ))
        .child(self.page(PERSONAL_MODE_PAGE, theme, cx))
        .child(note(
            &tr!(
                "A client of an app in Testing shows a warning before you consent, and makes you \
                 sign in again every seven days."
            ),
            theme,
        ))
        .child(note(
            &tr!(
                "The Firebase Management API, and the API of each service you choose, may have to \
                 be enabled in a project; Google's answer then names the project, and FireCraft \
                 shows where to enable it."
            ),
            theme,
        ))
        .child(self.page(API_LIBRARY_PAGE, theme, cx))
    }

    fn services_step(&self, body: Div, flow: &Flow, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let account = match flow.purpose() {
            Purpose::Grant(account) => Some(account),
            _ => None,
        };
        let granted: Vec<ServiceGrant> = account
            .and_then(|account| self.front.accounts.account(account))
            .map(|account| account.services.clone())
            .unwrap_or_default();
        let body = if account.is_some() {
            body.child(text(
                &tr!(
                    "Choose the service to grant. Google asks again for what the account has \
                     granted, together with the new one."
                ),
                theme,
            ))
        } else {
            body.children(flow.client().map(|client| {
                facts(
                    &[(tr!("Client"), client.name.clone(), Type::Small)],
                    self.class == LayoutClass::Compact,
                    theme,
                )
            }))
            .child(text(
                &tr!(
                    "Choose what the account lets FireCraft do. Google's page asks for exactly \
                     these, and lets you refuse any of them."
                ),
                theme,
            ))
        };
        let mut list = card(theme);
        for (at, service) in SERVICES.into_iter().enumerate() {
            let has = granted
                .iter()
                .any(|grant| grant.service == service && grant.granted);
            let label = tr!(
                "{service} ({scope})",
                service = service_name(service),
                scope = scopes_of(service, &granted)
            );
            let choice = if account.is_some() && has {
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.s)
                    .child(say(&label, Type::Small, theme.colors.text, theme))
                    .child(granted_tag(true))
                    .into_any_element()
            } else if account.is_some() {
                Toggle::checkbox(("grant", at), label, flow.grant == Some(service))
                    .on_change(cx.processor(move |this: &mut Self, on: bool, window, cx| {
                        this.on_adding(
                            |adding, _| {
                                adding.on_google(|flow| flow.grant = on.then_some(service));
                            },
                            window,
                            cx,
                        );
                    }))
                    .into_any_element()
            } else {
                let toggle = Toggle::checkbox(("service", at), label, flow.is_selected(service));
                if service == ServiceName::Projects {
                    toggle.disabled(tr!("It is always asked for"))
                } else {
                    toggle.on_change(cx.processor(move |this: &mut Self, on: bool, window, cx| {
                        this.on_adding(
                            |adding, _| adding.on_google(|flow| flow.select(service, on)),
                            window,
                            cx,
                        );
                    }))
                }
                .into_any_element()
            };
            list = list.when(at > 0, |el| el.child(line(theme))).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.xs)
                    .px(theme.space.l)
                    .py(theme.space.m)
                    .child(choice)
                    .child(note(&allows(service), theme)),
            );
        }
        body.child(list)
            .when(*flow.purpose() == Purpose::New, |el| {
                el.child(note(
                    &tr!(
                        "A service you do not choose now can be granted at any time, from the \
                         overview of a connection of the account: its test shows the service as \
                         not granted, with Grant access beside it."
                    ),
                    theme,
                ))
            })
            .child(note(
                &tr!(
                    "What you grant belongs to the Google account, not to one connection: every \
                     connection of the account shares it."
                ),
                theme,
            ))
            .child(note(
                &tr!(
                    "A read-only connection is kept from writing by FireCraft, not by Google: the \
                     account's grant still allows writing."
                ),
                theme,
            ))
    }

    fn ended_step(&self, body: Div, ending: &Ending, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let (status, sentence) = match ending {
            Ending::Said { status, text } => (*status, text.clone()),
            Ending::NoRefreshToken => (
                Status::Warning,
                tr!(
                    "Google's answer has no refresh token, so nothing was saved. Google may be \
                     keeping an earlier grant to this client: remove FireCraft's access in your \
                     Google Account, then sign in again to get a new one."
                ),
            ),
            Ending::DifferentAccount { held, signed_in } => (
                Status::Danger,
                tr!(
                    "You signed in as {signed_in}, but this sign-in is for {held}. Nothing was \
                     saved: sign in again as {held}.",
                    signed_in = signed_in.as_str(),
                    held = held.as_str()
                ),
            ),
            Ending::Expired => (
                Status::Warning,
                tr!(
                    "This choice waited too long, so what the sign-in brought was dropped and \
                     nothing was saved. Sign in again to decide anew."
                ),
            ),
            Ending::Renewed { address } => (
                Status::Success,
                tr!(
                    "{address} is signed in again; its connections use the new grant.",
                    address = address.as_str()
                ),
            ),
        };
        let page = matches!(ending, Ending::NoRefreshToken)
            .then(|| self.page(MANUAL_REVOCATION_PAGE, theme, cx));
        body.child(banner("ended", status, &sentence, Vec::new(), theme))
            .children(page)
    }

    fn answered_step(
        &self,
        body: Div,
        answered: &Answered,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let (status, sentence, page) = match answered {
            Answered::Kept { address } => (
                Status::Success,
                tr!(
                    "{address} is kept. Home lists it, with its projects.",
                    address = address.as_str()
                ),
                None,
            ),
            Answered::Declined { page } => (
                Status::Info,
                tr!(
                    "Nothing was kept. The access you granted stays listed in your Google Account \
                     until you remove it there:"
                ),
                Some(page),
            ),
            Answered::Settled { text } => (Status::Success, text.clone(), None),
        };
        body.child(banner("answered", status, &sentence, Vec::new(), theme))
            .children(page.map(|page| self.page(page, theme, cx)))
    }
}

fn review_step(body: Div, flow: &Flow, supplied: &Supplied, inputs: &Inputs, theme: &Theme) -> Div {
    let file = supplied.file.as_deref().filter(|name| !name.is_empty());
    body.child(
        column(theme)
            .gap(theme.space.xs)
            .child(text(&tr!("The client ID, in full:"), theme))
            .child(data(&supplied.client_id, theme))
            .children(file.map(|name| note(&tr!("From the file {name}.", name = name), theme))),
    )
    .child(text(
        &tr!(
            "Use a client from a Google Cloud project that you control: whoever controls that \
             project controls the client."
        ),
        theme,
    ))
    .child(rows_of(any(inputs.text(Field::ClientName)), theme))
    .when(flow.is_saving(), |el| {
        el.child(loading("saving", &tr!("Saving the client"), theme))
    })
}

fn decision_step(body: Div, decision: &DecisionView, theme: &Theme) -> Div {
    let who = shown_address(decision.address.as_ref());
    let sentence = match decision.asks {
        DecisionKind::KeepNewAccount => tr!(
            "{address} signed in with the client {client}. Keep this account in FireCraft?",
            address = who.as_str(),
            client = decision.client_name.as_str()
        ),
        DecisionKind::ReplaceOrKeep => {
            let losing: Vec<String> = decision
                .losing
                .iter()
                .map(|service| service_name(*service))
                .collect();
            tr!(
                "{address} signed in with the client {client}, granting less than FireCraft \
                 holds: using the new grant takes away {losing}.",
                address = who.as_str(),
                client = decision.client_name.as_str(),
                losing = losing.join(", ")
            )
        }
    };
    let mut list = card(theme);
    for (at, grant) in decision.services.iter().enumerate() {
        list = list.when(at > 0, |el| el.child(line(theme))).child(
            div()
                .id(("decided", at))
                .w_full()
                .flex()
                .items_center()
                .gap(theme.space.m)
                .px(theme.space.m)
                .py(theme.space.s)
                .child(text(&service_name(grant.service), theme).flex_1().min_w_0())
                .child(granted_tag(grant.granted)),
        );
    }
    body.child(text(&sentence, theme))
        .child(list)
        .child(note(
            &tr!(
                one: "Nothing is saved until you choose. The choice waits up to {count} minute; then it is dropped, and you sign in again.",
                other: "Nothing is saved until you choose. The choice waits up to {count} minutes; then it is dropped, and you sign in again.",
                count = decision.expires_in_minutes,
            ),
            theme,
        ))
}
