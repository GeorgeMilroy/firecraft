//! Signing in with a Google account, inside Add connection (CON-080, CON-105, CON-129 to
//! CON-134, SEC-011, SEC-033, SEC-128): the OAuth client, the services, the wait for the
//! browser, each way a sign-in ends, and the decision to keep the account.
//!
//! Every step is an engine command: `connections.google_client.list`, `.set` and `.remove`,
//! `connections.add_google`, `connections.grant_scopes` and `connections.answer_sign_in`. The
//! interface never builds Google's address and never opens it: the engine opens it in the system
//! browser and waits for the answer, and cancelling the command closes its listener.
//!
//! The secrets the interface holds here: the text of the two masked fields (a pasted client file
//! and a client secret), and once taken from them or read from a file, one buffer that erases
//! itself, kept until the client is saved or Add connection ends. Before a client is saved its ID
//! is shown in full, as the engine read it: a file or a typed client goes first to
//! `connections.google_client.check`, which refuses it with the same reasons as saving, and
//! saves and sends nothing (CON-129).

use egui::{Id, RichText, Ui};
use firecraft_engine::commands::google::{
    AddGoogle, AddGoogleParams, Answer, AnswerOutput, AnswerParams, AnswerSignIn, CheckClient,
    CheckClientOutput, CheckClientParams, DecisionKind, DecisionView, GrantScopes,
    GrantScopesParams, ListClients, ListClientsOutput, ListClientsParams, RemoveClient,
    RemoveClientOutput, RemoveClientParams, SetClient, SetClientOutput, SetClientParams,
    SignInOutput,
};
use firecraft_engine::connections::google::{ClientView, ServiceGrant, ServiceName};
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation, Options};
use firecraft_i18n::tr;
use firecraft_model::{Error, FactValue, SecretBytes};
use firecraft_ports::FileFilter;

use super::file::{self, Mailbox};
use super::links::address;
use super::secret::{self, SecretField};
use super::{DATA, SECONDARY, TEXT, fact, sentence, words};
use crate::app::kept::ended;
use crate::app::screens::Screens;
use crate::components::chip::{Status, Tone, chip};
use crate::components::choice::{checkbox, radio_group};
use crate::components::{Button, TextField, feedback};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::Palette;
use crate::tokens::space;
use crate::{ident, web_page, wire};

/// The console page of the Google Auth Platform where a desktop client is created (KC-392).
pub(crate) const CLIENTS_PAGE: &str =
    web_page!("https://console.developers.google.com/auth/clients");
/// The page where a client in Personal mode is made (KC-377, KC-392).
pub(crate) const PERSONAL_MODE_PAGE: &str =
    web_page!("https://console.cloud.google.com/auth/overview/personal");
/// The API Library, where an API is enabled (KC-392, CON-103).
pub(crate) const API_LIBRARY_PAGE: &str =
    web_page!("https://console.cloud.google.com/apis/library");

/// The label of the picker's filter for a client file, which the host translates.
pub(crate) const CLIENT_FILES: firecraft_i18n::Key = firecraft_i18n::key!("OAuth client files");

/// The IDs of the masked fields of the client step, whose memory egui keeps between frames until
/// the flow removes it (CON-012, CON-129): the pasted client file's and the client secret's.
#[must_use]
pub fn client_secret_fields() -> [Id; 2] {
    [client_file_field_id(), client_secret_field_id()]
}

fn client_file_field_id() -> Id {
    Id::unique(ident!("add-connection-client-file"))
}

fn client_secret_field_id() -> Id {
    Id::unique(ident!("add-connection-client-secret"))
}

/// How the Google part of Add connection begins.
pub(crate) enum Begin {
    /// Chosen among the methods: the saved clients, or how to make one when none is saved.
    Method,
    /// A client file chosen or dropped where a key was expected (CON-129, UX-362).
    ClientFile(file::Read),
    /// A signed-in account signs in again (CON-130), with its own client.
    Again { account: String },
    /// One more service for a signed-in account (CON-105); `None` lets the user choose which.
    Grant {
        account: String,
        service: Option<ServiceName>,
    },
    /// The client of an account is supplied again (CON-133): the client step, replacing the
    /// client the account records.
    SupplyClient { client: String },
}

/// What the sign-in is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Purpose {
    /// A new account.
    New,
    /// The account again.
    Again(String),
    /// One more service for the account.
    Grant(String),
}

/// A client supplied and not saved yet.
enum Supplied {
    /// A client file, its name and its bytes, with the client ID read from it.
    File {
        name: String,
        bytes: SecretBytes,
        client_id: String,
        pasted: bool,
    },
    /// An ID and a secret typed or pasted.
    Typed {
        client_id: String,
        secret: SecretBytes,
    },
}

impl Supplied {
    fn client_id(&self) -> &str {
        match self {
            Self::File { client_id, .. } | Self::Typed { client_id, .. } => client_id,
        }
    }

    /// Whether any of it came through the clipboard's way in: a pasted file, or the masked field
    /// of the secret, which the user may have pasted into (CON-010, SEC-033).
    const fn may_be_in_clipboard(&self) -> bool {
        match self {
            Self::File { pasted, .. } => *pasted,
            Self::Typed { .. } => true,
        }
    }
}

/// Where the flow is.
enum Step {
    /// The saved clients are being read.
    Loading,
    /// More than none is saved: which one to use (CON-133).
    Clients,
    /// How to make a client, and the ways to supply it (CON-134, CON-129).
    Supply,
    /// A client supplied, before it is saved: its ID in full and a name (CON-129).
    Review(Supplied),
    /// The services to ask for (CON-105).
    Services,
    /// Google's page is open in the browser; the engine waits for its answer (CON-080).
    Waiting,
    /// The sign-in ended without an account kept: why, in words.
    Ended(Ending),
    /// An account signed in: keep it or not (CON-132, CON-135).
    Decision(Box<DecisionView>),
    /// What answering the decision did.
    Answered(Answered),
}

/// How a sign-in ended, when it did not end with an account to decide on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ending {
    /// What happened, in a sentence, and whether it is a problem.
    Said { status: Status, text: String },
    /// Google gave no refresh token: it may keep an earlier grant (CON-131).
    NoRefreshToken,
    /// Another account answered than the one asked for (CON-130, CON-101).
    DifferentAccount { held: String, signed_in: String },
    /// The decision waited too long (CON-132).
    Expired,
    /// The account signed in again or was granted a service: its grant was replaced.
    Renewed { address: String },
}

/// What the answer to a decision did.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Answered {
    /// The account is kept; Home lists it.
    Kept { address: String },
    /// Nothing was kept: the access is removed by hand on this page (CON-132, KC-387).
    Declined { page: String },
    /// The grant held stays, or the new one replaced it.
    Settled { text: String },
}

/// The offer to clear the clipboard after a pasted client file or secret was used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clipboard {
    None,
    Offered,
    Cleared,
}

/// What the flow asks of Add connection at the end of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Nothing,
    /// The flow is finished: Add connection closes.
    Close,
}

