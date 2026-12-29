//! Removing a credential with every connection that uses it (CON-109, SEC-007, SEC-124), from a
//! connection's menu and from its settings.
//!
//! The engine is asked first (`connections.credential_users`, which removes nothing): it answers
//! the connections that go with the credential, the same ones removing it removes, and the
//! confirmation lists exactly those, by name and tag. Cancel has the first focus, and the
//! confirmation sent is the one the engine asks for: the connection's name, which the user does
//! not type. A Google sign-in is removed by
//! signing the account out, which Home already offers; it is not built twice.

use egui::{Id, RichText, Ui};
use firecraft_engine::commands::connections::{
    CredentialUsers, CredentialUsersOutput, RemoveCredential, RemoveCredentialOutput,
    RemoveCredentialParams,
};
use firecraft_engine::connections::view::{ConnectionView, MethodName};
use firecraft_engine::{Invocation, Options};
use firecraft_i18n::tr;
use firecraft_ui_core::app::home::{key_stays, removed_with};

use super::super::connections;
use super::super::kept::ended;
use super::super::screens::Screens;
use super::super::view::{self, Load};
use super::Outcome;
use crate::components::chip::environment_tag;
use crate::components::overlay::{self, Overlay};
use crate::components::{Button, feedback};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

/// The colors the confirmation draws (UX-064).
pub const INKS: &[Ink] = &[TEXT, DATA];
const TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);
const DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);

/// What a connection's credential is removed by, or `None` when it has none to remove: a
/// `gcloud` connection uses gcloud's own sign-in, and an emulator has no credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Removal {
    /// A service account key, destroyed with its connections.
    Key,
    /// A pasted token, discarded with every connection that holds it.
    Token,
    /// A Google sign-in: **Sign out**.
    SignOut,
}

impl Removal {
    pub(crate) const fn of(view: &ConnectionView) -> Option<Self> {
        match view.method {
            MethodName::ServiceAccountKey => Some(Self::Key),
            MethodName::PastedToken => Some(Self::Token),
            MethodName::GoogleSignIn => Some(Self::SignOut),
            MethodName::Gcloud | MethodName::Emulator => None,
        }
    }

    /// What removing the credential does, in a sentence, where the action is offered.
    pub(crate) fn explained(self) -> String {
        match self {
            Self::Key => tr!("Removing the key also removes every connection that uses it."),
            Self::Token => {
                tr!("Removing the token discards it, with every connection that holds it.")
            }
            Self::SignOut => tr!(
                "A Google account is removed by signing it out, with every connection that uses it."
            ),
        }
    }

    /// The action's name, in a menu and on a button.
    pub(crate) fn action(self) -> String {
        match self {
            Self::Key => tr!("Remove key and its connections"),
            Self::Token => tr!("Remove token and its connections"),
            Self::SignOut => tr!("Sign out"),
        }
    }
}

/// What the engine said removing the credential would do: the connections that go with it, as
/// Home lists them, in Home's order. A connection the engine names that Home has not listed yet
/// is named by its ID.
#[derive(Clone, Debug)]
struct Statement {
    users: Vec<User>,
    /// How many other connections have the same key saved by themselves, or may have it.
    copies: (u64, u64),
}

impl Statement {
    /// That the same key stays saved here, or may (SEC-007).
    fn stays(&self) -> Option<String> {
        key_stays(self.copies.0, self.copies.1)
    }
}

/// One connection that goes with the credential.
#[derive(Clone, Debug)]
enum User {
    Listed(Box<ConnectionView>),
    Unlisted(String),
}

impl User {
    fn name(&self) -> String {
        match self {
            Self::Listed(view) => view.name.clone(),
            Self::Unlisted(id) => id.clone(),
        }
    }
}

impl Statement {
    fn of(output: &CredentialUsersOutput, listed: &[ConnectionView]) -> Self {
        let mut users: Vec<User> = listed
            .iter()
            .filter(|view| output.connections.contains(&view.id))
            .map(|view| User::Listed(Box::new(view.clone())))
            .collect();
        users.extend(
            output
                .connections
                .iter()
                .filter(|id| !listed.iter().any(|view| view.id == **id))
                .map(|id| User::Unlisted(id.clone())),
        );
        let key = output.key.as_ref();
        Self {
            users,
            copies: key.map_or((0, 0), |key| (key.other_copies, key.perhaps_copies)),
        }
    }
}

/// The confirmation, while it is open, and the removal on its way.
#[derive(Default)]
pub(crate) struct Flow {
    overlay: Overlay,
    /// The connection it was asked from, and the kind of its credential.
    target: Option<(ConnectionView, Removal)>,
    statement: Option<Load<Statement>>,
    asking: Option<Invocation<CredentialUsersOutput>>,
    running: Option<(Vec<String>, Invocation<RemoveCredentialOutput>)>,
}

impl Flow {
    /// Takes in what the engine answered; `listed` are the connections as Home lists them.
    pub(crate) fn follow(&mut self, listed: &[ConnectionView]) -> Option<Outcome> {
        if let Some(asking) = &mut self.asking
            && let Some(result) = ended(asking)
        {
            self.asking = None;
            let what = tr!("What removing the credential would do could not be read.");
            self.statement = Some(match result {
                Ok(output) => Load::Ready(Statement::of(&output, listed)),
                Err(error) => Load::Failed(view::report(&error, &what)),
            });
        }
        let (names, running) = self.running.as_mut()?;
        let result = ended(running)?;
        let names = connections::some_of(names);
        self.running = None;
        Some(match result {
            Ok(output) => Outcome::Done(removed_with(&output, names)),
            Err(error) => Outcome::Failed(view::stated(
                &error,
                tr!(
                    "The credential was not removed: {problem}, code {code}.",
                    problem = view::category_name(error.category()).to_lowercase(),
                    code = error.code().as_str()
                ),
            )),
        })
    }
}

