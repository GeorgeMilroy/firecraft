//! The Google Cloud CLI's sign-in: the program's location, its account and the project it is kept
//! with (spec 003, section 5).

use firecraft_engine::commands::gcloud::{GcloudAnswer, GcloudAsks, GcloudDecision};
use firecraft_i18n::tr;
use firecraft_ui_core::app::add::gcloud::Failure;
use firecraft_ui_core::app::add::{Form, words as said};
use firecraft_ui_core::app::front::Front;
use firecraft_ui_core::app::front::adding::gcloud::{Flow, Listing, Step};
use firecraft_ui_core::app::front::adding::{Adding, Field};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{Context, Div};

use super::{Inputs, Main, any, data, named, note, rule, text};
use crate::app::AppView;
use crate::app::home::guarded;
use crate::app::overview::copy_button;
use crate::app::parts::{banner, labelled, loading, rows_of};
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::icons::Icon;
use crate::theme::Theme;

/// Whether the program waits to be run: the focus is then not on what runs it.
pub(super) const fn asks_to_run(flow: &Flow) -> bool {
    matches!(flow.step(), Step::Location(_))
}

pub(super) fn main(flow: &Flow, form: &Form, blocked: Option<String>) -> Option<Main> {
    match flow.step() {
        // Not the one bright button: running a program with the account is no small thing.
        Step::Location(_) => {
            Some(Main::new(tr!("Run this program"), blocked).look(Look::Secondary))
        }
        Step::Account(_) => {
            let missing = if form.project().is_none() {
                Some(tr!("Enter the project ID first."))
            } else {
                form.tag()
                    .is_none()
                    .then(|| tr!("Choose an environment tag first."))
            };
            Some(Main::new(tr!("Keep and test"), blocked.or(missing)))
        }
        Step::Failed(_) | Step::Declined => {
            Some(Main::new(tr!("Start again"), None).look(Look::Secondary))
        }
        Step::Examining
        | Step::Running
        | Step::Answering(_)
        | Step::Added(_)
        | Step::Confirmed(_) => None,
    }
}

/// Does what the main button says.
pub(super) fn confirm(flow: &mut Flow, form: &Form, front: &Front) {
    match flow.step() {
        Step::Location(_) => flow.run(front),
        Step::Account(_) => flow.answer(GcloudAnswer::Keep, form, front),
        Step::Failed(_) | Step::Declined => flow.start_again(front),
        _ => {}
    }
}

impl AppView {
    /// The button beside the main one.
    pub(super) fn gcloud_beside(&self, flow: &Flow, cx: &mut Context<Self>) -> Option<Button> {
        matches!(flow.step(), Step::Account(_)).then(|| {
            Button::new("decline", tr!("Decline")).on_click(self.adds(
                |adding, front| {
                    adding.on_gcloud(|flow, form| {
                        flow.answer(GcloudAnswer::Decline, form, front);
                    });
                },
                cx,
            ))
        })
    }

    pub(super) fn gcloud_step(
        &self,
        body: Div,
        flow: &Flow,
        adding: &Adding,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        match flow.step() {
            Step::Examining => body
                .child(loading(
                    "examining",
                    &tr!("Looking at the Google Cloud CLI"),
                    theme,
                ))
                .child(note(
                    &tr!("Nothing is run until you confirm the program's location."),
                    theme,
                )),
            Step::Location(decision) => {
                let body = location_step(body, decision, theme).child(rule(theme));
                self.other_location(body, inputs, theme, cx)
            }
            Step::Running => body.child(loading(
                "running",
                &tr!("Running the Google Cloud CLI to learn whose token it prints"),
                theme,
            )),
            Step::Answering(_) => body.child(loading(
                "answering",
                &tr!("Testing the connection to each service"),
                theme,
            )),
            Step::Account(decision) => {
                self.account_step(body, flow, decision, adding, inputs, theme, cx)
            }
            Step::Added(output) => {
                let project = adding.form.project.trim();
                body.when(output.connection.is_none(), |el| {
                    el.child(banner(
                        "not-saved",
                        Status::Warning,
                        &tr!(
                            "Nothing was saved: Google does not know the project {project} for \
                             this account. Start again with another project ID.",
                            project = project
                        ),
                        Vec::new(),
                        theme,
                    ))
                })
                .map(|el| self.saved(el, output, project, theme, cx))
                .children(
                    output
                        .notices
                        .iter()
                        .map(|notice| note(&said::notice(*notice), theme)),
                )
            }
            Step::Declined => body.child(banner(
                "declined",
                Status::Info,
                &tr!("Nothing was kept. The Google Cloud CLI's sign-in is as it was."),
                Vec::new(),
                theme,
            )),
            Step::Failed(failed) => {
                let body = failed_step(body, failed, theme).child(rule(theme));
                self.other_location(body, inputs, theme, cx)
            }
            Step::Confirmed(count) => body.child(banner(
                "confirmed",
                Status::Success,
                &tr!(
                    one: "The location was confirmed again: {count} connection runs this program from now on. Test it again to use it.",
                    other: "The location was confirmed again: {count} connections run this program from now on. Test them again to use them.",
                    count = *count,
                ),
                Vec::new(),
                theme,
            )),
        }
    }

