//! The `gcloud` commands (CON-020 to CON-024, CON-101, CON-125, CON-126, SEC-010, SEC-011,
//! SEC-117 to SEC-121, SEC-124, SEC-126): what is found on the device, the adding of a `gcloud`
//! connection in its fixed order, the confirmation of a principal learned later, and the switch
//! to the account a connection's token now names when it differs from the one confirmed. The
//! listing of the account's projects before any of them is a connection is `projects.list` with
//! the decision named (CON-024).
//!
//! The order of adding is fixed, and each step needs the one before it:
//!
//! 1. `connections.add_gcloud` examines the location, found or typed (SEC-126, SEC-117), and
//!    waits: nothing is started.
//! 2. `connections.confirm_gcloud_location` needs the location's full path as its confirmation
//!    (SEC-126, SEC-124), then checks that it is the Google Cloud CLI (SEC-118), has it print a
//!    token (CON-021) and asks token information once whose token it is, and shows the account
//!    (CON-020). The token is dropped there: it never reaches a request.
//! 3. `connections.answer_gcloud` keeps the account with a project and a tag the user chose
//!    (CON-003), tests the connection and saves it (CON-002), or declines.
//!
//! A saved connection without a location on this device, as an imported one (LOC-041), is given
//! one in the same order: `connections.add_gcloud` with `connection`, the location confirmed, and
//! then its account. That account takes the place of what the connection names, so it is judged as
//! a replaced credential is (CON-101): what an imported file claims is not known, and
//! `connections.answer_gcloud` needs the connection's name as its confirmation, judged on what was
//! shown. The location is saved only then, for this connection alone.
//!
//! Cancelling any step ends the program's whole tree, through the port (ARC-037, SEC-119), and
//! saves nothing. In the CLI, where each run is a process of its own and no decision outlives
//! it, step 2 is given the location instead of a decision, and with `keep` the account it
//! expects and the connection's settings: `--confirm` carries the location's full path, and the
//! address in `keep` the account, which must be the one token information names.
//!
//! Every command but the detection is interactive-only (ARC-039): adding runs a program on the
//! user's machine after a confirmation that a script could type, and every one of them changes
//! connections. The detection is not: it starts nothing, reads no file's contents and contacts
//! no host (CON-126).

use std::sync::Arc;

use firecraft_auth::ScopeSet;
use firecraft_auth::gcloud::outcome::GcloudFailure;
use firecraft_auth::gcloud::run::{
    ConfirmedLocation, PrintFailure, confirm, examine, find, print_token,
};
use firecraft_auth::pasted::CredentialPrincipal;
use firecraft_auth::source::ACCOUNT_NOT_CONFIRMED;
use firecraft_auth::source::unsettled::ask_token_info;
use firecraft_auth::token_info::{Account, Principal};
use firecraft_clients::ProjectId;
use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::system::process::LocationRefusal;
use firecraft_ports::{BoxFuture, ProgramLocation};
use firecraft_store::records::{ConnectionRecord, CredentialRecord, Method, RecordId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::commands::connections::add::{
    AddOutput, Notice, Settings, name_of, new_record, test_and_save,
};
use crate::commands::connections::edit::{
    CheckCredentialOutput, compared, judged, old_principal, replaces,
};
use crate::commands::connections::{as_shown, meant, open, real_project_tag, shown, usable};
use crate::connections::Held;
use crate::connections::gcloud::{
    ANSWER_INVALID, AccountShown, DECISION_LIFETIME, GcloudPorts, NO_PRINCIPAL_OFFERED,
    NO_SWITCH_OFFERED, Pending, Purpose, Stage, account_shown, failure_error, record_of,
};
use crate::connections::view::{
    ConnectionView, NOT_READY, SETTING_INVALID, Shown, Tag, WRONG_KIND, parse_id,
};
use crate::dispatch::outdated;
use crate::firestore::writes::connection_changed;
use crate::given::LeadsTo;
use crate::local::Slot;
use crate::spec::{CommandMeta, StoreNeed};

/// The location named by `typed`, or the one CON-125's search finds.
///
/// # Errors
///
/// The refusal of SEC-117 or SEC-126 for a typed location; `auth.gcloud.not_found`, with the
/// command for the user to run, when none is found (CON-022).
async fn location_of(ports: &GcloudPorts, typed: Option<&str>) -> Result<ProgramLocation, Error> {
    match typed {
        Some(text) => {
            ProgramLocation::new(ports.system, text).map_err(|refusal| refusal.to_error())
        }
        None => find(&*ports.process)
            .await?
            .ok_or_else(|| failure_error(GcloudFailure::NotFound)),
    }
}

/// A run of `gcloud` that gave no token, as the error the user sees (CON-022).
fn print_error(failure: PrintFailure) -> Error {
    match failure {
        PrintFailure::Gcloud(failure) => failure_error(failure),
        PrintFailure::LocationChanged | PrintFailure::Cancelled => failure.to_error(),
    }
}

// ----- connections.detect_gcloud ---------------------------------------------------------------

/// `connections.detect_gcloud` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DetectParams {}

/// A file a variable of the environment names, as found by its path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NamedFileView {
    /// The path, cleaned (SEC-128).
    pub path: Shown,
    /// Whether a file is there.
    pub exists: bool,
}

/// What `connections.detect_gcloud` found (CON-020, CON-126).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DetectOutput {
    /// Where CON-125's search found `gcloud`, cleaned; `None` when it found none, and the user
    /// may choose its location by hand.
    pub found: Option<Shown>,
    /// Whether Application Default Credentials exist (KC-007).
    pub application_default_credentials: bool,
    /// The key file `GOOGLE_APPLICATION_CREDENTIALS` names, offered as a service account key
    /// (CON-025, CON-126); `None` when the variable is not set.
    pub credentials_file: Option<NamedFileView>,
    /// The locations confirmed before and remembered on this device, cleaned.
    pub confirmed: Vec<Shown>,
}