/// Starts removing the credential of `view`: a key or a token asks the engine what goes and
/// opens the confirmation; a Google sign-in leads to signing its account out.
pub(crate) fn start(
    ctx: &egui::Context,
    screens: &mut Screens,
    view: &ConnectionView,
    opener: Option<egui::Id>,
) {
    let Some(removal) = Removal::of(view) else {
        return;
    };
    if removal == Removal::SignOut {
        if let Some(account) = &view.credential {
            super::super::google::sign_out(screens, account, opener);
        }
        return;
    }
    let flow = &mut screens.editing.credential;
    flow.target = Some((view.clone(), removal));
    flow.statement = Some(Load::Loading);
    flow.asking = Some(
        screens
            .engine
            .call::<CredentialUsers>(RemoveCredentialParams {
                connection: Some(view.id.clone()),
                account: None,
            }),
    );
    flow.overlay.open_for(opener);
    ctx.request_repaint();
}

fn text(ui: &mut Ui, sentence: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Body.wrapped(sentence).color(TEXT.color(&palette)));
    ui.add_space(space::S);
}

/// One connection that goes: its name, project and tag.
fn user(ui: &mut Ui, user: &User) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let User::Listed(view) = user else {
        ui.label(
            RichText::new(user.name())
                .text_style(Type::Mono.style())
                .color(DATA.color(&palette)),
        );
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(
            Type::Body
                .wrapped(view.name.as_str())
                .family(fonts::bold())
                .color(TEXT.color(&palette)),
        );
        ui.label(
            RichText::new(view.project_id.as_str())
                .text_style(Type::Mono.style())
                .color(DATA.color(&palette)),
        );
        let _ = environment_tag(ui, connections::environment(view));
    });
}

/// The confirmation (CON-109, SEC-007, SEC-124).
pub(crate) fn dialog(ctx: &egui::Context, screens: &mut Screens) {
    let flow = &mut screens.editing.credential;
    let Some((target, removal)) = flow.target.clone() else {
        return;
    };
    let statement = flow.statement.clone();
    let stays = match &statement {
        Some(Load::Ready(statement)) => statement.stays(),
        _ => None,
    };
    let title = match removal {
        Removal::Token => tr!("Remove the token of {name}?", name = target.name.as_str()),
        _ => tr!("Remove the key of {name}?", name = target.name.as_str()),
    };
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("remove-credential-dialog")),
        &title,
        &mut flow.overlay,
        |ui| {
            match removal {
                Removal::Token => text(
                    ui,
                    &tr!(
                        "The pasted token is discarded, and every connection that holds it is \
                         removed from this device with its settings:"
                    ),
                ),
                // Another connection has the same key saved, so it is not said to be destroyed.
                _ if stays.is_some() => text(
                    ui,
                    &tr!(
                        "The credential with the service account key {principal} is removed, and \
                         every connection that uses it is removed with its settings:",
                        principal = connections::principal(&target)
                    ),
                ),
                _ => text(
                    ui,
                    &tr!(
                        "The service account key {principal} is destroyed on this device, and \
                         every connection that uses it is removed with its settings:",
                        principal = connections::principal(&target)
                    ),
                ),
            }
            match &statement {
                None | Some(Load::Loading) => {
                    view::loading(ui, &tr!("Reading what removing it would do"));
                }
                Some(Load::Failed(report)) => {
                    let _ = feedback::error_panel(ui, report);
                }
                Some(Load::Ready(statement)) => {
                    // Exactly the connections the engine removes with it.
                    for one in &statement.users {
                        user(ui, one);
                    }
                    ui.add_space(space::S);
                    let count = statement.users.len();
                    let what = if stays.is_some() {
                        tr!(
                            one: "{count} connection is removed with the credential. This cannot be undone.",
                            other: "{count} connections are removed with the credential. This cannot be undone.",
                            count = count,
                        )
                    } else {
                        tr!(
                            one: "{count} connection is removed, and the credential is destroyed. This cannot be undone.",
                            other: "{count} connections are removed, and the credential is destroyed. This cannot be undone.",
                            count = count,
                        )
                    };
                    text(ui, &what);
                    if let Some(stays) = &stays {
                        text(ui, stays);
                    }
                }
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let ready = matches!(statement, Some(Load::Ready(_)));
            let confirm = Button::danger(removal.action())
                .icon(Icon::Trash)
                .disabled_if((!ready).then(|| tr!("Wait until it says what is removed.")))
                .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        if !flow.overlay.is_open() {
            flow.target = None;
            flow.asking = None;
        }
        return;
    };
    if confirmed && matches!(flow.statement, Some(Load::Ready(_))) {
        // The engine asks for the connection's name; the user does not type it (SEC-124).
        let options = Options::default().confirmed(target.name.clone());
        let running = screens.engine.call_with::<RemoveCredential>(
            RemoveCredentialParams {
                connection: Some(target.id.clone()),
                account: None,
            },
            options,
        );
        let names = match &statement {
            Some(Load::Ready(statement)) => statement.users.iter().map(User::name).collect(),
            _ => Vec::new(),
        };
        let flow = &mut screens.editing.credential;
        flow.running = Some((names, running));
    }
    let flow = &mut screens.editing.credential;
    if confirmed || cancelled {
        flow.overlay.close(ctx);
        flow.asking = None;
        flow.target = None;
    }
}
