//! **Add connection** (CON-001 to CON-003, CON-010 to CON-014, CON-026 to CON-029, CON-100 to
//! CON-103, SEC-013, SEC-033, SEC-050, SEC-051, SEC-061, SEC-076, SEC-128): a dialog over the
//! workspace that leads from a method to a saved, tested connection.
//!
//! Every step is an engine command, sent by the interface with typed parameters, so that a
//! secret is never held in a JSON value: `connections.add_service_account`,
//! `connections.add_access_token`, `connections.add_project` and `connections.set_credential`.
//!
//! A key is checked by the engine as soon as it arrives, by the same command sent without an
//! environment tag: the engine imports it, refuses it with its one reason or answers that
//! nothing was sent and nothing was saved because no tag was chosen (`not_saved:
//! environment_needed`).
//! That check answers, cleaned, the project and the service account the key names
//! (`AddOutput.key`), which are shown before a tag is chosen. A credential that would replace a
//! connection's is read first by `connections.check_credential`, which saves nothing: the
//! confirmation is asked only when the engine says replacing would ask for it, and names the
//! account the connection uses now beside the new one (CON-101).
//!
//! The secrets the interface holds: the masked fields' text, and once a key or token was taken
//! from them or read from a file, one buffer that erases itself ([`SecretBytes`]), held only
//! while a command still needs it (CON-012): from the check of a key to the add that saves it,
//! and after an add that saved nothing because Google did not know the project, until it is
//! tried again with another project ID (CON-102). It is erased as soon as the connection is
//! saved or given its credential, when a check refuses it, when another key is chosen or read,
//! when a pasted token is refused (it is pasted again) and when Add connection closes, by any
//! way. Each command gets a copy of its own, which the engine erases.

mod emulator;
mod file;
mod gcloud;
mod google;
mod links;
pub(crate) mod methods;
mod report;
mod secret;
mod words;

pub(crate) use emulator::{Prefill, store_blocked};
pub use google::client_secret_fields;
pub(crate) use google::{Begin, CLIENT_FILES};
pub(crate) use links::{Links, SERVICE_ACCOUNTS_PAGE, address};
pub(crate) use words::failure as failure_words;

use std::cell::RefCell;

use egui::{Id, RichText, Ui};
use firecraft_engine::commands::connections::add::KeyNames;
use firecraft_engine::commands::connections::edit::{PrincipalShown, Principals};
use firecraft_engine::commands::connections::{
    AddAccessToken, AddAccessTokenParams, AddOutput, AddProject, AddProjectParams,
    AddServiceAccount, AddServiceAccountParams, CheckCredential, CheckCredentialOutput,
    CheckCredentialParams, NotSaved, Notice, SetCredential, SetCredentialParams,
};
use firecraft_engine::connections::view::{ConnectionView, MethodName, Tag};
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation, Options, StoreState};
use firecraft_i18n::tr;
use firecraft_model::{Error, SecretBytes};
use firecraft_ports::PlatformKind;

use super::kept::ended;
use super::screens::Screens;
use crate::components::chip::{Status, environment_tag};
use crate::components::choice::{checkbox, radio_group};
use crate::components::feedback;
use crate::components::overlay::{self, Overlay};
use crate::components::{Button, TextField};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;
use crate::wire;
use methods::{Availability, Method};
use secret::SecretField;

/// The colors of Add connection, on the dialog's raised surface (UX-064).
pub const INKS: &[Ink] = &[TEXT, SECONDARY, DATA, FIELD_LABEL, FIELD_HINT];
/// The sentences of the dialog.
const TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);
/// What a sentence explains further.
const SECONDARY: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);
/// Data: an address, a command, a value as an answer named it.
const DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);
/// A field's label.
const FIELD_LABEL: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);
/// A field's hint.
const FIELD_HINT: Ink = Ink::text(Token::TextMuted, &[Token::Raised]);

/// The most a key file may hold (SEC-061, CON-010): the engine's own limit, so that the two never
/// differ. A file is read up to one byte more, so that the engine refuses a larger one by its
/// size.
pub(crate) const KEY_FILE_LIMIT: usize = firecraft_engine::MAX_KEY_FILE_BYTES;

/// The label of the picker's filter, which the host translates ([`super::filter_label`]).
pub(crate) const KEY_FILES: firecraft_i18n::Key = firecraft_i18n::key!("Service account key files");

/// The IDs of the masked fields, whose memory egui keeps between frames until Add connection
/// removes it (CON-012): the key's and the token's.
#[must_use]
pub fn secret_fields() -> [Id; 2] {
    [key_field_id(), token_field_id()]
}

fn key_field_id() -> Id {
    Id::unique(ident!("add-connection-key"))
}

fn token_field_id() -> Id {
    Id::unique(ident!("add-connection-token"))
}

/// How Add connection begins.
pub(crate) enum Start {
    /// The method chooser (CON-001).
    Methods,
    /// A file dropped on the window while Add connection was not open (UX-362).
    Dropped(egui::DroppedFileHandle),
    /// Another project with the credential of this connection (CON-014).
    Project(Box<ConnectionView>),
    /// A new credential for this connection (CON-101), or the token a pasted-token connection
    /// asks for again (CON-028).
    Credential(Box<ConnectionView>),
    /// Google sign-in (CON-080): a new account, an account again, one more service, or a
    /// client supplied again.
    Google(Begin),
    /// The emulators method: prefilled with emulators discovery found (CON-030), or as the
    /// method chooser opens it.
    Emulator(Option<Prefill>),
    /// A sign-in found on this device, chosen at first run (CON-126): its method.
    Suggested(super::suggest::Chosen),
    /// The location of this Google Cloud CLI connection is confirmed again, after the program
    /// there changed (SEC-126).
    GcloudAgain(String),
}

/// How a frame of Add connection ended.
pub(crate) enum End {
    /// It is still open.
    Open,
    /// The user closed it; nothing was saved.
    Cancelled,
    /// A connection was saved, or got its credential: its ID.
    Saved { connection: String },
}

/// What the user is adding.
enum Flow {
    /// Choosing a method.
    Choose,
    /// A new connection with a service account key.
    Key,
    /// A new connection with a pasted token.
    Token,
    /// Another project with the credential of this connection.
    Project(Box<ConnectionView>),
    /// A new credential for this connection.
    Credential(Box<ConnectionView>),
    /// Signing in with a Google account.
    Google(Box<google::Flow>),
    /// A connection to the emulators.
    Emulator(Box<emulator::Flow>),
    /// A connection with the Google Cloud CLI's sign-in.
    Gcloud(Box<gcloud::Flow>),
}

/// Where the flow is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// The credential is asked for.
    Supply,
    /// The project, name, tag and read-only setting are asked for.
    Details,
    /// The engine adds and tests.
    Running,
    /// What the engine answered.
    Result,
}

/// The settings of the new connection, as typed.
struct Form {
    project: String,
    name: String,
    label: String,
    /// The index of the chosen tag in [`words::TAGS`]; none is chosen at first (CON-003).
    tag: usize,
    read_only: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            project: String::new(),
            name: String::new(),
            label: String::new(),
            tag: usize::MAX,
            read_only: false,
        }
    }
}