/// `connections.detect_gcloud` (CON-020, CON-125, CON-126): lists what is found on the device
/// without running anything. Desktop only.
#[derive(Clone, Copy, Debug, Default)]
pub struct DetectGcloud;

impl Command for DetectGcloud {
    type Params = DetectParams;
    type Output = DetectOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.detect_gcloud"),
        title: key!("Look for the Google Cloud CLI"),
        summary: key!(
            "Lists the Google Cloud CLI and the sign-in files found on this device, without \
             running anything."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        _params: DetectParams,
        context: Context,
    ) -> BoxFuture<'a, Result<DetectOutput, Error>> {
        Box::pin(async move {
            let (_, ports) = context.local().net().gcloud_ports()?;
            // By path only: nothing is started and no file's contents are read (CON-126).
            let found = find(&*ports.process).await?;
            let files = ports.process.sign_in_files().await?;
            let confirmed = {
                let mut slot = context.hold(StoreNeed::Open).await?;
                let (store, keeper) = slot.keeper()?;
                keeper
                    .credentials(store)
                    .await?
                    .iter()
                    .filter_map(|credential| match credential {
                        CredentialRecord::GcloudLocation(location) => {
                            Some(Shown::of(&location.location))
                        }
                        _ => None,
                    })
                    .collect()
            };
            Ok(DetectOutput {
                found: found.map(|location| Shown::of(location.as_str())),
                application_default_credentials: files.application_default_credentials,
                credentials_file: files.credentials_file.map(|file| NamedFileView {
                    path: Shown::of(&file.path),
                    exists: file.exists,
                }),
                confirmed,
            })
        })
    }
}

// ----- the decision as the interface shows it --------------------------------------------------

/// What a decision asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GcloudAsks {
    /// Confirm the location by its full path: `connections.confirm_gcloud_location`.
    ConfirmLocation,
    /// Keep the account shown with a project and a tag, or decline: `connections.answer_gcloud`.
    KeepAccount,
    /// Give the account shown to the saved connection in `gives`, or decline:
    /// `connections.answer_gcloud`, confirmed with the connection's name (CON-101).
    GiveAccount,
}

/// The saved connection that would be given an account, and what would change (CON-101).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Gives {
    /// The connection as it is now.
    pub connection: ConnectionView,
    /// The account it names beside the one shown: what an imported file claims is `claimed`.
    pub compared: CheckCredentialOutput,
}

/// A decision of an adding that waits for the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GcloudDecision {
    /// Its ID.
    pub id: String,
    /// What it asks.
    pub asks: GcloudAsks,
    /// The location, cleaned: its full path is what confirms it.
    pub location: Shown,
    /// The real path it resolves to, cleaned, when it differs: the confirmation shows it too
    /// (SEC-126).
    pub real_path: Option<Shown>,
    /// A group can write to the file or the folder that holds it: the confirmation says so
    /// (SEC-126).
    pub group_can_write: bool,
    /// For `keep_account`: the account the token belongs to (CON-020).
    pub account: Option<AccountShown>,
    /// The adding confirms the location again for the connections that need it.
    pub again: bool,
    /// For `give_account`: the connection it is given to, and the accounts compared.
    pub gives: Option<Box<Gives>>,
    /// How long it waits, in milliseconds.
    pub expires_in_ms: u64,
    /// The same, in whole minutes, rounded up.
    pub expires_in_minutes: u64,
}

fn decision_view(pending: &Pending) -> GcloudDecision {
    let expires_in_ms = u64::try_from(DECISION_LIFETIME.as_millis()).unwrap_or(u64::MAX);
    let expires_in_minutes = crate::connections::view::whole_minutes(DECISION_LIFETIME);
    match &pending.stage {
        Stage::Location { examined } => GcloudDecision {
            id: pending.id.as_str().to_owned(),
            asks: GcloudAsks::ConfirmLocation,
            location: Shown::of(examined.location().as_str()),
            real_path: examined
                .resolves_elsewhere()
                .then(|| Shown::of(examined.real_path().as_str())),
            group_can_write: examined.group_can_write(),
            account: None,
            again: matches!(pending.purpose, Purpose::Again(_)),
            gives: None,
            expires_in_ms,
            expires_in_minutes,
        },
        Stage::Account { confirmed, account } => GcloudDecision {
            id: pending.id.as_str().to_owned(),
            asks: GcloudAsks::KeepAccount,
            location: Shown::of(confirmed.location.as_str()),
            real_path: (confirmed.real_path != confirmed.location)
                .then(|| Shown::of(confirmed.real_path.as_str())),
            group_can_write: false,
            account: Some(account_shown(account)),
            again: false,
            gives: None,
            expires_in_ms,
            expires_in_minutes,
        },
    }
}

// ----- connections.add_gcloud ------------------------------------------------------------------

/// `connections.add_gcloud`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddGcloudParams {
    /// The location the user chose by hand (CON-125); the one the search finds when not given.
    #[serde(default)]
    pub location: Option<String>,
    /// A `gcloud` connection whose location must be confirmed again
    /// (`auth.gcloud.location_changed`): every connection that shares its location gets the one
    /// confirmed. Its remembered location is examined when no other is given. Or one that has no
    /// location on this device, as an imported one (LOC-041): the one the search finds is examined
    /// when no other is given, and this connection alone gets the one confirmed.
    #[serde(default)]
    pub connection: Option<String>,
}

/// What `connections.add_gcloud` returns: the decision that waits for the location's
/// confirmation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AddGcloudOutput {
    /// The decision.
    pub decision: GcloudDecision,
}

