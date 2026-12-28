//! `projects.list` (CON-024, CON-110, UX-363, SEC-128): the Firebase projects a connection's
//! credential, or a signed-in Google account, can reach; also the refresh of CON-110.
//!
//! The listing is sent through the connection's source in the driver, with no quota project
//! (CON-024), so it works for any credential a later package gives a source: a `gcloud` sign-in
//! or a Google sign-in lists through [`list_with`] once its connection, or the account's own
//! entry in the driver, has a source. The list is not stored (UX-363); the connections of the
//! same credential whose project is no longer listed are marked, never removed (CON-110).

use firecraft_auth::driver::TokenDriver;
use firecraft_auth::{Access, ScopeNeed, scopes_for};
use firecraft_clients::{ClientError, MAX_PAGES, ProjectListing, ProjectState, list_projects_page};
use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, RunsAs, Scope, Undo, error_code, text};
use firecraft_ports::{BoxFuture, HttpClient, MaybeSend, MaybeSync};
use firecraft_store::records::{Method, RecordId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::command::{Command, Context};
use crate::commands::connections::{meant, network, open, usable};
use crate::commands::google::{account_standing, announce_if_changed, say_of_account};
use crate::connections::google::{NO_SUCH_ACCOUNT, granted_of, sign_in_of};
use crate::connections::join::{Joined, Quota};
use crate::connections::limit::Gate;
use crate::connections::view::{
    NOT_READY, RemedyReport, ReportFor, SETTING_INVALID, Shown, parse_id, record_access,
    remedy_report,
};
use crate::spec::{CommandMeta, StoreNeed};

/// Lists the projects that the source of `connection` in `driver` can reach (CON-024), with no
/// quota project, at most as many requests at once as `gate` lets through (ARC-044), until there is no page left or [`MAX_PAGES`] pages were read. `cancelled` is
/// asked before each page; once it says yes, no further request is sent (ARC-037).
///
/// The pages are followed here rather than by `firecraft_clients::list_projects`, whose
/// cancellation check is a `&dyn Fn` that cannot be held across an await by a future that
/// must be `Send` on desktop (ARC-041); the rules are the same.
///
/// # Errors
///
/// As [`list_projects_page`], for the first page that fails; `Cancelled` with code
/// `clients.cancelled`.
pub(crate) async fn list_with(
    driver: TokenDriver<RecordId>,
    http: Arc<dyn HttpClient>,
    connection: RecordId,
    access: Access,
    gate: Gate,
    uses: Option<crate::connections::uses::UseNote>,
    cancelled: impl Fn() -> bool + MaybeSend + MaybeSync,
) -> Result<ProjectListing, ClientError> {
    let joined = Joined {
        driver,
        http,
        connection,
        access,
        quota: Quota::NotChosen,
        gate,
        uses,
        // The listing names no project (CON-024), so it reaches none (SEC-027).
        scope: firecraft_ports::ResourceScope::account(),
    };
    let mut listing = ProjectListing {
        projects: Vec::new(),
        pages: 0,
        complete: true,
    };
    let mut next = None;
    loop {
        if listing.pages >= MAX_PAGES {
            listing.complete = false;
            return Ok(listing);
        }
        if cancelled() {
            return Err(ClientError::Failed(Error::new(
                Category::Cancelled,
                error_code!("clients.cancelled"),
            )));
        }
        let page = list_projects_page(&joined, next.as_ref()).await?;
        listing.pages = listing.pages.saturating_add(1);
        listing.projects.extend(page.projects);
        match page.next {
            Some(token) => next = Some(token),
            None => return Ok(listing),
        }
    }
}

/// `projects.list`: `{"connection": "<ID>"}`, a connection whose credential lists, or
/// `{"account": "<ID>"}`, a signed-in Google account (UX-363); exactly one.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// The connection.
    #[serde(default)]
    pub connection: Option<String>,
    /// The signed-in Google account, by its credential's ID: its projects are listed before any
    /// of them is a connection (CON-024, UX-363).
    #[serde(default)]
    pub account: Option<String>,
    /// The decision of a `gcloud` adding whose account is shown: the account's projects are
    /// listed before any of them is a connection (CON-024).
    #[serde(default)]
    pub decision: Option<String>,
}

