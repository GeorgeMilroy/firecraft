//! `connections.set_credential`, `connections.update`, `connections.duplicate` and
//! `connections.arrange` (CON-028, CON-054, CON-060 to CON-062, CON-101, CON-112, SEC-050,
//! SEC-054, LOC-041).

use firecraft_auth::import_key_file;
use firecraft_auth::key_file::read_key_file;
use firecraft_auth::pasted::{
    CredentialPrincipal, ReplacementConfirmation, read_pasted_token, replacement_confirmation,
};
use firecraft_auth::token_info::Principal as AccountPrincipal;
use firecraft_clients::ProjectId;
use firecraft_i18n::key;
use firecraft_model::firestore::check_database_id;
use firecraft_model::{Category, Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::keeping::Saved;
use firecraft_store::records::{
    ConnectionRecord, CredentialRecord, Method, RecordId, ServiceAccountKeyRecord, UserProject,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::add::attach_shared;
use super::remove::{OldKey, old_key};
use super::{account, meant, open, real_project_tag, shown};
use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::connections::Held;
use crate::connections::texts::typed;
use crate::connections::view::{
    ARRANGEMENT_INCOMPLETE, ConnectionView, MethodName, PROJECT_NOT_REACHED, QuotaProject,
    SETTING_INVALID, Shown, Tag, TestReport, WRONG_KIND, parse_id, setting_refused,
};
use crate::dispatch::outdated;
use crate::given::StatedChange;
use crate::secret::SecretText;
use crate::spec::{CommandMeta, StoreNeed};

fn invalid() -> Error {
    Error::new(Category::InvalidInput, SETTING_INVALID)
}

fn wrong_kind() -> Error {
    Error::new(Category::InvalidInput, WRONG_KIND)
}

/// Records that the connection `id` changed.
fn changed(context: &Context, id: &RecordId) {
    context.local().changed(|changes| {
        changes.connections.changed.insert(id.as_str().to_owned());
    });
}

// ----- connections.set_credential --------------------------------------------------------------

/// `connections.set_credential`: exactly one of `key`, `token` and `account`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCredentialParams {
    /// The connection.
    pub connection: String,
    /// A service account key file's text, to replace the credential (CON-101) or supply a
    /// missing one (LOC-041).
    #[serde(default)]
    pub key: Option<SecretText>,
    /// An access token: the next token of a pasted-token connection (CON-028), or a pasted token
    /// in place of its credential.
    #[serde(default)]
    pub token: Option<SecretText>,
    /// A signed-in Google account, by its credential's ID, for a Google sign-in connection that
    /// has none any more (LOC-041, CON-106). It is tested with the connection's project first, and
    /// not kept when it cannot reach it.
    #[serde(default)]
    pub account: Option<String>,
}

/// Why a connection was not given the Google account, with which the test reached no service of its
/// project (CON-101).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotGiven {
    /// Google does not know the project for the account.
    ProjectUnknown,
    /// The account has granted none of the services.
    NotGranted,
    /// Google refused; the test says for each service what is missing (CON-103).
    Refused,
    /// The account's sign-in can no longer be used, such as when its grant has ended: the user signs
    /// in with it again (CON-130).
    SignInEnded,
    /// Google refused the account's OAuth client, or the client is no longer kept: the user supplies
    /// it again (CON-133).
    ClientRefused,
    /// There was no usable answer.
    Failed,
}

impl NotGiven {
    /// The same as an error, for a caller that tells a refusal by one, as the CLI does: the code
    /// [`PROJECT_NOT_REACHED`] with the fact `reason`.
    #[must_use]
    pub fn to_error(self) -> Error {
        let (category, reason) = match self {
            Self::ProjectUnknown => (Category::NotFound, text!("project_unknown")),
            Self::NotGranted => (Category::Permission, text!("not_granted")),
            Self::Refused => (Category::Permission, text!("refused")),
            Self::SignInEnded => (Category::Auth, text!("sign_in_ended")),
            Self::ClientRefused => (Category::Auth, text!("client_refused")),
            Self::Failed => (Category::Network, text!("failed")),
        };
        Error::new(category, PROJECT_NOT_REACHED).with_fact(text!("reason"), reason)
    }
}