/// The services as M1 offers them (CON-105), in the order of the scope table.
const SERVICES: [ServiceName; 5] = [
    ServiceName::Projects,
    ServiceName::Firestore,
    ServiceName::Authentication,
    ServiceName::RealtimeDatabaseInstances,
    ServiceName::StorageBuckets,
];

/// A service's name.
pub(crate) fn service_name(service: ServiceName) -> String {
    match service {
        ServiceName::Projects => tr!("Your Firebase projects"),
        ServiceName::Firestore => tr!("Cloud Firestore"),
        ServiceName::Authentication => tr!("Authentication"),
        ServiceName::RealtimeDatabaseInstances => tr!("Realtime Database instances"),
        ServiceName::StorageBuckets => tr!("Cloud Storage buckets"),
    }
}

/// The scopes `service` needs, as Google names them: the engine's own list (CON-105), before the
/// browser opens and, for an account, as its grant gives them. Each is shown by its last part,
/// `datastore` for `…/auth/datastore`, the name the consent page and Google's lists use.
fn scopes_of(service: ServiceName, granted: &[ServiceGrant]) -> String {
    granted
        .iter()
        .find(|grant| grant.service == service)
        .map_or_else(|| service.scopes(), |grant| grant.scopes)
        .iter()
        .map(|scope| scope.rsplit('/').next().unwrap_or(scope))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the scope lets FireCraft do, in FireCraft's own words (CON-105).
fn allows(service: ServiceName) -> String {
    match service {
        ServiceName::Projects => tr!(
            "Lists the Firebase projects the account can reach, and reads each one's name. It is \
             always asked for."
        ),
        ServiceName::Firestore => tr!(
            "Reads and writes the databases and documents of Cloud Firestore in the account's \
             projects."
        ),
        ServiceName::Authentication => tr!(
            "Reads and manages the users of Authentication, and the other Firebase settings of \
             the account's projects."
        ),
        ServiceName::RealtimeDatabaseInstances => tr!(
            "Lists the Realtime Database instances of the account's projects, without their data."
        ),
        ServiceName::StorageBuckets => {
            tr!("Lists the Cloud Storage buckets linked to Firebase, without the files in them.")
        }
    }
}

/// The Google part of Add connection.
pub(crate) struct Flow {
    purpose: Purpose,
    step: Step,
    /// The saved clients, as last read.
    clients: Vec<ClientView>,
    /// The index of the client chosen in [`Flow::clients`].
    chosen: usize,
    /// The client an account records, which a supplied client replaces (CON-133).
    replacing: Option<String>,
    listing: Option<Invocation<ListClientsOutput>>,
    /// The client whose removal waits for the user's confirmation.
    confirm_remove: Option<ClientView>,
    removing: Option<(String, Invocation<RemoveClientOutput>)>,
    file_field: SecretField,
    secret_field: SecretField,
    client_id: String,
    name: String,
    reading: Option<Mailbox<Result<Option<file::Read>, Error>>>,
    /// A client supplied, while the engine reads it (CON-129): what was supplied, what the
    /// messages call it, and the check.
    checking: Option<(Supplied, String, Invocation<CheckClientOutput>)>,
    saving: Option<Invocation<SetClientOutput>>,
    /// Which of [`SERVICES`] are selected for a new sign-in.
    selected: [bool; 5],
    /// The index in [`SERVICES`] of the service to grant.
    grant: usize,
    signing: Option<Invocation<SignInOutput>>,
    answering: Option<Invocation<AnswerOutput>>,
    problem: Option<String>,
    clipboard: Clipboard,
}

impl Flow {
    /// The flow from `begin`; it reads the saved clients first.
    pub(crate) fn new(begin: Begin, screens: &Screens) -> Self {
        let mut flow = Self {
            purpose: Purpose::New,
            step: Step::Loading,
            clients: Vec::new(),
            chosen: 0,
            replacing: None,
            listing: None,
            confirm_remove: None,
            removing: None,
            file_field: SecretField::new(client_file_field_id()),
            secret_field: SecretField::new(client_secret_field_id()),
            client_id: String::new(),
            name: String::new(),
            reading: None,
            checking: None,
            saving: None,
            selected: [true, false, false, false, false],
            grant: usize::MAX,
            signing: None,
            answering: None,
            problem: None,
            clipboard: Clipboard::None,
        };
        match begin {
            Begin::Method => flow.list_clients(screens),
            Begin::ClientFile(read) => {
                flow.list_clients(screens);
                flow.supplied_file(read, false, screens);
            }
            Begin::Again { account } => {
                flow.purpose = Purpose::Again(account);
                flow.sign_in(screens);
            }
            Begin::Grant { account, service } => {
                flow.purpose = Purpose::Grant(account);
                match service {
                    Some(service) => {
                        flow.grant = SERVICES
                            .iter()
                            .position(|known| *known == service)
                            .unwrap_or(usize::MAX);
                        flow.sign_in(screens);
                    }
                    None => flow.step = Step::Services,
                }
            }
            Begin::SupplyClient { client } => {
                flow.replacing = Some(client);
                flow.step = Step::Supply;
            }
        }
        flow
    }

    fn list_clients(&mut self, screens: &Screens) {
        self.listing = Some(screens.engine.call::<ListClients>(ListClientsParams {}));
        if !matches!(self.step, Step::Review(_)) {
            self.step = Step::Loading;
        }
    }

    /// Whether the flow has ended with something done: an account kept, declined, renewed or
    /// settled. Nothing is left to cancel then, and **Done** stands alone.
    pub(crate) const fn finished(&self) -> bool {
        matches!(
            self.step,
            Step::Answered(_) | Step::Ended(Ending::Renewed { .. })
        )
    }

    /// Whether the flow takes a client file now: chosen, dropped or pasted.
    pub(crate) const fn takes_file(&self) -> bool {
        matches!(self.step, Step::Supply)
    }

    /// Whether something runs that a drop must not interrupt.
    pub(crate) const fn busy(&self) -> bool {
        self.reading.is_some()
            || self.checking.is_some()
            || self.saving.is_some()
            || self.signing.is_some()
            || self.answering.is_some()
    }

    /// Stops what runs and erases every secret the flow holds (CON-012): Add connection closes.
    pub(crate) fn end(&mut self, ctx: &egui::Context) {
        if let Some(signing) = self.signing.take() {
            // Cancelling the sign-in closes the engine's listener (CON-080).
            signing.cancel();
        }
        if let Some(saving) = self.saving.take() {
            saving.cancel();
        }
        if let Some((_, _, checking)) = self.checking.take() {
            checking.cancel();
        }
        self.reading = None;
        self.file_field.clear(ctx);
        self.secret_field.clear(ctx);
        if matches!(self.step, Step::Review(_)) {
            self.step = Step::Supply;
        }
    }

    /// A client file arrived as `read`: the engine reads it, and its answer decides what
    /// happens (CON-129). Nothing of its content is ever shown.
    pub(crate) fn supplied_file(&mut self, read: file::Read, pasted: bool, screens: &Screens) {
        let source = if pasted {
            tr!("The pasted text")
        } else {
            read.name.clone()
        };
        let params = CheckClientParams {
            name: None,
            file: Some(secret::parameter(&read.bytes)),
            client_id: None,
            secret: None,
        };
        let supplied = Supplied::File {
            name: read.name,
            bytes: read.bytes,
            client_id: String::new(),
            pasted,
        };
        self.check(supplied, source, params, screens);
    }

    /// A client ID and secret typed: the engine checks them as it checks a file (CON-129).
    fn supplied_typed(&mut self, client_id: String, secret: SecretBytes, screens: &Screens) {
        let params = CheckClientParams {
            name: None,
            file: None,
            client_id: Some(client_id.clone()),
            secret: Some(secret::parameter(&secret)),
        };
        let supplied = Supplied::Typed { client_id, secret };
        self.check(supplied, tr!("The typed client"), params, screens);
    }

    /// Sends `supplied` to `connections.google_client.check`: nothing is saved or sent, and the
    /// client ID shown before saving is the one the engine read.
    fn check(
        &mut self,
        supplied: Supplied,
        source: String,
        params: CheckClientParams,
        screens: &Screens,
    ) {
        self.problem = None;
        if let Some((_, _, checking)) = self.checking.take() {
            checking.cancel();
        }
        let invocation = screens.engine.call::<CheckClient>(params);
        self.checking = Some((supplied, source, invocation));
    }

    // ----- following the engine ------------------------------------------------------------

    /// Takes in what arrived since the last frame.
    pub(crate) fn follow(&mut self, screens: &mut Screens) {
        if let Some(listing) = &mut self.listing
            && let Some(result) = ended(listing)
        {
            self.listing = None;
            match result {
                Ok(output) => {
                    self.clients = output.clients;
                    self.chosen = self.chosen.min(self.clients.len().saturating_sub(1));
                    if matches!(self.step, Step::Loading) {
                        self.step = if self.clients.is_empty() {
                            Step::Supply
                        } else {
                            Step::Clients
                        };
                    }
                }
                Err(error) => {
                    self.problem = Some(refusal(&error));
                    self.step = Step::Supply;
                }
            }
        }
        if let Some(reading) = &self.reading
            && let Some(result) = reading.take()
        {
            self.reading = None;
            match result {
                Ok(None) => {}
                Ok(Some(read)) => self.supplied_file(read, false, screens),
                Err(error) => {
                    self.problem = Some(tr!(
                        "The file could not be read: {failure}.",
                        failure = words::failure(&error)
                    ));
                }
            }
        }
        if let Some((_, _, checking)) = &mut self.checking
            && let Some(result) = ended(checking)
            && let Some((supplied, source, _)) = self.checking.take()
        {
            match result {
                Ok(output) => {
                    self.name.clear();
                    self.step = Step::Review(match supplied {
                        Supplied::File {
                            name,
                            bytes,
                            pasted,
                            ..
                        } => Supplied::File {
                            name,
                            bytes,
                            client_id: output.client_id,
                            pasted,
                        },
                        Supplied::Typed { secret, .. } => Supplied::Typed {
                            client_id: output.client_id,
                            secret,
                        },
                    });
                }
                // The supplied client, its secret with it, is erased here.
                Err(error) => self.problem = Some(not_used(&error, &source, &self.clients)),
            }
        }
        if let Some(saving) = &mut self.saving
            && let Some(result) = ended(saving)
        {
            self.saving = None;
            match result {
                Ok(saved) => {
                    let id = saved.client.id.clone();
                    let in_clipboard = match &self.step {
                        Step::Review(supplied) => supplied.may_be_in_clipboard(),
                        _ => false,
                    };
                    self.clipboard = if in_clipboard {
                        Clipboard::Offered
                    } else {
                        Clipboard::None
                    };
                    self.clients.retain(|client| client.id != id);
                    self.clients.push(saved.client);
                    self.chosen = self.clients.len().saturating_sub(1);
                    self.replacing = None;
                    self.problem = None;
                    // The secrets of the client are erased with the step.
                    self.step = Step::Services;
                }
                Err(error) => {
                    self.problem = Some(client_refusal(&error, &self.clients));
                }
            }
        }
        if let Some((_, removing)) = &mut self.removing
            && let Some(result) = ended(removing)
        {
            self.removing = None;
            match result {
                Ok(output) => {
                    self.clients.retain(|client| client.id != output.removed);
                    self.chosen = 0;
                    self.problem = None;
                    if self.clients.is_empty() {
                        self.step = Step::Supply;
                    }
                    screens.accounts.refresh();
                    self.clipboard = Clipboard::None;
                }
                Err(error) => self.problem = Some(client_refusal(&error, &self.clients)),
            }
        }
        if let Some(signing) = &mut self.signing
            && let Some(result) = ended(signing)
        {
            self.signing = None;
            self.step = self.after_sign_in(result, screens);
        }
        if let Some(answering) = &mut self.answering
            && let Some(result) = ended(answering)
        {
            self.answering = None;
            self.step = match result {
                Ok(AnswerOutput::Kept { account }) => {
                    // Home lists the account, and lists its projects once by itself (UX-363).
                    screens.accounts.kept(&account.id);
                    Step::Answered(Answered::Kept {
                        address: shown_address(account.address.as_ref()),
                    })
                }
                Ok(AnswerOutput::Declined { manual_page }) => Step::Answered(Answered::Declined {
                    page: manual_page.to_owned(),
                }),
                Ok(AnswerOutput::Replaced { account }) => {
                    screens.accounts.refresh();
                    Step::Answered(Answered::Settled {
                        text: tr!(
                            "{address} now has the new grant; its connections use it.",
                            address = shown_address(account.address.as_ref())
                        ),
                    })
                }
                Ok(AnswerOutput::KeptHeld { account }) => {
                    screens.accounts.refresh();
                    Step::Answered(Answered::Settled {
                        text: tr!(
                            "{address} keeps the grant it had. The new one was dropped without \
                             ending anything at Google.",
                            address = shown_address(account.address.as_ref())
                        ),
                    })
                }
                Err(error)
                    if error.code().as_str() == wire!("connections.google.decision_expired") =>
                {
                    Step::Ended(Ending::Expired)
                }
                Err(error) if error.code().as_str() == wire!("connections.google.no_decision") => {
                    Step::Ended(Ending::Expired)
                }
                Err(error) => {
                    self.problem = Some(refusal(&error));
                    return;
                }
            };
        }
    }

    /// The step a sign-in's end leads to.
    fn after_sign_in(
        &mut self,
        result: Result<SignInOutput, Error>,
        screens: &mut Screens,
    ) -> Step {
        match result {
            Ok(SignInOutput::DecisionNeeded { decision, .. }) => Step::Decision(Box::new(decision)),
            Ok(SignInOutput::Replaced { account, .. }) => {
                screens.accounts.refresh();
                Step::Ended(Ending::Renewed {
                    address: shown_address(account.address.as_ref()),
                })
            }
            Ok(SignInOutput::NotGranted { service, .. }) => Step::Ended(Ending::Said {
                status: Status::Warning,
                text: match service {
                    Some(service) => tr!(
                        "Google did not grant {service}: its answer kept the earlier grant, so \
                         nothing changed. Google may be keeping an earlier grant to this client; \
                         removing FireCraft's access in your Google Account and signing in again \
                         asks anew.",
                        service = service_name(service)
                    ),
                    None => tr!(
                        "Google kept the earlier grant and gave no new one, so nothing changed."
                    ),
                },
            }),
            Ok(SignInOutput::DifferentAccount {
                held, signed_in, ..
            }) => Step::Ended(Ending::DifferentAccount {
                held: shown_address(held.as_ref()),
                signed_in: shown_address(signed_in.as_ref()),
            }),
            Ok(SignInOutput::GoogleError { code, .. }) => Step::Ended(Ending::Said {
                status: Status::Danger,
                text: tr!(
                    "Google's page answered with the error {code}, so nothing was saved.",
                    code = code.shown.as_str()
                ),
            }),
            Err(error) => ending_of(&error),
        }
    }

    // ----- commands ------------------------------------------------------------------------

    /// Starts the sign-in: a new account with the chosen client and services, the account again,
    /// or one more service for it.
    fn sign_in(&mut self, screens: &Screens) {
        self.problem = None;
        let invocation = match &self.purpose {
            Purpose::New => {
                let services: Vec<ServiceName> = SERVICES
                    .iter()
                    .zip(self.selected)
                    .filter(|(service, on)| *on && **service != ServiceName::Projects)
                    .map(|(service, _)| *service)
                    .collect();
                screens.engine.call::<AddGoogle>(AddGoogleParams {
                    client: self
                        .clients
                        .get(self.chosen)
                        .map(|client| client.id.clone()),
                    services,
                    account: None,
                })
            }
            Purpose::Again(account) => screens.engine.call::<AddGoogle>(AddGoogleParams {
                client: None,
                services: Vec::new(),
                account: Some(account.clone()),
            }),
            Purpose::Grant(account) => {
                let Some(service) = SERVICES.get(self.grant).copied() else {
                    return;
                };
                screens.engine.call::<GrantScopes>(GrantScopesParams {
                    account: account.clone(),
                    service,
                })
            }
        };
        self.signing = Some(invocation);
        self.step = Step::Waiting;
    }

    fn answer(&mut self, screens: &Screens, decision: &str, answer: Answer) {
        self.problem = None;
        self.answering = Some(screens.engine.call::<AnswerSignIn>(AnswerParams {
            decision: decision.to_owned(),
            answer,
        }));
    }

    fn save(&mut self, screens: &Screens) {
        let Step::Review(supplied) = &self.step else {
            return;
        };
        let name = self.name.trim().to_owned();
        let params = match supplied {
            Supplied::File { bytes, .. } => SetClientParams {
                name,
                file: Some(secret::parameter(bytes)),
                client_id: None,
                secret: None,
                client: self.replacing.clone(),
            },
            Supplied::Typed { client_id, secret } => SetClientParams {
                name,
                file: None,
                client_id: Some(client_id.clone()),
                secret: Some(secret::parameter(secret)),
                client: self.replacing.clone(),
            },
        };
        self.problem = None;
        self.saving = Some(screens.engine.call::<SetClient>(params));
    }

    fn remove_client(&mut self, screens: &Screens, client: &ClientView) {
        // The engine asks for the client's name; the user does not type it (SEC-124).
        let options = Options::default().confirmed(client.name.clone());
        self.removing = Some((
            client.name.clone(),
            screens.engine.call_with::<RemoveClient>(
                RemoveClientParams {
                    client: client.id.clone(),
                },
                options,
            ),
        ));
    }

    fn pick(&mut self, ctx: &egui::Context, screens: &Screens) {
        let Some(picker) = screens.files.clone() else {
            return;
        };
        self.problem = None;
        let mailbox = Mailbox::new();
        let answer = mailbox.clone();
        let ctx = ctx.clone();
        let task = Box::pin(async move {
            let filter = vec![FileFilter {
                label_key: CLIENT_FILES.english(),
                extensions: vec![wire!("json")],
            }];
            let read = match picker.pick_open(filter, false).await {
                Ok(mut chosen) => match chosen.pop() {
                    Some(source) => file::read(source).await.map(Some),
                    None => Ok(None),
                },
                Err(error) => Err(error),
            };
            answer.put(read);
            ctx.request_repaint();
        });
        match screens.spawner.spawn(task) {
            Ok(()) => self.reading = Some(mailbox),
            Err(error) => {
                self.problem = Some(tr!(
                    "The file could not be read: {failure}.",
                    failure = words::failure(&error)
                ));
            }
        }
    }

    /// Reads a dropped client file, as the key step reads a dropped key.
    pub(crate) fn read_drop(
        &mut self,
        file: egui::DroppedFileHandle,
        ctx: &egui::Context,
        screens: &Screens,
    ) {
        self.problem = None;
        let picker = screens.files.clone();
        let mailbox = Mailbox::new();
        let answer = mailbox.clone();
        let ctx = ctx.clone();
        let task = Box::pin(async move {
            let read = file::dropped(picker, file).await.map(Some);
            answer.put(read);
            ctx.request_repaint();
        });
        match screens.spawner.spawn(task) {
            Ok(()) => self.reading = Some(mailbox),
            Err(error) => {
                self.problem = Some(tr!(
                    "The file could not be read: {failure}.",
                    failure = words::failure(&error)
                ));
            }
        }
    }

    // ----- drawing -------------------------------------------------------------------------

    /// The step's body.
    pub(crate) fn body(&mut self, ui: &mut Ui, screens: &mut Screens) {
        if let Some(problem) = self.problem.clone() {
            feedback::banner(ui, Status::Danger, &problem, None);
            ui.add_space(space::S);
        }
        match &self.step {
            Step::Loading => crate::app::view::loading(ui, &tr!("Reading the saved OAuth clients")),
            Step::Clients => self.clients_step(ui, screens),
            Step::Supply => self.supply_step(ui, screens),
            Step::Review(_) => self.review_step(ui),
            Step::Services => {
                self.clipboard_offer(ui);
                self.services_step(ui, screens);
            }
            Step::Waiting => waiting(ui, &self.purpose),
            Step::Ended(ending) => {
                let ending = ending.clone();
                ended_step(ui, screens, &ending);
            }
            Step::Decision(decision) => {
                let decision = decision.clone();
                decision_step(ui, &decision);
            }
            Step::Answered(answered) => {
                let answered = answered.clone();
                answered_step(ui, screens, &answered);
            }
        }
    }

    fn clients_step(&mut self, ui: &mut Ui, screens: &mut Screens) {
        sentence(ui, &tr!("Choose the OAuth client to sign in with."));
        let options: Vec<String> = self
            .clients
            .iter()
            .map(|client| {
                tr!(
                    "{name} ({start}…)",
                    name = client.name.as_str(),
                    start = client.chooser_label.as_str()
                )
            })
            .collect();
        let _ = radio_group(ui, &tr!("OAuth client"), &mut self.chosen, &options, None);
        ui.add_space(space::S);
        let Some(client) = self.clients.get(self.chosen).cloned() else {
            return;
        };
        fact(ui, &tr!("Client ID"), &client.client_id);
        ui.add_space(space::S);
        let busy = self.removing.is_some();
        if let Some(confirm) = self.confirm_remove.clone() {
            sentence(
                ui,
                &tr!(
                    "Remove the client {name} from this device? Its secret is destroyed. This \
                     cannot be undone.",
                    name = confirm.name.as_str()
                ),
            );
            ui.horizontal_wrapped(|ui| {
                let keep = Button::new(tr!("Keep the client")).show(ui);
                let remove = Button::danger(tr!("Remove the client"))
                    .icon(Icon::Trash)
                    .disabled_if(busy.then(|| tr!("Wait until it is removed.")))
                    .show(ui);
                if keep.clicked() {
                    self.confirm_remove = None;
                } else if remove.clicked() {
                    self.confirm_remove = None;
                    self.remove_client(screens, &confirm);
                }
            });
            return;
        }
        let in_use = (!client.accounts.is_empty()).then(|| {
            let addresses: Vec<String> = client
                .accounts
                .iter()
                .map(|account| shown_address(account.address.as_ref()))
                .collect();
            tr!(
                "The client {name} is used by {accounts}. Sign those accounts out first, from \
                 Home.",
                name = client.name.as_str(),
                accounts = addresses.join(", ")
            )
        });
        if let Some(in_use) = &in_use {
            sentence(ui, in_use);
        }
        ui.horizontal_wrapped(|ui| {
            if Button::new(tr!("Add another client"))
                .icon(Icon::Plus)
                .show(ui)
                .clicked()
            {
                self.problem = None;
                self.step = Step::Supply;
            }
            let remove = Button::quiet(tr!("Remove this client"))
                .icon(Icon::Trash)
                .disabled_if(
                    in_use
                        .clone()
                        .or_else(|| busy.then(|| tr!("Wait until it is removed."))),
                )
                .show(ui);
            if remove.clicked() {
                self.confirm_remove = Some(client.clone());
            }
        });
    }

    fn supply_step(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let links = screens.links();
        sentence(
            ui,
            &tr!(
                "FireCraft has no OAuth client of its own: you create one, once, in a Google Cloud \
                 project you control. A consent page that names FireCraft therefore shows a client \
                 that someone created."
            ),
        );
        sentence(
            ui,
            &tr!(
                "To create one: open Clients in the Google Auth Platform of the console; choose \
                 or create a project, and register the app if it asks you to; choose Create \
                 client, then Desktop app, give it a name and choose Create; then download its \
                 JSON file at once, because the secret is shown only then."
            ),
        );
        address(ui, &links, CLIENTS_PAGE, DATA);
        ui.add_space(space::S);
        sentence(
            ui,
            &tr!(
                "A client in Personal mode needs no review and shows no warning, but only the \
                 Google account that created it can sign in with it: each further account needs \
                 a client of its own."
            ),
        );
        address(ui, &links, PERSONAL_MODE_PAGE, DATA);
        ui.add_space(space::S);
        sentence(
            ui,
            &tr!(
                "A client of an app in Testing shows a warning before you consent, and makes you \
                 sign in again every seven days."
            ),
        );
        sentence(
            ui,
            &tr!(
                "The Firebase Management API, and the API of each service you choose, may have \
                 to be enabled in a project; Google's answer then names the project, and \
                 FireCraft shows where to enable it."
            ),
        );
        address(ui, &links, API_LIBRARY_PAGE, DATA);
        ui.add_space(space::M);
        self.supply_inputs(ui, screens);
    }

    /// The three ways a client arrives: a file chosen or dropped, its text pasted, or its ID and
    /// secret typed (CON-129).
    fn supply_inputs(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let store = words::store_reason(screens.store.state(), screens.platform);
        let busy = self.reading.is_some() || self.checking.is_some();
        if busy {
            let _ = feedback::spinner(ui, &tr!("Reading the client"));
        }
        let wait = busy.then(|| tr!("Wait for the file being read."));
        let picker = screens
            .files
            .is_none()
            .then(|| tr!("This platform cannot show a file picker."));
        if Button::new(tr!("Choose the client file"))
            .icon(Icon::File)
            .disabled_if(store.clone().or(picker).or_else(|| wait.clone()))
            .show(ui)
            .clicked()
        {
            self.pick(ui.ctx(), screens);
        }
        sentence(
            ui,
            &tr!("Or drop the client file on this window, or paste its text:"),
        );
        let _ = self.file_field.show(
            ui,
            &tr!("Client file text"),
            &tr!("What you paste stays hidden and is erased once it is used."),
            store.as_deref(),
        );
        let empty = self
            .file_field
            .is_blank()
            .then(|| tr!("Paste the client file first."));
        if Button::new(tr!("Use the pasted client file"))
            .disabled_if(store.clone().or_else(|| wait.clone()).or(empty))
            .show(ui)
            .clicked()
        {
            let ctx = ui.ctx().clone();
            let bytes = self.file_field.take(&ctx);
            self.supplied_file(
                file::Read {
                    name: String::new(),
                    bytes,
                },
                true,
                screens,
            );
        }
        ui.add_space(space::S);
        sentence(ui, &tr!("Or type the client ID and the client secret:"));
        let _ = TextField::new(tr!("Client ID"), &mut self.client_id)
            .hint(tr!("It ends in .apps.googleusercontent.com."))
            .show(ui);
        let _ = self.secret_field.show(
            ui,
            &tr!("Client secret"),
            &tr!("It stays hidden and is erased from this field once it is used."),
            store.as_deref(),
        );
        let missing = if self.client_id.trim().is_empty() {
            Some(tr!("Type the client ID first."))
        } else if self.secret_field.is_blank() {
            Some(tr!("Type or paste the client secret first."))
        } else {
            None
        };
        if Button::new(tr!("Use this ID and secret"))
            .disabled_if(store.or(wait).or(missing))
            .show(ui)
            .clicked()
        {
            let ctx = ui.ctx().clone();
            let secret = self.secret_field.take(&ctx);
            let client_id = self.client_id.trim().to_owned();
            self.supplied_typed(client_id, secret, screens);
        }
    }

    fn review_step(&mut self, ui: &mut Ui) {
        let Step::Review(supplied) = &self.step else {
            return;
        };
        let palette = *Palette::of(ui.visuals().dark_mode);
        sentence(ui, &tr!("The client ID, in full:"));
        ui.add(
            egui::Label::new(
                RichText::new(supplied.client_id())
                    .text_style(Type::Mono.style())
                    .color(DATA.color(&palette)),
            )
            .selectable(true),
        );
        ui.add_space(space::S);
        sentence(
            ui,
            &tr!(
                "Use a client from a Google Cloud project that you control: whoever controls that \
                 project controls the client."
            ),
        );
        if let Supplied::File { name, .. } = supplied
            && !name.is_empty()
        {
            ui.label(
                Type::Small
                    .wrapped(tr!("From the file {name}.", name = name.as_str()))
                    .color(SECONDARY.color(&palette)),
            );
            ui.add_space(space::S);
        }
        let _ = TextField::new(tr!("Name of the client"), &mut self.name)
            .hint(tr!(
                "How FireCraft names this client when it asks which one to use."
            ))
            .show(ui);
        if self.saving.is_some() {
            let _ = feedback::spinner(ui, &tr!("Saving the client"));
        }
    }

    fn services_step(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        let granted: Vec<ServiceGrant> = match &self.purpose {
            Purpose::Grant(account) => screens
                .accounts
                .account(account)
                .map(|account| account.services.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        match &self.purpose {
            Purpose::Grant(_) => sentence(
                ui,
                &tr!(
                    "Choose the service to grant. Google asks again for what the account has \
                     granted, together with the new one."
                ),
            ),
            _ => {
                if let Some(client) = self.clients.get(self.chosen) {
                    fact(ui, &tr!("Client"), &client.name);
                }
                sentence(
                    ui,
                    &tr!(
                        "Choose what the account lets FireCraft do. Google's page asks for \
                         exactly these, and lets you refuse any of them."
                    ),
                );
            }
        }
        for (index, service) in SERVICES.iter().enumerate() {
            ui.add_space(space::S);
            ui.push_id(index, |ui| {
                let label = tr!(
                    "{service} ({scope})",
                    service = service_name(*service),
                    scope = scopes_of(*service, &granted)
                );
                match &self.purpose {
                    Purpose::Grant(_) => {
                        let has = granted
                            .iter()
                            .any(|grant| grant.service == *service && grant.granted);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                Type::Body
                                    .wrapped(label.as_str())
                                    .family(fonts::bold())
                                    .color(TEXT.color(&palette)),
                            );
                            if has {
                                let _ = chip(
                                    ui,
                                    &tr!("Granted"),
                                    Some(Status::Success.icon()),
                                    Tone::Status(Status::Success),
                                );
                            }
                        });
                        if !has {
                            let mut on = self.grant == index;
                            let _ = checkbox(ui, &mut on, &tr!("Grant this service"), false, None);
                            if on {
                                self.grant = index;
                            } else if self.grant == index {
                                self.grant = usize::MAX;
                            }
                        }
                    }
                    _ => {
                        let always = *service == ServiceName::Projects;
                        let mut on = self.selected.get(index).copied().unwrap_or(false);
                        let _ = checkbox(
                            ui,
                            &mut on,
                            &label,
                            false,
                            always.then(|| tr!("It is always asked for")).as_deref(),
                        );
                        if let Some(slot) = self.selected.get_mut(index) {
                            *slot = on || always;
                        }
                    }
                }
                ui.label(
                    Type::Small
                        .wrapped(allows(*service))
                        .color(SECONDARY.color(&palette)),
                );
            });
        }
        ui.add_space(space::M);
        if matches!(self.purpose, Purpose::New) {
            sentence(
                ui,
                &tr!(
                    "A service you do not choose now can be granted at any time, from the \
                     overview of a connection of the account: its test shows the service as not \
                     granted, with Grant access beside it."
                ),
            );
        }
        sentence(
            ui,
            &tr!(
                "What you grant belongs to the Google account, not to one connection: every \
                 connection of the account shares it."
            ),
        );
        sentence(
            ui,
            &tr!(
                "A read-only connection is kept from writing by FireCraft, not by Google: the \
                 account's grant still allows writing."
            ),
        );
    }

    /// The offer to clear the clipboard once a pasted client file or secret was used (CON-129,
    /// SEC-033).
    fn clipboard_offer(&mut self, ui: &mut Ui) {
        match self.clipboard {
            Clipboard::None => {}
            Clipboard::Offered => {
                let clear = feedback::banner(
                    ui,
                    Status::Warning,
                    &tr!(
                        "If you pasted the client file or its secret, it is still in the \
                         clipboard, and in its history where your system keeps one."
                    ),
                    Some(&tr!("Clear the clipboard")),
                );
                if clear {
                    // Copying nothing is the one way the toolkit writes the clipboard.
                    ui.ctx().copy_text(String::new());
                    self.clipboard = Clipboard::Cleared;
                }
                ui.add_space(space::S);
            }
            Clipboard::Cleared => {
                feedback::banner(
                    ui,
                    Status::Info,
                    &tr!(
                        "The clipboard was emptied. A clipboard history your system keeps may \
                         still hold the secret: clear it there."
                    ),
                    None,
                );
                ui.add_space(space::S);
            }
        }
    }

    /// The actions row after **Cancel**: the step's own action.
    pub(crate) fn actions(&mut self, ui: &mut Ui, screens: &mut Screens) -> Act {
        let store = words::store_reason(screens.store.state(), screens.platform);
        match &self.step {
            Step::Loading | Step::Supply => {
                if !self.clients.is_empty()
                    && self.replacing.is_none()
                    && matches!(self.step, Step::Supply)
                    && Button::new(tr!("Back to the clients")).show(ui).clicked()
                {
                    self.problem = None;
                    self.step = Step::Clients;
                }
            }
            Step::Clients => {
                let continue_ = Button::primary(tr!("Continue"))
                    .disabled_if(store.or_else(|| {
                        self.removing
                            .is_some()
                            .then(|| tr!("Wait until the client is removed."))
                    }))
                    .show(ui);
                if continue_.clicked() {
                    self.problem = None;
                    self.step = Step::Services;
                }
            }
            Step::Review(_) => {
                if Button::new(tr!("Use another client")).show(ui).clicked() {
                    self.problem = None;
                    self.step = Step::Supply;
                    return Act::Nothing;
                }
                let missing = if self.name.trim().is_empty() {
                    Some(tr!("Give the client a name first."))
                } else {
                    self.saving
                        .is_some()
                        .then(|| tr!("Wait until the client is saved."))
                };
                if Button::primary(tr!("Save the client"))
                    .disabled_if(store.or(missing))
                    .show(ui)
                    .clicked()
                {
                    self.save(screens);
                }
            }
            Step::Services => {
                let missing = (matches!(self.purpose, Purpose::Grant(_))
                    && SERVICES.get(self.grant).is_none())
                .then(|| tr!("Choose a service to grant first."));
                if Button::primary(tr!("Continue in your browser"))
                    .icon(Icon::ExternalLink)
                    .disabled_if(store.or(missing))
                    .show(ui)
                    .clicked()
                {
                    self.sign_in(screens);
                }
            }
            Step::Waiting => {
                if Button::new(tr!("Stop waiting")).show(ui).clicked()
                    && let Some(signing) = self.signing.take()
                {
                    // Cancelling the invocation closes the listener (CON-080).
                    signing.cancel();
                    self.step = Step::Ended(Ending::Said {
                        status: Status::Info,
                        text: tr!("The sign-in was cancelled. Nothing was saved."),
                    });
                }
            }
            Step::Ended(ending) => {
                let ending = ending.clone();
                if matches!(ending, Ending::Renewed { .. }) {
                    if Button::primary(tr!("Done")).show(ui).clicked() {
                        return Act::Close;
                    }
                } else if Button::primary(tr!("Sign in again")).show(ui).clicked() {
                    self.retry(screens);
                }
            }
            Step::Decision(decision) => {
                let decision = (**decision).clone();
                let busy = self
                    .answering
                    .is_some()
                    .then(|| tr!("Wait for the answer to be taken in."));
                match decision.asks {
                    DecisionKind::KeepNewAccount => {
                        let decline = Button::new(tr!("Don't keep"))
                            .disabled_if(busy.clone())
                            .show(ui);
                        let keep = Button::primary(tr!("Keep this account"))
                            .disabled_if(busy)
                            .show(ui);
                        if keep.clicked() {
                            self.answer(screens, &decision.id, Answer::Keep);
                        } else if decline.clicked() {
                            self.answer(screens, &decision.id, Answer::Decline);
                        }
                    }
                    DecisionKind::ReplaceOrKeep => {
                        let held = Button::new(tr!("Keep the earlier grant"))
                            .disabled_if(busy.clone())
                            .show(ui);
                        let replace = Button::primary(tr!("Use the new grant"))
                            .disabled_if(busy)
                            .show(ui);
                        if replace.clicked() {
                            self.answer(screens, &decision.id, Answer::Replace);
                        } else if held.clicked() {
                            self.answer(screens, &decision.id, Answer::KeepHeld);
                        }
                    }
                }
            }
            Step::Answered(_) => {
                if Button::primary(tr!("Done")).show(ui).clicked() {
                    return Act::Close;
                }
            }
        }
        Act::Nothing
    }

    /// Starts over after an ending: the sign-in again, or the services of a new one.
    fn retry(&mut self, screens: &Screens) {
        self.problem = None;
        match self.purpose {
            Purpose::New => self.step = Step::Services,
            Purpose::Again(_) | Purpose::Grant(_) => self.sign_in(screens),
        }
    }
}