/// `connections.add_gcloud` (CON-020, CON-125, SEC-117, SEC-126): the first step of adding a
/// `gcloud` connection, or of confirming a location again. It starts nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct AddGcloud;

impl Command for AddGcloud {
    type Params = AddGcloudParams;
    type Output = AddGcloudOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.add_gcloud"),
        title: key!("Connect with the Google Cloud CLI"),
        summary: key!(
            "Examines the location of the Google Cloud CLI and asks the user to confirm it."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
        // It begins what runs a program on the user's machine (ARC-039).
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: AddGcloudParams,
        context: Context,
    ) -> BoxFuture<'a, Result<AddGcloudOutput, Error>> {
        Box::pin(async move {
            let net = context.local().net();
            let (_, ports) = net.gcloud_ports()?;
            let mut typed = params.location.clone();
            let purpose = match params.connection.as_deref() {
                Some(connection) => {
                    let id = parse_id(connection)?;
                    let mut slot = open(&context).await?;
                    let record = meant(&context, &mut slot, &id)?.record;
                    let wrong_kind = || Error::new(Category::InvalidInput, WRONG_KIND);
                    if record.method != Method::Gcloud {
                        return Err(wrong_kind());
                    }
                    let (store, keeper, _) = slot.connections()?;
                    let kept = match &record.credential {
                        Some(credential) => keeper.credential(store, credential).await?,
                        None => None,
                    };
                    match (kept, &record.credential) {
                        (Some(CredentialRecord::GcloudLocation(location)), Some(credential)) => {
                            typed.get_or_insert(location.location);
                            Purpose::Again(credential.clone())
                        }
                        (Some(_), _) => return Err(wrong_kind()),
                        // Imported, or its location was cleared with the credentials.
                        (None, _) => Purpose::Give(Box::new(record)),
                    }
                }
                None => Purpose::New,
            };
            let location = location_of(&ports, typed.as_deref()).await?;
            // Its facts only: nothing is started before the user confirms it (SEC-126).
            let examined = examine(&*ports.process, location).await?;
            let pending = Pending {
                id: RecordId::new(&*context.local().random()?)?,
                purpose,
                stage: Stage::Location { examined },
                until: context
                    .ports()
                    .clock
                    .monotonic()
                    .saturating_add(DECISION_LIFETIME),
            };
            let decision = decision_view(&pending);
            net.hold_gcloud(pending);
            Ok(AddGcloudOutput { decision })
        })
    }
}

// ----- connections.confirm_gcloud_location -----------------------------------------------------

/// The account the CLI expects token information to name.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExpectedAccount {
    /// This address.
    Address(String),
    /// None: the account is unknown, and the connection is labelled so (CON-021).
    Unknown,
}

impl ExpectedAccount {
    fn is(&self, account: &Account) -> bool {
        match (self, account) {
            (Self::Address(expected), Account::Known(address)) => {
                expected == address || *expected == Shown::of(address).details
            }
            (Self::Unknown, Account::Unknown) => true,
            _ => false,
        }
    }
}

/// What keeps the account and saves the connection.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeepParams {
    /// The account the user saw and keeps.
    pub account: ExpectedAccount,
    /// The project, listed (CON-024) or typed (CON-102).
    pub project_id: String,
    /// The connection's name; the project ID when not given.
    #[serde(default)]
    pub name: Option<String>,
    /// The environment tag. Without it nothing is tested and nothing is saved (CON-003).
    #[serde(default)]
    pub environment: Option<Tag>,
    /// Whether the connection is read-only (SEC-050), which the engine alone enforces (SEC-008).
    #[serde(default)]
    pub read_only: bool,
}

/// `connections.confirm_gcloud_location`: `{"decision": "<ID>"}` in the interface; in the CLI
/// `{"location": "<path>"}` or `{}` for the one found, with `keep` to end the adding in one run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfirmLocationParams {
    /// The decision `connections.add_gcloud` made.
    #[serde(default)]
    pub decision: Option<String>,
    /// Without a decision: the location chosen by hand; the one found when not given.
    #[serde(default)]
    pub location: Option<String>,
    /// Without a decision: the account expected and the new connection's settings.
    #[serde(default)]
    pub keep: Option<KeepParams>,
}

/// What `connections.confirm_gcloud_location` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ConfirmLocationOutput {
    /// The account is shown and nothing is saved: the decision waits for
    /// `connections.answer_gcloud` (CON-020). In the CLI, also when `keep` named another
    /// account than the one shown.
    AccountShown {
        /// The decision.
        decision: Box<GcloudDecision>,
    },
    /// The location was confirmed again: these connections run it from now on (SEC-126).
    LocationConfirmed {
        /// Their IDs.
        connections: Vec<String>,
    },
    /// `keep` was given and named the account shown: the connection was tested, and saved if
    /// a tag was chosen.
    Added {
        /// What adding gave.
        added: Box<AddOutput>,
    },
}

/// `connections.confirm_gcloud_location` (CON-020, CON-021, CON-022, SEC-118, SEC-124, SEC-126):
/// the user's confirmation of the location, then the first run of it.
#[derive(Clone, Copy, Debug, Default)]
pub struct ConfirmGcloudLocation;

/// The location a confirmation is for: the decision's, the one typed or the one found.
async fn location_to_confirm(
    context: &Context,
    params: &ConfirmLocationParams,
) -> Result<String, Error> {
    let net = context.local().net();
    let (_, ports) = net.gcloud_ports()?;
    match params.decision.as_deref() {
        Some(decision) => {
            if params.location.is_some() || params.keep.is_some() {
                return Err(Error::new(Category::InvalidInput, SETTING_INVALID));
            }
            let id = parse_id(decision)?;
            let pending = net.gcloud.peek(&id, context.ports().clock.monotonic())?;
            match pending.stage {
                Stage::Location { examined } => Ok(examined.location().as_str().to_owned()),
                Stage::Account { .. } => Err(Error::new(Category::InvalidInput, ANSWER_INVALID)),
            }
        }
        None => Ok(location_of(&ports, params.location.as_deref())
            .await?
            .as_str()
            .to_owned()),
    }
}