impl Form {
    fn tag(&self) -> Option<Tag> {
        words::TAGS.get(self.tag).copied()
    }

    fn name(&self) -> Option<String> {
        let name = self.name.trim();
        (!name.is_empty()).then(|| name.to_owned())
    }

    fn project(&self) -> Option<String> {
        let project = self.project.trim();
        (!project.is_empty()).then(|| project.to_owned())
    }
}

/// A command the engine is running for the flow.
enum Pending {
    Add(Invocation<AddOutput>),
    Set(Invocation<firecraft_engine::commands::connections::edit::SetCredentialOutput>),
}

impl Pending {
    fn cancel(&self) {
        match self {
            Self::Add(invocation) => invocation.cancel(),
            Self::Set(invocation) => invocation.cancel(),
        }
    }
}

/// What the engine answered at the end.
enum Outcome {
    Added(Box<AddOutput>),
    /// The connection, and whether its old key was kept because a saved connection that cannot
    /// be read may still use it (SEC-007, LOC-015).
    Credential(Box<ConnectionView>, bool),
}

/// The offer to clear the clipboard after a pasted key was accepted (CON-010, SEC-033).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clipboard {
    None,
    Offered,
    Cleared,
}

/// The confirmation CON-101 asks for when the principals differ or one is not known.
struct Confirm {
    /// What `connections.check_credential` read: whose the credential is now, whose the new
    /// one is, and how they compare.
    check: CheckCredentialOutput,
    overlay: Overlay,
}

/// Add connection, from its first frame to its last.
pub(crate) struct Add {
    start: Option<Start>,
    began: bool,
    overlay: Overlay,
    flow: Flow,
    stage: Stage,
    key: SecretField,
    token: SecretField,
    /// The key or token taken from a field or read from a file, until Add connection ends.
    kept: Option<SecretBytes>,
    /// Whether the kept key was pasted rather than read from a file.
    pasted: bool,
    /// The name of the file the kept key was read from, for the result's sentence (SEC-006).
    file_name: Option<String>,
    form: Form,
    reading: Option<file::Mailbox<Result<Option<file::Read>, Error>>>,
    checking: Option<Invocation<AddOutput>>,
    /// The project and service account the checked key names, cleaned (`AddOutput.key`).
    key_names: Option<KeyNames>,
    pending: Option<Pending>,
    outcome: Option<Outcome>,
    notices: Vec<Notice>,
    problem: Option<String>,
    clipboard: Clipboard,
    confirm: Option<Confirm>,
    /// The new credential being read by `connections.check_credential` before it replaces the
    /// old one, and whether the confirmation is asked whatever the reading says (CON-101).
    credential_check: Option<(Invocation<CheckCredentialOutput>, bool)>,
    /// The warning about long-lived keys was shown before the key was given (SEC-013).
    warned: bool,
    /// The key file a suggestion named (CON-126): shown with its path, and read only when the
    /// user asks.
    suggested_key: Option<String>,
    /// **Done** takes the focus at the next frame: the connection was just saved.
    focus_done: bool,
    /// **Done** stood alone in the last frame, so the focus was given to it already.
    done_shown: bool,
    /// Whether the location step of the Google Cloud CLI was shown last frame: when it appears,
    /// **Cancel** takes the focus, not **Run this program** (SEC-126).
    location_shown: bool,
    /// Whether the method chooser said that Security Rules do not apply (CON-107): a way in that
    /// skips the chooser says it at the top of its first step instead.
    rules_said: bool,
}

impl Add {
    pub(crate) fn new(start: Start) -> Self {
        Self {
            start: Some(start),
            began: false,
            overlay: Overlay::default(),
            flow: Flow::Choose,
            stage: Stage::Supply,
            key: SecretField::new(key_field_id()),
            token: SecretField::new(token_field_id()),
            kept: None,
            pasted: false,
            file_name: None,
            form: Form::default(),
            reading: None,
            checking: None,
            key_names: None,
            pending: None,
            outcome: None,
            notices: Vec::new(),
            problem: None,
            clipboard: Clipboard::None,
            confirm: None,
            credential_check: None,
            warned: false,
            suggested_key: None,
            focus_done: false,
            done_shown: false,
            location_shown: false,
            rules_said: false,
        }
    }

    /// Draws Add connection over the workspace and says how the frame ended.
    pub(crate) fn show(&mut self, ctx: &egui::Context, screens: &mut Screens) -> End {
        if !self.began {
            self.began = true;
            // What has the focus now opened Add connection: it gets the focus back at the end.
            let opener = ctx.memory(|memory| memory.focused());
            self.overlay.open_for(opener);
            if let Some(start) = self.start.take() {
                self.begin(start, ctx, screens);
            }
        }
        self.follow(screens);
        if let Flow::Google(flow) = &mut self.flow {
            flow.follow(screens);
        }
        if let Flow::Emulator(flow) = &mut self.flow {
            flow.follow(screens);
        }
        if let Flow::Gcloud(flow) = &mut self.flow {
            flow.follow(screens);
        }
        self.take_drops(ctx, screens);

        let mut overlay = self.overlay;
        let title = tr!("Add connection");
        let shared = RefCell::new((&mut *self, &mut *screens));
        let answer = overlay::decision(
            ctx,
            Id::unique(ident!("add-connection")),
            &title,
            &mut overlay,
            |ui| {
                let mut parts = shared.borrow_mut();
                let (add, screens) = &mut *parts;
                add.body(ui, screens);
            },
            |ui, first| {
                let mut parts = shared.borrow_mut();
                let (add, screens) = &mut *parts;
                add.actions(ui, first, screens)
            },
        );
        self.overlay = overlay;
        self.confirmation(ctx, screens);

        let action = answer.unwrap_or(Act::Nothing);
        if !self.overlay.is_open() || matches!(action, Act::Cancel | Act::Close) {
            self.end(ctx);
            return End::Cancelled;
        }
        if action == Act::Done
            && let Some(connection) = self.saved()
        {
            self.end(ctx);
            return End::Saved { connection };
        }
        End::Open
    }

    /// The ID of the connection saved or given its credential, once the engine said so.
    fn saved(&self) -> Option<String> {
        if let Flow::Emulator(flow) = &self.flow {
            return flow.saved();
        }
        if let Flow::Gcloud(flow) = &self.flow {
            return flow.saved();
        }
        match &self.outcome {
            Some(Outcome::Added(output)) => output.connection.as_ref().map(|view| view.id.clone()),
            Some(Outcome::Credential(view, _)) => Some(view.id.clone()),
            None => None,
        }
    }

    /// Closes Add connection: stops what runs, erases every secret it holds and gives the focus
    /// back to what opened it.
    fn end(&mut self, ctx: &egui::Context) {
        if let Some(pending) = self.pending.take() {
            pending.cancel();
        }
        if let Some(checking) = self.checking.take() {
            checking.cancel();
        }
        self.reading = None;
        if let Flow::Google(flow) = &mut self.flow {
            flow.end(ctx);
        }
        if let Flow::Emulator(flow) = &mut self.flow {
            flow.end();
        }
        if let Flow::Gcloud(flow) = &mut self.flow {
            flow.end();
        }
        self.key.clear(ctx);
        self.token.clear(ctx);
        self.kept = None;
        if let Some(confirm) = &mut self.confirm {
            confirm.overlay.close(ctx);
        }
        self.confirm = None;
        if let Some((checking, _)) = self.credential_check.take() {
            checking.cancel();
        }
        self.overlay.close(ctx);
    }