/// An address Google gave, cleaned, or that it gave none.
fn shown_address(shown: Option<&firecraft_engine::connections::view::Shown>) -> String {
    shown.map_or_else(
        || tr!("An account without an address"),
        |shown| shown.shown.clone(),
    )
}

/// While Google's page is open in the browser.
fn waiting(ui: &mut Ui, purpose: &Purpose) {
    let _ = feedback::spinner(ui, &tr!("Waiting for your answer in the browser"));
    ui.add_space(space::S);
    sentence(
        ui,
        &match purpose {
            Purpose::Grant(_) => tr!(
                "Google's page is open in your browser. Sign in there with the same account and \
                 allow the service; FireCraft waits up to five minutes."
            ),
            _ => tr!(
                "Google's page is open in your browser. Sign in there and choose what to allow; \
                 FireCraft waits up to five minutes. Nothing is saved until you decide here."
            ),
        },
    );
}

/// The sentence of each way a sign-in fails (CON-080, CON-131): in words of its own.
fn ending_of(error: &Error) -> Step {
    let code = error.code().as_str();
    let said = |status: Status, text: String| Step::Ended(Ending::Said { status, text });
    if code == wire!("auth.google.sign_in.refused") {
        said(
            Status::Info,
            tr!("You did not allow access on Google's page, so nothing was saved."),
        )
    } else if code == wire!("auth.google.sign_in.timed_out") {
        said(
            Status::Warning,
            tr!("No answer came from the browser within five minutes, so nothing was saved."),
        )
    } else if code == wire!("auth.google.sign_in.cancelled")
        || code == firecraft_engine::CANCELLED.as_str()
    {
        said(
            Status::Info,
            tr!("The sign-in was cancelled. Nothing was saved."),
        )
    } else if code == wire!("auth.google.sign_in.browser_not_opened") {
        said(
            Status::Danger,
            tr!(
                "The browser could not be opened, so the sign-in did not start and nothing was \
                 saved."
            ),
        )
    } else if code == wire!("auth.google.sign_in.unusable_answer") {
        said(
            Status::Danger,
            tr!(
                "The answer that reached FireCraft from the browser could not be used, so \
                 nothing was saved."
            ),
        )
    } else if code == wire!("auth.google.exchange.no_refresh_token") {
        Step::Ended(Ending::NoRefreshToken)
    } else if code == wire!("auth.google.exchange.not_bearer") {
        said(
            Status::Danger,
            tr!("Google's answer has no access token of the type Bearer, so nothing was saved."),
        )
    } else if code == wire!("auth.google.exchange.no_id_token") {
        said(
            Status::Danger,
            tr!("Google's answer has no ID token, which says who signed in, so nothing was saved."),
        )
    } else if code == wire!("auth.google.exchange.invalid_sub") {
        said(
            Status::Danger,
            tr!(
                "Google's answer names the account in a form FireCraft does not accept, so \
                 nothing was saved."
            ),
        )
    } else if code == wire!("auth.google.exchange.repeated_member")
        || code == wire!("auth.google.exchange.malformed")
    {
        said(
            Status::Danger,
            tr!("Google's answer could not be read, so nothing was saved."),
        )
    } else if code == wire!("auth.google.exchange.client_refused") {
        said(
            Status::Danger,
            tr!(
                "Google refused the OAuth client, so nothing was saved. Check its ID and secret \
                 in the console, then supply the client again."
            ),
        )
    } else if code == wire!("auth.google.exchange.refused") {
        said(
            Status::Danger,
            tr!("Google refused to complete the sign-in, so nothing was saved."),
        )
    } else if code == wire!("connections.google.arrives_later") {
        said(
            Status::Info,
            tr!("This build of FireCraft cannot sign in with Google yet."),
        )
    } else {
        said(
            Status::Danger,
            tr!(
                "The sign-in did not complete: {failure}. Nothing was saved.",
                failure = words::failure(error)
            ),
        )
    }
}