/// The text that confirms `location` (SEC-124, SEC-126): the location as every decision and
/// listing shows it, cleaned (SEC-128) and whole, the `details` of its [`Shown`], compared
/// exactly, as signing out by address is. The interface sends back the text it was shown.
///
/// A location that cleaning changes is never confirmable: the rules of SEC-126 refuse a path that
/// holds any character cleaning replaces before it is examined, so no decision holds one; and
/// should one ever reach here, it is refused rather than confirmed by its cleaned look-alike.
fn confirmation_text(location: &str) -> Result<String, Error> {
    let shown = Shown::of(location);
    if shown.details != location {
        return Err(LocationRefusal::DisguisingCharacter.to_error());
    }
    Ok(shown.details)
}

/// The confirmation that running the program at `location` needs.
fn confirmation_of(location: &str) -> Result<Confirmation, Error> {
    Ok(Confirmation {
        text: ConfirmText::Typed {
            kind: text!("gcloud_location"),
            text: confirmation_text(location)?,
        },
        facts: vec![(text!("runs_program"), true.into())],
    })
}

impl Command for ConfirmGcloudLocation {
    type Params = ConfirmLocationParams;
    type Output = ConfirmLocationOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.confirm_gcloud_location"),
        title: key!("Confirm the location of the Google Cloud CLI"),
        summary: key!(
            "Runs the Google Cloud CLI from the location the user confirmed, and shows whose \
             token it prints."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        // The first run of a location needs the user's action on its full path (SEC-126).
        confirm: Confirm::Required,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn confirmation<'a>(
        &'a self,
        params: &'a ConfirmLocationParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let location = location_to_confirm(context, params).await?;
            Ok(Some(confirmation_of(&location)?))
        })
    }

    fn run<'a>(
        &'a self,
        params: ConfirmLocationParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ConfirmLocationOutput, Error>> {
        Box::pin(async move {
            let net = context.local().net();
            let (network, ports) = net.gcloud_ports()?;
            let clock = Arc::clone(&context.ports().clock);
            let (examined, purpose, id) = match params.decision.as_deref() {
                Some(decision) => {
                    let id = parse_id(decision)?;
                    let pending = net.take_gcloud(&id, clock.monotonic())?;
                    match pending.stage.clone() {
                        Stage::Location { examined } => (examined, pending.purpose, pending.id),
                        Stage::Account { .. } => {
                            net.put_back_gcloud(pending);
                            return Err(Error::new(Category::InvalidInput, ANSWER_INVALID));
                        }
                    }
                }
                None => {
                    let location = location_of(&ports, params.location.as_deref()).await?;
                    // The search can find another program than the one that was confirmed: one
                    // that appeared earlier on the PATH since. Only the confirmed path runs.
                    let wanted = confirmation_of(location.as_str())?;
                    context.still_confirmed(vec![wanted], &[])?;
                    let examined = examine(&*ports.process, location).await?;
                    let id = RecordId::new(&*context.local().random()?)?;
                    (examined, Purpose::New, id)
                }
            };
            if let Purpose::Give(asked) = &purpose {
                // Nothing runs for a connection that is gone or is not the one it was.
                let mut slot = open(&context).await?;
                still_as_asked(&context, &mut slot, asked)?;
            }
            // The confirmation is this location's full path, exactly: the dispatcher has checked
            // it for a decision, and the search above for one without. `confirm` examines the
            // location again and refuses one that changed, then runs the version check (SEC-118).
            let confirmed =
                confirm(&*ports.process, &examined, examined.location().as_str()).await?;
            if let Purpose::Again(credential) = &purpose {
                return confirmed_again(&context, credential, &confirmed).await;
            }
            let printed = print_token(&*ports.process, &*clock, &confirmed)
                .await
                .map_err(print_error)?;
            // One call; the token goes in the `Authorization` header only (SEC-024). It is
            // then handed to the decision's source in the driver, so that the first listing of
            // the account's projects uses it instead of running `gcloud` again (CON-024); it is
            // erased with the decision (SEC-010).
            let info = ask_token_info(&*network.http, &printed.token).await;
            if let Purpose::Give(asked) = purpose {
                // The connection runs the program itself once it has the location.
                drop(printed);
                return account_to_give(&context, id, asked, confirmed, info.account).await;
            }
            let first = printed.renewed(info.expiry, clock.monotonic());
            let pending = Pending {
                id,
                purpose: Purpose::New,
                stage: Stage::Account {
                    confirmed,
                    account: info.account,
                },
                until: clock.monotonic().saturating_add(DECISION_LIFETIME),
            };
            net.attach_gcloud_decision(&pending, Some(first))?;
            if let Some(keep) = params.keep
                && let Stage::Account { account, .. } = &pending.stage
                && keep.account.is(account)
            {
                let added = keep_account(&context, pending, keep).await?;
                return Ok(ConfirmLocationOutput::Added {
                    added: Box::new(added),
                });
            }
            let decision = Box::new(decision_view(&pending));
            net.hold_gcloud(pending);
            Ok(ConfirmLocationOutput::AccountShown { decision })
        })
    }
}

/// Whose the credentials of `gcloud` are, for the comparison of CON-101.
fn principal(account: &Account) -> CredentialPrincipal {
    CredentialPrincipal::Gcloud(match account {
        Account::Known(address) => Principal::Known(address.clone()),
        Account::Unknown => Principal::Unknown,
    })
}

