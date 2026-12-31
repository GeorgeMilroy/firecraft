//! Signing in with a Google account: the OAuth client, the services, the wait for the browser and
//! the decision about the account (spec 003, section 4; CON-100 to CON-110).
//!
//! Taken from `firecraft-ui`'s `app/add/google.rs`, without what draws.

use std::path::PathBuf;
use std::sync::Arc;

use firecraft_engine::commands::google::{
    AddGoogle, AddGoogleParams, Answer, AnswerOutput, AnswerParams, AnswerSignIn, CheckClient,
    CheckClientOutput, CheckClientParams, DecisionView, GrantScopes, GrantScopesParams,
    ListClients, ListClientsOutput, ListClientsParams, RemoveClient, RemoveClientOutput,
    RemoveClientParams, SetClient, SetClientOutput, SetClientParams, SignInOutput,
};
use firecraft_engine::connections::google::{AccountView, ClientView, ServiceName};
use firecraft_engine::{Invocation, Options};
use firecraft_i18n::tr;
use firecraft_model::{Error, SecretBytes};
use firecraft_ports::{FileFilter, FilePicker};

use super::{Clipboard, Field, Reading, Secret, read_file, read_path, ready};
use crate::app::add::file::{self, Mailbox, Read};
use crate::app::add::google::{
    CLIENT_FILES, Ending, SERVICES, client_refusal, ended_meanwhile, ending_of, not_used, refusal,
    service_name, shown_address,
};
use crate::app::add::not_read;
use crate::app::add::secret::parameter;
use crate::app::following::ended;
use crate::app::front::Front;
use crate::status::Status;
use crate::wire;

/// How the sign-in begins.
pub enum Begin {
    /// The method was chosen.
    Method,
    /// An OAuth client file was given where a key was asked for.
    ClientFile(Read),
    /// An account signs in again.
    Again { account: String },
    /// An account grants another service, or chooses which.
    Grant {
        account: String,
        service: Option<ServiceName>,
    },
    /// The client of an account is supplied again.
    SupplyClient { client: String },
}

impl std::fmt::Debug for Begin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(std::any::type_name::<Self>())
    }
}

/// What the sign-in is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    New,
    Again(String),
    Grant(String),
}

/// An OAuth client the user gave, checked and not saved yet.
pub struct Supplied {
    pub client_id: String,
    /// The name of the file it is from, if any.
    pub file: Option<String>,
    secret: SecretBytes,
    /// Whether `secret` is the whole client file.
    whole: bool,
    /// Whether the secret may still be in the clipboard.
    pasted: bool,
}

impl Supplied {
    /// The client as a command takes it: the file's text, or the ID and the secret.
    fn parameters(
        &self,
    ) -> (
        Option<firecraft_engine::SecretText>,
        Option<String>,
        Option<firecraft_engine::SecretText>,
    ) {
        let secret = Some(parameter(&self.secret));
        if self.whole {
            (secret, None, None)
        } else {
            (None, Some(self.client_id.clone()), secret)
        }
    }
}

pub enum Step {
    /// The saved clients are read.
    Loading,
    /// One of the saved clients is chosen.
    Clients,
    /// A client is asked for.
    Supply,
    /// The client is shown before it is saved.
    Review(Supplied),
    Services,
    /// The browser is open.
    Waiting,
    Ended(Ending),
    /// The account waits to be kept or declined.
    Decision(Box<DecisionView>),
    Answered(Answered),
}

/// What the answer to a decision did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answered {
    Kept { address: String },
    Declined { page: String },
    Settled { text: String },
}

/// See the module documentation.
pub struct Flow {
    purpose: Purpose,
    step: Step,
    clients: Vec<ClientView>,
    chosen: usize,
    /// The client that the one supplied takes the place of.
    replacing: Option<String>,
    /// Whether a client was supplied in the place of another and saved.
    pub(super) supplied_again: bool,
    listing: Option<Invocation<ListClientsOutput>>,
    /// Whether removing the chosen client is being asked about.
    pub asks_remove: bool,
    removing: Option<Invocation<RemoveClientOutput>>,
    pub(super) client_id: String,
    pub(super) name: String,
    reading: Option<Reading>,
    checking: Option<(Supplied, String, Invocation<CheckClientOutput>)>,
    saving: Option<Invocation<SetClientOutput>>,
    selected: Vec<ServiceName>,
    /// The service to grant.
    pub grant: Option<ServiceName>,
    signing: Option<Invocation<SignInOutput>>,
    answering: Option<Invocation<AnswerOutput>>,
    problem: Option<String>,
    pub(super) clipboard: Clipboard,
    /// The account that signed in here and is kept, by its ID and its address.
    pub(super) signed_in: Option<(String, String)>,
}