/// An ending, with what can be done next.
fn ended_step(ui: &mut Ui, screens: &mut Screens, ending: &Ending) {
    match ending {
        Ending::Said { status, text } => {
            feedback::banner(ui, *status, text, None);
        }
        Ending::NoRefreshToken => {
            feedback::banner(
                ui,
                Status::Warning,
                &tr!(
                    "Google's answer has no refresh token, so nothing was saved. Google may be \
                     keeping an earlier grant to this client: remove FireCraft's access in your \
                     Google Account, then sign in again to get a new one."
                ),
                None,
            );
            ui.add_space(space::S);
            address(
                ui,
                &screens.links(),
                firecraft_engine::connections::google::MANUAL_REVOCATION_PAGE,
                DATA,
            );
        }
        Ending::DifferentAccount { held, signed_in } => {
            feedback::banner(
                ui,
                Status::Danger,
                &tr!(
                    "You signed in as {signed_in}, but this sign-in is for {held}. Nothing was \
                     saved: sign in again as {held}.",
                    signed_in = signed_in.as_str(),
                    held = held.as_str()
                ),
                None,
            );
        }
        Ending::Expired => {
            feedback::banner(
                ui,
                Status::Warning,
                &tr!(
                    "This choice waited too long, so what the sign-in brought was dropped and \
                     nothing was saved. Sign in again to decide anew."
                ),
                None,
            );
        }
        Ending::Renewed { address } => {
            feedback::banner(
                ui,
                Status::Success,
                &tr!(
                    "{address} is signed in again; its connections use the new grant.",
                    address = address.as_str()
                ),
                None,
            );
        }
    }
}

