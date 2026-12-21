//! The Firebase projects an account can reach (CON-024, CON-110, KC-010, KC-391), and one
//! project's number (KC-293).
//!
//! Of each listed project only the display name, the ID and the state are read; `resources`,
//! `projectNumber` and every other member are left alone (KC-391). The page token is followed
//! until there is none, at most [`MAX_PAGES`] pages, each refused above 1 MiB (SEC-061). The whole
//! listing can be cancelled between pages (ARC-037); dropping its future cancels it too.
//!
//! The requests carry no header of their own: the `HttpClient` the engine hands over adds the
//! token, and for a listing made before any project is chosen no `x-goog-user-project`
//! (CON-024).

use std::fmt;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{HttpClient, MaybeSync};

use crate::exchange::{ClientError, fetch, unexpected_answer};
use crate::json::Value;
use crate::received::ReceivedText;
use crate::request::{PAGE_TOKEN_PARAMETER, ProjectId, ProjectNumber, Request, get, project_path};

/// The most pages the listing follows before it stops and says that it is incomplete (CON-024).
pub const MAX_PAGES: u32 = 100;

/// The longest page token taken from an answer: it goes back into a URL.
pub const MAX_PAGE_TOKEN_LEN: usize = 4096;

/// A project's state (KC-391).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProjectState {
    /// `ACTIVE`.
    Active,
    /// `DELETED`: the project was deleted and may still be listed (CON-110 marks it).
    Deleted,
    /// `STATE_UNSPECIFIED`, no state, or a value the register does not record.
    Unspecified,
}

/// One listed project: what CON-024 shows, as Google sent it (SEC-128).
#[derive(Clone, PartialEq, Eq)]
pub struct ListedProject {
    /// The project ID.
    pub project_id: ReceivedText,
    /// The display name, when the answer gave one.
    pub display_name: Option<ReceivedText>,
    /// The state.
    pub state: ProjectState,
}

impl fmt::Debug for ListedProject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListedProject")
            .field("project_id", &self.project_id)
            .field("display_name", &self.display_name)
            .field("state", &self.state)
            .finish()
    }
}

/// An opaque page token from the listing's answer, handed back for the next page.
#[derive(Clone, PartialEq, Eq)]
pub struct PageToken(String);

/// Not shown: Google's token may encode where the listing stands.
impl fmt::Debug for PageToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PageToken(<redacted>)")
    }
}

/// One page of the listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectPage {
    /// The projects of the page, in the answer's order.
    pub projects: Vec<ListedProject>,
    /// The token of the next page; `None` on the last page.
    pub next: Option<PageToken>,
}

/// The whole listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectListing {
    /// The projects of every page read, in order.
    pub projects: Vec<ListedProject>,
    /// How many pages were read.
    pub pages: u32,
    /// `false` when the listing stopped after [`MAX_PAGES`] with a further page announced.
    pub complete: bool,
}

/// Reads one page of the listing: the first for `page` `None`, else the page the token names.
///
/// # Errors
///
/// [`ClientError::Refused`] with the refusal Google answered, which names the API and the project
/// the answer named (CON-024, CON-103); [`ClientError::Failed`] for the network, a page above
/// 1 MiB, or a page that is not what the API documents.
pub async fn list_projects_page(
    http: &dyn HttpClient,
    page: Option<&PageToken>,
) -> Result<ProjectPage, ClientError> {
    let query: Vec<(&str, &str)> = page
        .map(|token| vec![(PAGE_TOKEN_PARAMETER, token.0.as_str())])
        .unwrap_or_default();
    let built =
        get(Request::ProjectList, "/v1beta1/projects", &query).map_err(ClientError::Failed)?;
    let answer = fetch(http, Request::ProjectList, built).await?;
    read_page(&answer).ok_or_else(|| unexpected_answer(Request::ProjectList, None))
}