/// What `connections.set_credential` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SetCredentialOutput {
    /// The connection, with its new credential.
    pub connection: ConnectionView,
    /// The credential it no longer uses would have been deleted, but is kept: some saved
    /// connections cannot be read, and one of them may use it (LOC-015).
    pub kept_for_unreadable: bool,
    /// What became of the service account key it used before, if it used one (SEC-076).
    pub old_key: Option<OldKey>,
    /// Why the connection was not given the Google account: it is as it was, and `test` says what
    /// each service answered. `None` when it has the new credential.
    pub not_given: Option<NotGiven>,
    /// For a Google account, what its test with the connection's project found per service, also
    /// when it was not given (CON-103).
    pub test: Option<TestReport>,
}

/// `connections.set_credential` (CON-028, CON-101, CON-054, LOC-041): supplies a missing
/// credential, the next pasted token, or a replacement, keeping the connection's settings. When
/// the principals differ, or one of them is not known, the caller must confirm with the
/// connection's name; the refusal's fact `principals` says which case it is, and the interface
/// names the principals it holds (an error holds no address).
#[derive(Clone, Copy, Debug, Default)]
pub struct SetCredential;

/// The principal that the connection of `record` names though it never used a credential on this
/// device: for an imported one that is what its file says, which anyone can have written (SEC-065).
fn claimed(record: &ConnectionRecord) -> Option<&String> {
    let never_used = record.credential.is_none() && record.last_used.is_none();
    let principal = record.principal.as_ref();
    principal.filter(|_| never_used && record.method != Method::PastedToken)
}

/// What the connection's credential is, for the comparison of CON-101. One that is only claimed is
/// not known.
pub(crate) fn old_principal(record: &ConnectionRecord) -> CredentialPrincipal {
    if claimed(record).is_some() {
        return CredentialPrincipal::Gcloud(AccountPrincipal::Unknown);
    }
    match (record.method, &record.principal) {
        (Method::ServiceAccountKey, Some(address)) => {
            CredentialPrincipal::ServiceAccount(address.clone())
        }
        (Method::PastedToken, _) => CredentialPrincipal::Pasted {
            label: record.principal_label.clone(),
        },
        (_, Some(address)) => CredentialPrincipal::Gcloud(AccountPrincipal::Known(address.clone())),
        (_, None) => CredentialPrincipal::Gcloud(AccountPrincipal::Unknown),
    }
}

/// The confirmation of a credential of `new` in place of the one `record` has: the connection's
/// name, when the principals differ or one of them is not known (CON-101). With it, the change
/// it is about, which holds every fact the question shows.
pub(crate) fn replaces(
    record: &ConnectionRecord,
    new: &CredentialPrincipal,
    old_key: Option<OldKey>,
) -> (Option<Confirmation>, Vec<StatedChange>) {
    let asked = replacement_confirmation(&old_principal(record), new);
    if !asked.asks() {
        return (None, Vec::new());
    }
    let wanted = Confirmation {
        text: ConfirmText::ConnectionName(record.name.clone()),
        facts: vec![(text!("principals"), principals_fact(&asked).into())],
    };
    (
        Some(wanted),
        vec![StatedChange::credential(&compared(record, new, old_key))],
    )
}

/// Refuses the replacement of the credential of `record` by one of `new`, unless what was
/// confirmed is what is there now. A text confirms only what it was judged on: when any fact of
/// the question changed since, it is asked again.
pub(crate) fn judged(
    context: &Context,
    record: &ConnectionRecord,
    new: &CredentialPrincipal,
    old_key: Option<OldKey>,
) -> Result<(), Error> {
    let (wanted, changes) = replaces(record, new, old_key);
    if wanted.is_some() && !context.judged_the_same(&changes) {
        return Err(outdated(wanted.into_iter().collect()));
    }
    context.still_confirmed(wanted.into_iter().collect(), &changes)
}

/// The connection's credential beside a new one, as the user is shown them (CON-101).
pub(crate) fn compared(
    record: &ConnectionRecord,
    new: &CredentialPrincipal,
    old_key: Option<OldKey>,
) -> CheckCredentialOutput {
    let old = old_principal(record);
    let asked = replacement_confirmation(&old, new);
    CheckCredentialOutput {
        old_method: record.method.into(),
        old: PrincipalShown::of(&old),
        claimed: claimed(record).map(|address| Shown::of(address)),
        new: PrincipalShown::of(new),
        principals: principals_of(&asked),
        asks_confirmation: asked.asks(),
        old_key,
    }
}