/// The connection of `asked` as it is now, for giving it a location.
///
/// # Errors
///
/// The refusal of a connection that is gone; `connections.changed_meanwhile` when it leads
/// elsewhere, signs in otherwise, names another account or has a credential by now; and, as
/// unconfirmed, when it has another name, tag, read-only state or quota project than was shown.
fn still_as_asked(
    context: &Context,
    slot: &mut Slot,
    asked: &ConnectionRecord,
) -> Result<Held, Error> {
    let held = meant(context, slot, &asked.id)?;
    let now = &held.record;
    if now.method != asked.method
        || now.credential != asked.credential
        || now.principal != asked.principal
        || now.last_used != asked.last_used
        || LeadsTo::of_record(now) != LeadsTo::of_record(asked)
    {
        return Err(connection_changed());
    }
    if now.name != asked.name
        || now.environment != asked.environment
        || now.read_only != asked.read_only
        || now.user_project != asked.user_project
    {
        return Err(outdated(Vec::new()));
    }
    Ok(held)
}

/// The account that `gcloud` at `confirmed` named, for the connection of `asked`, which has no
/// location: shown for the user to confirm, or given at once when it is the very account that the
/// connection used on this device before (CON-101).
async fn account_to_give(
    context: &Context,
    id: RecordId,
    asked: Box<ConnectionRecord>,
    confirmed: ConfirmedLocation,
    account: Account,
) -> Result<ConfirmLocationOutput, Error> {
    let mut slot = open(context).await?;
    let held = still_as_asked(context, &mut slot, &asked)?;
    let new = principal(&account);
    // A token whose account is not known is never used for a connection whose account is (CON-021).
    if matches!(account, Account::Unknown)
        && matches!(
            old_principal(&held.record),
            CredentialPrincipal::Gcloud(Principal::Known(_))
        )
    {
        return Err(Error::new(Category::Auth, ACCOUNT_NOT_CONFIRMED));
    }
    if replaces(&held.record, &new, None).0.is_none() {
        let view = give(context, &mut slot, held, &confirmed, &account).await?;
        return Ok(ConfirmLocationOutput::LocationConfirmed {
            connections: vec![view.id],
        });
    }
    let gives = Gives {
        connection: shown(context, &held),
        compared: compared(&held.record, &new, None),
    };
    drop(slot);
    let clock = &context.ports().clock;
    let pending = Pending {
        id,
        purpose: Purpose::Give(asked),
        stage: Stage::Account { confirmed, account },
        until: clock.monotonic().saturating_add(DECISION_LIFETIME),
    };
    let decision = GcloudDecision {
        asks: GcloudAsks::GiveAccount,
        gives: Some(Box::new(gives)),
        ..decision_view(&pending)
    };
    context.local().net().hold_gcloud(pending);
    Ok(ConfirmLocationOutput::AccountShown {
        decision: Box::new(decision),
    })
}

/// Saves `confirmed` as the location of the connection `held`, a record of its own, with
/// `account` as its principal; all else of the connection stays. The store is held since `held`
/// was read and judged.
async fn give(
    context: &Context,
    slot: &mut Slot,
    held: Held,
    confirmed: &ConfirmedLocation,
    account: &Account,
) -> Result<ConnectionView, Error> {
    let credential_id = RecordId::new(&*context.local().random()?)?;
    let credential = CredentialRecord::GcloudLocation(record_of(credential_id.clone(), confirmed));
    let mut record = held.record;
    record.credential = Some(credential_id.clone());
    record.principal = match account {
        Account::Known(address) => Some(address.clone()),
        Account::Unknown => None,
    };
    record.principal_label = None;
    // A new credential, not used yet (SEC-009).
    record.last_used = None;
    let id = record.id.clone();
    let (store, keeper, book) = slot.connections()?;
    keeper
        .save(
            store,
            &id,
            record.clone(),
            Some((credential_id, credential.duplicate())),
        )
        .await?;
    let holding = context.local().net().replace(&record, Some(&credential));
    let held = Held {
        record,
        holding,
        project_gone: held.project_gone,
        last_test: None,
        last_used: None,
    };
    let view = shown(context, &held);
    book.entries.insert(id.clone(), held);
    context.local().changed(|changes| {
        changes.connections.changed.insert(id.as_str().to_owned());
    });
    Ok(view)
}

/// Replaces the location record `credential` with `confirmed`, and gives every connection that
/// names it a source that runs the new one (SEC-126).
async fn confirmed_again(
    context: &Context,
    credential: &RecordId,
    confirmed: &ConfirmedLocation,
) -> Result<ConfirmLocationOutput, Error> {
    let net = context.local().net();
    let mut slot = open(context).await?;
    let (store, keeper, book) = slot.connections()?;
    if !matches!(
        keeper.credential(store, credential).await?,
        Some(CredentialRecord::GcloudLocation(_))
    ) {
        return Err(Error::new(
            Category::NotFound,
            crate::connections::view::UNKNOWN,
        ));
    }
    let record = CredentialRecord::GcloudLocation(record_of(credential.clone(), confirmed));
    // A location is no secret and releases no token: the proof of the write is not needed.
    let _written = keeper.keep_credential(store, record.duplicate()).await?;
    let users = book.users_of(credential);
    for user in &users {
        if let Some(held) = book.entries.get_mut(user) {
            held.holding = net.attach(&held.record, Some(&record));
        }
    }
    drop(slot);
    let connections: Vec<String> = users.iter().map(|id| id.as_str().to_owned()).collect();
    context.local().changed(|changes| {
        changes
            .connections
            .changed
            .extend(connections.iter().cloned());
    });
    Ok(ConfirmLocationOutput::LocationConfirmed { connections })
}

