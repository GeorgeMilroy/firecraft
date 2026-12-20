//! Where `gcloud` is looked for, and which locations are refused (CON-125, SEC-117, SEC-126).
//!
//! Paths are handled as text, for a [`HostSystem`] given as an argument rather than the one this
//! code was built for, so that the rules of every system are decided, and tested, the same way
//! everywhere. A `PATH` entry or a location that is not valid Unicode cannot be shown to the user
//! for confirmation; the adapter skips it.
//!
//! The rules a path must pass ([`check_location`]) live beside the `Process` port, so that its
//! adapter applies them too; they are re-exported here with the rest of the location rules.

use firecraft_model::{Category, Error, error_code};
pub use firecraft_ports::system::process::{
    EntryFacts, HostSystem, LocationRefusal, Owner, ProgramLocation, UNIX_FILE_NAME,
    WINDOWS_FILE_NAME, WINDOWS_FORBIDDEN, check_location, is_local_absolute,
};

/// The folders searched on macOS after `PATH`, in order: Homebrew on Apple silicon (KC-347) and
/// on Intel (KC-355).
pub const MACOS_FOLDERS: [&str; 4] = [
    "/opt/homebrew/bin",
    "/opt/homebrew/share/google-cloud-sdk/bin",
    "/usr/local/bin",
    "/usr/local/share/google-cloud-sdk/bin",
];

/// The folder of the interactive installer's default, inside the home folder (KC-348), searched
/// last on macOS.
pub const MACOS_HOME_FOLDER: &str = "google-cloud-sdk/bin";

/// `folder` joined with the file name of `gcloud`.
fn join(system: HostSystem, folder: &str) -> String {
    let (separators, separator, name): (&[char], char, &str) = match system {
        HostSystem::Windows => (&['\\', '/'], '\\', WINDOWS_FILE_NAME),
        HostSystem::MacOs | HostSystem::Linux => (&['/'], '/', UNIX_FILE_NAME),
    };
    let mut joined =
        String::with_capacity(folder.len().saturating_add(name.len()).saturating_add(1));
    joined.push_str(folder);
    if !folder.ends_with(separators) {
        joined.push(separator);
    }
    joined.push_str(name);
    joined
}

/// The places to look for `gcloud`, in order (CON-125): each entry of `path` (the value of
/// `PATH`) that is an absolute path on a local drive; on macOS then [`MACOS_FOLDERS`] and
/// [`MACOS_HOME_FOLDER`] under `home` when it is one. A place named twice is listed once.
///
/// Empty and relative entries are skipped, and so is every entry SEC-126 refuses as not on a
/// local drive (`\\server\share`, `\\?\`, `\\.\`, `\??\`, and elsewhere a leading `//`), before
/// anything is asked about it: asking whether `\\host\share\gcloud.cmd` exists would contact
/// that host. A candidate whose path the rules of [`check_location`] refuse for any other reason
/// is skipped too. A skipped entry never hides a later one.
///
/// On Windows a drive letter is taken by its text: an entry on a mapped network drive (`Z:\…`)
/// is still *asked* whether it holds `gcloud.cmd`, which reaches the share. The drive type is not
/// detected before asking, since that needs a call into the system that safe Rust does not have.
/// A location found there is refused when it is examined: its real path is the share's
/// (`\\?\UNC\…`), which is not on a local drive (SEC-126).
///
/// Every candidate is a [`ProgramLocation`], the only form in which the `Process` port takes a
/// path, so the adapter is never asked about a path that has not passed the rules. The search
/// itself ([`super::run::find`]) takes the first candidate that is a file. That candidate is then
/// examined ([`judge_ownership`] on macOS and Linux) and confirmed by the user before it is run.
#[must_use]
pub fn candidates(
    system: HostSystem,
    path: Option<&str>,
    home: Option<&str>,
) -> Vec<ProgramLocation> {
    let delimiter = match system {
        HostSystem::Windows => ';',
        HostSystem::MacOs | HostSystem::Linux => ':',
    };
    let mut folders: Vec<String> = Vec::new();
    for entry in path.unwrap_or_default().split(delimiter) {
        // Windows lets an entry be quoted, so that it can hold the delimiter.
        let entry = match system {
            HostSystem::Windows => entry
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .unwrap_or(entry),
            HostSystem::MacOs | HostSystem::Linux => entry,
        };
        if is_local_absolute(system, entry) {
            folders.push(entry.to_owned());
        }
    }
    if system == HostSystem::MacOs {
        folders.extend(super::unsettled::macos_fixed_folders(home));
    }
    let mut found: Vec<ProgramLocation> = Vec::new();
    for folder in &folders {
        let Ok(candidate) = ProgramLocation::new(system, &join(system, folder)) else {
            continue;
        };
        let seen = found.iter().any(|earlier| match system {
            HostSystem::Windows => earlier.as_str().eq_ignore_ascii_case(candidate.as_str()),
            HostSystem::MacOs | HostSystem::Linux => earlier.as_str() == candidate.as_str(),
        });
        if !seen {
            found.push(candidate);
        }
    }
    found
}

