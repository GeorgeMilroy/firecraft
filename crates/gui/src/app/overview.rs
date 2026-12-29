//! The overview of a connection (UX-361): what it is, what its last test found for each service,
//! and what to do next. Opening it sends nothing to the project.

use firecraft_engine::connections::google::ServiceName as Granted;
use firecraft_engine::connections::view::{
    ConnectionView, LastTest, MethodName, Outcome, ServiceName, ServiceReport,
};
use firecraft_i18n::tr;
use firecraft_model::Category;
use firecraft_ui_core::app::connections::Lock;
use firecraft_ui_core::app::emulators::{
    address_text, not_encrypted_warning, running_sentence, running_word,
    service_name as emulator_name,
};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::saving::Keeping;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::overview::{
    credential_action, credential_kind, granted_service, lists_projects, remedy_sentence, revoking,
    tested_at,
};
use firecraft_ui_core::app::{connections, emulators, view as words_of};
use firecraft_ui_core::status::Status;
use firecraft_ui_core::{dates, wire};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Role, Stateful, Window, div, px};

use super::AppView;
use super::home::{colour_mark, guarded};
use super::parts::{
    banner, caption, card, empty, environment_tag, facts, failure, heading, id_of, line, loading,
    say, tone,
};
use crate::clipboard;
use crate::components::button::{Button, Height, Kind};
use crate::components::tag::{Tag, Tone};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

pub(super) fn service_name(service: ServiceName) -> String {
    match service {
        ServiceName::Firestore => tr!("Cloud Firestore"),
        ServiceName::Authentication => tr!("Authentication"),
        ServiceName::CloudStorage => tr!("Cloud Storage"),
        ServiceName::RealtimeDatabase => tr!("Realtime Database"),
    }
}

pub(super) const fn service_icon(service: ServiceName) -> Icon {
    match service {
        ServiceName::Firestore => Icon::Database,
        ServiceName::Authentication => Icon::User,
        ServiceName::CloudStorage => Icon::Folder,
        ServiceName::RealtimeDatabase => Icon::ListTree,
    }
}

/// How a service answered, in a word.
pub(super) fn outcome_word(outcome: Outcome) -> (Status, String) {
    match outcome {
        Outcome::Reachable => (Status::Success, tr!("Reachable")),
        Outcome::ListingWorksDataUnknown => (Status::Info, tr!("Listing works")),
        Outcome::Refused => (Status::Danger, tr!("Refused")),
        Outcome::NotGranted => (Status::Info, tr!("Not granted")),
        Outcome::Failed => (Status::Warning, tr!("Failed")),
    }
}

/// Whether nothing of the last test could be reached over the network (UX-006).
pub(super) fn is_offline(last: &LastTest) -> bool {
    !last.test.services.is_empty()
        && last.test.services.iter().all(|service| {
            service.outcome == Outcome::Failed
                && service.category == Some(Category::Network.as_str())
        })
}

/// A part of the page under its own heading.
fn part(title: &str, theme: &Theme) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space.s)
        .child(caption(title, theme))
}

/// What a part says, on its surface.
fn sheet(theme: &Theme) -> Div {
    card(theme)
        .p(theme.space.m)
        .gap(theme.space.s)
        .items_start()
}

