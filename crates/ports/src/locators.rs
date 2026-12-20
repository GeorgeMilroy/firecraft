//! The `HubLocators` port: the hub locator files that the Firebase CLI writes to the system's
//! temporary directory while an Emulator Suite runs (KC-019, CON-030). Desktop only: a browser
//! page cannot read that directory, and its adapter reports the port as unsupported.
//!
//! The port is narrow on purpose. It takes no path from its caller: an adapter reads its own
//! system's temporary directory and nothing else, and only the files whose name is
//! `hub-<project>.json`. It returns at most [`MAX_LOCATOR_FILES`] of them, each at most
//! [`MAX_LOCATOR_BYTES`] long, and only regular files: a link, a directory or anything else of
//! that name is skipped, never followed. What a file says is not trusted here: `firecraft-clients`
//! reads it and uses it only when the hub it names answers with the file's process ID
//! (KC-309, KC-310).

use std::fmt;

use firecraft_model::Error;

use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

/// The start of a locator file's name (KC-019).
pub const LOCATOR_PREFIX: &str = "hub-";
/// The end of a locator file's name (KC-019).
pub const LOCATOR_SUFFIX: &str = ".json";
/// The most locator files one reading returns.
pub const MAX_LOCATOR_FILES: usize = 64;
/// The longest locator file read, in bytes. The CLI writes about a hundred bytes per listen
/// address of its hub.
pub const MAX_LOCATOR_BYTES: usize = 16 * 1024;
/// The longest project part of a name taken: the longest project ID `firecraft-clients` accepts.
pub const MAX_PROJECT_PART: usize = 128;

/// The project part of a locator file's name, `hub-<project>.json`, when `name` has that form and
/// the part is between one and [`MAX_PROJECT_PART`] bytes long. The part is not checked further
/// here: the caller checks it against the form of a project ID.
#[must_use]
pub fn locator_project(name: &str) -> Option<&str> {
    name.strip_prefix(LOCATOR_PREFIX)
        .and_then(|rest| rest.strip_suffix(LOCATOR_SUFFIX))
        .filter(|project| (1..=MAX_PROJECT_PART).contains(&project.len()))
}

/// One locator file: the project part of its name and its bytes, as read.
#[derive(Clone, PartialEq, Eq)]
pub struct LocatorFile {
    project: String,
    bytes: Vec<u8>,
}

impl LocatorFile {
    /// A file whose name's project part is `project`, holding `bytes`.
    #[must_use]
    pub const fn new(project: String, bytes: Vec<u8>) -> Self {
        Self { project, bytes }
    }

    /// The project part of the name, unchecked.
    #[must_use]
    pub fn project(&self) -> &str {
        &self.project
    }

    /// The file's bytes, at most [`MAX_LOCATOR_BYTES`].
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Shows the sizes only: the name holds a project ID, and the content names processes and ports
/// of this machine (SEC-041).
impl fmt::Debug for LocatorFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "LocatorFile(<{} byte name part>, <{} bytes>)",
            self.project.len(),
            self.bytes.len()
        )
    }
}

/// Reads the hub locator files of the system's temporary directory (KC-019, CON-030).
///
/// An adapter **must**:
///
/// - read the system's temporary directory and no other, and take no path from its caller;
/// - return only the entries whose name gives a project part by [`locator_project`], that are
///   regular files when looked at without following a link, and that are at most
///   [`MAX_LOCATOR_BYTES`] long; skip every other entry, and never follow a link;
/// - return at most [`MAX_LOCATOR_FILES`] files, the most recently changed first, because a
///   running hub writes its file when it starts (KC-309) and a stale file may be old;
/// - read no more than [`MAX_LOCATOR_BYTES`] of a file, whatever its size said before it was
///   opened;
/// - keep its work off the caller's thread, and map failures to errors that name no path.
///
/// A temporary directory that cannot be read gives an error; one with no locator file gives an
/// empty list.
pub trait HubLocators: MaybeSend + MaybeSync {
    /// The locator files there are now.
    fn read(&self) -> BoxFuture<'_, Result<Vec<LocatorFile>, Error>>;
}

#[cfg(test)]
mod tests {
    use super::{LocatorFile, MAX_PROJECT_PART, locator_project};
    use firecraft_testkit::covers;

    #[test]
    fn only_names_of_the_locator_form_give_a_project_part() {
        covers!("CON-117");
        assert_eq!(
            locator_project("hub-demo-project.json"),
            Some("demo-project")
        );
        assert_eq!(
            locator_project("hub-demo-no-project.json"),
            Some("demo-no-project")
        );
        let longest = format!("hub-{}.json", "a".repeat(MAX_PROJECT_PART));
        assert!(locator_project(&longest).is_some());
        for name in [
            "hub-.json",
            "hub-demo-project.json.tmp",
            "Hub-demo-project.json",
            "hub-demo-project.JSON",
            "xhub-demo-project.json",
            "hub-demo-project",
            "demo-project.json",
            "",
            &format!("hub-{}.json", "a".repeat(MAX_PROJECT_PART + 1)),
        ] {
            assert_eq!(locator_project(name), None, "{name:?}");
        }
    }

    #[test]
    fn a_file_shows_its_sizes_only() {
        covers!("SEC-041");
        let file = LocatorFile::new(String::from("demo-project"), br#"{"pid":1234}"#.to_vec());
        let shown = format!("{file:?}");
        assert!(
            !shown.contains("demo") && !shown.contains("1234"),
            "{shown}"
        );
        assert_eq!(file.project(), "demo-project");
    }
}