/// An account by its ID and its address.
fn named(account: &AccountView) -> (String, String) {
    (account.id.clone(), shown_address(account.address.as_ref()))
}

impl Flow {
    pub(super) fn new(begin: Begin, front: &Front) -> Self {
        let mut flow = Self {
            purpose: Purpose::New,
            step: Step::Loading,
            clients: Vec::new(),
            chosen: 0,
            replacing: None,
            supplied_again: false,
            listing: None,
            asks_remove: false,
            removing: None,
            client_id: String::new(),
            name: String::new(),
            reading: None,
            checking: None,
            saving: None,
            selected: Vec::new(),
            grant: None,
            signing: None,
            answering: None,
            problem: None,
            clipboard: Clipboard::Nothing,
            signed_in: None,
        };
        let list = || Some(front.engine.call::<ListClients>(ListClientsParams {}));
        match begin {
            Begin::Method => flow.listing = list(),
            Begin::ClientFile(read) => {
                flow.listing = list();
                flow.take_file(read, front);
            }
            Begin::Again { account } => {
                flow.purpose = Purpose::Again(account);
                flow.sign_in(front);
            }
            Begin::Grant { account, service } => {
                flow.purpose = Purpose::Grant(account);
                flow.grant = service;
                if service.is_some() {
                    flow.sign_in(front);
                } else {
                    flow.step = Step::Services;
                }
            }
            Begin::SupplyClient { client } => {
                flow.replacing = Some(client);
                flow.step = Step::Supply;
            }
        }
        flow
    }

    #[must_use]
    pub const fn step(&self) -> &Step {
        &self.step
    }

    #[must_use]
    pub const fn purpose(&self) -> &Purpose {
        &self.purpose
    }

    #[must_use]
    pub fn clients(&self) -> &[ClientView] {
        &self.clients
    }

    #[must_use]
    pub const fn chosen(&self) -> usize {
        self.chosen
    }

    /// The client that signs in.
    #[must_use]
    pub fn client(&self) -> Option<&ClientView> {
        self.clients.get(self.chosen)
    }

    pub const fn choose_client(&mut self, at: usize) {
        self.chosen = at;
        self.asks_remove = false;
    }

    pub(super) const fn problem(&self) -> Option<&String> {
        self.problem.as_ref()
    }

    pub(super) const fn finished(&self) -> bool {
        matches!(
            self.step,
            Step::Answered(_) | Step::Ended(Ending::Renewed { .. })
        )
    }

    /// Whether a client file is asked for now.
    pub(super) const fn takes_file(&self) -> bool {
        matches!(self.step, Step::Supply) && !self.is_reading()
    }

    /// Whether a client is being read or checked.
    #[must_use]
    pub const fn is_reading(&self) -> bool {
        self.reading.is_some() || self.checking.is_some()
    }

    /// Whether the secret of a client is held that is not saved yet.
    pub(super) const fn holds_secret(&self) -> bool {
        self.checking.is_some() || matches!(self.step, Step::Review(_))
    }

    /// Whether the client has no name yet.
    #[must_use]
    pub fn is_unnamed(&self) -> bool {
        self.name.trim().is_empty()
    }

    #[must_use]
    pub const fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    #[must_use]
    pub const fn is_removing(&self) -> bool {
        self.removing.is_some()
    }

    #[must_use]
    pub const fn is_answering(&self) -> bool {
        self.answering.is_some()
    }

    pub(super) fn asks(&self) -> (Vec<Field>, Vec<Secret>) {
        match self.step {
            Step::Supply => (
                vec![Field::ClientId],
                vec![Secret::ClientFile, Secret::ClientSecret],
            ),
            Step::Review(_) => (vec![Field::ClientName], Vec::new()),
            _ => Default::default(),
        }
    }

    /// Whether `service` is asked for.
    #[must_use]
    pub fn is_selected(&self, service: ServiceName) -> bool {
        service == ServiceName::Projects || self.selected.contains(&service)
    }

    pub fn select(&mut self, service: ServiceName, on: bool) {
        self.selected.retain(|known| *known != service);
        if on && service != ServiceName::Projects {
            self.selected.push(service);
        }
    }

    /// Stops reading and checking a client that is not wanted any more.
    fn stop_supply(&mut self) {
        if let Some((_, _, checking)) = self.checking.take() {
            checking.cancel();
        }
        self.reading = None;
    }