    fn other_location(
        &self,
        body: Div,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let empty = inputs
            .text(Field::Location)
            .is_none_or(|field| field.read(cx).is_blank())
            .then(|| tr!("Type the full path first."));
        body.child(rows_of(any(inputs.text(Field::Location)), theme))
            .child(guarded(
                Button::new("use-location", tr!("Use this location")).on_click(self.adds(
                    |adding, front| adding.on_gcloud(|flow, _| flow.use_location(front)),
                    cx,
                )),
                empty.as_deref(),
            ))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one step of the dialog, as the others"
    )]
    fn account_step(
        &self,
        body: Div,
        flow: &Flow,
        decision: &GcloudDecision,
        adding: &Adding,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let account = decision.account.as_ref();
        let known = account.and_then(|account| account.address.as_ref());
        body.map(|el| match known {
            Some(address) => el
                .child(text(
                    &tr!("The Google Cloud CLI's token belongs to this account:"),
                    theme,
                ))
                .child(data(&address.shown, theme))
                .when(
                    account.is_some_and(|account| account.service_account),
                    |el| el.child(note(&tr!("It is a service account."), theme)),
                ),
            None => el.child(text(
                &tr!(
                    "The account the token belongs to could not be learned. The connection's \
                     account is then shown as Unknown until a later token names it."
                ),
                theme,
            )),
        })
        .child(note(
            &tr!(
                one: "Keep it with a project and an environment tag, or decline. Nothing is saved until you choose. The choice waits up to {count} minute; then it is dropped, and you start again.",
                other: "Keep it with a project and an environment tag, or decline. Nothing is saved until you choose. The choice waits up to {count} minutes; then it is dropped, and you start again.",
                count = decision.expires_in_minutes,
            ),
            theme,
        ))
        .child(rule(theme))
        .map(|el| self.account_projects(el, flow, adding, theme, cx))
        .map(|el| self.common_settings(el, &[Field::Project], adding, inputs, theme, cx))
    }

    /// The projects of the account, once they were asked for.
    fn account_projects(
        &self,
        body: Div,
        flow: &Flow,
        adding: &Adding,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        match flow.listing() {
            Listing::None => body.child(
                Button::new("list-projects", tr!("List the account's projects"))
                    .icon(Icon::Search)
                    .on_click(self.adds(
                        |adding, front| adding.on_gcloud(|flow, _| flow.list_projects(front)),
                        cx,
                    )),
            ),
            Listing::Running(_) => body.child(loading(
                "listing",
                &tr!("Listing the account's projects"),
                theme,
            )),
            Listing::Refused(refused) => body.child(banner(
                "refused",
                Status::Warning,
                refused,
                Vec::new(),
                theme,
            )),
            Listing::Listed(projects, _) if projects.is_empty() => body.child(text(
                &tr!(
                    "The account reaches no Firebase project. Type a project ID, or add Firebase \
                     to a project in the Firebase console first."
                ),
                theme,
            )),
            Listing::Listed(projects, complete) => {
                let items = projects
                    .iter()
                    .enumerate()
                    .map(|(at, project)| Item::new(named("project", project, at), project.clone()))
                    .collect();
                let chosen = projects
                    .iter()
                    .position(|project| project == adding.form.project.trim());
                let listed = projects.clone();
                body.child(labelled(
                    &tr!("The account's projects"),
                    Choice::radios(
                        "project-choice",
                        tr!("The account's projects"),
                        items,
                        chosen,
                    )
                    .on_choose(cx.processor(
                        move |this: &mut Self, at: usize, window, cx| {
                            let project = listed.get(at).cloned().unwrap_or_default();
                            this.on_adding(|adding, _| adding.form.project = project, window, cx);
                        },
                    )),
                    self.class == LayoutClass::Compact,
                    theme,
                ))
                .when(!complete, |el| {
                    el.child(note(
                        &tr!("The listing is incomplete: type the project ID if it is not here."),
                        theme,
                    ))
                })
            }
        }
    }
}

fn location_step(body: Div, decision: &GcloudDecision, theme: &Theme) -> Div {
    let intro = if decision.again {
        tr!(
            "The program at the confirmed location changed since you confirmed it, so it was not \
             run. Running it lets that program act with your Google account, so confirm it again \
             only if you updated or reinstalled the Google Cloud CLI yourself:"
        )
    } else {
        tr!(
            "FireCraft found the Google Cloud CLI here. Running it lets that program act with \
             your Google account, so confirm only the program you installed:"
        )
    };
    body.child(text(&intro, theme))
        .child(data(&decision.location.details, theme))
        .when_some(decision.real_path.as_ref(), |el, real| {
            el.child(text(
                &tr!("It leads to this file, which is what runs:"),
                theme,
            ))
            .child(data(&real.details, theme))
        })
        .when(decision.group_can_write, |el| {
            el.child(banner(
                "group",
                Status::Warning,
                &tr!(
                    "A group of users other than you can change this program or its folder: \
                     anyone in it could change what runs with your account."
                ),
                Vec::new(),
                theme,
            ))
        })
        .when(decision.asks == GcloudAsks::ConfirmLocation, |el| {
            el.child(note(
                &tr!(
                    "Run this program confirms this full path. FireCraft runs it once to read its \
                     version and print a token, and runs nothing else."
                ),
                theme,
            ))
        })
}

fn failed_step(body: Div, failed: &Failure, theme: &Theme) -> Div {
    body.child(banner(
        "failed",
        Status::Danger,
        &failed.text,
        Vec::new(),
        theme,
    ))
    .when_some(failed.command.as_ref(), |el, command| {
        el.child(data(command, theme))
            .child(
                copy_button("copy-command", tr!("Copy the command"), command)
                    .height(Height::Compact),
            )
            .child(note(
                &tr!("FireCraft never runs this command for you."),
                theme,
            ))
    })
}