const fn principals_fact(asked: &ReplacementConfirmation) -> firecraft_model::StaticText {
    match asked {
        ReplacementConfirmation::NotNeeded => text!("same"),
        ReplacementConfirmation::BothNamed { .. } => text!("both_known_differ"),
        ReplacementConfirmation::OldNamedNewUnknown { .. } => text!("new_unknown"),
        ReplacementConfirmation::NewNamedOldUnknown { .. } => text!("old_unknown"),
        ReplacementConfirmation::NeitherKnown => text!("neither_known"),
    }
}

impl Command for SetCredential {
    type Params = SetCredentialParams;
    type Output = SetCredentialOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.set_credential"),
        title: key!("Set a connection's credential"),
        summary: key!(
            "Supplies a missing credential, the next pasted token, or a replacement, keeping the \
             connection's settings."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        // Asked only when the principals differ or one is unknown (CON-101).
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &SetCredentialParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a SetCredentialParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(context).await?;
            let held = meant(context, &mut slot, &id)?;
            let key = old_key(&mut slot, &id).await?;
            let new = match (&params.key, &params.token, &params.account) {
                (Some(key), None, None) => match read_key_file(&key.duplicate()) {
                    Ok(contents) => CredentialPrincipal::ServiceAccount(contents.client_email),
                    // The run refuses the file, naming the problem.
                    Err(_) => return Ok(None),
                },
                (None, Some(_), None) => CredentialPrincipal::Pasted { label: None },
                (None, None, Some(account)) => {
                    let account = parse_id(account)?;
                    account::needs_one(&held)?;
                    account::principal(&account::sign_in(context, &mut slot, &account).await?)
                }
                _ => return Ok(None),
            };
            drop(slot);
            let (wanted, changes) = replaces(&held.record, &new, key);
            context.judged_on(changes);
            Ok(wanted)
        })
    }

    fn run<'a>(
        &'a self,
        params: SetCredentialParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SetCredentialOutput, Error>> {
        Box::pin(async move {
            let mut params = params;
            let id = parse_id(&params.connection)?;
            if let Some(account) = &params.account {
                if params.key.is_some() || params.token.is_some() {
                    return Err(invalid());
                }
                return account::give(&context, &id, &parse_id(account)?).await;
            }
            let net = context.local().net();
            let network = super::network(net)?;
            let held = {
                let mut slot = open(&context).await?;
                meant(&context, &mut slot, &id)?
            };
            if held.record.method == Method::Emulator {
                return Err(wrong_kind());
            }
            let (new, credential, pasted) = match (params.key.as_mut(), params.token.as_mut()) {
                (Some(key), None) => {
                    let key = import_key_file(key.take(), &*network.signer).await?;
                    let random = context.local().random()?;
                    let credential_id = RecordId::new(&*random)?;
                    let new = CredentialPrincipal::ServiceAccount(key.client_email().to_owned());
                    let credential = ServiceAccountKeyRecord::of(&key);
                    (new, Some((credential_id, credential)), None)
                }
                (None, Some(token)) => {
                    let token = token.take();
                    // Checked before anything is written; the copy is erased at once.
                    read_pasted_token(token.duplicate()).map_err(|refusal| refusal.to_error())?;
                    (
                        CredentialPrincipal::Pasted { label: None },
                        None,
                        Some(token),
                    )
                }
                _ => return Err(invalid()),
            };
            // The store was let go while the key was imported: the connection as it is now is what
            // the confirmation is judged by and what is written over, so that a read-only state or
            // a tag set meanwhile stays (SEC-131).
            let mut slot = open(&context).await?;
            let old = old_key(&mut slot, &id).await;
            let still = meant(&context, &mut slot, &id).and_then(|held| {
                let key = old?;
                judged(&context, &held.record, &new, key)?;
                Ok((held, key))
            });
            let (held, old_key) = match still {
                Ok(judged) => judged,
                Err(refused) => {
                    if let Some((_, key)) = &credential {
                        network.signer.release(&key.signing_key());
                    }
                    return Err(refused);
                }
            };
            let mut record = held.record.clone();
            let credential = credential.map(|(credential_id, key)| {
                record.method = Method::ServiceAccountKey;
                // A new credential, not used yet (SEC-009).
                record.last_used = None;
                record.principal = Some(key.client_email.clone());
                record.principal_label = None;
                record.credential = Some(credential_id.clone());
                (credential_id, CredentialRecord::ServiceAccountKey(key))
            });
            if pasted.is_some() && record.method != Method::PastedToken {
                record.method = Method::PastedToken;
                record.last_used = None;
                record.principal = None;
                record.credential = None;
                record.user_project = UserProject::ConnectionProject;
            }
            let (store, keeper, book) = slot.connections()?;
            // The next token of a pasted-token connection changes nothing stored (CON-028).
            let mut kept_for_unreadable = false;
            if record != held.record {
                // One batch: the new credential, and the old key when nothing else uses it
                // (CON-054, CON-101).
                let credential_for_save = credential
                    .as_ref()
                    .map(|(credential_id, record)| (credential_id.clone(), record.duplicate()));
                let saved = keeper
                    .save(store, &id, record.clone(), credential_for_save)
                    .await?;
                kept_for_unreadable = saved == Saved::OldKeptForUnreadable;
            }
            // The next token of a pasted-token connection is not a replacement (CON-101): its
            // last test stays. Any other credential is a new one, not yet tested (UX-361).
            let next_token = pasted.is_some() && held.record.method == Method::PastedToken;
            // A new source starts with an empty cache: no token of the old credential is used
            // again (CON-101).
            let holding = if next_token {
                held.holding
            } else {
                net.replace(&record, credential.as_ref().map(|(_, record)| record))
            };
            let holding = match pasted {
                Some(token) => {
                    net.driver.supply_pasted(&id, token)?;
                    // A token given here is a new one, whoever held the last (CON-109).
                    crate::connections::Holding::Pasted {
                        token: Some(net.pasted()),
                    }
                }
                None => holding,
            };
            let held = Held {
                record,
                holding,
                project_gone: held.project_gone,
                last_test: if next_token { held.last_test } else { None },
                last_used: if next_token { held.last_used } else { None },
            };
            let view = shown(&context, &held);
            book.entries.insert(id.clone(), held);
            drop(slot);
            changed(&context, &id);
            Ok(SetCredentialOutput {
                connection: view,
                kept_for_unreadable,
                old_key,
                not_given: None,
                test: None,
            })
        })
    }
}