impl AppView {
    pub(super) fn overview(
        &self,
        id: &str,
        theme: &Theme,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let Some(view) = self.front.overview.current(&self.front.connections, id) else {
            if self
                .front
                .connections
                .load()
                .is_some_and(|load| !load.is_loading())
            {
                return empty(
                    Icon::Database,
                    &tr!("No connection is open"),
                    &tr!("Open a project from Home to see its overview."),
                    None,
                    theme,
                )
                .into_any_element();
            }
            return loading("reading", &tr!("Reading the connection"), theme).into_any_element();
        };
        let environment = connections::environment(view);
        let id = view.id.clone();
        let more = view.id.clone();
        // It is shown as it was last known, and nothing is done with it (LOC-015).
        let away = self.front.connections.view(&view.id).err();
        let title = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.m)
            .child(
                div()
                    .flex_1()
                    .min_w(px(theme.widths.field))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.m)
                    .child(heading(&view.name, Type::Display, theme))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(theme.space.s)
                            .child(environment_tag(environment))
                            .children(emulators::not_encrypted(view).then(|| {
                                Tag::new("unencrypted", tr!("Not encrypted")).tone(Tone::Warning)
                            }))
                            .children(match connections::lock(view) {
                                Lock::Connection => {
                                    Some(Tag::new("lock", tr!("Read-only")).icon(Icon::Lock))
                                }
                                Lock::Database => Some(
                                    Tag::new("lock", tr!("Database read-only")).icon(Icon::Lock),
                                ),
                                Lock::None => None,
                            })
                            .children(colour_mark(view, theme)),
                    ),
            )
            .child(self.browse_button(view, cx))
            .child(guarded(
                Button::new("connection-settings", tr!("Connection settings"))
                    .icon(Icon::Settings)
                    .height(Height::Compact)
                    .on_click(self.on(Action::ConnectionSettings(id), cx)),
                away.as_deref(),
            ))
            .child(guarded(
                self.menu_button(
                    "more",
                    tr!("Actions for {name}", name = view.name.as_str()),
                    move |this| this.connection_offers(&more),
                    cx,
                ),
                away.as_deref(),
            ));
        let said: Vec<AnyElement> = self
            .trouble_banner(view, false, theme, cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .chain(self.outcomes(theme, cx))
            .collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xl)
            .child(title)
            .children((!said.is_empty()).then(|| {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.s)
                    .children(said)
            }))
            .child(self.test_part(view, theme, cx))
            .children(Self::emulator_part(view, theme))
            .child(self.project_part(view, theme, cx))
            .child(self.credential_part(view, theme, cx))
            .text_color(c.text)
            .into_any_element()
    }

    /// The banner that stays while the connection cannot be used or nothing answers (UX-006): on
    /// its overview, and with `in_tab` over what its other tabs show.
    pub(super) fn trouble_banner(
        &self,
        view: &ConnectionView,
        in_tab: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if let Some(said) = connections::said(view) {
            let mut sentence = tr!(
                "{state}. {next_step}",
                state = said.state,
                next_step = said.next_step
            );
            if let Some(times) = connections::state_clock_times(view, self.front.formatting()) {
                sentence = tr!("{before} {times}", before = sentence, times = times);
            }
            let action = credential_action(view).map(|label| {
                guarded(
                    Button::new("give-credential", label)
                        .height(Height::Compact)
                        .on_click(self.on(Action::GiveCredential(view.id.clone()), cx)),
                    self.front.blocked().as_deref(),
                )
                .into_any_element()
            });
            return Some(banner(
                "connection-state",
                said.status,
                &sentence,
                action.into_iter().collect(),
                theme,
            ));
        }
        let last = view.last_test.as_ref()?;
        if self.front.overview.running(&view.id) {
            return None;
        }
        if is_offline(last) {
            let mut said = tr!(
                "Nothing answered: no service could be reached over the network. Check the \
                 connection to the internet, then test again."
            );
            let mut codes = last.test.services.iter().filter_map(|service| service.code);
            if let Some(hint) = codes.find_map(words_of::proxy_hint) {
                said = tr!("{before} {hint}", before = said, hint = hint);
            }
            if in_tab {
                // What was read since may have come through.
                let when = tested_at(last, self.front.formatting());
                said = tr!("{before} {when}.", before = said, when = when);
            }
            // On the overview, Test again is right below.
            let again = in_tab.then(|| {
                Button::new("test-again", tr!("Test again"))
                    .icon(Icon::RefreshCw)
                    .height(Height::Compact)
                    .on_click(self.on(Action::TestConnection(view.id.clone()), cx))
                    .into_any_element()
            });
            return Some(banner(
                "offline",
                Status::Warning,
                &said,
                again.into_iter().collect(),
                theme,
            ));
        }
        (last.test.project_unknown && !in_tab).then(|| {
            banner(
                "project-unknown",
                Status::Danger,
                &tr!(
                    "Google does not know this project: every service answered that it was not \
                     found."
                ),
                Vec::new(),
                theme,
            )
        })
    }

    fn test_part(&self, view: &ConnectionView, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let running = self.front.overview.running(&view.id);
        let usable = connections::usable(view);
        let test = Button::new("test", tr!("Test again"))
            .icon(Icon::RefreshCw)
            .height(Height::Compact)
            .on_click(self.on(Action::TestConnection(view.id.clone()), cx));
        let away = self.front.connections.view(&view.id).err();
        let test = if usable {
            guarded(test, away.as_deref())
        } else {
            test.disabled(tr!(
                "It cannot be tested until it has a credential it can use."
            ))
        };
        let head = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(theme.space.s)
            .child(caption(&tr!("Connection test"), theme))
            .when(!running, |el| el.child(test));
        let failed = self
            .front
            .overview
            .failed
            .as_ref()
            .filter(|(failed, _)| *failed == view.id && !running)
            .map(|(_, report)| failure("test-failed", report, Vec::new(), theme));
        // The reason why it is not ready stands above, in place of what was found before.
        let is_ready = connections::said(view).is_none();
        let mut list = card(theme);
        if running {
            list = list.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(theme.space.m)
                    .p(theme.space.l)
                    .child(loading("testing", &tr!("Testing the connection"), theme))
                    .child(
                        // It has the ID of the one that begins it, so that the focus goes from one
                        // to the other.
                        Button::new("test", tr!("Cancel the test"))
                            .stops()
                            .height(Height::Compact)
                            .on_click(self.on(Action::CancelTest(view.id.clone()), cx)),
                    ),
            );
        } else if let Some(last) = &view.last_test {
            for (at, service) in last.test.services.iter().enumerate() {
                list = list
                    .when(at > 0, |el| el.child(line(theme)))
                    .child(self.service(view, service, theme, cx));
            }
            if !last.test.services.is_empty() {
                list = list.child(line(theme));
            }
            list = list.child(
                say(
                    &tested_at(last, self.front.formatting()),
                    Type::Caption,
                    c.text_secondary,
                    theme,
                )
                .px(theme.space.m)
                .py(theme.space.s),
            );
        } else {
            list = list.child(
                say(
                    &tr!(
                        "Not tested in this session. Opening a connection sends nothing to its \
                         project; Test again asks each service whether it can be reached."
                    ),
                    Type::Small,
                    c.text_secondary,
                    theme,
                )
                .p(theme.space.l),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .child(head)
            .children(failed)
            .when(running || is_ready, |el| el.child(list))
    }

    fn service(
        &self,
        view: &ConnectionView,
        service: &ServiceReport,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let name = service_name(service.service);
        let (status, outcome) = outcome_word(service.outcome);
        let grant = (service.outcome == Outcome::NotGranted
            && view.method == MethodName::GoogleSignIn)
            .then(|| view.credential.clone())
            .flatten()
            .map(|account| {
                let wanted: Granted = granted_service(service.service);
                guarded(
                    Button::new(
                        "grant",
                        tr!("Grant access to {service}", service = name.as_str()),
                    )
                    .height(Height::Compact)
                    .on_click(self.on(Action::GrantAccess(account, wanted), cx)),
                    self.front.blocked().as_deref(),
                )
            });
        let details = service_details(service, self.front.formatting());
        let means = (service.remedy.as_ref())
            .map(|remedy| self.remedy_means(remedy, theme, cx))
            .unwrap_or_default();
        div()
            .id(id_of("service", &name))
            .semantics(
                Role::Group,
                spoken(&tr!(
                    "{service}: {outcome}",
                    service = name.as_str(),
                    outcome = outcome.as_str()
                )),
                States::default(),
            )
            .w_full()
            .flex()
            .items_start()
            .gap(theme.space.m)
            .px(theme.space.m)
            .py(theme.space.s)
            .child(
                div()
                    .pt(theme.space.xxs)
                    .child(service_icon(service.service).draw(theme.icon_s, c.text_secondary)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(theme.space.xs)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(theme.space.m)
                            .child(say(&name, Type::Button, c.text, theme).flex_1().min_w_0())
                            .child(Tag::new("outcome", outcome).tone(tone(status))),
                    )
                    .children(
                        details
                            .iter()
                            .map(|text| say(text, Type::Small, c.text_secondary, theme)),
                    )
                    .children(means)
                    .children(grant),
            )
    }

    fn emulator_part(view: &ConnectionView, theme: &Theme) -> Option<Div> {
        if view.method != MethodName::Emulator {
            return None;
        }
        let c = theme.colors;
        let open: Vec<String> = view
            .emulators
            .iter()
            .filter(|emulator| emulator.address.not_encrypted)
            .map(|emulator| address_text(&emulator.address))
            .collect();
        let warning = (!open.is_empty()).then(|| {
            banner(
                "not-encrypted",
                Status::Warning,
                &not_encrypted_warning(&open.join(", ")),
                Vec::new(),
                theme,
            )
        });
        let mut list = card(theme);
        for (at, emulator) in view.emulators.iter().enumerate() {
            let (status, word) = running_word(emulator.running);
            list = list.when(at > 0, |el| el.child(line(theme))).child(
                div()
                    .id(("emulator", at))
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(theme.space.m)
                    .px(theme.space.m)
                    .py(theme.space.s)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme.space.xs)
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap(theme.space.m)
                                    .child(
                                        say(
                                            &emulator_name(emulator.service),
                                            Type::Button,
                                            c.text,
                                            theme,
                                        )
                                        .flex_1()
                                        .min_w_0(),
                                    )
                                    .child(Tag::new("running", word).tone(tone(status))),
                            )
                            .child(say(
                                &address_text(&emulator.address),
                                Type::MonoSmall,
                                c.text_secondary,
                                theme,
                            ))
                            .children(running_sentence(emulator).map(|sentence| {
                                say(&sentence, Type::Small, c.text_secondary, theme)
                            })),
                    ),
            );
        }
        Some(part(&tr!("Emulators"), theme).children(warning).child(list))
    }

    fn project_part(&self, view: &ConnectionView, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let refreshing = self.front.overview.is_refreshing(&view.id);
        let gone = view.project_gone.then(|| {
            banner(
                "project-gone",
                Status::Warning,
                &tr!(
                    "Its project, {project}, was not in the last list of projects its credential can \
                     reach: the project may have been deleted, or the account may have lost access \
                     to it. The connection is kept; remove it from its menu if the project is gone \
                     for good.",
                    project = view.project_id.as_str()
                ),
                Vec::new(),
                theme,
            )
        });
        let refreshed = self
            .front
            .overview
            .refreshed
            .as_ref()
            .filter(|(id, _, _)| *id == view.id && !refreshing)
            .map(|(_, status, sentence)| banner("refreshed", *status, sentence, Vec::new(), theme));
        let refresh = lists_projects(view).then(|| {
            let reading = tr!("Reading the project list");
            let button = Button::new("refresh-projects", tr!("Refresh the project list"))
                .icon(Icon::RefreshCw)
                .height(Height::Compact)
                .on_click(self.on(Action::RefreshProjects(view.id.clone()), cx));
            // The button stays, and the focus on it.
            let button = guarded(button, refreshing.then_some(reading.as_str()));
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme.space.m)
                .child(button)
                .children(refreshing.then(|| loading("refreshing", &reading, theme)))
        });
        part(&tr!("Project"), theme)
            .children(gone)
            .children(refreshed)
            .child(facts(
                &[
                    (tr!("Project ID"), view.project_id.clone(), Type::Mono),
                    (tr!("Account"), connections::principal(view), Type::Small),
                    (
                        tr!("Default database"),
                        view.default_database.clone(),
                        Type::Mono,
                    ),
                ],
                self.drawn_class() == LayoutClass::Compact,
                theme,
            ))
            .children(refresh.map(|refresh| div().flex().child(refresh)))
    }

    fn credential_part(&self, view: &ConnectionView, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let (now, formatting) = (self.front.now(), self.front.formatting());
        let mut rows = vec![
            (tr!("Kind"), credential_kind(view.method), Type::Small),
            (
                tr!("Added"),
                view.added.map_or_else(
                    || tr!("Not known: it was added before FireCraft kept the date"),
                    |at| dates::when(at, now, formatting),
                ),
                Type::Small,
            ),
            (
                tr!("Last used"),
                view.last_used.map_or_else(
                    || tr!("Not since FireCraft started"),
                    |at| dates::when(at, now, formatting),
                ),
                Type::Small,
            ),
        ];
        if let Some(gcloud) = &view.gcloud {
            rows.push((
                tr!("Program"),
                gcloud.location.as_ref().map_or_else(
                    || tr!("Not known until the connection is used"),
                    |location| location.details.clone(),
                ),
                Type::MonoSmall,
            ));
        }
        let (sentence, page) = revoking(view.method, &view.project_id);
        part(&tr!("Credential"), theme)
            .children(self.gcloud(view, theme, cx))
            .child(facts(
                &rows,
                self.drawn_class() == LayoutClass::Compact,
                theme,
            ))
            .child(say(&sentence, Type::Small, c.text_secondary, theme).pt(theme.space.xs))
            .children(page.map(|page| self.page(&page, theme, cx)))
            .children(self.saved_here(view, theme, cx))
    }

    /// Whether the key is saved in this browser, or saving it (SEC-076).
    fn saved_here(
        &self,
        view: &ConnectionView,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let keeping = self.front.keeping(view)?;
        let why = match &keeping {
            Keeping::Not(why) => Some(why.as_str()),
            Keeping::Saved | Keeping::Offered => None,
        };
        let said = if keeping == Keeping::Saved {
            tr!("The key is saved in this browser, protected by your passphrase.")
        } else {
            tr!("The key is kept for this session only.")
        };
        let save = (keeping != Keeping::Saved).then(|| {
            let save = Button::new("save-key", tr!("Save on this device…"))
                .height(Height::Compact)
                .on_click(self.on(Action::SaveKey(view.id.clone()), cx));
            guarded(save, why)
        });
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.s)
                .pt(theme.space.xs)
                .child(say(&said, Type::Small, theme.colors.text_secondary, theme))
                .children(save),
        )
    }

    /// What the Google Cloud CLI's account asks of the user.
    fn gcloud(
        &self,
        view: &ConnectionView,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = theme.colors;
        let overview = &self.front.overview;
        let mut said: Vec<AnyElement> = Vec::new();
        let Some(gcloud) = &view.gcloud else {
            return said;
        };
        if let Some((_, problem)) = overview
            .principal_problem
            .as_ref()
            .filter(|(id, _)| *id == view.id)
        {
            said.push(
                banner(
                    "principal-problem",
                    Status::Danger,
                    problem,
                    Vec::new(),
                    theme,
                )
                .into_any_element(),
            );
        }
        if let Some(offered) = gcloud
            .offered_principal
            .as_ref()
            .filter(|_| view.principal.is_none())
        {
            let offer = (view.id.clone(), offered.details.clone());
            if overview.waiting.contains(&offer) {
                said.push(
                    say(
                        &tr!(
                            "The account stays unknown: {address} is not offered again until \
                             FireCraft starts again, and another account is offered as soon as the \
                             Google Cloud CLI names one.",
                            address = offered.shown.as_str()
                        ),
                        Type::Small,
                        c.text_secondary,
                        theme,
                    )
                    .into_any_element(),
                );
            } else {
                let busy = overview
                    .is_confirming(&view.id)
                    .then(|| tr!("Wait until the account is confirmed."));
                let use_it = Button::new("use-account", tr!("Use this account"))
                    .kind(Kind::Primary)
                    .height(Height::Compact)
                    .on_click(self.on(Action::ConfirmAccount(view.id.clone()), cx));
                let wait = Button::new("keep-waiting", tr!("Keep waiting"))
                    .height(Height::Compact)
                    .on_click(self.on(Action::KeepWaiting(view.id.clone()), cx));
                said.push(
                    banner(
                        "offered-account",
                        Status::Info,
                        &tr!(
                            "The Google Cloud CLI's token now names the account {address}, and this \
                             connection's account is not known yet. Use this account as its account? \
                             From then on a token of another account is not used.",
                            address = offered.shown.as_str()
                        ),
                        vec![
                            guarded(use_it, busy.as_deref()).into_any_element(),
                            guarded(wait, busy.as_deref()).into_any_element(),
                        ],
                        theme,
                    )
                    .into_any_element(),
                );
            }
        }
        if let Some(mismatch) = &gcloud.mismatch {
            let busy = overview
                .switch
                .is_some()
                .then(|| tr!("Wait until the account is switched or the switch is cancelled."));
            let switch = Button::new("switch-account", tr!("Use this account"))
                .height(Height::Compact)
                .on_click(self.on(Action::SwitchAccount(view.id.clone()), cx));
            said.push(
                banner(
                    "mismatch",
                    Status::Danger,
                    &tr!(
                        "The Google Cloud CLI's token belongs to {account}, not to this connection's \
                         account {principal}, so it is not used. Sign the Google Cloud CLI in to \
                         {principal} again, in your own terminal, or use {account} for this connection.",
                        account = mismatch.account.shown.as_str(),
                        principal = mismatch.principal.shown.as_str()
                    ),
                    vec![guarded(switch, busy.as_deref()).into_any_element()],
                    theme,
                )
                .into_any_element(),
            );
        }
        if let Some((_, sentence)) = overview.switched.as_ref().filter(|(id, _)| *id == view.id) {
            said.push(
                banner("switched", Status::Success, sentence, Vec::new(), theme).into_any_element(),
            );
        }
        if let Some(command) = gcloud.command {
            said.push(
                sheet(theme)
                    .gap(theme.space.s)
                    .child(say(
                        &tr!("Run this in your own terminal, then test again:"),
                        Type::Small,
                        c.text,
                        theme,
                    ))
                    .child(say(command, Type::Mono, c.text, theme))
                    .child(copy_button(
                        "copy-command",
                        tr!("Copy the command"),
                        command,
                    ))
                    .child(say(
                        &tr!("FireCraft never runs this command for you."),
                        Type::Small,
                        c.text_secondary,
                        theme,
                    ))
                    .into_any_element(),
            );
        }
        said
    }

    /// An address in full, with buttons that copy it and, where the platform can, open it.
    pub(super) fn page(&self, page: &str, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let address = page.to_owned();
        let open = self.front.opener.is_some().then(|| {
            Button::new("open-page", tr!("Open in your browser"))
                .icon(Icon::ExternalLink)
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .tip(address.clone())
                .on_click(cx.listener(move |this, _, _, _| this.front.open_page(&address)))
        });
        div()
            .id(id_of("page", page))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .child(say(page, Type::MonoSmall, theme.colors.text_secondary, theme).w_full())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.s)
                    .child(
                        copy_button("copy-page", tr!("Copy the address"), page)
                            .kind(Kind::Secondary),
                    )
                    .children(open.map(|open| open.kind(Kind::Secondary))),
            )
            .into_any_element()
    }
}