    fn begin(&mut self, start: Start, ctx: &egui::Context, screens: &mut Screens) {
        match start {
            Start::Methods => {
                self.flow = Flow::Choose;
                // What the device holds is looked for each time the chooser opens (CON-126).
                let offered = super::suggest::offered(screens);
                screens.suggestions.look(&screens.engine, offered);
            }
            Start::Suggested(chosen) => self.choose_suggestion(chosen),
            Start::GcloudAgain(connection) => {
                self.flow = Flow::Gcloud(Box::new(gcloud::Flow::again(connection)));
            }
            Start::Dropped(file) => {
                self.flow = Flow::Key;
                self.stage = Stage::Supply;
                self.read_drop(file, ctx, screens);
            }
            Start::Project(connection) => {
                self.flow = Flow::Project(connection);
                self.stage = Stage::Details;
            }
            Start::Credential(connection) => {
                self.flow = Flow::Credential(connection);
                self.stage = Stage::Supply;
            }
            Start::Google(begin) => {
                self.flow = Flow::Google(Box::new(google::Flow::new(begin, screens)));
            }
            Start::Emulator(prefill) => {
                self.flow = Flow::Emulator(Box::new(emulator::Flow::new(prefill)));
            }
        }
    }

    /// Leads to the method of a suggestion (CON-126): nothing is run or read yet.
    fn choose_suggestion(&mut self, chosen: super::suggest::Chosen) {
        self.problem = None;
        match chosen {
            super::suggest::Chosen::Gcloud => {
                self.flow = Flow::Gcloud(Box::new(gcloud::Flow::new()));
            }
            super::suggest::Chosen::KeyFile(path) => {
                self.flow = Flow::Key;
                self.stage = Stage::Supply;
                self.suggested_key = Some(path);
            }
        }
    }

    /// Reads the key file a suggestion named, now that the user asked for it (CON-126): through
    /// the platform's file port, under the same limits as a chosen file (CON-010).
    fn read_suggested(&mut self, path: String, ctx: &egui::Context, screens: &Screens) {
        if !ready(screens) {
            return;
        }
        self.problem = None;
        // Another key comes: the one held goes (CON-012).
        self.forget_key();
        let picker = screens.files.clone();
        let mailbox = file::Mailbox::new();
        let answer = mailbox.clone();
        let ctx = ctx.clone();
        let task = Box::pin(async move {
            let read = file::at_path(picker, path).await.map(Some);
            answer.put(read);
            ctx.request_repaint();
        });
        match screens.spawner.spawn(task) {
            Ok(()) => self.reading = Some(mailbox),
            Err(error) => self.problem = Some(not_read(&error)),
        }
    }

    /// Whether the flow takes a key now: a file chosen, dropped or pasted.
    fn takes_key(&self) -> bool {
        match &self.flow {
            Flow::Choose => true,
            Flow::Key => matches!(self.stage, Stage::Supply | Stage::Details),
            Flow::Credential(connection) => {
                connection.method != MethodName::PastedToken && self.stage == Stage::Supply
            }
            Flow::Token
            | Flow::Project(_)
            | Flow::Google(_)
            | Flow::Emulator(_)
            | Flow::Gcloud(_) => false,
        }
    }

