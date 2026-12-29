//! Adding a connection, and giving one its next credential (spec 003, sections 1 to 7): what the
//! dialog is at, what is chosen in it, and the commands it runs.
//!
//! Taken from `firecraft-ui`'s `app/add.rs`, without what draws. A view keeps the text of a
//! secret in a masked field of its own and hands it over once; it is held here only from the
//! check of a key to the command that uses it, and shown nowhere (SEC-040, CON-012).

pub mod emulator;
pub mod gcloud;
pub mod google;

use std::mem::{Discriminant, discriminant};
use std::path::PathBuf;

use firecraft_engine::commands::connections::add::KeyNames;
use firecraft_engine::commands::connections::edit::SetCredentialOutput;
use firecraft_engine::commands::connections::{
    AddAccessToken, AddAccessTokenParams, AddOutput, AddProject, AddProjectParams,
    AddServiceAccount, AddServiceAccountParams, CheckCredential, CheckCredentialOutput,
    CheckCredentialParams, CredentialUsers, CredentialUsersOutput, Notice, OldKey,
    RemoveCredentialParams, SetCredential, SetCredentialParams,
};
use firecraft_engine::connections::emulators::FoundView;
use firecraft_engine::connections::view::{
    ConnectionState, ConnectionView, MethodName, ServiceName, TestReport,
};
use firecraft_engine::{
    CANCELLED, CONFIRMATION_REQUIRED, Given, Invocation, LeadsTo, SecretText, StatedChange,
    StoreState,
};
use firecraft_i18n::tr;
use firecraft_model::{Error, SecretBytes};
use firecraft_ports::{BoxFuture, PlatformKind};

use self::google::Begin;
use super::Front;
use super::home::Outcome as HomeOutcome;
use crate::app::add::emulator::Prefill;
use crate::app::add::file::{self, Mailbox, Read};
use crate::app::add::google::shown_address;
use crate::app::add::methods::{self, Availability, Method};
use crate::app::add::secret::parameter;
use crate::app::add::{Form, not_read, oauth_client, words};
use crate::app::confirming::{Standing, leads_elsewhere, overtaken, shows};
use crate::app::emulators::typed_address;
use crate::app::following::ended;
use crate::app::google::{Need, state_of};
use crate::app::overview::missing;
use crate::app::suggest::{Chosen, Suggestions};
use crate::app::view;
use crate::wire;

/// How the dialog begins.
#[derive(Debug)]
pub enum Start {
    /// With the choice of a method.
    Methods,
    /// With a file dropped on the window.
    Dropped(PathBuf),
    /// Another project with the credential of a connection.
    Project(Box<ConnectionView>),
    /// The next credential of a connection.
    Credential(Box<ConnectionView>),
    Google(Begin),
    Emulator(Option<Prefill>),
    /// The Google Cloud CLI's location, confirmed for a connection: again, or for the first time
    /// on this device.
    GcloudFor(Box<ConnectionView>),
}

impl Start {
    /// The title of the dialog, which says what was asked for.
    fn title(&self) -> String {
        match self {
            Self::Google(Begin::Again { .. }) => tr!("Sign in again"),
            Self::Google(Begin::Grant { .. }) => tr!("Grant access"),
            Self::Google(Begin::SupplyClient { .. }) => tr!("Supply the client"),
            Self::GcloudFor(view) if !missing(view) => tr!("Confirm the Google Cloud CLI again"),
            _ => self
                .names()
                .map_or_else(|| tr!("Add connection"), |named| named.title()),
        }
    }

    /// The connection that the title names; `None` when it names none.
    fn names(&self) -> Option<Named> {
        let (asks, view) = match self {
            Self::Credential(view) if takes_account(view) => (Asks::Account, view),
            Self::Credential(view) => (Asks::Credential, view),
            Self::GcloudFor(view) if missing(view) => (Asks::Program, view),
            _ => return None,
        };
        Some(Named {
            asks,
            view: view.clone(),
        })
    }
}

/// What is asked for a connection whose name is in the title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    Account,
    Credential,
    Program,
}

/// The connection that the title names, as it was when the title was made.
struct Named {
    asks: Asks,
    view: Box<ConnectionView>,
}

impl Named {
    fn title(&self) -> String {
        let name = self.view.name.as_str();
        match self.asks {
            Asks::Account => tr!("Google account for {name}", name = name),
            Asks::Credential => tr!("New credential for {name}", name = name),
            Asks::Program => tr!("Google Cloud CLI for {name}", name = name),
        }
    }
}

/// A text the user types that is no secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Project,
    Name,
    /// The label of a pasted token's principal.
    Label,
    ClientId,
    ClientName,
    /// The Google Cloud CLI's path.
    Location,
    /// The address of an emulator.
    Address(ServiceName),
}

/// A text the user types or pastes that is a secret: only a masked field holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Secret {
    Key,
    Token,
    ClientFile,
    ClientSecret,
}

/// Whether a secret that was pasted may still be in the clipboard, and what was done about it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Clipboard {
    #[default]
    Nothing,
    /// Emptying it is offered.
    Offered,
    Emptied,
    /// The browser refused to empty it.
    Refused,
}

/// A dialog, by its number in this run, and how many secrets were given in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    dialog: u64,
    secrets: u64,
}

/// What the dialog adds, or for what.
enum Flow {
    Choose,
    Key,
    Token,
    Project(Box<ConnectionView>),
    Credential(Box<ConnectionView>),
    Google(Box<google::Flow>),
    Emulator(Box<emulator::Flow>),
    Gcloud(Box<gcloud::Flow>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Supply,
    Details,
    Running,
    Result,
}

/// The step the dialog is at. Another one has other fields and buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Methods,
    Key,
    Details,
    Token,
    Account,
    Testing,
    Result,
    Google(Discriminant<google::Step>),
    Emulator(emulator::Stage),
    Gcloud(Discriminant<gcloud::Step>),
}