// ----- connections.check_credential ------------------------------------------------------------

/// `connections.check_credential`: the parameters of `connections.set_credential`, exactly one of
/// `key`, `token` and `account`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckCredentialParams {
    /// The connection whose credential would be replaced.
    pub connection: String,
    /// A service account key file's text.
    #[serde(default)]
    pub key: Option<SecretText>,
    /// An access token.
    #[serde(default)]
    pub token: Option<SecretText>,
    /// A signed-in Google account, by its credential's ID.
    #[serde(default)]
    pub account: Option<String>,
}

/// A credential's principal as the comparison of CON-101 reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PrincipalShown {
    /// The account's address, cleaned (SEC-128); `None` when it is not known: a pasted token, or
    /// a `gcloud` sign-in whose account was never confirmed (CON-021, CON-029).
    pub address: Option<Shown>,
    /// For a pasted token, the label the user typed, cleaned; `None` otherwise.
    pub label: Option<Shown>,
}

impl PrincipalShown {
    fn of(principal: &CredentialPrincipal) -> Self {
        match principal {
            CredentialPrincipal::ServiceAccount(address)
            | CredentialPrincipal::Gcloud(AccountPrincipal::Known(address)) => Self {
                address: Some(Shown::of(address)),
                label: None,
            },
            CredentialPrincipal::Gcloud(AccountPrincipal::Unknown) => Self {
                address: None,
                label: None,
            },
            CredentialPrincipal::Pasted { label } => Self {
                address: None,
                label: label.as_deref().map(Shown::of),
            },
        }
    }
}