    /// Takes the files dropped on the window in this frame: they belong to Add connection while
    /// it is open (UX-362).
    fn take_drops(&mut self, ctx: &egui::Context, screens: &Screens) {
        let mut dropped = ctx.input(|input| input.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        if dropped.len() > 1 {
            self.problem = Some(tr!("Drop one key file at a time."));
            return;
        }
        if let Flow::Google(flow) = &mut self.flow {
            // A client file, while the client step asks for one (CON-129).
            if flow.takes_file()
                && !flow.busy()
                && let Some(file) = dropped.pop()
            {
                flow.read_drop(file, ctx, screens);
            }
            return;
        }
        if !self.takes_key() || self.busy() {
            self.problem = Some(tr!(
                "The dropped file was not used: drop a key file while Add connection asks for \
                 one."
            ));
            return;
        }
        if let Some(file) = dropped.pop() {
            if matches!(self.flow, Flow::Choose) {
                self.flow = Flow::Key;
            }
            if matches!(self.flow, Flow::Key) {
                self.stage = Stage::Supply;
            }
            self.read_drop(file, ctx, screens);
        }
    }

    /// Erases the key held, and what was read of it, before another arrives (CON-012). Nothing
    /// that still runs needs it: a key is read only while nothing runs.
    fn forget_key(&mut self) {
        if self.busy() {
            return;
        }
        self.kept = None;
        self.key_names = None;
        self.clipboard = Clipboard::None;
    }

    /// Whether Add connection holds the text of a key or token, beyond its masked fields.
    pub(crate) const fn holds_secret(&self) -> bool {
        self.kept.is_some()
    }

    /// Whether a file is being read or a command runs.
    fn busy(&self) -> bool {
        self.reading.is_some() || self.checking.is_some() || self.pending.is_some()
    }

    fn read_drop(&mut self, file: egui::DroppedFileHandle, ctx: &egui::Context, screens: &Screens) {
        if !ready(screens) {
            return;
        }
        self.problem = None;
        // Another key comes: the one held goes (CON-012).
        self.forget_key();
        let picker = screens.files.clone();
        let mailbox = file::Mailbox::new();
        let answer = mailbox.clone();
        let ctx = ctx.clone();
        let task = Box::pin(async move {
            let read = file::dropped(picker, file).await.map(Some);
            answer.put(read);
            ctx.request_repaint();
        });
        match screens.spawner.spawn(task) {
            Ok(()) => self.reading = Some(mailbox),
            Err(error) => self.problem = Some(not_read(&error)),
        }
    }

    fn pick(&mut self, ctx: &egui::Context, screens: &Screens) {
        let Some(picker) = screens.files.clone() else {
            return;
        };
        self.problem = None;
        // Another key comes: the one held goes (CON-012).
        self.forget_key();
        let mailbox = file::Mailbox::new();
        let answer = mailbox.clone();
        let ctx = ctx.clone();
        let task = Box::pin(async move {
            let read = file::pick(picker).await;
            answer.put(read);
            ctx.request_repaint();
        });
        match screens.spawner.spawn(task) {
            Ok(()) => self.reading = Some(mailbox),
            Err(error) => self.problem = Some(not_read(&error)),
        }
    }

    /// Takes in what arrived since the last frame: a file read, the engine's check of a key,
    /// the end of the command that adds or replaces.
    fn follow(&mut self, screens: &Screens) {
        if let Some(reading) = &self.reading
            && let Some(result) = reading.take()
        {
            self.reading = None;
            match result {
                // A cancel in the picker changes nothing and shows nothing.
                Ok(None) => {}
                Ok(Some(read)) => self.judge(read, screens),
                Err(error) => self.problem = Some(not_read(&error)),
            }
        }
        if let Some(checking) = &mut self.checking
            && let Some(result) = ended(checking)
        {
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
        if let Some((checking, ask_anyway)) = &mut self.credential_check
            && let Some(result) = ended(checking)
        {
            let ask_anyway = *ask_anyway;
            self.credential_check = None;
            match result {
                // The confirmation only where replacing would ask for it (CON-101).
                Ok(check) if check.asks_confirmation || ask_anyway => {
                    let mut overlay = Overlay::default();
                    overlay.open_for(None);
                    self.confirm = Some(Confirm { check, overlay });
                    self.stage = Stage::Supply;
                }
                Ok(_) => self.send_credential(screens, None),
                Err(error) => {
                    self.kept = None;
                    self.stage = Stage::Supply;
                    self.problem = Some(self.failed(&error));
                }
            }
        }
        self.follow_pending(screens);
    }

    fn follow_pending(&mut self, screens: &Screens) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        let back = match self.flow {
            Flow::Credential(_) => Stage::Supply,
            _ => Stage::Details,
        };
        match pending {
            Pending::Add(invocation) => {
                let Some(result) = ended(invocation) else {
                    return;
                };
                self.pending = None;
                match result {
                    Ok(output) => {
                        // Saved: no later command needs the key or token (CON-012). A project
                        // Google did not know saved nothing; it is tried again with it.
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
                        self.focus_done = true;
                    }
                    Err(error) => {
                        // A token is pasted again before the next add: the field takes it.
                        if matches!(self.flow, Flow::Token) {
                            self.kept = None;
                        }
                        self.stage = back;
                        self.problem = Some(self.failed(&error));
                    }
                }
            }
            Pending::Set(invocation) => {
                let Some(result) = ended(invocation) else {
                    return;
                };
                self.pending = None;
                match result {
                    Ok(output) => {
                        // Given: no later command needs it (CON-012).
                        self.kept = None;
                        self.outcome = Some(Outcome::Credential(
                            Box::new(output.connection),
                            output.kept_for_unreadable,
                        ));
                        self.focus_done = true;
                        self.stage = Stage::Result;
                    }
                    // The credential changed since it was read: read again, and ask.
                    Err(error) if error.code() == CONFIRMATION_REQUIRED => {
                        self.check_credential(screens, true);
                    }
                    Err(error) => {
                        self.kept = None;
                        self.stage = back;
                        self.problem = Some(self.failed(&error));
                    }
                }
            }
        }
    }

    /// What the flow says of a command that failed.
    fn failed(&self, error: &Error) -> String {
        if error.code().as_str().starts_with(wire!("auth.key_file")) {
            return words::key_refusal(error, &self.source());
        }
        if error
            .code()
            .as_str()
            .starts_with(wire!("auth.pasted_token"))
        {
            return words::token_refusal(error);
        }
        if error.code() == firecraft_engine::CANCELLED {
            return tr!("The test was cancelled. Nothing was saved.");
        }
        tr!(
            "Nothing was saved: {failure}.",
            failure = words::failure(error)
        )
    }

    /// What the messages call the kept key: the pasted text.
    fn source(&self) -> String {
        if self.pasted {
            tr!("The pasted text")
        } else {
            tr!("The file")
        }
    }

    /// A key arrived as `read`: an OAuth client file is answered at once; anything else goes
    /// to the engine, which judges it.
    fn judge(&mut self, read: file::Read, screens: &Screens) {
        if file::is_oauth_client(read.bytes.expose()) {
            let signs_in = methods::availability(
                Method::GoogleAccount,
                screens.platform,
                &screens.capabilities,
            ) == Availability::Available;
            if signs_in && !matches!(self.flow, Flow::Credential(_)) {
                // The client step of Google sign-in, with this file (CON-129, UX-362).
                self.problem = None;
                self.flow = Flow::Google(Box::new(google::Flow::new(
                    Begin::ClientFile(read),
                    screens,
                )));
            } else {
                self.problem = Some(oauth_client(&read.name, screens.platform, signs_in));
            }
            return;
        }
        self.pasted = false;
        self.file_name = Some(read.name);
        self.supply_key(read.bytes, screens);
    }

    /// Hands a key to the engine: checked for a new connection, sent as the replacement for
    /// an existing one.
    fn supply_key(&mut self, key: SecretBytes, screens: &Screens) {
        if !ready(screens) {
            return;
        }
        self.problem = None;
        self.clipboard = Clipboard::None;
        match &self.flow {
            Flow::Credential(_) => {
                self.kept = Some(key);
                self.check_credential(screens, false);
            }
            _ => {
                self.flow = Flow::Key;
                self.stage = Stage::Supply;
                // Checked, not tested and not saved: no tag (CON-003).
                let params = AddServiceAccountParams {
                    key: secret::parameter(&key),
                    project_id: None,
                    name: None,
                    environment: None,
                    read_only: false,
                    pasted: self.pasted,
                };
                self.kept = Some(key);
                self.checking = Some(screens.engine.call::<AddServiceAccount>(params));
            }
        }
    }

    /// Sends the command that adds the connection and tests it, with the settings typed.
    fn add(&mut self, screens: &Screens) {
        let Some(tag) = self.form.tag() else {
            return;
        };
        self.problem = None;
        let invocation =
            match &self.flow {
                Flow::Key => {
                    let Some(key) = &self.kept else {
                        return;
                    };
                    Pending::Add(screens.engine.call::<AddServiceAccount>(
                        AddServiceAccountParams {
                            key: secret::parameter(key),
                            project_id: self.form.project(),
                            name: self.form.name(),
                            environment: Some(tag),
                            read_only: self.form.read_only,
                            pasted: false,
                        },
                    ))
                }
                Flow::Token => {
                    let Some(token) = &self.kept else {
                        return;
                    };
                    Pending::Add(screens.engine.call::<AddAccessToken>(AddAccessTokenParams {
                        token: secret::parameter(token),
                        project_id: self.form.project().unwrap_or_default(),
                        name: self.form.name(),
                        label: {
                            let label = self.form.label.trim();
                            (!label.is_empty()).then(|| label.to_owned())
                        },
                        environment: Some(tag),
                        read_only: self.form.read_only,
                    }))
                }
                Flow::Project(from) => {
                    Pending::Add(screens.engine.call::<AddProject>(AddProjectParams {
                        from: Some(from.id.clone()),
                        account: None,
                        project_id: self.form.project().unwrap_or_default(),
                        name: self.form.name(),
                        environment: Some(tag),
                        read_only: self.form.read_only,
                    }))
                }
                Flow::Choose
                | Flow::Credential(_)
                | Flow::Google(_)
                | Flow::Emulator(_)
                | Flow::Gcloud(_) => {
                    return;
                }
            };
        self.outcome = None;
        self.pending = Some(invocation);
        self.stage = Stage::Running;
    }

    /// Sends the kept credential to the connection being given one, confirmed with `confirm`
    /// when the engine asked for it (CON-101).
    /// Has the engine read the kept credential beside the connection's own before anything is
    /// replaced (CON-101); `ask_anyway` asks for the confirmation whatever the reading says.
    fn check_credential(&mut self, screens: &Screens, ask_anyway: bool) {
        let Flow::Credential(connection) = &self.flow else {
            return;
        };
        let Some(kept) = &self.kept else {
            return;
        };
        let secret = secret::parameter(kept);
        let (key, token) = if connection.method == MethodName::PastedToken {
            (None, Some(secret))
        } else {
            (Some(secret), None)
        };
        let params = CheckCredentialParams {
            connection: connection.id.clone(),
            key,
            token,
        };
        self.problem = None;
        self.credential_check = Some((screens.engine.call::<CheckCredential>(params), ask_anyway));
        self.stage = Stage::Running;
    }

    fn send_credential(&mut self, screens: &Screens, confirm: Option<String>) {
        let Flow::Credential(connection) = &self.flow else {
            return;
        };
        let Some(kept) = &self.kept else {
            return;
        };
        let secret = secret::parameter(kept);
        let (key, token) = if connection.method == MethodName::PastedToken {
            (None, Some(secret))
        } else {
            (Some(secret), None)
        };
        let params = SetCredentialParams {
            connection: connection.id.clone(),
            key,
            token,
        };
        let mut options = Options::default();
        if let Some(confirm) = confirm {
            options = options.confirmed(confirm);
        }
        self.problem = None;
        self.pending = Some(Pending::Set(
            screens.engine.call_with::<SetCredential>(params, options),
        ));
        self.stage = Stage::Running;
    }

    // ----- drawing ----------------------------------------------------------------------------

    fn body(&mut self, ui: &mut Ui, screens: &mut Screens) {
        if let Some(reason) = words::store_reason(screens.store.state(), screens.platform) {
            feedback::banner(ui, Status::Info, &reason, None);
            ui.add_space(space::S);
        }
        if let Some(problem) = self.problem.clone() {
            feedback::banner(ui, Status::Danger, &problem, None);
            ui.add_space(space::S);
        }
        // CON-107: every way in that skips the chooser says it before anything is confirmed.
        if !self.rules_said && !matches!(self.flow, Flow::Choose) {
            sentence(ui, &words::rules_do_not_apply());
        }
        if let Flow::Google(flow) = &mut self.flow {
            flow.body(ui, screens);
            return;
        }
        if let Flow::Emulator(flow) = &mut self.flow {
            flow.body(ui, screens);
            return;
        }
        if let Flow::Gcloud(flow) = &mut self.flow {
            flow.body(ui, screens);
            return;
        }
        match (&self.flow, self.stage) {
            (Flow::Choose, _) => self.methods(ui, screens),
            (_, Stage::Running) => running(ui),
            (_, Stage::Result) => self.result(ui, screens),
            (Flow::Key, Stage::Supply) => self.key_supply(ui, screens),
            (Flow::Key, Stage::Details) => self.key_details(ui, screens),
            (Flow::Token, _) => self.token_details(ui, screens),
            (Flow::Project(_), _) => self.project_details(ui),
            (Flow::Credential(_), _) => self.credential_supply(ui, screens),
            (Flow::Google(_) | Flow::Emulator(_) | Flow::Gcloud(_), _) => {}
        }
    }

    fn methods(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        let store = words::store_reason(screens.store.state(), screens.platform);
        // Where the credential is chosen: what it is allowed decides what FireCraft can do
        // (CON-107), and the Firebase CLI's sign-in is not among the ways (CON-124).
        sentence(ui, &words::rules_do_not_apply());
        self.rules_said = true;
        sentence(ui, &words::firebase_cli_not_used(screens.platform));
        if let Some(chosen) = super::suggest::show(ui, &screens.suggestions, store.as_ref()) {
            self.choose_suggestion(chosen);
            return;
        }
        // On the web, before any method that keeps a credential, where it is safer (SEC-074).
        if super::capability::safer_choice_notice(ui, screens.platform) {
            ui.add_space(space::S);
        }
        for method in Method::ALL {
            let availability =
                methods::availability(method, screens.platform, &screens.capabilities);
            ui.add_space(space::S);
            ui.label(
                Type::Body
                    .wrapped(method.name())
                    .family(fonts::bold())
                    .color(TEXT.color(&palette)),
            );
            ui.label(
                Type::Small
                    .wrapped(method.needs())
                    .color(SECONDARY.color(&palette)),
            );
            let reason = availability.reason();
            if let Some(reason) = &reason {
                ui.label(
                    Type::Small
                        .wrapped(reason.as_str())
                        .color(SECONDARY.color(&palette)),
                );
            }
            let label = match method {
                Method::ServiceAccountKey => tr!("Use a service account key"),
                Method::PastedToken => tr!("Use a pasted access token"),
                Method::GoogleAccount => tr!("Sign in with a Google account"),
                Method::Gcloud => tr!("Use the Google Cloud CLI sign-in"),
                Method::Emulator => tr!("Connect to the emulators"),
            };
            let blocked = reason.or_else(|| store.clone());
            let chosen = Button::new(label).disabled_if(blocked).show(ui).clicked();
            if chosen && availability == Availability::Available {
                self.problem = None;
                match method {
                    Method::ServiceAccountKey => {
                        self.flow = Flow::Key;
                        self.stage = Stage::Supply;
                        self.suggested_key = None;
                    }
                    Method::PastedToken => {
                        self.flow = Flow::Token;
                        self.stage = Stage::Details;
                    }
                    Method::GoogleAccount => {
                        self.flow =
                            Flow::Google(Box::new(google::Flow::new(Begin::Method, screens)));
                    }
                    Method::Emulator => {
                        self.flow = Flow::Emulator(Box::new(emulator::Flow::new(None)));
                    }
                    Method::Gcloud => {
                        self.flow = Flow::Gcloud(Box::new(gcloud::Flow::new()));
                    }
                }
            }
        }
    }

    /// The warning of SEC-013, the steps of CON-100 and the three ways a key arrives.
    fn key_supply(&mut self, ui: &mut Ui, screens: &mut Screens) {
        feedback::banner(ui, Status::Warning, &words::long_lived(), None);
        self.warned = true;
        ui.add_space(space::S);
        sentence(
            ui,
            &tr!(
                "To create a key: open Service accounts in the Google Cloud console and choose \
                 the project; choose a service account, or create one with the least-privileged \
                 role it needs; under Keys, choose Add key, then Create new key, as JSON. Then \
                 bring the file here."
            ),
        );
        address(ui, &screens.links(), links::SERVICE_ACCOUNTS_PAGE, DATA);
        ui.add_space(space::S);
        if let Some(path) = self.suggested_key.clone() {
            self.suggested_input(ui, screens, path);
            ui.add_space(space::S);
        }
        self.key_input(ui, screens);
    }

    /// The key file a suggestion named, with its path, read only on **Read this key file**
    /// (CON-126).
    fn suggested_input(&mut self, ui: &mut Ui, screens: &mut Screens, path: String) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        sentence(
            ui,
            &tr!(
                "The key file that GOOGLE_APPLICATION_CREDENTIALS names. It has not been read: \
                 FireCraft reads it when you choose Read this key file."
            ),
        );
        ui.add(
            egui::Label::new(
                RichText::new(path.as_str())
                    .text_style(Type::Mono.style())
                    .color(DATA.color(&palette)),
            )
            .selectable(true),
        );
        ui.add_space(space::XS);
        let store = words::store_reason(screens.store.state(), screens.platform);
        let wait = self.busy().then(|| tr!("Wait for the key being read."));
        let picker = screens
            .files
            .is_none()
            .then(|| tr!("This platform cannot open a file."));
        if Button::new(tr!("Read this key file"))
            .icon(Icon::File)
            .disabled_if(store.or(picker).or(wait))
            .show(ui)
            .clicked()
        {
            self.read_suggested(path, ui.ctx(), screens);
        }
    }