    /// Ends what runs, and forgets the client that was not saved. An account that waits to be
    /// kept or declined is declined, so that its tokens do not outlast the dialog (CON-132).
    pub(super) fn end(&mut self, front: &mut Front) {
        if let Some(answering) = self.answering.take() {
            front.accounts.answered(answering);
        } else if let Step::Decision(decision) = &self.step {
            front.accounts.decline(&front.engine, decision);
        } else if let Some(Ok(SignInOutput::DecisionNeeded { decision, .. })) =
            self.signing.as_mut().and_then(ended)
        {
            // The question came as the dialog closed.
            front.accounts.decline(&front.engine, &decision);
        }
        if let Some(signing) = self.signing.take() {
            signing.cancel();
        }
        if let Some(saving) = self.saving.take() {
            saving.cancel();
        }
        self.stop_supply();
        if matches!(self.step, Step::Review(_)) {
            self.step = Step::Supply;
        }
    }

    /// Goes to the step where another client is supplied. A client being saved is waited for.
    pub fn another_client(&mut self) {
        if self.is_saving() {
            return;
        }
        self.stop_supply();
        self.problem = None;
        self.step = Step::Supply;
    }

    /// Whether the saved clients can be gone back to.
    #[must_use]
    pub const fn has_clients(&self) -> bool {
        !self.clients.is_empty() && self.replacing.is_none()
    }

    pub fn back_to_clients(&mut self) {
        if self.has_clients() {
            self.stop_supply();
            self.problem = None;
            self.step = Step::Clients;
        }
    }

    pub fn to_services(&mut self) {
        self.problem = None;
        self.step = Step::Services;
    }

    /// Reads the file at `path`, unless nothing can be read now.
    pub(super) fn read(&mut self, path: PathBuf, front: &Front) -> bool {
        let reads = ready(front);
        if reads {
            let reading = read_path(front, path);
            self.reads(reading);
        }
        reads
    }

    pub(super) fn pick(&mut self, picker: Arc<dyn FilePicker>, front: &Front) {
        if !ready(front) || !self.takes_file() {
            return;
        }
        let filter = vec![FileFilter {
            label_key: CLIENT_FILES.english(),
            extensions: vec![wire!("json")],
        }];
        let reading = read_file(
            front,
            Box::pin(async move {
                let chosen = picker.pick_open(filter, false).await?.pop();
                match chosen {
                    Some(source) => file::read(source).await.map(Some),
                    None => Ok(None),
                }
            }),
        );
        self.reads(reading);
    }

    fn reads(&mut self, reading: Result<Reading, Error>) {
        self.problem = None;
        match reading {
            Ok(reading) => self.reading = Some(reading),
            Err(error) => self.problem = Some(not_read(&error)),
        }
    }

    fn take_file(&mut self, read: Read, front: &Front) {
        let source = read.name.clone();
        let supplied = Supplied {
            client_id: String::new(),
            file: Some(read.name),
            secret: read.bytes,
            whole: true,
            pasted: false,
        };
        self.check(supplied, source, front);
    }

    /// Takes the text of a client file, or the secret that goes with the client ID typed.
    pub(super) fn supply(&mut self, secret: Secret, text: SecretBytes, front: &Front) {
        let whole = secret == Secret::ClientFile;
        let supplied = Supplied {
            client_id: self.client_id.trim().to_owned(),
            file: None,
            secret: text,
            whole,
            pasted: true,
        };
        let source = if whole {
            tr!("The pasted text")
        } else {
            tr!("The typed client")
        };
        self.check(supplied, source, front);
    }

    fn check(&mut self, supplied: Supplied, source: String, front: &Front) {
        self.problem = None;
        if let Some((_, _, checking)) = self.checking.take() {
            checking.cancel();
        }
        let (file, client_id, secret) = supplied.parameters();
        let running = front.engine.call::<CheckClient>(CheckClientParams {
            name: None,
            file,
            client_id,
            secret,
        });
        self.checking = Some((supplied, source, running));
    }

    /// Saves the client under the name typed.
    pub fn save(&mut self, front: &Front) {
        let Step::Review(supplied) = &self.step else {
            return;
        };
        let name = self.name.trim();
        if name.is_empty() || self.is_saving() {
            return;
        }
        let (file, client_id, secret) = supplied.parameters();
        self.saving = Some(front.engine.call::<SetClient>(SetClientParams {
            name: name.to_owned(),
            file,
            client_id,
            secret,
            client: self.replacing.clone(),
        }));
        self.problem = None;
    }