/// The decision of a sign-in (CON-132, CON-135): who signed in, with which client, what was
/// granted and what was not.
fn decision_step(ui: &mut Ui, decision: &DecisionView) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let who = shown_address(decision.address.as_ref());
    match decision.asks {
        DecisionKind::KeepNewAccount => sentence(
            ui,
            &tr!(
                "{address} signed in with the client {client}. Keep this account in FireCraft?",
                address = who.as_str(),
                client = decision.client_name.as_str()
            ),
        ),
        DecisionKind::ReplaceOrKeep => {
            let losing: Vec<String> = decision.losing.iter().map(|s| service_name(*s)).collect();
            sentence(
                ui,
                &tr!(
                    "{address} signed in with the client {client}, granting less than FireCraft \
                     holds: using the new grant takes away {losing}.",
                    address = who.as_str(),
                    client = decision.client_name.as_str(),
                    losing = losing.join(", ")
                ),
            );
        }
    }
    for grant in &decision.services {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                Type::Body
                    .wrapped(service_name(grant.service))
                    .color(TEXT.color(&palette)),
            );
            if grant.granted {
                let _ = chip(
                    ui,
                    &tr!("Granted"),
                    Some(Status::Success.icon()),
                    Tone::Status(Status::Success),
                );
            } else {
                let _ = chip(
                    ui,
                    &tr!("Not granted"),
                    Some(Status::Info.icon()),
                    Tone::Status(Status::Info),
                );
            }
        });
    }
    ui.add_space(space::S);
    // How long the choice waits, in whole minutes as the engine rounds them (CON-080, CON-132).
    sentence(
        ui,
        &tr!(
            one: "Nothing is saved until you choose. The choice waits up to {count} minute; then \
                  it is dropped, and you sign in again.",
            other: "Nothing is saved until you choose. The choice waits up to {count} minutes; \
                    then it is dropped, and you sign in again.",
            count = decision.expires_in_minutes,
        ),
    );
}