    /// A key by file, drop or paste.
    fn key_input(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let busy = self.busy();
        let store = words::store_reason(screens.store.state(), screens.platform);
        if busy {
            let _ = feedback::spinner(ui, &tr!("Reading the key"));
        }
        let wait = busy.then(|| tr!("Wait for the key being read."));
        let picker = screens
            .files
            .is_none()
            .then(|| tr!("This platform cannot show a file picker."));
        ui.horizontal_wrapped(|ui| {
            let choose = Button::new(tr!("Choose a key file"))
                .icon(Icon::File)
                .disabled_if(store.clone().or(picker).or_else(|| wait.clone()))
                .show(ui);
            if choose.clicked() {
                self.pick(ui.ctx(), screens);
            }
        });
        sentence(
            ui,
            &tr!("Or drop the key file on this window, or paste its text:"),
        );
        let _ = self.key.show(
            ui,
            &tr!("Key file text"),
            &tr!("What you paste stays hidden and is erased once the key is used."),
            store.as_deref(),
        );
        let empty = self.key.is_blank().then(|| tr!("Paste the key first."));
        let use_it = Button::new(tr!("Use the pasted key"))
            .disabled_if(store.or(wait).or(empty))
            .show(ui);
        if use_it.clicked() {
            let ctx = ui.ctx().clone();
            let key = self.key.take(&ctx);
            self.pasted = true;
            self.file_name = None;
            self.supply_key(key, screens);
        }
    }