/// Keeps the account of `pending` as a new connection with `keep`'s settings (CON-003,
/// CON-020): the location is remembered on this device as the connection's credential, the
/// connection tested (CON-002) and saved. A decision whose connection was not saved keeps
/// waiting, so that the user can choose a tag or another project.
async fn keep_account(
    context: &Context,
    pending: Pending,
    keep: KeepParams,
) -> Result<AddOutput, Error> {
    let net = context.local().net();
    let output = save_account(context, &pending, keep).await;
    if matches!(
        output,
        Ok(AddOutput {
            connection: Some(_),
            ..
        })
    ) {
        net.end_gcloud(&pending);
    } else {
        net.put_back_gcloud(pending);
    }
    output
}

async fn save_account(
    context: &Context,
    pending: &Pending,
    keep: KeepParams,
) -> Result<AddOutput, Error> {
    let Stage::Account { confirmed, account } = &pending.stage else {
        return Err(Error::new(Category::InvalidInput, ANSWER_INVALID));
    };
    let net = context.local().net();
    if let Some(tag) = keep.environment {
        real_project_tag(tag)?;
    }
    ProjectId::parse(&keep.project_id)?;
    let name = name_of(keep.name, &keep.project_id)?;
    let credential_id = RecordId::new(&*context.local().random()?)?;
    let credential = CredentialRecord::GcloudLocation(record_of(credential_id.clone(), confirmed));
    let principal = match account {
        Account::Known(address) => Some(address.clone()),
        Account::Unknown => None,
    };
    let record = new_record(
        context,
        name,
        keep.project_id,
        Method::Gcloud,
        principal,
        Some(credential_id.clone()),
        keep.read_only,
    )?;
    let holding = net.attach(&record, Some(&credential));
    if !usable(holding) {
        net.detach(&record.id);
        return Err(Error::new(Category::InvalidInput, NOT_READY));
    }
    let mut notices = vec![Notice::TokenInMemoryOnly];
    if keep.read_only {
        notices.push(Notice::ReadOnlyByEngineAlone);
    }
    let settings = Settings {
        environment: keep.environment,
        key: None,
    };
    test_and_save(
        context,
        record,
        Some((credential_id, credential)),
        holding,
        &settings,
        notices,
    )
    .await
}

// ----- connections.answer_gcloud ---------------------------------------------------------------

/// An answer to the account shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GcloudAnswer {
    /// Keep it, as a connection to `project_id` with the tag chosen; or give it to the saved
    /// connection that the decision names, whose settings all stay, so none is given here.
    Keep,
    /// Do not: nothing is saved.
    Decline,
}

/// `connections.answer_gcloud`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerGcloudParams {
    /// The decision.
    pub decision: String,
    /// The answer.
    pub answer: GcloudAnswer,
    /// For `keep`: the project, listed (`projects.list` with the decision, CON-024) or typed
    /// (CON-102).
    #[serde(default)]
    pub project_id: Option<String>,
    /// The connection's name; the project ID when not given.
    #[serde(default)]
    pub name: Option<String>,
    /// The environment tag. Without it nothing is tested and nothing is saved (CON-003).
    #[serde(default)]
    pub environment: Option<Tag>,
    /// Whether the connection is read-only (SEC-050).
    #[serde(default)]
    pub read_only: bool,
}

/// What `connections.answer_gcloud` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AnswerGcloudOutput {
    /// The connection was tested, and saved if a tag was chosen; when it was not saved, the
    /// decision keeps waiting.
    Added {
        /// What adding gave.
        added: Box<AddOutput>,
    },
    /// The saved connection has the location and the account from now on (CON-101).
    Given {
        /// The connection.
        connection: Box<ConnectionView>,
    },
    /// Nothing was saved.
    Declined,
}

/// `connections.answer_gcloud` (CON-002, CON-003, CON-020, CON-021, CON-101): keeps the account
/// shown as a connection, gives it to the saved connection that needs one, or declines it.
#[derive(Clone, Copy, Debug, Default)]
pub struct AnswerGcloud;

impl Command for AnswerGcloud {
    type Params = AnswerGcloudParams;
    type Output = AnswerGcloudOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.answer_gcloud"),
        title: key!("Keep the Google Cloud CLI's account"),
        summary: key!(
            "Keeps the account the Google Cloud CLI signed in with as a connection, or declines it."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    /// An account given to a saved connection needs the connection's name, as any credential that
    /// takes the place of another principal's or of one that is not known (CON-101).
    fn confirmation<'a>(
        &'a self,
        params: &'a AnswerGcloudParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            if params.answer != GcloudAnswer::Keep {
                return Ok(None);
            }
            let id = parse_id(&params.decision)?;
            let now = context.ports().clock.monotonic();
            let pending = context.local().net().gcloud.peek(&id, now);
            // The run refuses an answer to a decision that does not wait.
            let Ok(Pending {
                purpose: Purpose::Give(asked),
                stage: Stage::Account { account, .. },
                ..
            }) = pending
            else {
                return Ok(None);
            };
            let mut slot = open(context).await?;
            let held = still_as_asked(context, &mut slot, &asked)?;
            drop(slot);
            let (wanted, changes) = replaces(&held.record, &principal(&account), None);
            context.judged_on(changes);
            Ok(wanted)
        })
    }

    fn run<'a>(
        &'a self,
        params: AnswerGcloudParams,
        context: Context,
    ) -> BoxFuture<'a, Result<AnswerGcloudOutput, Error>> {
        Box::pin(async move {
            let net = context.local().net();
            net.gcloud_ports()?;
            let id = parse_id(&params.decision)?;
            let pending = net.take_gcloud(&id, context.ports().clock.monotonic())?;
            let Stage::Account { account, .. } = &pending.stage else {
                net.put_back_gcloud(pending);
                return Err(Error::new(Category::InvalidInput, ANSWER_INVALID));
            };
            if params.answer == GcloudAnswer::Keep && matches!(pending.purpose, Purpose::Give(_)) {
                return give_account(&context, pending, &params).await;
            }
            match params.answer {
                GcloudAnswer::Decline => {
                    net.end_gcloud(&pending);
                    Ok(AnswerGcloudOutput::Declined)
                }
                GcloudAnswer::Keep => {
                    let Some(project_id) = params.project_id else {
                        net.put_back_gcloud(pending);
                        return Err(Error::new(Category::InvalidInput, SETTING_INVALID));
                    };
                    let account = match account {
                        Account::Known(address) => ExpectedAccount::Address(address.clone()),
                        Account::Unknown => ExpectedAccount::Unknown,
                    };
                    let keep = KeepParams {
                        account,
                        project_id,
                        name: params.name,
                        environment: params.environment,
                        read_only: params.read_only,
                    };
                    let added = keep_account(&context, pending, keep).await?;
                    Ok(AnswerGcloudOutput::Added {
                        added: Box::new(added),
                    })
                }
            }
        })
    }
}