/// What answering the decision did.
fn answered_step(ui: &mut Ui, screens: &mut Screens, answered: &Answered) {
    match answered {
        Answered::Kept { address } => {
            feedback::banner(
                ui,
                Status::Success,
                &tr!(
                    "{address} is kept. Home lists it, with its projects.",
                    address = address.as_str()
                ),
                None,
            );
        }
        Answered::Declined { page } => {
            feedback::banner(
                ui,
                Status::Info,
                &tr!(
                    "Nothing was kept. The access you granted stays listed in your Google \
                     Account until you remove it there:"
                ),
                None,
            );
            ui.add_space(space::S);
            address(ui, &screens.links(), page, DATA);
        }
        Answered::Settled { text } => {
            feedback::banner(ui, Status::Success, text, None);
        }
    }
}

/// What a refusal of a command says, when it has no words of its own.
fn refusal(error: &Error) -> String {
    tr!(
        "This did not work: {failure}.",
        failure = words::failure(error)
    )
}

/// Why a client was not saved or not removed (CON-129, CON-133): one reason, never the file's
/// content.
fn client_refusal(error: &Error, clients: &[ClientView]) -> String {
    client_sentence(error, clients, &tr!("The client was not saved"))
}

/// Why a client supplied was not used: `source` names it (a file's name, the pasted text, the
/// typed client), and the reason is the engine's, never a quote of the file (CON-129).
fn not_used(error: &Error, source: &str, clients: &[ClientView]) -> String {
    client_sentence(
        error,
        clients,
        &tr!("{source} was not used", source = source),
    )
}