    /// The settings asked for once the key was accepted (CON-003, CON-014, SEC-050, SEC-076).
    fn key_details(&mut self, ui: &mut Ui, screens: &mut Screens) {
        feedback::banner(
            ui,
            Status::Success,
            &tr!("The key was accepted. Nothing is saved until you add the connection."),
            None,
        );
        ui.add_space(space::S);
        self.clipboard_offer(ui);
        if let Some(names) = &self.key_names {
            fact(ui, &tr!("Project in the key"), &names.project_id.shown);
            fact(ui, &tr!("Service account"), &names.principal.shown);
            ui.add_space(space::S);
        }
        let _ = TextField::new(tr!("Project ID"), &mut self.form.project)
            .hint(tr!(
                "Leave empty to use the project named in the key, or type another project the \
                 service account can reach."
            ))
            .show(ui);
        self.common_settings(ui);
        if screens.platform == PlatformKind::Web {
            let mut keep = false;
            let _ = checkbox(
                ui,
                &mut keep,
                &tr!("Save on this device"),
                false,
                Some(&tr!(
                    "Saving a credential on this device needs a passphrase, which a later \
                     release adds"
                )),
            );
        }
        if Button::quiet(tr!("Use another key")).show(ui).clicked() {
            self.kept = None;
            self.key_names = None;
            self.clipboard = Clipboard::None;
            self.stage = Stage::Supply;
        }
    }

    /// Name, tag and read-only, which every new connection asks for.
    fn common_settings(&mut self, ui: &mut Ui) {
        let _ = TextField::new(tr!("Name"), &mut self.form.name)
            .hint(tr!("Leave empty to use the project ID."))
            .show(ui);
        ui.add_space(space::S);
        let options: Vec<String> = words::TAGS
            .iter()
            .map(|tag| words::environment(*tag).name())
            .collect();
        let _ = radio_group(ui, &tr!("Environment"), &mut self.form.tag, &options, None);
        if let Some(tag) = self.form.tag() {
            let _ = environment_tag(ui, words::environment(tag));
        }
        sentence(
            ui,
            &tr!("Local is the tag of emulator connections, so it is not offered here."),
        );
        let _ = checkbox(
            ui,
            &mut self.form.read_only,
            &tr!("Read-only: refuse every change to this project's data"),
            false,
            None,
        );
    }

    fn token_details(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let store = words::store_reason(screens.store.state(), screens.platform);
        let _ = self.token.show(
            ui,
            &tr!("Access token"),
            &tr!(
                "For example what gcloud auth application-default print-access-token prints. \
                 It stays hidden, is kept in memory only, and is erased from this field once it \
                 is used."
            ),
            store.as_deref(),
        );
        let _ = TextField::new(tr!("Project ID"), &mut self.form.project).show(ui);
        let _ = TextField::new(tr!("Principal label (optional)"), &mut self.form.label)
            .hint(tr!(
                "Shown in place of “Unknown (pasted token)”. FireCraft does not check it."
            ))
            .show(ui);
        self.common_settings(ui);
        sentence(ui, &words::read_only_by_engine());
    }

    fn project_details(&mut self, ui: &mut Ui) {
        if let Flow::Project(from) = &self.flow {
            sentence(
                ui,
                &tr!(
                    "Another project with the credential of {name}: {principal}.",
                    name = from.name.as_str(),
                    principal = super::connections::principal(from)
                ),
            );
        }
        let _ = TextField::new(tr!("Project ID"), &mut self.form.project)
            .hint(tr!(
                "A project this credential can reach. The test checks it first."
            ))
            .show(ui);
        self.common_settings(ui);
    }

    fn credential_supply(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let Flow::Credential(connection) = &self.flow else {
            return;
        };
        let pasted = connection.method == MethodName::PastedToken;
        let name = connection.name.clone();
        if pasted {
            sentence(
                ui,
                &tr!(
                    "{name} needs the next access token. Its settings stay as they are.",
                    name = name.as_str()
                ),
            );
            let store = words::store_reason(screens.store.state(), screens.platform);
            let _ = self.token.show(
                ui,
                &tr!("Access token"),
                &tr!("It stays hidden, is kept in memory only, and is erased from this field once it is used."),
                store.as_deref(),
            );
        } else {
            sentence(
                ui,
                &tr!(
                    "A new key for {name}, for example after the old one was rotated. Its \
                     settings stay as they are.",
                    name = name.as_str()
                ),
            );
            feedback::banner(ui, Status::Warning, &words::long_lived(), None);
            self.warned = true;
            ui.add_space(space::S);
            self.key_input(ui, screens);
        }
    }