/// Gives the account of `pending` to the saved connection it was shown for. An answer that is
/// refused as unconfirmed leaves the decision waiting; one about a connection that is gone or
/// changed ends it.
async fn give_account(
    context: &Context,
    pending: Pending,
    params: &AnswerGcloudParams,
) -> Result<AnswerGcloudOutput, Error> {
    let net = context.local().net();
    let (Purpose::Give(asked), Stage::Account { confirmed, account }) =
        (&pending.purpose, &pending.stage)
    else {
        return Err(Error::new(Category::InvalidInput, ANSWER_INVALID));
    };
    let settings = params.project_id.is_some()
        || params.name.is_some()
        || params.environment.is_some()
        || params.read_only;
    if settings {
        net.put_back_gcloud(pending);
        return Err(Error::new(Category::InvalidInput, SETTING_INVALID));
    }
    let mut slot = open(context).await?;
    let held =
        still_as_asked(context, &mut slot, asked).inspect_err(|_| net.end_gcloud(&pending))?;
    let given = match judged(context, &held.record, &principal(account), None) {
        Ok(()) => give(context, &mut slot, held, confirmed, account).await,
        Err(refused) => Err(refused),
    };
    drop(slot);
    match given {
        Ok(connection) => {
            net.end_gcloud(&pending);
            Ok(AnswerGcloudOutput::Given {
                connection: Box::new(connection),
            })
        }
        Err(error) => {
            net.put_back_gcloud(pending);
            Err(error)
        }
    }
}

// ----- connections.confirm_principal -----------------------------------------------------------

/// `connections.confirm_principal`: `{"connection": "<ID>", "address": "<address>"}`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfirmPrincipalParams {
    /// A `gcloud` connection whose principal is unknown.
    pub connection: String,
    /// The address it offers, as shown (`gcloud.offered_principal` of `connections.list`).
    pub address: String,
}

/// What `connections.confirm_principal` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ConfirmPrincipalOutput {
    /// The connection, with its principal.
    pub connection: ConnectionView,
}

/// `connections.confirm_principal` (CON-021, CON-101): the user confirms, as the principal of a
/// `gcloud` connection created while its account was unknown, the first address a later
/// token-information answer named. From then on a token of another account, or of an account
/// not known, is not used.
#[derive(Clone, Copy, Debug, Default)]
pub struct ConfirmPrincipal;

impl Command for ConfirmPrincipal {
    type Params = ConfirmPrincipalParams;
    type Output = ConfirmPrincipalOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.confirm_principal"),
        title: key!("Confirm the account of a connection"),
        summary: key!(
            "Confirms the account a Google Cloud CLI connection's tokens belong to as its \
             principal."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        // It changes what protects the user: which account a connection's tokens must name.
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &ConfirmPrincipalParams) -> Option<&str> {
        Some(params.connection.as_str())
    }

    fn run<'a>(
        &'a self,
        params: ConfirmPrincipalParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ConfirmPrincipalOutput, Error>> {
        Box::pin(async move {
            let net = context.local().net();
            let id = parse_id(&params.connection)?;
            let mut slot = open(&context).await?;
            let held = meant(&context, &mut slot, &id)?;
            if held.record.method != Method::Gcloud {
                return Err(Error::new(Category::InvalidInput, WRONG_KIND));
            }
            let not_offered = || Error::new(Category::InvalidInput, NO_PRINCIPAL_OFFERED);
            if held.record.principal.is_some() {
                return Err(not_offered());
            }
            let source = net.gcloud_source_of(&id).ok_or_else(not_offered)?;
            let offered = source
                .offered_principal()
                .filter(|offered| {
                    *offered == params.address || Shown::of(offered).details == params.address
                })
                .ok_or_else(not_offered)?;
            let mut record = held.record.clone();
            record.principal = Some(offered.clone());
            let (store, keeper, book) = slot.connections()?;
            keeper.save(store, &id, record.clone(), None).await?;
            source.confirm_principal(offered);
            let view = match book.entries.get_mut(&id) {
                Some(entry) => {
                    entry.record = record;
                    shown(&context, entry)
                }
                None => {
                    return Err(Error::new(
                        Category::NotFound,
                        crate::connections::view::UNKNOWN,
                    ));
                }
            };
            drop(slot);
            context.local().changed(|changes| {
                changes.connections.changed.insert(id.as_str().to_owned());
            });
            Ok(ConfirmPrincipalOutput { connection: view })
        })
    }
}

