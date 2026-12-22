//! What About says of the build and of the trademarks (UX-166, PRD-041).

use firecraft_engine::BuildInfo;
use firecraft_i18n::tr;

use crate::tokens::shell;

/// The trademark notice of PRD-041, as the README carries it.
#[must_use]
pub fn trademark_notice() -> String {
    tr!(
        "FireCraft is an independent open-source project. It is not affiliated with, endorsed by \
         or sponsored by Google LLC. Firebase, Cloud Firestore and Google Cloud are trademarks of \
         Google LLC and are used only to describe the services this tool works with."
    )
}

/// How About names a build: the start of the commit hash it was built from, or a development
/// build when the build recorded none.
#[must_use]
pub fn build_name(commit: &str) -> String {
    if commit == BuildInfo::UNKNOWN || commit.is_empty() {
        tr!("Development build")
    } else {
        let short = commit.get(..shell::SHORT_HASH).unwrap_or(commit);
        short.to_owned()
    }
}