    /// The offer to clear the clipboard once a pasted key was accepted (CON-010, SEC-033).
    fn clipboard_offer(&mut self, ui: &mut Ui) {
        match self.clipboard {
            Clipboard::None => {}
            Clipboard::Offered => {
                let clear = feedback::banner(
                    ui,
                    Status::Warning,
                    &words::notice(Notice::ClearClipboard),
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
                         still hold the key: clear it there."
                    ),
                    None,
                );
                ui.add_space(space::S);
            }
        }
    }

    fn result(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        let links = screens.links();
        self.clipboard_offer(ui);
        match &self.outcome {
            Some(Outcome::Credential(connection, kept)) => {
                feedback::banner(
                    ui,
                    Status::Success,
                    &tr!(
                        "{name} uses the new credential. Its settings are as they were.",
                        name = connection.name.as_str()
                    ),
                    None,
                );
                if *kept {
                    sentence(
                        ui,
                        &tr!(
                            "The old key was kept, because a saved connection that cannot be \
                             read may still use it. Settings → Data lists what cannot be read."
                        ),
                    );
                }
                fact(
                    ui,
                    &tr!("Principal"),
                    &super::connections::principal(connection),
                );
                self.file_not_needed(ui);
            }
            Some(Outcome::Added(output)) => {
                let output = output.clone();
                if let Some(connection) = &output.connection {
                    feedback::banner(
                        ui,
                        Status::Success,
                        &tr!("Connection saved: {name}.", name = connection.name.as_str()),
                        None,
                    );
                    ui.add_space(space::S);
                    fact(ui, &tr!("Project"), &connection.project_id);
                    fact(
                        ui,
                        &tr!("Principal"),
                        &super::connections::principal(connection),
                    );
                    ui.horizontal_wrapped(|ui| {
                        let _ = environment_tag(ui, words::environment(connection.environment));
                        if connection.read_only {
                            ui.label(
                                Type::Small
                                    .wrapped(tr!("Read-only"))
                                    .color(SECONDARY.color(&palette)),
                            );
                        }
                    });
                } else if output.not_saved == Some(NotSaved::ProjectUnknown) {
                    self.project_unknown(ui, screens);
                }
                if output.connection.is_some() && matches!(self.flow, Flow::Key) {
                    self.file_not_needed(ui);
                }
                for notice in &self.notices {
                    // The warning about keys was given before the key was; it is not repeated.
                    let warned = *notice == Notice::KeyIsLongLived && self.warned;
                    if *notice != Notice::ClearClipboard && !warned {
                        sentence(ui, &words::notice(*notice));
                    }
                }
                if let Some(test) = &output.test {
                    ui.add_space(space::S);
                    let (principal, project) = match &output.connection {
                        Some(connection) => (
                            super::connections::principal(connection),
                            connection.project_id.clone(),
                        ),
                        None => (tr!("Unknown"), self.form.project.trim().to_owned()),
                    };
                    report::show(
                        ui,
                        &links,
                        test,
                        &principal,
                        &project,
                        super::overview::formatting(screens),
                    );
                }
            }
            None => {}
        }
    }

    /// SEC-006: once a key read from a file is in use, the file is no longer needed, and
    /// FireCraft keeps no reference to it. Nothing is said of a pasted key, which has no file.
    fn file_not_needed(&self, ui: &mut Ui) {
        let Some(name) = self.file_name.as_deref().filter(|_| !self.pasted) else {
            return;
        };
        let text = if name.is_empty() {
            tr!(
                "FireCraft no longer needs the key file: it holds the key itself, keeps no \
                 reference to the file and never reads it again. The file was not changed or \
                 deleted; delete it, or keep it where only you can read it."
            )
        } else {
            tr!(
                "FireCraft no longer needs the file {name}: it holds the key itself, keeps no \
                 reference to the file and never reads it again. The file was not changed or \
                 deleted; delete it, or keep it where only you can read it.",
                name = name
            )
        };
        feedback::banner(ui, Status::Info, &text, None);
        ui.add_space(space::S);
    }

    /// CON-102: Google does not know the project for this credential; nothing was saved.
    fn project_unknown(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let project = self
            .form
            .project()
            .unwrap_or_else(|| tr!("the project named in the key"));
        feedback::banner(
            ui,
            Status::Warning,
            &tr!(
                "Google does not know the project {project} for this credential, so nothing was \
                 saved. Check the project ID, or type another one and try again.",
                project = project
            ),
            None,
        );
        ui.add_space(space::S);
        let _ = TextField::new(tr!("Project ID"), &mut self.form.project).show(ui);
        let needed =
            matches!(self.flow, Flow::Token | Flow::Project(_)) && self.form.project().is_none();
        if Button::primary(tr!("Try again"))
            .disabled_if(needed.then(|| tr!("Enter the project ID first.")))
            .show(ui)
            .clicked()
        {
            self.add(screens);
        }
    }

    /// The actions row: **Cancel** always, and the step's own action.
    fn actions(&mut self, ui: &mut Ui, first: bool, screens: &mut Screens) -> Act {
        // Once saved there is nothing to cancel: **Done** alone, with the focus. A Google
        // sign-in saves no connection; it ends when its account was kept, declined or renewed.
        let google_done = matches!(&self.flow, Flow::Google(flow) if flow.finished());
        let method_done =
            matches!(self.flow, Flow::Gcloud(_) | Flow::Emulator(_)) && self.saved().is_some();
        if google_done
            || method_done
            || (!matches!(self.flow, Flow::Google(_))
                && matches!(self.stage, Stage::Result)
                && self.saved().is_some())
        {
            let done = Button::primary(tr!("Done")).show(ui);
            if first || core::mem::take(&mut self.focus_done) || !self.done_shown {
                done.request_focus();
            }
            self.done_shown = true;
            return match (done.clicked(), google_done) {
                (true, true) => Act::Close,
                (true, false) => Act::Done,
                (false, _) => Act::Nothing,
            };
        }
        self.done_shown = false;
        let cancel = Button::new(tr!("Cancel")).show(ui);
        let at_location = matches!(&self.flow, Flow::Gcloud(flow) if flow.at_location());
        if first || (at_location && !self.location_shown) {
            cancel.request_focus();
        }
        self.location_shown = at_location;
        if cancel.clicked() {
            return Act::Cancel;
        }
        if let Flow::Google(flow) = &mut self.flow {
            return match flow.actions(ui, screens) {
                google::Act::Nothing => Act::Nothing,
                google::Act::Close => Act::Close,
            };
        }
        if let Flow::Gcloud(flow) = &mut self.flow {
            return if flow.actions(ui, screens) {
                Act::Done
            } else {
                Act::Nothing
            };
        }
        if let Flow::Emulator(flow) = &mut self.flow {
            return if flow.actions(ui, screens) {
                Act::Done
            } else {
                Act::Nothing
            };
        }
        let store = words::store_reason(screens.store.state(), screens.platform);
        match (&self.flow, self.stage) {
            (Flow::Choose, _) | (Flow::Key, Stage::Supply) => {}
            (_, Stage::Running) => {
                if Button::new(tr!("Cancel the test")).show(ui).clicked()
                    && (self.pending.is_some() || self.credential_check.is_some())
                {
                    if let Some(pending) = self.pending.take() {
                        pending.cancel();
                    }
                    if let Some((checking, _)) = self.credential_check.take() {
                        checking.cancel();
                        self.kept = None;
                    }
                    self.stage = match self.flow {
                        Flow::Credential(_) => Stage::Supply,
                        _ => Stage::Details,
                    };
                    self.problem = Some(tr!("The test was cancelled. Nothing was saved."));
                }
            }
            (_, Stage::Result) => {
                if self.saved().is_some() && Button::primary(tr!("Done")).show(ui).clicked() {
                    return Act::Done;
                }
            }
            (Flow::Credential(connection), _) => {
                if connection.method == MethodName::PastedToken {
                    let empty = self.token.is_blank().then(|| tr!("Paste the token first."));
                    let supply = Button::primary(tr!("Use this token"))
                        .disabled_if(store.or(empty))
                        .show(ui);
                    if supply.clicked() {
                        let ctx = ui.ctx().clone();
                        self.kept = Some(self.token.take(&ctx));
                        self.check_credential(screens, false);
                    }
                }
            }
            (Flow::Google(_) | Flow::Emulator(_) | Flow::Gcloud(_), _) => {}
            (Flow::Key | Flow::Token | Flow::Project(_), _) => {
                let missing = self.missing();
                let add = Button::primary(tr!("Add and test"))
                    .disabled_if(store.or(missing))
                    .show(ui);
                if add.clicked() {
                    if matches!(self.flow, Flow::Token) {
                        let ctx = ui.ctx().clone();
                        self.kept = Some(self.token.take(&ctx));
                    }
                    self.add(screens);
                }
            }
        }
        Act::Nothing
    }

    /// Why **Add and test** cannot be pressed yet.
    fn missing(&self) -> Option<String> {
        if matches!(self.flow, Flow::Token) && self.token.is_blank() {
            return Some(tr!("Paste the token first."));
        }
        if matches!(self.flow, Flow::Token | Flow::Project(_)) && self.form.project().is_none() {
            return Some(tr!("Enter the project ID first."));
        }
        if self.form.tag().is_none() {
            return Some(tr!("Choose an environment tag first."));
        }
        if self.busy() {
            return Some(tr!("Wait for the key being read."));
        }
        None
    }

    /// The confirmation of CON-101, over Add connection.
    fn confirmation(&mut self, ctx: &egui::Context, screens: &mut Screens) {
        let Some(confirm) = &mut self.confirm else {
            return;
        };
        let Flow::Credential(connection) = &self.flow else {
            return;
        };
        let name = connection.name.clone();
        let old = principal_shown(&confirm.check.old)
            .unwrap_or_else(|| super::connections::principal(connection));
        let principals = confirm.check.principals;
        let new = confirm
            .check
            .new
            .address
            .as_ref()
            .map(|address| address.shown.clone());
        let answer = overlay::decision(
            ctx,
            Id::unique(ident!("add-connection-confirm")),
            &tr!("Replace the credential of {name}?", name = name.as_str()),
            &mut confirm.overlay,
            |ui| {
                let text = if principals == Principals::OldUnknown {
                    tr!(
                        "The principal {name} uses now is not known ({old}). The new key \
                         belongs to a service account. Replace the credential anyway?",
                        name = name.as_str(),
                        old = old.as_str()
                    )
                } else if principals == Principals::NewUnknown {
                    tr!(
                        "{name} uses {old} now. The principal of the new credential is not \
                         known. Replace the credential anyway?",
                        name = name.as_str(),
                        old = old.as_str()
                    )
                } else if principals == Principals::NeitherKnown {
                    tr!(
                        "Neither the principal {name} uses now nor that of the new credential is \
                         known. Replace the credential anyway?",
                        name = name.as_str()
                    )
                } else {
                    tr!(
                        "{name} uses {old} now. The new key belongs to another service account, \
                         so what the connection can reach may change. Its settings stay.",
                        name = name.as_str(),
                        old = old.as_str()
                    )
                };
                sentence(ui, &text);
                // Both service accounts side by side, as CON-101 asks: the new one as the
                // engine read it from the key, cleaned.
                fact(ui, &tr!("Now"), &old);
                if let Some(new) = &new {
                    fact(ui, &tr!("New key"), new);
                }
            },
            |ui, first| {
                let cancel = Button::new(tr!("Cancel")).show(ui);
                if first {
                    cancel.request_focus();
                }
                let replace = Button::danger(tr!("Replace the credential")).show(ui);
                (replace.clicked(), cancel.clicked())
            },
        );
        let closed = !confirm.overlay.is_open();
        let (replace, cancelled) = answer.unwrap_or((false, false));
        if replace {
            confirm.overlay.close(ctx);
            self.confirm = None;
            // The engine asked for the connection's name as the confirmation.
            self.send_credential(screens, Some(name));
        } else if cancelled || closed {
            confirm.overlay.close(ctx);
            self.confirm = None;
            self.kept = None;
            self.problem = Some(tr!("The credential was not replaced."));
        }
    }
}