// ----- connections.switch_principal ------------------------------------------------------------

/// `connections.switch_principal`: `{"connection": "<ID>"}` to see both accounts, then
/// `{"connection": "<ID>", "address": "<account now>", "replaces": "<principal>"}` to switch.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SwitchPrincipalParams {
    /// A `gcloud` connection whose principal is known.
    pub connection: String,
    /// The account the connection's token names now, as shown (`account` of the first answer, or
    /// `gcloud.mismatch.account` of `connections.list`). Given with `replaces`, the switch is
    /// made; without both, nothing is saved.
    #[serde(default)]
    pub address: Option<String>,
    /// The connection's principal, as shown (`principal` of the first answer): the account the
    /// user saw being replaced.
    #[serde(default)]
    pub replaces: Option<String>,
}

/// What `connections.switch_principal` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SwitchPrincipalOutput {
    /// Nothing was saved: the two accounts, for the user to confirm the switch by naming both.
    ConfirmNeeded {
        /// The connection's principal, cleaned.
        principal: Shown,
        /// The account its token names now, cleaned.
        account: Shown,
    },
    /// The connection's principal is now the account its token names; its token source starts
    /// again with an empty cache (CON-101).
    Switched {
        /// The principal it replaced, cleaned.
        replaced: Shown,
        /// The connection, with its new principal.
        connection: Box<ConnectionView>,
    },
}

/// Whether `given`, as the user typed or copied it, names `address`: as it is, or as shown.
fn names(given: Option<&str>, address: &str) -> bool {
    given.is_some_and(|given| given == address || Shown::of(address).details == given)
}

/// `connections.switch_principal` (CON-021, CON-101): the user accepts, as the principal of a
/// `gcloud` connection, the account its token now names when that differs from the principal
/// confirmed before. A separate command rather than a parameter of
/// `connections.confirm_principal`, which only ever sets a principal that was unknown: this one
/// replaces an account the user confirmed, so it first answers with both accounts and saves
/// nothing, and switches only when the next call names both. When this run has not learned the
/// token's account yet (a new CLI run), it runs the confirmed location once and asks token
/// information once to learn it, as a renewal does.
#[derive(Clone, Copy, Debug, Default)]
pub struct SwitchPrincipal;

impl Command for SwitchPrincipal {
    type Params = SwitchPrincipalParams;
    type Output = SwitchPrincipalOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.switch_principal"),
        title: key!("Switch the account of a connection"),
        summary: key!(
            "Makes the account a Google Cloud CLI connection's token now names its principal, in \
             place of the one confirmed before."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        // It changes what protects the user: which account a connection's tokens must name.
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &SwitchPrincipalParams) -> Option<&str> {
        Some(params.connection.as_str())
    }

    fn run<'a>(
        &'a self,
        params: SwitchPrincipalParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SwitchPrincipalOutput, Error>> {
        Box::pin(async move {
            let net = context.local().net();
            let id = parse_id(&params.connection)?;
            let held = {
                let mut slot = open(&context).await?;
                meant(&context, &mut slot, &id)?
            };
            if held.record.method != Method::Gcloud {
                return Err(Error::new(Category::InvalidInput, WRONG_KIND));
            }
            let not_offered = || Error::new(Category::InvalidInput, NO_SWITCH_OFFERED);
            let Some(principal) = held.record.principal.clone() else {
                // An unknown principal is confirmed with `connections.confirm_principal`.
                return Err(not_offered());
            };
            let source = net.gcloud_source_of(&id).ok_or_else(not_offered)?;
            if source.mismatch().is_none() {
                // Not learned in this run: one renewal says whose token it is. Its failure, a
                // mismatch included, is what is looked at next, not an error of this command.
                let _ = net.driver.renewal_requested(&id, ScopeSet::NONE);
                let _ = net
                    .driver
                    .with_token(&id, ScopeSet::NONE, |_, _, _| ())
                    .await;
            }
            let account = source
                .mismatch()
                .filter(|(held_principal, _)| *held_principal == principal)
                .map(|(_, account)| account)
                .ok_or_else(not_offered)?;
            if params.address.is_none() && params.replaces.is_none() {
                return Ok(SwitchPrincipalOutput::ConfirmNeeded {
                    principal: Shown::of(&principal),
                    account: Shown::of(&account),
                });
            }
            if !names(params.address.as_deref(), &account)
                || !names(params.replaces.as_deref(), &principal)
            {
                return Err(not_offered());
            }
            let mut slot = open(&context).await?;
            let (store, keeper, book) = slot.connections()?;
            let Some(entry) = book.entries.get_mut(&id) else {
                return Err(Error::new(
                    Category::NotFound,
                    crate::connections::view::UNKNOWN,
                ));
            };
            if !context.given().fits(&entry.record) {
                return Err(connection_changed());
            }
            as_shown(&context, &entry.record)?;
            if entry.record.principal.as_deref() != Some(principal.as_str()) {
                // Changed by another command while the token was asked for.
                return Err(not_offered());
            }
            let mut record = entry.record.clone();
            record.principal = Some(account);
            keeper.save(store, &id, record.clone(), None).await?;
            let credential = match &record.credential {
                Some(credential) => keeper.credential(store, credential).await?,
                None => None,
            };
            // A new source, which expects the new principal, with an empty cache (CON-101).
            entry.holding = net.attach(&record, credential.as_ref());
            entry.record = record;
            entry.last_test = None;
            let view = shown(&context, entry);
            drop(slot);
            context.local().changed(|changes| {
                changes.connections.changed.insert(id.as_str().to_owned());
            });
            Ok(SwitchPrincipalOutput::Switched {
                replaced: Shown::of(&principal),
                connection: Box::new(view),
            })
        })
    }
}