/// The folder that holds the file at `location`: the working directory `gcloud` is started in
/// (SEC-126). `None` for a location [`check_location`] refuses.
#[must_use]
pub fn working_directory(system: HostSystem, location: &str) -> Option<String> {
    ProgramLocation::new(system, location)
        .ok()
        .map(|location| location.folder().to_owned())
}

/// Why a location is refused for who owns or can change it (SEC-126).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OwnershipRefusal {
    /// The file, or a folder above it, belongs to an account other than the user or root.
    OwnedByAnotherAccount,
    /// The file, or a folder above it, can be written by everyone.
    WritableByEveryone,
}

impl OwnershipRefusal {
    /// The refusal as the application's error.
    #[must_use]
    pub const fn to_error(&self) -> Error {
        match self {
            Self::OwnedByAnotherAccount => Error::new(
                Category::InvalidInput,
                error_code!("auth.gcloud.location_owner"),
            ),
            Self::WritableByEveryone => Error::new(
                Category::InvalidInput,
                error_code!("auth.gcloud.location_writable"),
            ),
        }
    }
}

/// What the confirmation of an accepted location must say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OwnershipVerdict {
    /// A group can write to the file or to the folder that holds it: the confirmation says so.
    pub group_can_write: bool,
}

/// Judges the real path of a location on macOS and Linux (SEC-126): `file` is the resolved file,
/// `folders` every folder above it, the one that holds it first and the root last. On Windows
/// FireCraft does not examine this (SEC-126, a deliberate limit of M1).
///
/// # Errors
///
/// [`OwnershipRefusal::OwnedByAnotherAccount`] before [`OwnershipRefusal::WritableByEveryone`],
/// whichever entry it concerns.
pub fn judge_ownership(
    file: EntryFacts,
    folders: &[EntryFacts],
) -> Result<OwnershipVerdict, OwnershipRefusal> {
    let all = || std::iter::once(&file).chain(folders);
    if all().any(|entry| entry.owner == Owner::Other) {
        return Err(OwnershipRefusal::OwnedByAnotherAccount);
    }
    if all().any(|entry| entry.writable_by_everyone) {
        return Err(OwnershipRefusal::WritableByEveryone);
    }
    let holder_writable = folders
        .first()
        .is_some_and(|folder| folder.writable_by_group);
    Ok(OwnershipVerdict {
        group_can_write: file.writable_by_group || holder_writable,
    })
}

/// Whether `confirmation` confirms `location`: exactly its full path, as the CLI's
/// `--confirm <the location's full path>` gives it (SEC-124, SEC-126).
#[must_use]
pub fn confirms(location: &str, confirmation: &str) -> bool {
    !location.is_empty() && location == confirmation
}

#[cfg(test)]
mod tests;