/// The sentence of a refusal of a client, which begins with `opening`.
fn client_sentence(error: &Error, clients: &[ClientView], opening: &str) -> String {
    let code = error.code().as_str();
    let place = match (error.fact(wire!("line")), error.fact(wire!("column"))) {
        (Some(FactValue::Unsigned(line)), Some(FactValue::Unsigned(column))) => Some(tr!(
            "The problem is at line {line}, column {column}.",
            line = line.to_string(),
            column = column.to_string()
        )),
        _ => None,
    };
    let reason = if code == wire!("auth.google.client.too_large") {
        tr!(
            "it is larger than {limit} bytes, the most a client file may be.",
            limit = match error.fact(wire!("limit_bytes")) {
                Some(FactValue::Unsigned(limit)) => limit.to_string(),
                _ => firecraft_engine::MAX_KEY_FILE_BYTES.to_string(),
            }
        )
    } else if code == wire!("auth.google.client.too_deep") {
        tr!("it nests deeper than a client file may.")
    } else if code == wire!("auth.google.client.not_json") {
        tr!("it is not JSON.")
    } else if code == wire!("auth.google.client.repeated_member") {
        tr!("an object in it names a member twice.")
    } else if code == wire!("auth.google.client.service_account") {
        tr!(
            "it is a service account key, not an OAuth client. Choose Use a service account key \
             to add it as a key."
        )
    } else if code == wire!("auth.google.client.web_client") {
        tr!("it is a client of the type Web application. Create a client of the type Desktop app.")
    } else if code == wire!("auth.google.client.no_secret") {
        tr!("its client has no secret, and Google has not been seen to accept one without.")
    } else if code == wire!("auth.google.client.invalid_id") {
        tr!("the client ID must be 1 to 256 letters, digits, “-”, “_” and “.”.")
    } else if code == wire!("auth.google.client.invalid_secret") {
        tr!("the client secret must be 1 to 256 printable characters without spaces.")
    } else if code == wire!("auth.google.client.not_a_client") {
        tr!("it is not the file of a Desktop app client.")
    } else if code == wire!("connections.google_client.in_use") {
        let users: Vec<String> = clients
            .iter()
            .flat_map(|client| client.accounts.iter())
            .map(|account| shown_address(account.address.as_ref()))
            .collect();
        return tr!(
            "The client was not changed: it is used by {accounts}. Sign those accounts out \
             first, from Home.",
            accounts = if users.is_empty() {
                tr!("a signed-in account")
            } else {
                users.join(", ")
            }
        );
    } else if code == wire!("connections.google.no_such_client") {
        return tr!(
            "The client was not saved in the place of the one the account used, because that \
             client is no longer on this device. Sign the account out, then sign in with the \
             new client."
        );
    } else if code == CONFIRMATION_REQUIRED.as_str() {
        return tr!("The client was not removed: the confirmation was not taken.");
    } else {
        return tr!(
            "The client was not saved: {failure}.",
            failure = words::failure(error)
        );
    };
    let sentence = tr!("{opening}: {reason}", opening = opening, reason = reason);
    match place {
        Some(place) => tr!("{sentence} {place}", sentence = sentence, place = place),
        None => sentence,
    }
}
