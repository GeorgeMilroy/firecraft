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
use firecraft_ports::PlatformKind;

use crate::web_page;

/// The console page where service accounts and their keys are created (CON-100). Google's own
/// pages give this address; whether a `project` parameter selects the project the user named is
/// not settled (KC-184), so none is added and the console asks for the project itself.
pub const SERVICE_ACCOUNTS_PAGE: &str =
    web_page!("https://console.cloud.google.com/iam-admin/serviceaccounts");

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