/// Reads the whole listing, following the page token until there is none or [`MAX_PAGES`] pages
/// were read. `cancelled` is asked before each page; once it says yes, no further request is
/// sent. It is [`MaybeSync`], so that the listing's future can be sent to another thread on
/// desktop (ARC-041), and asks nothing more of it in the browser, which has no threads.
///
/// # Errors
///
/// As [`list_projects_page`], for the first page that fails; `Cancelled` with code
/// `clients.cancelled` when `cancelled` said yes.
pub async fn list_projects<C: Fn() -> bool + MaybeSync + ?Sized>(
    http: &dyn HttpClient,
    cancelled: &C,
) -> Result<ProjectListing, ClientError> {
    let mut listing = ProjectListing {
        projects: Vec::new(),
        pages: 0,
        complete: true,
    };
    let mut next: Option<PageToken> = None;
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
        let page = list_projects_page(http, next.as_ref()).await?;
        listing.pages = listing.pages.saturating_add(1);
        listing.projects.extend(page.projects);
        match page.next {
            Some(token) => next = Some(token),
            None => return Ok(listing),
        }
    }
}

/// Reads `projectNumber` of `project` with `projects.get` (KC-293), which the instance listing
/// needs (KC-012).
///
/// # Errors
///
/// As [`list_projects_page`]; an answer that names another project than the one asked for, or
/// whose number is not decimal digits, is an answer that is not what the API documents.
pub async fn project_number(
    http: &dyn HttpClient,
    project: &ProjectId,
) -> Result<ProjectNumber, ClientError> {
    let path = project_path(Request::ProjectGet, project);
    let built = get(Request::ProjectGet, &path, &[]).map_err(ClientError::Failed)?;
    let answer = fetch(http, Request::ProjectGet, built).await?;
    // The number is kept and later admits requests that name the project by it (SEC-027), so it
    // is taken only from an answer that names the project asked for.
    if answer.get("projectId").and_then(Value::as_str) != Some(project.as_str()) {
        return Err(unexpected_answer(Request::ProjectGet, None));
    }
    answer
        .get("projectNumber")
        .and_then(Value::as_str)
        .and_then(|number| ProjectNumber::parse(number).ok())
        .ok_or_else(|| unexpected_answer(Request::ProjectGet, None))
}

/// The page in `answer`, or `None` when it is not what KC-010 and KC-391 document: `results`, when
/// present, a list of objects each with a non-empty string `projectId`; `displayName` and `state`,
/// when present, strings; `nextPageToken`, when present, a string within [`MAX_PAGE_TOKEN_LEN`].
/// An empty token means the last page.
pub(crate) fn read_page(answer: &Value) -> Option<ProjectPage> {
    let results = match answer.get("results") {
        None => &[][..],
        Some(results) => results.as_array()?,
    };
    let mut projects = Vec::with_capacity(results.len());
    for item in results {
        if !item.is_object() {
            return None;
        }
        let project_id = item
            .get("projectId")?
            .as_str()
            .filter(|id| !id.is_empty())?;
        let display_name = match item.get("displayName") {
            None => None,
            Some(name) => Some(ReceivedText::new(name.as_str()?.to_owned())),
        };
        let state = match item.get("state") {
            None => ProjectState::Unspecified,
            Some(state) => match state.as_str()? {
                "ACTIVE" => ProjectState::Active,
                "DELETED" => ProjectState::Deleted,
                _ => ProjectState::Unspecified,
            },
        };
        projects.push(ListedProject {
            project_id: ReceivedText::new(project_id.to_owned()),
            display_name,
            state,
        });
    }
    let next = match answer.get("nextPageToken") {
        None => None,
        Some(token) => {
            let token = token.as_str()?;
            if token.len() > MAX_PAGE_TOKEN_LEN {
                return None;
            }
            (!token.is_empty()).then(|| PageToken(token.to_owned()))
        }
    };
    Some(ProjectPage { projects, next })
}

#[cfg(test)]
mod tests;