    /// Removes the chosen client, after the question.
    pub fn remove_client(&mut self, front: &Front) {
        if !std::mem::take(&mut self.asks_remove) || self.is_removing() {
            return;
        }
        if let Some(client) = self.client() {
            let options = Options::default().confirmed(client.name.clone());
            let params = RemoveClientParams {
                client: client.id.clone(),
            };
            self.removing = Some(front.engine.call_with::<RemoveClient>(params, options));
        }
    }

    /// Opens Google's page and waits for its answer.
    pub fn sign_in(&mut self, front: &Front) {
        let running = match &self.purpose {
            Purpose::New => front.engine.call::<AddGoogle>(AddGoogleParams {
                client: self.client().map(|client| client.id.clone()),
                services: SERVICES
                    .into_iter()
                    .filter(|service| self.selected.contains(service))
                    .collect(),
                account: None,
            }),
            Purpose::Again(account) => front.engine.call::<AddGoogle>(AddGoogleParams {
                client: None,
                services: Vec::new(),
                account: Some(account.clone()),
            }),
            Purpose::Grant(account) => {
                let Some(service) = self.grant else {
                    return;
                };
                front.engine.call::<GrantScopes>(GrantScopesParams {
                    account: account.clone(),
                    service,
                })
            }
        };
        self.problem = None;
        self.signing = Some(running);
        self.step = Step::Waiting;
    }

    pub fn stop_waiting(&mut self) {
        if let Some(signing) = self.signing.take() {
            signing.cancel();
            self.step = Step::Ended(Ending::Said {
                status: Status::Info,
                text: tr!("The sign-in was cancelled. Nothing was saved."),
            });
        }
    }

    /// Begins again after a sign-in that ended with nothing.
    pub fn retry(&mut self, front: &Front) {
        self.problem = None;
        if self.purpose == Purpose::New {
            self.step = Step::Services;
        } else {
            self.sign_in(front);
        }
    }

    /// Answers what the sign-in asks.
    pub fn answer(&mut self, answer: Answer, front: &Front) {
        if let Step::Decision(decision) = &self.step
            && !self.is_answering()
        {
            self.problem = None;
            self.answering = Some(front.engine.call::<AnswerSignIn>(AnswerParams {
                decision: decision.id.clone(),
                answer,
            }));
        }
    }

    pub(super) fn follow(&mut self, front: &mut Front) {
        self.follow_clients(front);
        self.follow_supply(front);
        if let Some(result) = self.signing.as_mut().and_then(ended) {
            self.signing = None;
            if let Ok(SignInOutput::Replaced { account, .. }) = &result {
                self.signed_in = Some(named(account));
            }
            self.step = after_sign_in(result, front);
        }
        if let Some(result) = self.answering.as_mut().and_then(ended) {
            self.answering = None;
            if let Ok(
                AnswerOutput::Kept { account }
                | AnswerOutput::Replaced { account }
                | AnswerOutput::KeptHeld { account },
            ) = &result
            {
                self.signed_in = Some(named(account));
            }
            match after_answer(result, front) {
                Ok(step) => self.step = step,
                Err(problem) => self.problem = Some(problem),
            }
        }
    }

    fn follow_clients(&mut self, front: &mut Front) {
        if let Some(result) = self.listing.as_mut().and_then(ended) {
            self.listing = None;
            let waits = matches!(self.step, Step::Loading);
            match result {
                Ok(output) => {
                    self.clients = output.clients;
                    if waits {
                        self.step = if self.clients.is_empty() {
                            Step::Supply
                        } else {
                            Step::Clients
                        };
                    }
                }
                Err(error) => {
                    self.problem = Some(refusal(&error));
                    if waits {
                        self.step = Step::Supply;
                    }
                }
            }
        }
        if let Some(result) = self.removing.as_mut().and_then(ended) {
            self.removing = None;
            match result {
                Ok(output) => {
                    self.clients.retain(|client| client.id != output.removed);
                    self.chosen = 0;
                    self.problem = None;
                    if self.clients.is_empty() {
                        self.step = Step::Supply;
                    }
                    front.accounts.refresh();
                }
                Err(error) => self.problem = Some(client_refusal(&error, &self.clients)),
            }
        }
    }