/// A project's state (KC-391).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Active.
    Active,
    /// Deleted, and still listed.
    Deleted,
    /// Not said.
    Unspecified,
}

/// One project, as Google listed it (SEC-128: cleaned).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ProjectView {
    /// The project ID.
    pub project_id: Shown,
    /// The display name, when there is one.
    pub display_name: Option<Shown>,
    /// The state.
    pub state: State,
    /// A connection of the same credential reaches it already.
    pub added: bool,
}

/// A refused listing (CON-024, CON-103).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListingRefused {
    /// The error's category.
    pub category: &'static str,
    /// The error's code.
    pub code: &'static str,
    /// The request refused, `firebase.projects.list`.
    pub request: &'static str,
    /// The missing permission the answer named, cleaned (SEC-128).
    pub permission: Option<Shown>,
    /// The API to enable the answer named, cleaned.
    pub api: Option<Shown>,
    /// The project the answer named, cleaned: whichever project Google counted the request
    /// against (CON-023).
    pub project: Option<Shown>,
    /// What to do.
    pub remedy: RemedyReport,
}

/// What `projects.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListOutput {
    /// The projects, in the listing's order; empty when the listing was refused.
    pub projects: Vec<ProjectView>,
    /// `false` when the listing stopped after 100 pages, or was refused (CON-024).
    pub complete: bool,
    /// How many pages were read.
    pub pages: u32,
    /// Google refused the listing: what the answer named, and what to do (CON-024, CON-103).
    /// The user can type a project ID (CON-102).
    pub refused: Option<ListingRefused>,
    /// The connections of this credential whose project is no longer listed (CON-110).
    pub gone: Vec<String>,
    /// The account was not granted `firebase.readonly`: nothing was sent, and the projects are
    /// listed once the user grants it (`connections.grant_scopes` with `projects`, CON-105).
    pub scope_not_granted: bool,
}

/// What a listing is sent for.
struct Target {
    /// The entry of the driver it is sent through: the connection, or the account.
    entry: RecordId,
    /// The access of its tokens.
    access: Access,
    /// The credential whose connections the listing marks (CON-110).
    credential: Option<RecordId>,
    /// What a refusal is reported against.
    project: String,
    principal: Option<String>,
    google_sign_in: bool,
    /// The listing of a `gcloud` adding: the `gcloud` connections are those it marks.
    gcloud: bool,
    /// The concurrency of a saved connection (ARC-044); `None` for an account or a decision,
    /// which have the default.
    concurrency: Option<u8>,
    /// The credential that a saved connection had as the listing began, as its uses are told apart
    /// by (SEC-009).
    used: Option<crate::connections::uses::Credential>,
}

/// `projects.list` (CON-024, CON-110).
#[derive(Clone, Copy, Debug, Default)]
pub struct List;

/// The listing of the `gcloud` adding `decision`, whose account is shown: through the decision's
/// own entry in the driver, with no quota project (CON-024).
fn gcloud_target(context: &Context, decision: &str) -> Result<Target, Error> {
    use crate::connections::gcloud::{ANSWER_INVALID, Stage};
    let id = parse_id(decision)?;
    let pending = context
        .local()
        .net()
        .gcloud
        .peek(&id, context.ports().clock.monotonic())?;
    let Stage::Account { account, .. } = pending.stage else {
        return Err(Error::new(Category::InvalidInput, ANSWER_INVALID));
    };
    Ok(Target {
        entry: id,
        access: Access::ReadOnly,
        credential: None,
        project: String::new(),
        principal: match account {
            firecraft_auth::token_info::Account::Known(address) => Some(address),
            firecraft_auth::token_info::Account::Unknown => None,
        },
        google_sign_in: false,
        gcloud: true,
        concurrency: None,
        used: None,
    })
}

const fn state(state: ProjectState) -> State {
    match state {
        ProjectState::Active => State::Active,
        ProjectState::Deleted => State::Deleted,
        ProjectState::Unspecified => State::Unspecified,
    }
}