/// How the two principals compare (CON-101): the fact `principals` of the refusal
/// `connections.set_credential` gives without its confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Principals {
    /// The same principal, or the next token of a pasted-token connection: nothing is asked.
    Same,
    /// Both are known and differ.
    BothKnownDiffer,
    /// The old one is known, the new one is not.
    NewUnknown,
    /// The new one is known, the old one is not.
    OldUnknown,
    /// Neither is known.
    NeitherKnown,
}

/// What `connections.check_credential` found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CheckCredentialOutput {
    /// How the connection signs in now.
    pub old_method: MethodName,
    /// The principal of the connection's credential now.
    pub old: PrincipalShown,
    /// The address that the connection names though it never used a credential on this device,
    /// cleaned: for an imported connection only what its file says, so that `old` is not known.
    pub claimed: Option<Shown>,
    /// The principal of the credential given.
    pub new: PrincipalShown,
    /// How they compare.
    pub principals: Principals,
    /// Whether `connections.set_credential` with this credential asks for the connection's name
    /// as its confirmation (CON-101).
    pub asks_confirmation: bool,
    /// What becomes of the service account key it uses now (SEC-076).
    pub old_key: Option<OldKey>,
}

/// `connections.check_credential` (CON-101): reads a credential that would replace a
/// connection's, and says whose it is beside whose the connection's is now, before anything is
/// replaced. It saves nothing, sends nothing, and gives the key to no signer: the key file is
/// read for its address alone, and a token only checked to be one.
#[derive(Clone, Copy, Debug, Default)]
pub struct CheckCredential;

impl Command for CheckCredential {
    type Params = CheckCredentialParams;
    type Output = CheckCredentialOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.check_credential"),
        title: key!("Check a new credential"),
        summary: key!(
            "Says whose a credential is beside whose the connection's credential is now, without \
             replacing or saving anything."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn connection(params: &CheckCredentialParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn run<'a>(
        &'a self,
        params: CheckCredentialParams,
        context: Context,
    ) -> BoxFuture<'a, Result<CheckCredentialOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(&context).await?;
            let held = meant(&context, &mut slot, &id)?;
            let key = old_key(&mut slot, &id).await?;
            if held.record.method == Method::Emulator {
                return Err(wrong_kind());
            }
            let new = match (&params.key, &params.token, &params.account) {
                (Some(key), None, None) => {
                    // Read for its address only: the signer never sees it.
                    let contents =
                        read_key_file(&key.duplicate()).map_err(|refusal| refusal.to_error())?;
                    CredentialPrincipal::ServiceAccount(contents.client_email)
                }
                (None, Some(token), None) => {
                    read_pasted_token(token.duplicate()).map_err(|refusal| refusal.to_error())?;
                    CredentialPrincipal::Pasted { label: None }
                }
                (None, None, Some(account)) => {
                    let account = parse_id(account)?;
                    account::needs_one(&held)?;
                    account::principal(&account::sign_in(&context, &mut slot, &account).await?)
                }
                _ => return Err(invalid()),
            };
            drop(slot);
            Ok(compared(&held.record, &new, key))
        })
    }
}

const fn principals_of(asked: &ReplacementConfirmation) -> Principals {
    match asked {
        ReplacementConfirmation::NotNeeded => Principals::Same,
        ReplacementConfirmation::BothNamed { .. } => Principals::BothKnownDiffer,
        ReplacementConfirmation::OldNamedNewUnknown { .. } => Principals::NewUnknown,
        ReplacementConfirmation::NewNamedOldUnknown { .. } => Principals::OldUnknown,
        ReplacementConfirmation::NeitherKnown => Principals::NeitherKnown,
    }
}

// ----- connections.update ----------------------------------------------------------------------