/// What the dialog shows.
#[derive(Clone, Copy)]
pub enum Page<'a> {
    Methods,
    /// A service account key is asked for.
    Key,
    /// The key was accepted; its project and settings follow.
    KeyDetails,
    Token,
    Project(&'a ConnectionView),
    Credential(&'a ConnectionView),
    /// The Google account of a connection that has none any more is chosen.
    Account(&'a ConnectionView),
    /// The test runs.
    Testing,
    Result(&'a Outcome),
    Google(&'a google::Flow),
    Emulator(&'a emulator::Flow),
    Gcloud(&'a gcloud::Flow),
}

enum Pending {
    Add(Invocation<AddOutput>),
    Set(Invocation<SetCredentialOutput>),
}

/// How adding ended.
pub enum Outcome {
    Added(Box<AddOutput>),
    /// The connection with its new credential, what became of the key it used before (SEC-007),
    /// and what the test of a Google account found.
    Credential(Box<ConnectionView>, Option<OldKey>, Option<TestReport>),
}

/// A file being read: nothing while it is, and nothing in it when no file was chosen.
type Reading = Mailbox<Result<Option<Read>, Error>>;

/// See the module documentation.
pub struct Adding {
    title: String,
    /// The connection in the title.
    named: Option<Named>,
    /// Whether it began with the choice of a method, and showed it.
    chooses: bool,
    flow: Flow,
    stage: Stage,
    pub form: Form,
    /// The secret of the open flow, from its check to the command that uses it.
    kept: Option<SecretBytes>,
    pasted: bool,
    offer: Offer,
    file_name: Option<String>,
    reading: Option<Reading>,
    checking: Option<Invocation<AddOutput>>,
    key_names: Option<KeyNames>,
    pending: Option<Pending>,
    outcome: Option<Outcome>,
    notices: Vec<Notice>,
    problem: Option<String>,
    clipboard: Clipboard,
    confirm: Option<Box<CheckCredentialOutput>>,
    credential_check: Option<(Invocation<CheckCredentialOutput>, bool)>,
    /// What becomes of the key that is replaced, as far as it is known before another is given.
    old_key: Option<OldKey>,
    asking_old_key: Option<Invocation<CredentialUsersOutput>>,
    /// The saved connections as the last answer was of them.
    standing: Option<Standing>,
    /// Whether it was said that a key is long-lived.
    warned: bool,
    suggestions: Suggestions,
    suggested_key: Option<String>,
    /// The key is to be saved in the browser: it is asked for again once the connection is there
    /// (SEC-076).
    pub save_key: bool,
    /// The Google account chosen for the connection, by its ID and its address.
    account: Option<(String, String)>,
    /// What the test of the account found when it was not given to the connection, and its address.
    refused: Option<(TestReport, String)>,
    /// The sign-in of another account, which the connection can then be given.
    signing: Option<Box<google::Flow>>,
}

impl std::fmt::Debug for Adding {
    /// Without what is typed and held.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.stage)
            .finish_non_exhaustive()
    }
}

/// Why nothing can be added now, in the words of the dialog.
fn blocked(front: &Front) -> Option<String> {
    words::store_reason(front.store_state(), front.platform)
}

const fn ready(front: &Front) -> bool {
    matches!(front.store_state(), StoreState::Ready { .. })
}

/// Reads a file off the interface thread; the view is woken once it is read.
fn read_file(
    front: &Front,
    read: BoxFuture<'static, Result<Option<Read>, Error>>,
) -> Result<Reading, Error> {
    let mailbox = Mailbox::new();
    let (answer, wake) = (mailbox.clone(), front.wake.clone());
    front.spawner.spawn(Box::pin(async move {
        answer.put(read.await);
        wake.notify();
    }))?;
    Ok(mailbox)
}

/// Reads the file at `path`, which the user dropped or chose to read.
fn read_path(front: &Front, path: PathBuf) -> Result<Reading, Error> {
    let picker = front.files.clone();
    let path = path.to_string_lossy().into_owned();
    read_file(
        front,
        Box::pin(async move { file::at_path(picker, path).await.map(Some) }),
    )
}

/// What the dialog is prefilled with to add `found`: it and the other found emulators that run
/// for the same project.
fn prefill(all: &[FoundView], found: &FoundView) -> Prefill {
    let project = |emulator: &FoundView| {
        emulator
            .project
            .as_ref()
            .map(|project| project.shown.clone())
    };
    let mut addresses = vec![(found.service, typed_address(&found.address))];
    for other in all {
        let taken = addresses
            .iter()
            .any(|(service, _)| *service == other.service);
        if !taken && project(other) == project(found) {
            addresses.push((other.service, typed_address(&other.address)));
        }
    }
    Prefill { addresses }
}

impl Adding {
    fn new(start: Start, front: &mut Front) -> Self {
        let mut adding = Self {
            title: start.title(),
            named: start.names(),
            chooses: matches!(start, Start::Methods),
            flow: Flow::Choose,
            stage: Stage::Supply,
            form: Form::default(),
            kept: None,
            pasted: false,
            offer: Offer::default(),
            file_name: None,
            reading: None,
            checking: None,
            key_names: None,
            pending: None,
            outcome: None,
            notices: Vec::new(),
            problem: None,
            clipboard: Clipboard::default(),
            confirm: None,
            credential_check: None,
            old_key: None,
            asking_old_key: None,
            standing: None,
            warned: false,
            suggestions: Suggestions::default(),
            suggested_key: None,
            save_key: false,
            account: None,
            refused: None,
            signing: None,
        };
        match start {
            Start::Methods => {
                let offered = front.platform == PlatformKind::Desktop
                    && methods::availability(Method::Gcloud, front.platform, &front.capabilities)
                        == Availability::Available;
                adding.suggestions.look(&front.engine, offered);
            }
            Start::Dropped(path) => {
                adding.flow = Flow::Key;
                adding.read_key(path, front);
            }
            Start::Project(view) => {
                adding.flow = Flow::Project(view);
                adding.stage = Stage::Details;
            }
            Start::Credential(view) => {
                adding.flow = Flow::Credential(view);
                adding.warned = true;
            }
            Start::Google(begin) => {
                adding.flow = Flow::Google(Box::new(google::Flow::new(begin, front)));
            }
            Start::Emulator(prefill) => {
                adding.flow = Flow::Emulator(Box::new(emulator::Flow::new(prefill)));
            }
            Start::GcloudFor(connection) => {
                adding.flow = Flow::Gcloud(Box::new(gcloud::Flow::new(Some(connection), front)));
            }
        }
        adding.follow(front);
        adding
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Whether a step has to say that Security Rules do not apply, which the choice of a method
    /// says where the dialog began with it (CON-107).
    #[must_use]
    pub const fn says_rules(&self) -> bool {
        !self.chooses && !matches!(self.flow, Flow::Choose)
    }

    /// The ID of the connection that was saved or got its credential, once one was.
    #[must_use]
    pub fn saved(&self) -> Option<String> {
        match (&self.flow, &self.outcome) {
            (Flow::Emulator(flow), _) => flow.saved(),
            (Flow::Gcloud(flow), _) => flow.saved(),
            (_, Some(Outcome::Added(output))) => {
                output.connection.as_ref().map(|view| view.id.clone())
            }
            (_, Some(Outcome::Credential(view, ..))) => Some(view.id.clone()),
            (_, None) => None,
        }
    }

    /// Whether there is nothing left to do but close the dialog.
    #[must_use]
    pub fn finished(&self) -> bool {
        match &self.flow {
            Flow::Google(flow) => flow.finished(),
            _ => self.saved().is_some(),
        }
    }

    /// Whether a secret is held here, beyond the masked fields: a key or a token from its check to
    /// the end of the command that uses it, and the secret of an OAuth client until it is saved
    /// (CON-012). The bytes of a file that was just read and is not taken over yet are not seen here.
    #[must_use]
    pub fn holds_secret(&self) -> bool {
        self.kept.is_some() || self.google().is_some_and(google::Flow::holds_secret)
    }

    /// Ends what runs, and forgets the secrets.
    fn end(&mut self, front: &mut Front) {
        match self.pending.take() {
            Some(Pending::Add(running)) => running.cancel(),
            Some(Pending::Set(running)) => running.cancel(),
            None => {}
        }
        if let Some(checking) = self.checking.take() {
            checking.cancel();
        }
        if let Some((checking, _)) = self.credential_check.take() {
            checking.cancel();
        }
        self.reading = None;
        self.kept = None;
        self.confirm = None;
        if let Some(flow) = self.google_mut() {
            flow.end(front);
        }
        match &mut self.flow {
            Flow::Emulator(flow) => flow.end(),
            Flow::Gcloud(flow) => flow.end(),
            _ => {}
        }
    }

    /// The Google sign-in that is open: the dialog's own, or that of another account for a
    /// connection.
    fn google(&self) -> Option<&google::Flow> {
        match &self.flow {
            Flow::Google(flow) => Some(flow),
            _ => self.signing.as_deref(),
        }
    }

    fn google_mut(&mut self) -> Option<&mut google::Flow> {
        match &mut self.flow {
            Flow::Google(flow) => Some(flow),
            _ => self.signing.as_deref_mut(),
        }
    }

    #[must_use]
    pub fn page(&self) -> Page<'_> {
        if let Some(flow) = self.google() {
            return Page::Google(flow);
        }
        match (&self.flow, self.stage) {
            (Flow::Choose, _) => Page::Methods,
            (Flow::Emulator(flow), _) => Page::Emulator(flow),
            (Flow::Gcloud(flow), _) => Page::Gcloud(flow),
            (_, Stage::Running) => Page::Testing,
            (flow, stage) => match (flow, stage, &self.outcome) {
                (_, Stage::Result, Some(outcome)) => Page::Result(outcome),
                (Flow::Token, ..) => Page::Token,
                (Flow::Project(from), ..) => Page::Project(from),
                (Flow::Credential(view), ..) if takes_account(view) => Page::Account(view),
                (Flow::Credential(view), ..) => Page::Credential(view),
                (_, Stage::Details, _) => Page::KeyDetails,
                _ => Page::Key,
            },
        }
    }

    /// The step, to tell when another one begins.
    #[must_use]
    pub fn place(&self) -> Place {
        match self.page() {
            Page::Methods => Place::Methods,
            Page::Key | Page::Credential(_) => Place::Key,
            Page::KeyDetails | Page::Project(_) => Place::Details,
            Page::Token => Place::Token,
            Page::Account(_) => Place::Account,
            Page::Testing => Place::Testing,
            Page::Result(_) => Place::Result,
            Page::Google(flow) => Place::Google(discriminant(flow.step())),
            Page::Emulator(flow) => Place::Emulator(flow.stage()),
            Page::Gcloud(flow) => Place::Gcloud(discriminant(flow.step())),
        }
    }

    /// The fields of the step.
    #[must_use]
    pub fn asks(&self) -> (Vec<Field>, Vec<Secret>) {
        match self.page() {
            Page::Methods | Page::Testing | Page::Account(_) => Default::default(),
            Page::Key => (vec![Field::Project], vec![Secret::Key]),
            Page::KeyDetails | Page::Project(_) => (vec![Field::Project, Field::Name], Vec::new()),
            Page::Token => (
                vec![Field::Project, Field::Label, Field::Name],
                vec![Secret::Token],
            ),
            Page::Credential(view) => (Vec::new(), vec![secret_of(view)]),
            Page::Result(_) if self.saved().is_none() => (vec![Field::Project], Vec::new()),
            Page::Result(_) => Default::default(),
            Page::Google(flow) => flow.asks(),
            Page::Emulator(flow) => (flow.asks(), Vec::new()),
            Page::Gcloud(flow) => (flow.asks(), Vec::new()),
        }
    }

    #[must_use]
    pub fn text(&self, field: Field) -> &str {
        match (field, &self.flow) {
            (Field::Project, _) => &self.form.project,
            (Field::Name, _) => &self.form.name,
            (Field::Label, _) => &self.form.label,
            (Field::ClientId, _) => self.google().map_or("", |flow| &flow.client_id),
            (Field::ClientName, _) => self.google().map_or("", |flow| &flow.name),
            (Field::Location, Flow::Gcloud(flow)) => &flow.location,
            (Field::Address(service), Flow::Emulator(flow)) => flow.address(service),
            _ => "",
        }
    }

    pub fn set_text(&mut self, field: Field, text: String) {
        if let (Field::ClientId | Field::ClientName, Some(flow)) = (field, self.google_mut()) {
            if field == Field::ClientId {
                flow.client_id = text;
            } else {
                flow.name = text;
            }
            return;
        }
        match (field, &mut self.flow) {
            (Field::Project, _) => self.form.project = text,
            (Field::Name, _) => self.form.name = text,
            (Field::Label, _) => self.form.label = text,
            (Field::Location, Flow::Gcloud(flow)) => flow.location = text,
            (Field::Address(service), Flow::Emulator(flow)) => flow.set_address(service, text),
            _ => {}
        }
    }

    /// What to say above the step, when something did not work.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        match (self.google(), &self.flow) {
            (Some(flow), _) => flow.problem(),
            (None, Flow::Gcloud(flow)) => flow.problem(),
            _ => None,
        }
        .or(self.problem.as_ref())
        .map(String::as_str)
    }

    #[must_use]
    pub fn clipboard(&self) -> Clipboard {
        self.google().map_or(self.clipboard, |flow| flow.clipboard)
    }

    /// What an offer to empty the clipboard is made for: this dialog, and the last secret given
    /// in it.
    #[must_use]
    pub const fn offer(&self) -> Offer {
        self.offer
    }

    /// The clipboard was emptied, or the browser refused, after the offer made for `offer`. An
    /// answer that comes when another secret was given meanwhile says nothing about that one.
    pub fn emptied(&mut self, offer: Offer, done: bool) {
        if offer != self.offer {
            return;
        }
        let clipboard = if done {
            Clipboard::Emptied
        } else {
            Clipboard::Refused
        };
        match self.google_mut() {
            Some(flow) => flow.clipboard = clipboard,
            None => self.clipboard = clipboard,
        }
    }

    #[must_use]
    pub const fn key_names(&self) -> Option<&KeyNames> {
        self.key_names.as_ref()
    }

    /// That the project typed is not the one that the key names; `None` when it is, or either is
    /// not known.
    #[must_use]
    pub fn other_project(&self) -> Option<String> {
        let named = &self.key_names.as_ref()?.project_id;
        let typed = self.form.project()?;
        (typed != named.details).then(|| {
            tr!(
                "The connection is for the project ID typed below, and not for {project}, which \
                 the key names.",
                project = named.shown.as_str()
            )
        })
    }

    /// What was found on this computer.
    #[must_use]
    pub const fn suggestions(&self) -> &Suggestions {
        &self.suggestions
    }

    /// The key file `GOOGLE_APPLICATION_CREDENTIALS` names, once the user chose it.
    #[must_use]
    pub fn suggested_key(&self) -> Option<&str> {
        self.suggested_key.as_deref()
    }

    /// What the engine says of the credential, beyond what was said before.
    #[must_use]
    pub fn notices(&self) -> Vec<String> {
        self.notices
            .iter()
            .filter(|notice| match notice {
                Notice::ClearClipboard => false,
                Notice::KeyIsLongLived => !self.warned,
                _ => true,
            })
            .map(|notice| words::notice(*notice))
            .collect()
    }

    /// The name of the key file that is not needed any more, empty when it is not known.
    #[must_use]
    pub fn file_not_needed(&self) -> Option<&str> {
        let took_key = match &self.flow {
            Flow::Key => self.saved().is_some(),
            Flow::Credential(_) => true,
            _ => false,
        };
        self.file_name
            .as_deref()
            .filter(|_| took_key && !self.pasted)
    }

    /// Whether a new project ID has to be given before the add is tried again.
    #[must_use]
    pub fn needs_project(&self) -> bool {
        matches!(self.flow, Flow::Token | Flow::Project(_)) && self.form.project().is_none()
    }

    /// What is asked before the credential of a connection is replaced by one of another, or of
    /// an unknown, principal.
    #[must_use]
    pub fn confirms(&self) -> Option<(&ConnectionView, &CheckCredentialOutput)> {
        match (&self.flow, &self.confirm) {
            (Flow::Credential(view), Some(check)) => Some((view, check)),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_busy(&self) -> bool {
        self.reading.is_some() || self.checking.is_some() || self.pending.is_some()
    }

    /// Why **Add and test** cannot be used yet. `token` says whether the token's field is empty.
    #[must_use]
    pub fn missing(&self, token: bool) -> Option<String> {
        if matches!(self.flow, Flow::Token) && token {
            Some(tr!("Paste the token first."))
        } else if self.needs_project() {
            Some(tr!("Enter the project ID first."))
        } else if self.form.tag().is_none() {
            Some(tr!("Choose an environment tag first."))
        } else {
            self.is_busy().then(|| tr!("Wait for the key being read."))
        }
    }

    fn takes_key(&self) -> bool {
        match &self.flow {
            Flow::Choose => true,
            Flow::Key => matches!(self.stage, Stage::Supply | Stage::Details),
            Flow::Credential(view) => {
                view.method != MethodName::PastedToken
                    && !takes_account(view)
                    && self.stage == Stage::Supply
            }
            _ => false,
        }
    }

    /// Takes the files dropped on the dialog. Whether one is opened.
    fn drop_files(&mut self, mut paths: Vec<PathBuf>, front: &Front) -> bool {
        let Some(path) = paths.pop() else {
            return false;
        };
        if !paths.is_empty() {
            self.problem = Some(tr!("Drop one key file at a time."));
            return false;
        }
        if let Some(flow) = self.google_mut()
            && flow.takes_file()
        {
            return flow.read(path, front);
        }
        if !self.takes_key() || self.is_busy() {
            self.problem = Some(tr!(
                "The dropped file was not used: drop a key file while Add connection asks for \
                 one."
            ));
            return false;
        }
        if matches!(self.flow, Flow::Choose) {
            self.flow = Flow::Key;
        }
        self.stage = Stage::Supply;
        self.read_key(path, front)
    }

    /// Forgets the key that was given, before another one.
    pub fn forget_key(&mut self) {
        if self.is_busy() {
            return;
        }
        self.kept = None;
        self.key_names = None;
        self.clipboard = Clipboard::Nothing;
        self.stage = Stage::Supply;
    }

    /// Reads the file at `path`, unless nothing can be read now.
    fn read_key(&mut self, path: PathBuf, front: &Front) -> bool {
        let reads = ready(front) && !self.is_busy();
        if reads {
            self.forget_key();
            let reading = read_path(front, path);
            self.reads(reading);
        }
        reads
    }

    fn reads(&mut self, reading: Result<Reading, Error>) {
        self.problem = None;
        match reading {
            Ok(reading) => self.reading = Some(reading),
            Err(error) => self.problem = Some(not_read(&error)),
        }
    }

    /// Reads the key file `GOOGLE_APPLICATION_CREDENTIALS` names.
    pub fn read_suggested(&mut self, front: &Front) {
        if let Some(path) = self.suggested_key.clone() {
            self.read_key(PathBuf::from(path), front);
        }
    }

    /// Lets the user choose a file, of a key or of an OAuth client.
    pub fn pick(&mut self, front: &Front) {
        let Some(picker) = front.files.clone() else {
            return;
        };
        if let Some(flow) = self.google_mut() {
            flow.pick(picker, front);
        } else if ready(front) && !self.is_busy() {
            self.forget_key();
            let reading = read_file(front, Box::pin(file::pick(picker)));
            self.reads(reading);
        }
    }

    pub fn choose(&mut self, method: Method, front: &mut Front) {
        let available = methods::availability(method, front.platform, &front.capabilities)
            == Availability::Available;
        if !available || !matches!(self.flow, Flow::Choose) {
            return;
        }
        self.problem = None;
        match method {
            Method::ServiceAccountKey => {
                self.flow = Flow::Key;
                self.warned = true;
            }
            Method::PastedToken => {
                self.flow = Flow::Token;
                self.stage = Stage::Details;
            }
            Method::GoogleAccount => {
                self.flow = Flow::Google(Box::new(google::Flow::new(Begin::Method, front)));
            }
            Method::Emulator => self.flow = Flow::Emulator(Box::new(emulator::Flow::new(None))),
            Method::Gcloud => self.flow = Flow::Gcloud(Box::new(gcloud::Flow::new(None, front))),
        }
    }

    pub fn choose_found(&mut self, chosen: Chosen, front: &mut Front) {
        match chosen {
            Chosen::Gcloud => self.choose(Method::Gcloud, front),
            Chosen::KeyFile(path) => {
                self.choose(Method::ServiceAccountKey, front);
                self.suggested_key = Some(path);
            }
        }
    }

    /// Takes the secret of a masked field. An OAuth client's secret goes with the ID typed.
    pub fn supply(&mut self, secret: Secret, text: SecretBytes, front: &Front) {
        if !ready(front) {
            return;
        }
        self.offer.secrets = self.offer.secrets.saturating_add(1);
        match secret {
            Secret::Key => {
                self.pasted = true;
                self.file_name = None;
                self.supply_key(text, front);
            }
            Secret::Token => {
                self.kept = Some(text);
                if matches!(self.flow, Flow::Credential(_)) {
                    self.check_credential(front, false);
                } else {
                    self.add(front);
                }
            }
            Secret::ClientFile | Secret::ClientSecret => {
                if let Some(flow) = self.google_mut() {
                    flow.supply(secret, text, front);
                }
            }
        }
    }

    fn supply_key(&mut self, key: SecretBytes, front: &Front) {
        self.problem = None;
        self.clipboard = Clipboard::Nothing;
        if matches!(self.flow, Flow::Credential(_)) {
            self.kept = Some(key);
            self.check_credential(front, false);
            return;
        }
        self.flow = Flow::Key;
        self.stage = Stage::Supply;
        // Without a tag nothing is saved: it checks the key and says whose it is.
        self.checking = Some(
            front
                .engine
                .call::<AddServiceAccount>(AddServiceAccountParams {
                    key: parameter(&key),
                    project_id: None,
                    name: None,
                    environment: None,
                    read_only: false,
                    pasted: self.pasted,
                }),
        );
        self.kept = Some(key);
    }

    /// Takes a file that was read: a key, or an OAuth client, which begins a sign-in.
    fn judge(&mut self, read: Read, front: &mut Front) {
        if !file::is_oauth_client(read.bytes.expose()) {
            self.pasted = false;
            self.file_name = Some(read.name);
            if ready(front) {
                self.supply_key(read.bytes, front);
            }
            return;
        }
        let signs_in =
            methods::availability(Method::GoogleAccount, front.platform, &front.capabilities)
                == Availability::Available;
        if signs_in && !matches!(self.flow, Flow::Credential(_)) {
            self.problem = None;
            self.flow = Flow::Google(Box::new(google::Flow::new(Begin::ClientFile(read), front)));
        } else {
            self.problem = Some(oauth_client(&read.name, front.platform, signs_in));
        }
    }

    /// Adds the connection, and tests it.
    pub fn add(&mut self, front: &Front) {
        let Some(tag) = self.form.tag().filter(|_| !self.is_busy()) else {
            return;
        };
        let form = &self.form;
        let running = match (&self.flow, &self.kept) {
            (Flow::Key, Some(key)) => {
                front
                    .engine
                    .call::<AddServiceAccount>(AddServiceAccountParams {
                        key: parameter(key),
                        project_id: form.project(),
                        name: form.name(),
                        environment: Some(tag),
                        read_only: form.read_only,
                        pasted: false,
                    })
            }
            (Flow::Token, Some(token)) => {
                let label = form.label.trim();
                front.engine.call::<AddAccessToken>(AddAccessTokenParams {
                    token: parameter(token),
                    project_id: form.project().unwrap_or_default(),
                    name: form.name(),
                    label: (!label.is_empty()).then(|| label.to_owned()),
                    environment: Some(tag),
                    read_only: form.read_only,
                })
            }
            (Flow::Project(from), _) => front.engine.call_confirming::<AddProject>(
                AddProjectParams {
                    from: Some(from.id.clone()),
                    account: None,
                    project_id: form.project().unwrap_or_default(),
                    name: form.name(),
                    environment: Some(tag),
                    read_only: form.read_only,
                },
                Given::default().prepared_for(LeadsTo::of(from)),
            ),
            _ => return,
        };
        self.problem = None;
        self.outcome = None;
        self.pending = Some(Pending::Add(running));
        self.stage = Stage::Running;
    }

    /// Stops the test; nothing is saved.
    pub fn cancel_test(&mut self) {
        match self.pending.take() {
            Some(Pending::Add(running)) => running.cancel(),
            Some(Pending::Set(running)) => running.cancel(),
            None => {}
        }
        if let Some((checking, _)) = self.credential_check.take() {
            checking.cancel();
        }
        if !matches!(self.flow, Flow::Key) {
            self.kept = None;
        }
        self.stage = self.before();
        self.problem = Some(tr!("The test was cancelled. Nothing was saved."));
    }

    /// The step before the test.
    const fn before(&self) -> Stage {
        match self.flow {
            Flow::Credential(_) => Stage::Supply,
            _ => Stage::Details,
        }
    }

    /// The next credential of the connection.
    fn next_credential(&self) -> Option<Next> {
        let Flow::Credential(view) = &self.flow else {
            return None;
        };
        let mut next = Next {
            connection: view.id.clone(),
            key: None,
            token: None,
            account: None,
        };
        if takes_account(view) {
            next.account = Some(self.account.as_ref()?.0.clone());
            return Some(next);
        }
        let secret = parameter(self.kept.as_ref()?);
        match secret_of(view) {
            Secret::Token => next.token = Some(secret),
            _ => next.key = Some(secret),
        }
        Some(next)
    }

    /// `given` for the connection as it led when the dialog opened, and for no other place. A
    /// connection that is given an account is shown with its name, its tag, whether it is read-only
    /// and its quota project, which are stated too (CON-101, SEC-051, SEC-050, CON-023).
    fn for_its_place(&self, given: Given) -> Given {
        match &self.flow {
            Flow::Credential(view) if takes_account(view) => given
                .prepared_for(LeadsTo::of(view))
                .named(view.name.clone())
                .tagged(view.environment)
                .read_only(view.read_only)
                .quota(view.quota_project.clone()),
            Flow::Credential(view) => given.prepared_for(LeadsTo::of(view)),
            _ => given,
        }
    }

    fn check_credential(&mut self, front: &Front, ask_anyway: bool) {
        if let Some(next) = self.next_credential() {
            let params = CheckCredentialParams {
                connection: next.connection,
                key: next.key,
                token: next.token,
                account: next.account,
            };
            self.problem = None;
            self.refused = None;
            let given = self.for_its_place(Given::default());
            let checking = front
                .engine
                .call_confirming::<CheckCredential>(params, given);
            self.credential_check = Some((checking, ask_anyway));
            self.stage = Stage::Running;
        }
    }

    fn send_credential(&mut self, front: &Front, given: Given) {
        if let Some(next) = self.next_credential() {
            let params = SetCredentialParams {
                connection: next.connection,
                key: next.key,
                token: next.token,
                account: next.account,
            };
            self.problem = None;
            let given = self.for_its_place(given);
            self.pending = Some(Pending::Set(
                front.engine.call_confirming::<SetCredential>(params, given),
            ));
            self.stage = Stage::Running;
        }
    }

    /// Replaces the credential after the question.
    pub fn replace(&mut self, front: &Front) {
        let given = self.confirms().map(|(view, check)| {
            let texts = vec![view.name.clone()];
            // The engine is told what the user was shown, so that the name confirms the
            // replacement of no other credential.
            if check.asks_confirmation {
                Given::of(texts, vec![StatedChange::credential(check)])
            } else {
                Given::from(texts)
            }
        });
        self.confirm = None;
        if let Some(given) = given {
            self.send_credential(front, given);
        }
    }

    /// Leaves the credential as it is.
    pub fn keep_credential(&mut self) {
        self.confirm = None;
        self.kept = None;
        self.problem = Some(if matches!(self.page(), Page::Account(_)) {
            tr!("The connection was not given the account.")
        } else {
            tr!("The credential was not replaced.")
        });
    }

    /// Which of the signed-in accounts is chosen for the connection, by its place among them.
    #[must_use]
    pub fn chosen_account(&self, front: &Front) -> Option<usize> {
        let (id, _) = self.account.as_ref()?;
        let accounts = front.accounts.listed();
        accounts.iter().position(|account| account.id == *id)
    }

    /// Chooses the account at `at` for the connection. Nothing is done with it yet.
    pub fn choose_account(&mut self, at: usize, front: &Front) {
        if let Some(account) = front.accounts.listed().get(at) {
            self.account = Some((account.id.clone(), shown_address(account.address.as_ref())));
            // What was said was about the account before.
            self.problem = None;
            self.refused = None;
        }
    }

    /// What each service answered to the account that the connection was not given, and the address
    /// of that account (CON-103).
    #[must_use]
    pub fn refused(&self) -> Option<(&TestReport, &str)> {
        let (test, address) = self.refused.as_ref()?;
        Some((test, address))
    }

    /// Why no other account can sign in for the connection here.
    #[must_use]
    pub fn cannot_sign_in(front: &Front) -> Option<String> {
        methods::availability(Method::GoogleAccount, front.platform, &front.capabilities).reason()
    }

    /// Lets another account sign in, which is then chosen for the connection.
    pub fn sign_in_another(&mut self, front: &Front) {
        if matches!(self.page(), Page::Account(_)) && Self::cannot_sign_in(front).is_none() {
            self.problem = None;
            self.signing = Some(Box::new(google::Flow::new(Begin::Method, front)));
        }
    }

    /// The client of the account chosen for the connection, when Google refused it or it is gone, by
    /// its ID: it is supplied again before the account can be used (CON-133).
    #[must_use]
    pub fn client_needed(&self, front: &Front) -> Option<String> {
        let (id, _) = self.account.as_ref()?;
        let account = front.accounts.account(id)?;
        matches!(state_of(account), Some((.., Need::SupplyClient)))
            .then(|| account.client.id.clone())
    }

    /// Lets the user supply the client of the account chosen again. The choice of an account comes
    /// back once it is saved.
    pub fn supply_client(&mut self, front: &Front) {
        if matches!(self.page(), Page::Account(_))
            && let Some(client) = self.client_needed(front)
        {
            self.problem = None;
            let begin = Begin::SupplyClient { client };
            self.signing = Some(Box::new(google::Flow::new(begin, front)));
        }
    }

    /// Whether the open sign-in is that of another account for a connection.
    #[must_use]
    pub const fn signs_in_another(&self) -> bool {
        self.signing.is_some()
    }

    /// Goes back from the sign-in of another account to the choice of one.
    pub fn back_to_accounts(&mut self, front: &mut Front) {
        if let Some(mut flow) = self.signing.take() {
            flow.end(front);
        }
    }

    /// Tests the project of the connection with the account chosen, and gives it that account.
    pub fn use_account(&mut self, front: &Front) {
        let can = matches!(self.page(), Page::Account(_)) && self.chosen_account(front).is_some();
        if can && !self.is_busy() {
            self.check_credential(front, false);
        }
    }

    /// Follows the sign-in of another account: once it is kept, it is chosen for the connection,
    /// which it is given only when the user says so.
    fn follow_signing(&mut self, front: &mut Front) {
        let Some(mut flow) = self.signing.take() else {
            return;
        };
        flow.follow(front);
        if let Some(account) = flow.signed_in.take() {
            self.account = Some(account);
        } else if !flow.supplied_again {
            self.signing = Some(flow);
            return;
        }
        self.refused = None;
        // A secret that was pasted on the way may still be there.
        self.clipboard = flow.clipboard;
    }

    /// What becomes of the key that is replaced; `None` when there is none, or it is not known yet.
    #[must_use]
    pub const fn old_key(&self) -> Option<&OldKey> {
        self.old_key.as_ref()
    }

    /// Asks what becomes of the key that is replaced, and again when the connections that could
    /// keep it are others.
    fn follow_old_key(&mut self, front: &Front) {
        let Flow::Credential(view) = &self.flow else {
            return;
        };
        if view.method != MethodName::ServiceAccountKey || self.outcome.is_some() {
            return;
        }
        let now = Standing::of(front.connections.listed());
        if ready(front) && self.standing.as_ref() != Some(&now) {
            self.standing = Some(now);
            let params = RemoveCredentialParams {
                connection: Some(view.id.clone()),
                account: None,
            };
            let given = Given::default().prepared_for(LeadsTo::of(view));
            let asking = front
                .engine
                .call_confirming::<CredentialUsers>(params, given);
            self.asking_old_key = Some(asking);
        }
        if let Some(result) = self.asking_old_key.as_mut().and_then(ended) {
            self.asking_old_key = None;
            self.old_key = result.ok().and_then(|output| output.key);
        }
    }

    /// The connection whose credential is given to it, or taken from it, leads elsewhere now: a
    /// key is not taken for what took its place. What is on its way ends by itself, since the
    /// engine refuses it.
    fn follow_place(&mut self, front: &Front) {
        let (Flow::Credential(view) | Flow::Project(view)) = &self.flow else {
            return;
        };
        let now = front.connections.get(&view.id);
        let elsewhere = now.is_some_and(|now| leads_elsewhere(view, now));
        let runs = self.pending.is_some() || self.credential_check.is_some();
        // Where it is given an account it is shown by its name, with its tag, whether it is read-only
        // and its quota project: it is as it is now, and the account is chosen anew (SEC-051).
        let same = |now: &ConnectionView| {
            shows(view, now)
                && now.read_only == view.read_only
                && now.quota_project == view.quota_project
        };
        let other = now.filter(|now| takes_account(view) && !elsewhere && !same(now));
        if let Some(now) = other.filter(|_| !runs && self.outcome.is_none()) {
            self.problem = Some(tr!(
                "{name} was changed meanwhile, so nothing was done. Look at it as it is now, and \
                 choose the account again.",
                name = now.name.as_str()
            ));
            self.confirm = None;
            self.account = None;
            self.refused = None;
            self.flow = Flow::Credential(Box::new(now.clone()));
        } else if elsewhere && !runs && self.outcome.is_none() {
            self.confirm = None;
            self.kept = None;
            self.account = None;
            self.refused = None;
            self.problem = Some(tr!(
                "{name} leads elsewhere now, so nothing is saved here. Close this, look at the \
                 connection, and begin again.",
                name = view.name.as_str()
            ));
        }
    }

    /// The title names the connection as it is called now, unless it leads elsewhere: what took its
    /// place is not what the dialog was opened for.
    fn follow_title(&mut self, front: &Front) {
        let Some(named) = &mut self.named else {
            return;
        };
        let now = front.connections.get(&named.view.id);
        let renamed =
            now.filter(|now| now.name != named.view.name && !leads_elsewhere(&named.view, now));
        if let Some(now) = renamed {
            named.view.name.clone_from(&now.name);
            self.title = named.title();
        }
    }

    /// Takes in what the commands and the reading have brought.
    fn follow(&mut self, front: &mut Front) {
        self.follow_title(front);
        self.suggestions.follow();
        self.follow_old_key(front);
        if let Some(result) = self.reading.as_ref().and_then(Mailbox::take) {
            self.reading = None;
            match result {
                Ok(None) => {}
                Ok(Some(read)) => self.judge(read, front),
                Err(error) => self.problem = Some(not_read(&error)),
            }
        }
        self.follow_check();
        self.follow_credential(front);
        self.follow_pending(front);
        self.follow_place(front);
        self.follow_signing(front);
        match &mut self.flow {
            Flow::Google(flow) => flow.follow(front),
            Flow::Emulator(flow) => flow.follow(&self.form, front),
            Flow::Gcloud(flow) => flow.follow(&self.form, front),
            _ => {}
        }
    }

    fn follow_check(&mut self) {
        let Some(result) = self.checking.as_mut().and_then(ended) else {
            return;
        };
        self.checking = None;
        match result {
            Ok(output) => {
                self.notices = output.notices;
                self.key_names = output.key;
                self.stage = Stage::Details;
                self.problem = None;
                if self.pasted && self.notices.contains(&Notice::ClearClipboard) {
                    self.clipboard = Clipboard::Offered;
                }
            }
            Err(error) => {
                self.kept = None;
                self.key_names = None;
                self.problem = Some(words::key_refusal(&error, &self.source()));
            }
        }
    }

    fn follow_credential(&mut self, front: &Front) {
        let Some((checking, ask_anyway)) = &mut self.credential_check else {
            return;
        };
        let ask_anyway = *ask_anyway;
        let Some(result) = ended(checking) else {
            return;
        };
        self.credential_check = None;
        // The engine read the key, so the text that was pasted is a key (CON-010).
        if self.pasted && result.is_ok() {
            self.clipboard = Clipboard::Offered;
        }
        match result {
            Ok(check) if check.asks_confirmation || ask_anyway => {
                self.confirm = Some(Box::new(check));
                self.stage = Stage::Supply;
            }
            Ok(_) => self.send_credential(front, Given::default()),
            Err(error) => {
                self.kept = None;
                self.stage = Stage::Supply;
                self.problem = Some(self.failed(&error));
            }
        }
    }

    fn follow_pending(&mut self, front: &mut Front) {
        match &mut self.pending {
            Some(Pending::Add(running)) => {
                if let Some(result) = ended(running) {
                    self.pending = None;
                    self.added(result);
                }
            }
            Some(Pending::Set(running)) => {
                if let Some(result) = ended(running) {
                    self.pending = None;
                    self.replaced(result, front);
                }
            }
            None => {}
        }
    }

    fn added(&mut self, result: Result<AddOutput, Error>) {
        match result {
            Ok(output) => {
                if output.connection.is_some() {
                    self.kept = None;
                }
                for notice in &output.notices {
                    if !self.notices.contains(notice) {
                        self.notices.push(*notice);
                    }
                }
                self.outcome = Some(Outcome::Added(Box::new(output)));
                self.stage = Stage::Result;
            }
            Err(error) => {
                if matches!(self.flow, Flow::Token) {
                    self.kept = None;
                }
                self.stage = Stage::Details;
                self.problem = Some(self.failed(&error));
            }
        }
    }

    fn replaced(&mut self, result: Result<SetCredentialOutput, Error>, front: &mut Front) {
        match result {
            Ok(SetCredentialOutput {
                not_given: Some(reason),
                test,
                connection,
                ..
            }) => {
                let address = self.account.as_ref().map(|(_, address)| address.clone());
                let address = address.unwrap_or_default();
                self.stage = Stage::Supply;
                self.problem = Some(words::not_given(reason, &address, &connection));
                self.refused = test.map(|test| (test, address));
            }
            Ok(output) => {
                // That the key before it was saved is no longer so.
                front.saving.outcomes.clear();
                self.kept = None;
                self.outcome = Some(Outcome::Credential(
                    Box::new(output.connection),
                    output.old_key,
                    output.test,
                ));
                self.stage = Stage::Result;
            }
            // The connection's principal changed between the check and the change.
            Err(error) if error.code() == CONFIRMATION_REQUIRED => {
                self.check_credential(front, true);
            }
            Err(error) => {
                self.kept = None;
                self.stage = Stage::Supply;
                self.problem = Some(self.failed(&error));
            }
        }
    }

    fn failed(&self, error: &Error) -> String {
        let code = error.code();
        let account = match (&self.flow, &self.account) {
            (Flow::Credential(view), Some((_, address))) if takes_account(view) => {
                words::account_refusal(error, address, view)
            }
            _ => None,
        };
        if let Some(refusal) = account {
            refusal
        } else if code.as_str().starts_with(wire!("auth.key_file")) {
            words::key_refusal(error, &self.source())
        } else if code.as_str().starts_with(wire!("auth.pasted_token")) {
            words::token_refusal(error)
        } else if let Some(overtaken) = overtaken(error) {
            overtaken
        } else if code == CANCELLED {
            tr!("The test was cancelled. Nothing was saved.")
        } else {
            tr!(
                "Nothing was saved: {failure}.",
                failure = words::failure(error)
            )
        }
    }

    fn source(&self) -> String {
        if self.pasted {
            tr!("The pasted text")
        } else {
            tr!("The file")
        }
    }

    /// Does `act` on the emulators' flow, if it is the open one.
    pub fn on_emulators(&mut self, act: impl FnOnce(&mut emulator::Flow, &Form)) {
        if let Flow::Emulator(flow) = &mut self.flow {
            act(flow, &self.form);
        }
    }

    /// Does `act` on the Google sign-in's flow, if it is the open one.
    pub fn on_google(&mut self, act: impl FnOnce(&mut google::Flow)) {
        if let Some(flow) = self.google_mut() {
            act(flow);
        }
    }

    /// Does `act` on the Google Cloud CLI's flow, if it is the open one.
    pub fn on_gcloud(&mut self, act: impl FnOnce(&mut gcloud::Flow, &mut Form)) {
        if let Flow::Gcloud(flow) = &mut self.flow {
            act(flow, &mut self.form);
        }
    }
}

/// The next credential of a connection, as the commands take it: one of the three.
struct Next {
    connection: String,
    key: Option<SecretText>,
    token: Option<SecretText>,
    account: Option<String>,
}

/// Whether the next credential of `view` is a Google account that is signed in (LOC-041).
const fn takes_account(view: &ConnectionView) -> bool {
    matches!(view.method, MethodName::GoogleSignIn)
}

/// The secret that is the next credential of `view`.
fn secret_of(view: &ConnectionView) -> Secret {
    if view.method == MethodName::PastedToken {
        Secret::Token
    } else {
        Secret::Key
    }
}

impl Front {
    /// Opens the dialog that adds a connection, or gives one its credential.
    pub(super) fn begin_adding(&mut self, start: Start) {
        self.cancel_adding();
        let mut adding = Adding::new(start, self);
        self.dialogs = self.dialogs.saturating_add(1);
        adding.offer.dialog = self.dialogs;
        self.adding = Some(Box::new(adding));
    }

    /// Does `act` on the open dialog, then takes in what it led to.
    pub fn with_adding(&mut self, act: impl FnOnce(&mut Adding, &mut Self)) {
        if let Some(mut adding) = self.adding.take() {
            act(&mut adding, self);
            adding.follow(self);
            self.adding = Some(adding);
        }
    }

    /// Closes the dialog, ends what runs in it and forgets its secrets.
    pub fn cancel_adding(&mut self) {
        if let Some(mut adding) = self.adding.take() {
            adding.end(self);
        }
    }

    /// Closes the dialog as the user asks. A key that was to be saved of a connection that is
    /// there is asked for all the same (SEC-076).
    pub fn leave_adding(&mut self) {
        let adding = self.adding.as_ref().filter(|adding| adding.save_key);
        if let Some(id) = adding.and_then(|adding| adding.saved()) {
            self.save_once_added(&id);
        }
        self.cancel_adding();
    }

    /// Closes the dialog and opens the connection it saved.
    pub fn finish_adding(&mut self) {
        let saved = self.adding.as_ref().and_then(|adding| adding.saved());
        self.leave_adding();
        if saved.is_some() {
            self.saved = saved;
            self.open_saved();
        }
    }

    /// Why nothing can be added now, in the words of the dialog.
    #[must_use]
    pub fn adding_blocked(&self) -> Option<String> {
        blocked(self)
    }

    /// Takes files dropped on the window: the open dialog's, or a key that begins one.
    /// Whether one of them is opened; the others are not needed any more.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>) -> bool {
        if self.adding.is_some() {
            let mut opened = false;
            self.with_adding(|adding, front| opened = adding.drop_files(paths, front));
            return opened;
        }
        let mut paths = paths.into_iter();
        let Some(path) = paths.next() else {
            return false;
        };
        let name = view::file_name(
            &path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        let json = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(wire!("json")));
        let refused = if paths.next().is_some() {
            Some(tr!("The files were not opened: drop one file at a time."))
        } else if !json {
            Some(tr!(
                "{name} was not opened: only a JSON file, such as a service account key, starts \
                 adding a project.",
                name = name
            ))
        } else {
            self.blocked().map(|reason| {
                tr!(
                    "{name} was not opened: {reason}",
                    name = name,
                    reason = reason
                )
            })
        };
        self.home.outcomes = refused
            .map(|refused| HomeOutcome::Failed(view::said(refused)))
            .into_iter()
            .collect();
        let opened = self.home.outcomes.is_empty();
        if opened {
            self.begin_adding(Start::Dropped(path));
        }
        opened
    }

    /// How the next credential of `view` is given.
    fn credential_start(&self, view: &ConnectionView) -> Start {
        match (view.method, &view.credential) {
            // Signing in again is for one that has its account: the others are given one that the
            // user chooses (LOC-041, CON-106).
            (MethodName::GoogleSignIn, Some(account))
                if !matches!(view.state, ConnectionState::CredentialNeeded { .. }) =>
            {
                let supply = matches!(
                    &view.state,
                    ConnectionState::NeedsAttention { next, .. }
                        if *next == Some(wire!("supply_client"))
                );
                self.client_start(account, supply)
            }
            (MethodName::Gcloud, _) => Start::GcloudFor(Box::new(view.clone())),
            _ => Start::Credential(Box::new(view.clone())),
        }
    }

    /// The account signs in again, with its client supplied first where it is gone.
    fn client_start(&self, account: &str, supply: bool) -> Start {
        Start::Google(match self.accounts.account(account) {
            Some(found) if supply => Begin::SupplyClient {
                client: found.client.id.clone(),
            },
            _ => Begin::Again {
                account: account.to_owned(),
            },
        })
    }

    /// Does an action that opens the dialog.
    pub(super) fn perform_adding(&mut self, action: super::Action) {
        use super::Action;
        // A method that is named from outside the dialog skips the choice, and what it says.
        let is_open = self.adding.is_some();
        if let Action::AddWith(method) = action {
            self.begin_adding(Start::Methods);
            self.with_adding(|adding, front| {
                adding.chooses = is_open;
                adding.choose(method, front);
            });
            return;
        }
        if let Action::AddFound(chosen) = action {
            self.begin_adding(Start::Methods);
            self.with_adding(|adding, front| {
                adding.chooses = is_open;
                adding.choose_found(chosen, front);
            });
            return;
        }
        let view = |id: &str| self.connections.get(id).cloned().map(Box::new);
        let start = match action {
            Action::AddConnection => Some(Start::Methods),
            Action::AddProjectWith(id) => view(&id).map(Start::Project),
            Action::GiveCredential(id) => view(&id).map(|view| self.credential_start(&view)),
            Action::SignInAgain(account) => Some(self.client_start(&account, false)),
            Action::SupplyClient(account) => Some(self.client_start(&account, true)),
            Action::GrantAccess(account, service) => Some(Start::Google(Begin::Grant {
                account,
                service: Some(service),
            })),
            Action::AddFoundEmulator(at) => {
                let found = self.connections.found();
                found
                    .get(at)
                    .map(|chosen| Start::Emulator(Some(prefill(found, chosen))))
            }
            _ => None,
        };
        if let Some(start) = start {
            self.begin_adding(start);
        }
    }
}