impl Command for List {
    type Params = ListParams;
    type Output = ListOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("projects.list"),
        title: key!("List projects"),
        summary: key!("Lists the Firebase projects that a connection's credential can reach."),
        effect: Effect::Read,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn connection(params: &ListParams) -> Option<&str> {
        params.connection.as_deref()
    }

    fn run<'a>(
        &'a self,
        params: ListParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ListOutput, Error>> {
        Box::pin(async move {
            let net = context.local().net();
            let ports = network(net)?;
            let target = match (&params.connection, &params.account, &params.decision) {
                (None, None, Some(decision)) => gcloud_target(&context, decision)?,
                (Some(connection), None, None) => {
                    let id = parse_id(connection)?;
                    let (held, used) = {
                        let mut slot = open(&context).await?;
                        (meant(&context, &mut slot, &id)?, net.uses.now(&id))
                    };
                    if !usable(held.holding) {
                        return Err(Error::new(Category::InvalidInput, NOT_READY));
                    }
                    Target {
                        entry: id,
                        access: record_access(&held.record),
                        credential: held.record.credential.clone(),
                        project: held.record.project_id.clone(),
                        principal: held.record.principal.clone(),
                        google_sign_in: held.record.method == Method::GoogleSignIn,
                        gcloud: false,
                        concurrency: Some(held.record.request_concurrency),
                        used: Some(used),
                    }
                }
                (None, Some(account), None) => {
                    let id = parse_id(account)?;
                    let sign_in = {
                        let mut slot = open(&context).await?;
                        let (store, keeper, _) = slot.connections()?;
                        let credentials = keeper.credentials(store).await?;
                        let Some(sign_in) = sign_in_of(&credentials, &id) else {
                            return Err(Error::new(Category::NotFound, NO_SUCH_ACCOUNT));
                        };
                        (granted_of(sign_in).lists_projects(), sign_in.email.clone())
                    };
                    let (lists, email) = sign_in;
                    // Scopes are read, never assumed (CON-105): without `firebase.readonly`
                    // nothing is sent.
                    if !lists {
                        return Ok(ListOutput {
                            projects: Vec::new(),
                            complete: false,
                            pages: 0,
                            refused: None,
                            gone: Vec::new(),
                            scope_not_granted: true,
                        });
                    }
                    if !net.attach_account(&id) {
                        return Err(Error::new(Category::InvalidInput, NOT_READY));
                    }
                    Target {
                        entry: id.clone(),
                        access: Access::ReadOnly,
                        credential: Some(id),
                        project: String::new(),
                        principal: (!email.is_empty()).then_some(email),
                        google_sign_in: true,
                        gcloud: false,
                        concurrency: None,
                        used: None,
                    }
                }
                _ => return Err(Error::new(Category::InvalidInput, SETTING_INVALID)),
            };
            let id = target.entry.clone();
            // An account's renewal during the listing may change its state (CON-130).
            let account = match &target.credential {
                Some(credential) if target.google_sign_in => Some((
                    credential.clone(),
                    account_standing(&context, credential).await?,
                )),
                _ => None,
            };
            let sources = match &target.credential {
                Some(credential) if target.google_sign_in => {
                    let mut slot = open(&context).await?;
                    let (_, _, book) = slot.connections()?;
                    Some(net.account_sources(credential, book.users_of(credential)))
                }
                _ => None,
            };
            // The user asks again: so does this of Google, whatever it said of the account or of one
            // of its connections before (CON-051), and with a token of now, which shows whether that
            // still stands. A script or an automation client waits as any other.
            let scopes = scopes_for(ScopeNeed::FirebaseProjects, target.access);
            let in_need = matches!(&account, Some((_, Some(_))));
            if in_need && context.caller().is_interactive() {
                // A failure here is the listing's to report, unless it still holds a token.
                let _ = net.driver.renewal_requested(&id, scopes);
                net.driver.renewal_ended(&id, scopes).await;
            }
            let watched = context.clone();
            let gate = match target.concurrency {
                Some(limit) => net.gates.of(&id, limit),
                None => net.gates.of_entry(&id),
            };
            // Only a connection's use is kept (SEC-009); an account's or a decision's is not.
            let uses = target
                .concurrency
                .is_some()
                .then(|| crate::connections::uses::UseNote::of(net));
            let listed = list_with(
                (*net.driver).clone(),
                ports.http,
                id.clone(),
                target.access,
                gate,
                uses,
                move || watched.is_cancelled(),
            )
            .await;
            // A token that Google gave for this listing shows that the account is well (CON-130).
            if let (Some((credential, _)), Some(sources), Ok(_)) = (&account, sources, &listed)
                && net.renewed_since(&id, &sources)
            {
                say_of_account(&context, credential, sources, Ok(()));
            }
            if let Some((credential, before)) = &account {
                announce_if_changed(&context, credential, *before).await;
            }
            let listing = match listed {
                Ok(listing) => listing,
                Err(ClientError::Refused(refusal)) => {
                    let report = ReportFor {
                        project: &target.project,
                        quota_project: &target.project,
                        principal: target.principal.as_deref(),
                        google_sign_in: target.google_sign_in,
                    };
                    let error = refusal.error();
                    return Ok(ListOutput {
                        projects: Vec::new(),
                        complete: false,
                        pages: 0,
                        refused: Some(ListingRefused {
                            category: error.category().as_str(),
                            code: error.code().as_str(),
                            request: refusal.request().name().as_str(),
                            permission: refusal.permission().map(|text| text.cleaned().into()),
                            api: refusal.service().map(|text| text.cleaned().into()),
                            project: refusal.project().map(|text| text.cleaned().into()),
                            remedy: remedy_report(&refusal, &report),
                        }),
                        gone: Vec::new(),
                        scope_not_granted: false,
                    });
                }
                Err(ClientError::Failed(error)) => return Err(error),
            };
            // CON-110: mark, on the connections of the same credential, the projects that the
            // listing no longer names; only a complete listing can say that one is gone.
            let mut slot = open(&context).await?;
            let (_, _, book) = slot.connections()?;
            let alive = |project: &str| {
                listing.projects.iter().any(|listed| {
                    listed.project_id.as_received() == project
                        && listed.state != ProjectState::Deleted
                })
            };
            // Whether the connection the listing went through still has the credential it used: it
            // may have been given another meanwhile, or replaced by one that has none.
            let still = target.used.is_some_and(|used| net.uses.is(&id, used));
            let same_credential = |other: &crate::connections::Held| match &target.credential {
                _ if target.gcloud => other.record.method == Method::Gcloud,
                Some(credential) => other.record.credential.as_ref() == Some(credential),
                None => still && other.record.id == id,
            };
            let mut gone = Vec::new();
            let mut flipped = Vec::new();
            let listed_at = context.ports().clock.now_utc();
            for other in book.entries.values_mut() {
                // The connection the listing went through used its credential now (SEC-009).
                if still && other.record.id == id {
                    other.last_used = Some(listed_at);
                    flipped.push(other.record.id.as_str().to_owned());
                }
                if !same_credential(other) {
                    continue;
                }
                let missing = listing.complete && !alive(&other.record.project_id);
                if missing != other.project_gone {
                    other.project_gone = missing;
                    if other.record.id != id {
                        flipped.push(other.record.id.as_str().to_owned());
                    }
                }
                if missing {
                    gone.push(other.record.id.as_str().to_owned());
                }
            }
            let reached: Vec<String> = book
                .entries
                .values()
                .filter(|other| same_credential(other))
                .map(|other| other.record.project_id.clone())
                .collect();
            drop(slot);
            if !flipped.is_empty() {
                context.local().changed(|changes| {
                    changes.connections.changed.extend(flipped);
                });
            }
            let projects = listing
                .projects
                .iter()
                .map(|listed| ProjectView {
                    project_id: listed.project_id.cleaned().into(),
                    display_name: listed
                        .display_name
                        .as_ref()
                        .map(|name| name.cleaned().into()),
                    state: state(listed.state),
                    added: reached
                        .iter()
                        .any(|project| project == listed.project_id.as_received()),
                })
                .collect();
            Ok(ListOutput {
                projects,
                complete: listing.complete,
                pages: listing.pages,
                refused: None,
                gone,
                scope_not_granted: false,
            })
        })
    }
}