/// `connections.update`: the settings to change; the others stay. The project and the hosts are
/// fixed (SEC-054), so there is no parameter for them.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateParams {
    /// The connection.
    pub connection: String,
    /// A new name.
    #[serde(default)]
    pub name: Option<String>,
    /// A new environment tag (SEC-051). An emulator connection stays Local (CON-033).
    #[serde(default)]
    pub environment: Option<Tag>,
    /// Read-only on or off (SEC-050).
    #[serde(default)]
    pub read_only: Option<bool>,
    /// The quota project (CON-023): `none` is for a Google sign-in connection only.
    #[serde(default)]
    pub quota_project: Option<QuotaProject>,
    /// The colour, 1 to 8 (CON-112); 0 removes it.
    #[serde(default)]
    pub colour: Option<u8>,
    /// The notes.
    #[serde(default)]
    pub notes: Option<String>,
    /// The Firestore database opened first.
    #[serde(default)]
    pub default_database: Option<String>,
    /// The request concurrency, 1 to 64 (ARC-044).
    #[serde(default)]
    pub request_concurrency: Option<u8>,
    /// The automatic counts of FS-202 on or off.
    #[serde(default)]
    pub automatic_counts: Option<bool>,
    /// The label of a pasted-token connection's principal (CON-029); empty removes it.
    #[serde(default)]
    pub principal_label: Option<String>,
}

/// What `connections.update` returns: the connection before and after, so that the change can
/// be undone by restoring the previous settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UpdateOutput {
    /// The connection now.
    pub connection: ConnectionView,
    /// The connection before.
    pub previous: ConnectionView,
}

/// The most requests a connection may run at once.
const MAX_CONCURRENCY: u8 = 64;

/// `record` with the settings of `params`.
fn updated(mut record: ConnectionRecord, params: UpdateParams) -> Result<ConnectionRecord, Error> {
    if let Some(name) = params.name {
        record.name = typed(name, text!("name"))?;
    }
    if let Some(tag) = params.environment {
        if record.method == Method::Emulator {
            if tag != Tag::Local {
                return Err(wrong_kind());
            }
        } else {
            record.environment = real_project_tag(tag)?.into();
        }
    }
    if let Some(read_only) = params.read_only {
        record.read_only = read_only;
    }
    if let Some(quota) = params.quota_project {
        record.user_project = match quota {
            QuotaProject::ConnectionProject => UserProject::ConnectionProject,
            QuotaProject::Project { project_id } => {
                ProjectId::parse(&project_id)?;
                UserProject::Project(project_id)
            }
            QuotaProject::None if record.method == Method::GoogleSignIn => UserProject::NoHeader,
            QuotaProject::None => return Err(setting_refused(text!("quota_project"))),
        };
    }
    if let Some(colour) = params.colour {
        record.colour = match colour {
            0 => None,
            1..=8 => Some(colour),
            _ => return Err(setting_refused(text!("colour"))),
        };
    }
    if let Some(notes) = params.notes {
        record.notes = notes;
    }
    // The saved one may be sent back with the rest, also when it is one that none can be.
    let changed = |database: &String| *database != record.default_database;
    if let Some(database) = params.default_database.filter(changed) {
        let setting = text!("default_database");
        let database = typed(database, setting)?;
        check_database_id(&database)
            .map_err(|rule| setting_refused(setting).with_fact(text!("rule"), rule.name()))?;
        record.default_database = database;
    }
    if let Some(concurrency) = params.request_concurrency {
        if concurrency == 0 || concurrency > MAX_CONCURRENCY {
            return Err(setting_refused(text!("request_concurrency")));
        }
        record.request_concurrency = concurrency;
    }
    if let Some(on) = params.automatic_counts {
        record.automatic_counts = on;
    }
    if let Some(label) = params.principal_label {
        if record.method != Method::PastedToken {
            return Err(wrong_kind());
        }
        let label = (!label.is_empty()).then_some(label);
        record.principal_label = label
            .map(|label| typed(label, text!("principal_label")))
            .transpose()?;
    }
    Ok(record)
}

/// What the change from `before` to `after` needs confirmed, and each change it is about: the
/// environment tag, the read-only state (SEC-131, SEC-065), and the automatic counts where they
/// are turned on for a Production connection, for they cost reads (FS-202). The facts `change`
/// name them.
fn weakens(
    before: &ConnectionRecord,
    after: &ConnectionRecord,
) -> (Option<Confirmation>, Vec<StatedChange>) {
    let mut facts = Vec::new();
    let mut changes = Vec::new();
    if before.environment != after.environment {
        facts.push((text!("change"), text!("environment").into()));
        changes.push(StatedChange::environment(
            before.environment.into(),
            after.environment.into(),
        ));
    }
    if before.read_only != after.read_only {
        facts.push((text!("change"), text!("read_only").into()));
        changes.push(StatedChange::read_only(before.read_only, after.read_only));
    }
    let turned_on = after.automatic_counts && !before.automatic_counts;
    if turned_on && Tag::from(after.environment) == Tag::Production {
        facts.push((text!("change"), text!("automatic_counts").into()));
        changes.push(StatedChange::automatic_counts(false, true));
    }
    let wanted = (!facts.is_empty()).then(|| Confirmation {
        text: ConfirmText::ConnectionName(before.name.clone()),
        facts,
    });
    (wanted, changes)
}