/// Copies `text`, which is no secret, when it is pressed.
pub(super) fn copy_button(id: &'static str, label: String, text: &str) -> Button {
    let text = text.to_owned();
    Button::new(id, label)
        .icon(Icon::Copy)
        .kind(Kind::Quiet)
        .height(Height::Compact)
        .on_click(move |_, _, cx| clipboard::write(text.clone(), cx).detach())
}

/// What the test found of a service, in sentences.
pub(super) fn service_details(
    service: &ServiceReport,
    formatting: dates::Formatting<'_>,
) -> Vec<String> {
    let mut said = Vec::new();
    if service.outcome == Outcome::ListingWorksDataUnknown {
        said.push(tr!(
            "Its instances can be listed; whether this credential can read their data is not known."
        ));
    }
    if service.outcome == Outcome::NotGranted {
        said.push(connections::not_granted());
    }
    if let Some(category) = service.category.and_then(connections::category_of) {
        let problem = words_of::category_name(category);
        said.push(match (category, service.code) {
            (Category::Network, _) => tr!("{problem}: nothing answered.", problem = problem),
            (_, Some(code)) => tr!("{problem}, code {code}.", problem = problem, code = code),
            (_, None) => tr!("{problem}.", problem = problem),
        });
    }
    said.extend(service.code.and_then(words_of::proxy_hint));
    if service.code == Some(wire!("auth.token.clock_wrong")) {
        said.push(tr!(
            "This computer's clock is too far from Google's: set it to the right time, with \
             its time zone, then test again."
        ));
    }
    said.extend(connections::clock_times(
        service.device_time,
        service.google_time,
        formatting,
    ));
    if let Some(permission) = &service.permission {
        said.push(tr!(
            "Missing permission: {permission}",
            permission = permission.shown.as_str()
        ));
    }
    if let Some(api) = &service.api {
        said.push(tr!("API: {api}", api = api.shown.as_str()));
    }
    said.extend(
        service
            .remedy
            .as_ref()
            .and_then(|remedy| remedy_sentence(remedy, service)),
    );
    said
}