/// A principal as `connections.check_credential` read it: its address, or for a pasted token the
/// label the user typed; `None` when neither is known.
fn principal_shown(principal: &PrincipalShown) -> Option<String> {
    principal
        .address
        .as_ref()
        .or(principal.label.as_ref())
        .map(|shown| shown.shown.clone())
}

/// What the actions row decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Nothing,
    Cancel,
    Done,
    /// A flow that saves no connection has ended: Add connection closes.
    Close,
}

/// Whether the store is open for writing: nothing is sent otherwise.
fn ready(screens: &Screens) -> bool {
    matches!(screens.store.state(), StoreState::Ready { .. })
}

/// Why a file could not be read.
fn not_read(error: &Error) -> String {
    tr!(
        "The file could not be read: {failure}.",
        failure = words::failure(error)
    )
}

/// The answer to an OAuth client file, which belongs to Google sign-in (CON-129), where it was
/// given in place of a key: where this build signs in with Google (`signs_in`), that it is not a
/// key and where a client is supplied; elsewhere, that this build has no Google sign-in.
fn oauth_client(name: &str, platform: PlatformKind, signs_in: bool) -> String {
    if signs_in {
        return tr!(
            "{name} is an OAuth client file, not a service account key: it is for signing in with \
             a Google account. Give the key file of the service account here. A client is \
             supplied when you add a connection with Sign in with a Google account.",
            name = name
        );
    }
    match platform {
        PlatformKind::Desktop => tr!(
            "{name} is an OAuth client file, which is for signing in with a Google account. \
             Google sign-in is not in this build of FireCraft yet.",
            name = name
        ),
        PlatformKind::Web => tr!(
            "{name} is an OAuth client file, which is for signing in with a Google account. \
             Google sign-in arrives in the web version in a later release.",
            name = name
        ),
    }
}

/// While the engine adds and tests.
fn running(ui: &mut Ui) {
    let _ = feedback::spinner(ui, &tr!("Testing the connection to each service"));
    sentence(
        ui,
        &tr!(
            "FireCraft sends one small request per service. Nothing is saved until the test \
             ends."
        ),
    );
}

/// A sentence of the dialog.
fn sentence(ui: &mut Ui, text: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Body.wrapped(text).color(TEXT.color(&palette)));
    ui.add_space(space::S);
}

/// A fact of the new connection: its name, then its value as data.
fn fact(ui: &mut Ui, name: &str, value: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.horizontal_wrapped(|ui| {
        ui.label(Type::Small.wrapped(name).color(SECONDARY.color(&palette)));
        ui.add(
            egui::Label::new(
                RichText::new(value)
                    .text_style(Type::Mono.style())
                    .color(DATA.color(&palette)),
            )
            .selectable(true),
        );
    });
}