/// `connections.update` (CON-060, CON-112, SEC-050, SEC-051, SEC-054).
#[derive(Clone, Copy, Debug, Default)]
pub struct Update;

impl Command for Update {
    type Params = UpdateParams;
    type Output = UpdateOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.update"),
        title: key!("Change a connection's settings"),
        summary: key!("Changes a connection's name, tag, read-only mark and other settings."),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
        // It changes a read-only mark and an environment tag (ARC-039).
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &UpdateParams) -> Option<&str> {
        Some(&params.connection)
    }

    /// The connection's name, for a change that an import would ask to confirm item by item: the
    /// environment tag or the read-only state (SEC-131, SEC-065); and for automatic counts turned
    /// on in Production (FS-202). The facts `change` name them.
    fn confirmation<'a>(
        &'a self,
        params: &'a UpdateParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(context).await?;
            let before = meant(context, &mut slot, &id)?.record;
            drop(slot);
            let after = updated(before.clone(), params.clone())?;
            Ok(weakens(&before, &after).0)
        })
    }

    fn run<'a>(
        &'a self,
        params: UpdateParams,
        context: Context,
    ) -> BoxFuture<'a, Result<UpdateOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(&context).await?;
            let held = meant(&context, &mut slot, &id)?;
            let record = updated(held.record.clone(), params)?;
            // Another command may have changed the connection since the confirmation was judged.
            let (wanted, changes) = weakens(&held.record, &record);
            context.still_confirmed(wanted.into_iter().collect(), &changes)?;
            let (store, keeper, book) = slot.connections()?;
            keeper
                .save_connections(store, vec![(id.clone(), record.clone())])
                .await?;
            // The safety policy reads the new mark from now on (SEC-050), and the requests not
            // yet started the new limit (ARC-044).
            context.local().net().mark(&record);
            context
                .local()
                .net()
                .gates
                .set_limit(&id, record.request_concurrency);
            let previous = shown(&context, &held);
            let now = Held { record, ..held };
            let view = shown(&context, &now);
            book.entries.insert(id.clone(), now);
            drop(slot);
            changed(&context, &id);
            Ok(UpdateOutput {
                connection: view,
                previous,
            })
        })
    }
}

// ----- connections.duplicate -------------------------------------------------------------------

/// `connections.duplicate`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateParams {
    /// The connection to copy.
    pub connection: String,
    /// The copy's name; the original's when not given.
    #[serde(default)]
    pub name: Option<String>,
    /// Whether the copy is read-only; the original's setting when not given.
    #[serde(default)]
    pub read_only: Option<bool>,
    /// The copy's tag; the original's when not given.
    #[serde(default)]
    pub environment: Option<Tag>,
}

/// `connections.duplicate` (CON-062): one action, and the copy shares the original's
/// credential (CON-054). It returns the copy.
#[derive(Clone, Copy, Debug, Default)]
pub struct Duplicate;

