//! Adding a connection (spec 005, section 3) without its drawing: the methods, the settings
//! typed, the key file read, and what each answer of the engine says.

pub mod emulator;
pub mod file;
pub mod gcloud;
pub mod google;
pub mod methods;
pub mod report;
pub mod secret;
pub mod words;

use firecraft_engine::commands::connections::PrincipalShown;
use firecraft_engine::connections::view::Tag;
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::{PlatformKind, Url};

use crate::tokens::data::PROJECT_IN_ADDRESS;
use crate::{web_page, wire};

/// The console page where service accounts and their keys are created. Google's own pages give
/// this address.
const SERVICE_ACCOUNTS_PAGE: &str =
    web_page!("https://console.cloud.google.com/iam-admin/serviceaccounts");

/// `project` as it may stand in an address, or `None` when it cannot be an ID.
fn in_address(project: &str) -> Option<&str> {
    let project = project.trim();
    let fits = !project.is_empty()
        && project.len() <= PROJECT_IN_ADDRESS
        && project.bytes().all(|byte| byte.is_ascii_graphic());
    fits.then_some(project)
}

/// Why the page of the keys does not open for `typed`; `None` when it does, or nothing is typed.
#[must_use]
pub fn no_page_for(typed: &str) -> Option<String> {
    let refused = !typed.trim().is_empty() && in_address(typed).is_none();
    refused.then(|| {
        tr!("This is not a project ID, so the page opens without one and asks for the project.")
    })
}

/// The page where the keys of `project` are created, or the one that asks for the project when
/// none is named, or none that may stand in an address (CON-100, SEC-011). That the console takes
/// the project from the parameter is inferred (KC-184): where it does not, it asks for it.
#[must_use]
pub fn service_accounts_page(project: Option<&str>) -> String {
    let named = project.and_then(in_address);
    match (named, Url::parse(SERVICE_ACCOUNTS_PAGE)) {
        (Some(project), Ok(mut page)) => {
            page.query_pairs_mut()
                .append_pair(wire!("project"), project);
            page.into()
        }
        _ => SERVICE_ACCOUNTS_PAGE.to_owned(),
    }
}

/// The most a key file may hold (SEC-061, CON-010): the engine's own limit, so that the two never
/// differ. A file is read up to one byte more, so that the engine refuses a larger one by its
/// size.
pub const KEY_FILE_LIMIT: usize = firecraft_engine::MAX_KEY_FILE_BYTES;

/// The label of the picker's filter, which the host translates (`super::filter_label`).
pub const KEY_FILES: firecraft_i18n::Key = firecraft_i18n::key!("Service account key files");

/// The settings of the new connection, as typed.
pub struct Form {
    pub project: String,
    pub name: String,
    pub label: String,
    /// The index of the chosen tag in [`words::TAGS`]; none is chosen at first (CON-003).
    pub tag: usize,
    pub read_only: bool,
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
    pub fn tag(&self) -> Option<Tag> {
        words::TAGS.get(self.tag).copied()
    }

    pub fn name(&self) -> Option<String> {
        let name = self.name.trim();
        (!name.is_empty()).then(|| name.to_owned())
    }

    pub fn project(&self) -> Option<String> {
        let project = self.project.trim();
        (!project.is_empty()).then(|| project.to_owned())
    }
}

/// A principal as `connections.check_credential` read it: its address, or for a pasted token the
/// label the user typed; `None` when neither is known.
pub fn principal_shown(principal: &PrincipalShown) -> Option<String> {
    principal
        .address
        .as_ref()
        .or(principal.label.as_ref())
        .map(|shown| shown.shown.clone())
}

/// Why a file could not be read.
pub fn not_read(error: &Error) -> String {
    tr!(
        "The file could not be read: {failure}.",
        failure = words::failure(error)
    )
}

/// The answer to an OAuth client file, which belongs to Google sign-in (CON-129), where it was
/// given in place of a key: where this build signs in with Google (`signs_in`), that it is not a
/// key and where a client is supplied; elsewhere, that this build has no Google sign-in.
pub fn oauth_client(name: &str, platform: PlatformKind, signs_in: bool) -> String {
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

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a failed unwrap is how a test reports")]
mod tests {
    use firecraft_ports::Url;
    use firecraft_testkit::covers;

    use super::{SERVICE_ACCOUNTS_PAGE, no_page_for, service_accounts_page};

    #[test]
    fn the_page_of_keys_takes_a_named_project_as_one_encoded_value() {
        covers!("SEC-011");
        let general = SERVICE_ACCOUNTS_PAGE;
        let of = |project: &str| service_accounts_page(Some(project));
        assert_eq!(service_accounts_page(None), general);
        assert_eq!(
            of("demo-project"),
            format!("{general}?project=demo-project")
        );
        assert_eq!(of(" demo-project "), of("demo-project"));
        // Everything else of the address stays, and the value comes back as it was.
        for project in [
            "example.com:shop",
            "a&b=c#d?e/../f",
            "%26",
            "a+b",
            "@evil.example",
        ] {
            let page = Url::parse(&of(project)).unwrap();
            assert_eq!(page.host_str(), Some("console.cloud.google.com"));
            assert_eq!(page.path(), "/iam-admin/serviceaccounts");
            assert_eq!(page.fragment(), None);
            let pairs: Vec<_> = page.query_pairs().into_owned().collect();
            assert_eq!(pairs, [("project".to_owned(), project.to_owned())]);
        }
        // What cannot be an ID is not sent anywhere.
        let long = "a".repeat(129);
        for project in [
            "",
            "  ",
            "a b",
            "a\nb",
            "pr\u{f6}ject",
            "a\u{202e}b",
            long.as_str(),
        ] {
            assert_eq!(of(project), general, "{project:?}");
            // That the page opens without it is said, unless nothing is typed.
            assert_eq!(no_page_for(project).is_some(), !project.trim().is_empty());
        }
        assert_eq!(no_page_for(" demo-project "), None);
        assert_ne!(of(&"a".repeat(128)), general);
    }
}