    fn follow_supply(&mut self, front: &Front) {
        if let Some(result) = self.reading.as_ref().and_then(Mailbox::take) {
            self.reading = None;
            match result {
                Ok(None) => {}
                Ok(Some(read)) => self.take_file(read, front),
                Err(error) => self.problem = Some(not_read(&error)),
            }
        }
        if let Some((_, _, checking)) = &mut self.checking
            && let Some(result) = ended(checking)
            && let Some((supplied, source, _)) = self.checking.take()
        {
            match result {
                Ok(output) => {
                    self.name.clear();
                    self.step = Step::Review(Supplied {
                        client_id: output.client_id,
                        ..supplied
                    });
                }
                Err(error) => {
                    self.problem = Some(not_used(&error, &source, &self.clients));
                    // A client file given in place of a key begins here, with nothing shown yet.
                    if matches!(self.step, Step::Loading) {
                        self.step = Step::Supply;
                    }
                }
            }
        }
        if let Some(result) = self.saving.as_mut().and_then(ended) {
            self.saving = None;
            match result {
                Ok(saved) => {
                    let pasted = matches!(&self.step, Step::Review(supplied) if supplied.pasted);
                    self.clipboard = if pasted {
                        Clipboard::Offered
                    } else {
                        Clipboard::Nothing
                    };
                    self.clients.retain(|client| client.id != saved.client.id);
                    self.clients.push(saved.client);
                    self.chosen = self.clients.len().saturating_sub(1);
                    self.supplied_again = self.replacing.take().is_some();
                    self.problem = None;
                    self.step = Step::Services;
                }
                Err(error) => self.problem = Some(client_refusal(&error, &self.clients)),
            }
        }
    }
}

fn after_sign_in(result: Result<SignInOutput, Error>, front: &mut Front) -> Step {
    let output = match result {
        Ok(output) => output,
        Err(error) => return Step::Ended(ending_of(&error)),
    };
    Step::Ended(match output {
        SignInOutput::DecisionNeeded { decision, .. } => {
            return Step::Decision(Box::new(decision));
        }
        SignInOutput::Replaced { account, .. } => {
            front.accounts.refresh();
            Ending::Renewed {
                address: shown_address(account.address.as_ref()),
            }
        }
        SignInOutput::NotGranted { service, .. } => Ending::Said {
            status: Status::Warning,
            text: match service {
                Some(service) => tr!(
                    "Google did not grant {service}: its answer kept the earlier grant, so \
                     nothing changed. Google may be keeping an earlier grant to this client; \
                     removing FireCraft's access in your Google Account and signing in again \
                     asks anew.",
                    service = service_name(service)
                ),
                None => {
                    tr!("Google kept the earlier grant and gave no new one, so nothing changed.")
                }
            },
        },
        SignInOutput::DifferentAccount {
            held, signed_in, ..
        } => Ending::DifferentAccount {
            held: shown_address(held.as_ref()),
            signed_in: shown_address(signed_in.as_ref()),
        },
        SignInOutput::GoogleError { code, .. } => Ending::Said {
            status: Status::Danger,
            text: tr!(
                "Google's page answered with the error {code}, so nothing was saved.",
                code = code.shown.as_str()
            ),
        },
    })
}

/// The step after an answer, or what to say above the question when it was not taken.
fn after_answer(result: Result<AnswerOutput, Error>, front: &mut Front) -> Result<Step, String> {
    Ok(match result {
        Ok(AnswerOutput::Kept { account }) => {
            front.accounts.kept(&account.id);
            Step::Answered(Answered::Kept {
                address: shown_address(account.address.as_ref()),
            })
        }
        Ok(AnswerOutput::Declined { manual_page }) => Step::Answered(Answered::Declined {
            page: manual_page.to_owned(),
        }),
        Ok(AnswerOutput::Replaced { account }) => {
            front.accounts.refresh();
            Step::Answered(Answered::Settled {
                text: tr!(
                    "{address} now has the new grant; its connections use it.",
                    address = shown_address(account.address.as_ref())
                ),
            })
        }
        Ok(AnswerOutput::KeptHeld { account }) => {
            front.accounts.refresh();
            Step::Answered(Answered::Settled {
                text: tr!(
                    "{address} keeps the grant it had. The new one was dropped without ending \
                     anything at Google.",
                    address = shown_address(account.address.as_ref())
                ),
            })
        }
        Err(error) => {
            let code = error.code().as_str();
            if code == wire!("connections.google.decision_expired")
                || code == wire!("connections.google.no_decision")
            {
                Step::Ended(Ending::Expired)
            } else if ended_meanwhile(&error) {
                front.accounts.refresh();
                Step::Ended(ending_of(&error))
            } else {
                return Err(refusal(&error));
            }
        }
    })
}