impl Command for Duplicate {
    type Params = DuplicateParams;
    type Output = ConnectionView;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.duplicate"),
        title: key!("Duplicate a connection"),
        summary: key!("Saves a copy of a connection that shares its credential."),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: DuplicateParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ConnectionView, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let from = {
                let mut slot = open(&context).await?;
                meant(&context, &mut slot, &id)?
            };
            let random = context.local().random()?;
            let mut record = from.record.clone();
            record.id = RecordId::new(&*random)?;
            // The copy is a connection of its own, added now (SEC-009).
            record.added = Some(context.ports().clock.now_utc().millis_since_epoch());
            record.last_used = None;
            // What costs reads is turned on for each connection by itself (FS-202).
            record.automatic_counts = false;
            if let Some(name) = params.name {
                record.name = typed(name, text!("name"))?;
            }
            if let Some(read_only) = params.read_only {
                record.read_only = read_only;
            }
            if let Some(tag) = params.environment {
                record.environment = real_project_tag(tag)?.into();
            }
            let holding = attach_shared(&context, &from, &record).await?;
            let net = context.local().net();
            let saved_copy = async {
                let mut slot = open(&context).await?;
                net.google.may_use(record.credential.as_ref())?;
                let (store, keeper, book) = slot.connections()?;
                record.position = book.next_position();
                keeper.save(store, &record.id, record.clone(), None).await?;
                net.mark(&record);
                let held = Held {
                    record: record.clone(),
                    holding,
                    project_gone: false,
                    last_test: None,
                    last_used: None,
                };
                let view = shown(&context, &held);
                book.entries.insert(record.id.clone(), held);
                Ok::<_, Error>(view)
            }
            .await;
            match saved_copy {
                Ok(view) => {
                    context.local().changed(|changes| {
                        changes.connections.appeared.insert(view.id.clone());
                    });
                    Ok(view)
                }
                Err(error) => {
                    net.detach(&record.id);
                    Err(error)
                }
            }
        })
    }
}

// ----- connections.arrange ---------------------------------------------------------------------

/// One connection's place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    /// The connection.
    pub connection: String,
    /// Its group, one level deep; `None` for none (CON-061).
    #[serde(default)]
    pub group: Option<String>,
}

/// `connections.arrange`: every saved connection, once each, in the new order.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArrangeParams {
    /// The order, with each connection's group.
    pub order: Vec<Placement>,
}

/// What `connections.arrange` returns: the order before, to restore it (CON-061).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ArrangeOutput {
    /// The order before, with each connection's group.
    pub previous: Vec<Placement>,
}

/// `connections.arrange` (CON-061): the user's order and groups, saved in one batch.
#[derive(Clone, Copy, Debug, Default)]
pub struct Arrange;

impl Command for Arrange {
    type Params = ArrangeParams;
    type Output = ArrangeOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.arrange"),
        title: key!("Arrange connections"),
        summary: key!("Sets the order of the connections and the group of each."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: ArrangeParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ArrangeOutput, Error>> {
        Box::pin(async move {
            let mut slot = open(&context).await?;
            let (store, keeper, book) = slot.connections()?;
            let mut previous: Vec<&Held> = book.entries.values().collect();
            previous.sort_by(|a, b| {
                (a.record.position, &a.record.name, &a.record.id).cmp(&(
                    b.record.position,
                    &b.record.name,
                    &b.record.id,
                ))
            });
            let previous: Vec<Placement> = previous
                .into_iter()
                .map(|held| Placement {
                    connection: held.record.id.as_str().to_owned(),
                    group: held.record.group.clone(),
                })
                .collect();
            let mut changes = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            for (position, placement) in params.order.iter().enumerate() {
                let id = parse_id(&placement.connection)?;
                let Some(held) = book.get(&id) else {
                    return Err(Error::new(Category::InvalidInput, ARRANGEMENT_INCOMPLETE));
                };
                if !seen.insert(id.clone()) {
                    return Err(Error::new(Category::InvalidInput, ARRANGEMENT_INCOMPLETE));
                }
                let group = placement.group.clone();
                let group = group
                    .map(|group| typed(group, text!("group")))
                    .transpose()?;
                let mut record = held.record.clone();
                record.position =
                    u32::try_from(position).map_err(|_| setting_refused(text!("order")))?;
                record.group = group;
                if record != held.record {
                    changes.push((id, record));
                }
            }
            if seen.len() != book.entries.len() {
                return Err(Error::new(Category::InvalidInput, ARRANGEMENT_INCOMPLETE));
            }
            keeper.save_connections(store, changes.clone()).await?;
            for (id, record) in changes {
                if let Some(held) = book.entries.get_mut(&id) {
                    held.record = record;
                }
                context.local().changed(|changes| {
                    changes.connections.changed.insert(id.as_str().to_owned());
                });
            }
            Ok(ArrangeOutput { previous })
        })
    }
}
