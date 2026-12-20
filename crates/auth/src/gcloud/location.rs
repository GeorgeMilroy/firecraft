//! Where `gcloud` is looked for, and which locations are refused (CON-125, SEC-117, SEC-126).
//!
//! Paths are handled as text, for a [`HostSystem`] given as an argument rather than the one this
//! code was built for, so that the rules of every system are decided, and tested, the same way
//! everywhere. A `PATH` entry or a location that is not valid Unicode cannot be shown to the user
//! for confirmation; the adapter skips it.

use firecraft_model::{Category, Error, error_code, text};

/// The operating system whose rules apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostSystem {
    /// Windows: `gcloud.cmd`, a batch file (KC-088), and `;` between `PATH` entries.
    Windows,
    /// macOS: `gcloud`, and the fixed locations of CON-125, where an app started from Finder
    /// does not get the shell's `PATH` (KC-356).
    MacOs,
    /// Linux and other Unix systems: `gcloud`.
    Linux,
}

/// The file name of `gcloud` on Windows, compared without regard to letter case (SEC-126).
pub const WINDOWS_FILE_NAME: &str = "gcloud.cmd";

/// The file name of `gcloud` elsewhere, compared exactly (SEC-126).
pub const UNIX_FILE_NAME: &str = "gcloud";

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

/// The characters refused anywhere in a Windows location, because `gcloud.cmd` is run through the
/// command interpreter (SEC-117, KC-354).
pub const WINDOWS_FORBIDDEN: [char; 8] = ['%', '^', '&', '|', '<', '>', '"', '!'];

const fn is_separator(system: HostSystem, c: char) -> bool {
    match system {
        HostSystem::Windows => c == '\\' || c == '/',
        HostSystem::MacOs | HostSystem::Linux => c == '/',
    }
}

/// Whether `path` starts with a drive letter, a colon and a separator: `C:\`.
fn is_drive_absolute(path: &str) -> bool {
    let mut chars = path.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(letter), Some(':'), Some('\\' | '/')) if letter.is_ascii_alphabetic()
    )
}

/// Whether `path` starts with two separators: `\\server\share`, `\\?\…` or `\\.\…`.
fn is_unc_or_device(path: &str) -> bool {
    let mut chars = path.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some('\\' | '/'), Some('\\' | '/'))
    )
}

/// Whether a `PATH` entry is absolute, and so searched (CON-125).
fn is_absolute_entry(system: HostSystem, entry: &str) -> bool {
    match system {
        HostSystem::Windows => is_drive_absolute(entry) || is_unc_or_device(entry),
        HostSystem::MacOs | HostSystem::Linux => entry.starts_with('/'),
    }
}

/// `folder` joined with the file name of `gcloud`.
fn join(system: HostSystem, folder: &str) -> String {
    let (separator, name) = match system {
        HostSystem::Windows => ('\\', WINDOWS_FILE_NAME),
        HostSystem::MacOs | HostSystem::Linux => ('/', UNIX_FILE_NAME),
    };
    let mut joined =
        String::with_capacity(folder.len().saturating_add(name.len()).saturating_add(1));
    joined.push_str(folder);
    if !folder.ends_with(|c| is_separator(system, c)) {
        joined.push(separator);
    }
    joined.push_str(name);
    joined
}

/// The places to look for `gcloud`, in order (CON-125): each absolute entry of `path` (the value
/// of `PATH`), skipping empty and relative entries; on macOS then [`MACOS_FOLDERS`] and
/// [`MACOS_HOME_FOLDER`] under `home` when it is absolute. A place named twice is listed once.
///
/// The adapter takes the first candidate that exists as a file. That candidate is then checked
/// with [`check_location`] and, on macOS and Linux, [`judge_ownership`], and confirmed by the user,
/// before it is run.
#[must_use]
pub fn candidates(system: HostSystem, path: Option<&str>, home: Option<&str>) -> Vec<String> {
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
        if !entry.is_empty() && is_absolute_entry(system, entry) {
            folders.push(entry.to_owned());
        }
    }
    if system == HostSystem::MacOs {
        folders.extend(MACOS_FOLDERS.iter().map(|folder| (*folder).to_owned()));
        if let Some(home) = home.filter(|home| home.starts_with('/')) {
            folders.push(format!(
                "{}/{MACOS_HOME_FOLDER}",
                home.trim_end_matches('/')
            ));
        }
    }
    let mut found: Vec<String> = Vec::new();
    for candidate in folders.iter().map(|folder| join(system, folder)) {
        let seen = found.iter().any(|earlier| match system {
            HostSystem::Windows => earlier.eq_ignore_ascii_case(&candidate),
            HostSystem::MacOs | HostSystem::Linux => *earlier == candidate,
        });
        if !seen {
            found.push(candidate);
        }
    }
    found
}

/// Why a location is refused by its text alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LocationRefusal {
    /// On Windows, a character the command interpreter would act on (SEC-117), or a control
    /// character, which ends a command line.
    ForbiddenCharacter(char),
    /// Not an absolute path on a local drive: relative, `\\server\share`, `\\?\` or `\\.\`
    /// (SEC-126).
    NotLocalAbsolute,
    /// The file is not `gcloud.cmd` on Windows, in any letter case, or exactly `gcloud`
    /// elsewhere (SEC-126).
    WrongFileName,
}

impl LocationRefusal {
    /// The refusal as the application's error, with the reason.
    #[must_use]
    pub fn to_error(&self) -> Error {
        match *self {
            Self::ForbiddenCharacter(c) => {
                let character = match c {
                    '%' => text!("%"),
                    '^' => text!("^"),
                    '&' => text!("&"),
                    '|' => text!("|"),
                    '<' => text!("<"),
                    '>' => text!(">"),
                    '"' => text!("\""),
                    '!' => text!("!"),
                    _ => text!("control"),
                };
                Error::new(
                    Category::InvalidInput,
                    error_code!("auth.gcloud.location_character"),
                )
                .with_fact(text!("character"), character)
            }
            Self::NotLocalAbsolute => Error::new(
                Category::InvalidInput,
                error_code!("auth.gcloud.location_not_local"),
            ),
            Self::WrongFileName => Error::new(
                Category::InvalidInput,
                error_code!("auth.gcloud.location_file_name"),
            ),
        }
    }
}

/// The file name: what follows the last separator.
fn file_name(system: HostSystem, location: &str) -> &str {
    location
        .rsplit(|c| is_separator(system, c))
        .next()
        .unwrap_or(location)
}

/// Checks a location by its text (SEC-117, SEC-126), in this order: the characters, that it is an
/// absolute path on a local drive, and its file name.
///
/// # Errors
///
/// The first [`LocationRefusal`] that applies.
pub fn check_location(system: HostSystem, location: &str) -> Result<(), LocationRefusal> {
    if system == HostSystem::Windows
        && let Some(c) = location
            .chars()
            .find(|c| WINDOWS_FORBIDDEN.contains(c) || c.is_control())
    {
        return Err(LocationRefusal::ForbiddenCharacter(c));
    }
    let local_absolute = match system {
        HostSystem::Windows => is_drive_absolute(location),
        // Two leading slashes may name a network path (POSIX leaves it to the system).
        HostSystem::MacOs | HostSystem::Linux => {
            location.starts_with('/') && !location.starts_with("//")
        }
    };
    if !local_absolute {
        return Err(LocationRefusal::NotLocalAbsolute);
    }
    let name = file_name(system, location);
    let right_name = match system {
        HostSystem::Windows => name.eq_ignore_ascii_case(WINDOWS_FILE_NAME),
        HostSystem::MacOs | HostSystem::Linux => name == UNIX_FILE_NAME,
    };
    if !right_name {
        return Err(LocationRefusal::WrongFileName);
    }
    Ok(())
}

/// The folder that holds the file at `location`: the working directory `gcloud` is started in
/// (SEC-126). `None` for a location [`check_location`] refuses.
#[must_use]
pub fn working_directory(system: HostSystem, location: &str) -> Option<&str> {
    check_location(system, location).ok()?;
    let at = location.rfind(|c| is_separator(system, c))?;
    let folder = location.get(..at)?;
    // The root keeps its separator: `C:\` and `/`.
    match (system, folder) {
        (HostSystem::Windows, drive) if drive.len() == 2 => location.get(..=at),
        (HostSystem::MacOs | HostSystem::Linux, "") => Some("/"),
        _ => Some(folder),
    }
}

/// Who owns a file or a folder, as far as SEC-126 cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// The user FireCraft runs as.
    User,
    /// The superuser.
    Root,
    /// Any other account.
    Other,
}

/// What the adapter found about one file or folder on the real path of a location.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EntryFacts {
    /// Its owner.
    pub owner: Owner,
    /// Whether every account can write to it.
    pub writable_by_everyone: bool,
    /// Whether its group can write to it.
    pub writable_by_group: bool,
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
