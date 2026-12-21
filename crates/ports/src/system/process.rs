//! What the `Process` port takes and gives (SEC-011, SEC-061, SEC-117, SEC-119, SEC-120,
//! SEC-126, CON-125).
//!
//! The rules a location must pass are here, beside the port, rather than in the sign-in logic, so
//! that the adapter applies them itself before it asks the file system anything or starts
//! anything: a [`ProgramLocation`] can only be made by [`ProgramLocation::new`], which refuses
//! what the rules refuse, and [`check_run`] refuses arguments that are not one of the fixed lists
//! of [`ALLOWED_ARGUMENTS`].
//!
//! Paths are handled as text, for a [`HostSystem`] given as an argument rather than the one this
//! code was built for, so that the rules of every system are decided, and tested, the same way
//! everywhere. A path that is not valid Unicode cannot be shown to the user for confirmation; the
//! adapter skips it.

use std::time::Duration;

use firecraft_model::{Category, Error, error_code, must_escape, text};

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

/// The characters refused anywhere in a Windows location, because `gcloud.cmd` is run through the
/// command interpreter (SEC-117, KC-354).
pub const WINDOWS_FORBIDDEN: [char; 8] = ['%', '^', '&', '|', '<', '>', '"', '!'];

/// The arguments that make `gcloud` print an access token (CON-021, KC-009).
pub const PRINT_TOKEN_ARGS: &[&str] = &["auth", "application-default", "print-access-token"];

/// The arguments that make `gcloud` print its version as JSON, to check that a location is the
/// Google Cloud CLI (SEC-118).
pub const VERSION_ARGS: &[&str] = &["version", "--format=json"];

/// The only argument lists the port accepts (SEC-011): constants, so that no text from the user
/// or from remote data reaches a command line.
pub const ALLOWED_ARGUMENTS: [&[&str]; 2] = [PRINT_TOKEN_ARGS, VERSION_ARGS];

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

/// Whether `path` is an absolute path on a local drive (SEC-126): on Windows `C:\…`, never
/// `\\server\share`, `\\?\…`, `\\.\…` or `\??\…`; elsewhere a path that begins with one `/`,
/// since two may name a network path (POSIX leaves it to the system).
#[must_use]
pub fn is_local_absolute(system: HostSystem, path: &str) -> bool {
    match system {
        HostSystem::Windows => is_drive_absolute(path),
        HostSystem::MacOs | HostSystem::Linux => path.starts_with('/') && !path.starts_with("//"),
    }
}

/// The prefix of a Windows path in its final, verbatim form (`\\?\`), as the system gives the
/// final path of an open file and the standard library's `canonicalize` returns it.
pub const WINDOWS_VERBATIM: &str = r"\\?\";

/// The real path of a Windows location, from the text of its final path (SEC-126, CON-125).
///
/// The system's final path follows links and junctions, gives a mapped network drive as
/// `\\?\UNC\server\share\…` and a `subst` drive as the drive it stands for. Only a final path on
/// a drive, `\\?\<letter>:\…`, is local: it becomes `<letter>:\…`, which passes
/// [`is_local_absolute`]. Every other form (`\\?\UNC\…`, a volume GUID, a device, or text not in
/// the verbatim form) is refused as not on a local drive. The real path must then pass every
/// rule a location passes ([`ProgramLocation::new`]); this function judges the form alone.
///
/// # Errors
///
/// [`LocationRefusal::NotLocalAbsolute`] for any form but a verbatim drive path.
pub fn windows_real_path(final_path: &str) -> Result<&str, LocationRefusal> {
    let rest = final_path
        .strip_prefix(WINDOWS_VERBATIM)
        .ok_or(LocationRefusal::NotLocalAbsolute)?;
    let mut chars = rest.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(letter), Some(':'), Some('\\')) if letter.is_ascii_alphabetic() => Ok(rest),
        _ => Err(LocationRefusal::NotLocalAbsolute),
    }
}

/// Why a location is refused by its text alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LocationRefusal {
    /// On Windows, a character the command interpreter would act on (SEC-117).
    ForbiddenCharacter(char),
    /// A control character, a format character (Unicode category Cf, which holds the controls
    /// that change the direction of text) or a line or paragraph separator, any of which could
    /// make the path shown for confirmation read as another (SEC-126, SEC-117).
    DisguisingCharacter,
    /// Not an absolute path on a local drive: relative, `\\server\share`, `\\?\` or `\\.\`, or
    /// elsewhere a path that begins with `//` (SEC-126).
    NotLocalAbsolute,
    /// The file is not `gcloud.cmd` on Windows, in any letter case, or exactly `gcloud`
    /// elsewhere (SEC-126).
    WrongFileName,
}

impl LocationRefusal {
    /// The refusal as the application's error, with the reason. The character itself is named
    /// only when it is one of the interpreter's: a disguising one would disguise the message.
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
                    _ => text!("other"),
                };
                Error::new(
                    Category::InvalidInput,
                    error_code!("auth.gcloud.location_character"),
                )
                .with_fact(text!("character"), character)
            }
            Self::DisguisingCharacter => Error::new(
                Category::InvalidInput,
                error_code!("auth.gcloud.location_character"),
            )
            .with_fact(text!("character"), text!("control")),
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

/// Checks a location by its text (SEC-117, SEC-126), in this order: the characters that disguise
/// a path (on every system), the interpreter's characters (on Windows), that it is an absolute
/// path on a local drive, and its file name.
///
/// The disguising characters are those [`must_escape`] names for shown text: the model keeps the
/// one list, of Unicode 16.0, that the log and every printed value use as well.
///
/// # Errors
///
/// The first [`LocationRefusal`] that applies.
pub fn check_location(system: HostSystem, location: &str) -> Result<(), LocationRefusal> {
    if location.chars().any(must_escape) {
        return Err(LocationRefusal::DisguisingCharacter);
    }
    if system == HostSystem::Windows
        && let Some(c) = location.chars().find(|c| WINDOWS_FORBIDDEN.contains(c))
    {
        return Err(LocationRefusal::ForbiddenCharacter(c));
    }
    if !is_local_absolute(system, location) {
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

/// A location of `gcloud` that passed [`check_location`]: the only form in which a path reaches
/// the port, so that nothing the rules refuse is ever looked at or started.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProgramLocation {
    system: HostSystem,
    path: String,
}

impl ProgramLocation {
    /// `path` as a location on `system`.
    ///
    /// # Errors
    ///
    /// The [`LocationRefusal`] of [`check_location`].
    pub fn new(system: HostSystem, path: &str) -> Result<Self, LocationRefusal> {
        check_location(system, path)?;
        Ok(Self {
            system,
            path: path.to_owned(),
        })
    }

    /// The system whose rules it passed.
    #[must_use]
    pub const fn system(&self) -> HostSystem {
        self.system
    }

    /// The full path, as the user confirms it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.path
    }

    /// The folder that holds the file: the working directory `gcloud` is started in (SEC-126).
    /// The root keeps its separator: `C:\` and `/`.
    #[must_use]
    pub fn folder(&self) -> &str {
        let at = self
            .path
            .rfind(|c| is_separator(self.system, c))
            .unwrap_or(0);
        let folder = self.path.get(..at).unwrap_or_default();
        match (self.system, folder.len()) {
            (HostSystem::Windows, 2) | (HostSystem::MacOs | HostSystem::Linux, 0) => {
                self.path.get(..=at).unwrap_or_default()
            }
            _ => folder,
        }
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

/// What a file looked like when it was examined, so that a change since its confirmation is seen
/// (SEC-126): its owner, its mode (on Windows its attributes), its size and the time it was last
/// modified. Two readings are compared whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    /// The owner's account number on macOS and Linux; `None` on Windows, where it is not read.
    pub owner: Option<u32>,
    /// The mode bits on macOS and Linux, the file attributes on Windows.
    pub mode: u32,
    /// The size in bytes.
    pub size: u64,
    /// The modification time, in nanoseconds since 1970, if the system gives one.
    pub modified: Option<i128>,
}

/// What the adapter found at a location (SEC-126). Nothing of the file's contents is read.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LocationFacts {
    /// The real path the location resolves to, links and junctions followed, which passed the
    /// same rules as a location: what is started (SEC-126). On Windows it is on a local drive
    /// ([`windows_real_path`]): a location whose final path is on a share is refused.
    pub real_path: ProgramLocation,
    /// On macOS and Linux the file, then every folder above it, the one that holds it first and
    /// the root last, read without following a link. `None` on Windows, where FireCraft does not
    /// examine who may write to the folder: a deliberate limit of M1 (SEC-126).
    pub ownership: Option<(EntryFacts, Vec<EntryFacts>)>,
    /// What the file looks like now.
    pub fingerprint: Fingerprint,
}

/// What the search for `gcloud` starts from (CON-125): the system, and the values of `PATH` and
/// of the home folder, each `None` when it is not set or is not valid Unicode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchInputs {
    /// Whose rules apply.
    pub system: HostSystem,
    /// The value of `PATH`.
    pub path: Option<String>,
    /// The user's home folder (macOS: `HOME`).
    pub home: Option<String>,
}

/// A file a variable of the environment names, and whether a file is there (CON-126).
#[derive(Clone, PartialEq, Eq)]
pub struct NamedFile {
    /// The path, as the variable gives it.
    pub path: String,
    /// Whether a regular file is at that path, judged by the path alone; `false` for a path whose
    /// text may name a place on the network, which is not looked at, so that no host is asked
    /// (CON-126).
    pub exists: bool,
}

impl std::fmt::Debug for NamedFile {
    // A path of the user's machine is kept out of `Debug` (SEC-041).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NamedFile")
            .field("path", &"<path>")
            .field("exists", &self.exists)
            .finish()
    }
}

/// The sign-ins already on the device that **Add connection** suggests (CON-126), found by path
/// only: no file is opened and nothing is started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignInFiles {
    /// Whether the Application Default Credentials file is where the Google Cloud CLI writes it
    /// (KC-007): `%APPDATA%\gcloud\application_default_credentials.json` on Windows,
    /// `$HOME/.config/gcloud/application_default_credentials.json` elsewhere.
    pub application_default_credentials: bool,
    /// The file `GOOGLE_APPLICATION_CREDENTIALS` names; `None` when the variable is not set.
    pub credentials_file: Option<NamedFile>,
}

/// One run of a program (SEC-011, SEC-061, SEC-119).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// What is started: by this absolute path, in the folder that holds it. The caller gives the
    /// real path of [`LocationFacts::real_path`] that it judged, never the location the user
    /// knows, so that what was examined is what is started (SEC-126).
    pub location: ProgramLocation,
    /// One of [`ALLOWED_ARGUMENTS`].
    pub args: &'static [&'static str],
    /// The most bytes read from each of standard output and standard error. A stream that passes
    /// it ends the program, and the run fails with [`codes::OUTPUT_LIMIT`].
    pub output_limit: usize,
    /// How long the program may run. When it is reached the program is ended, and the run fails
    /// with [`codes::TIME_LIMIT`].
    pub time_limit: Duration,
}

/// The codes of the port's own errors.
pub mod codes {
    use firecraft_model::{ErrorCode, error_code};

    /// The arguments are not one of the fixed lists, or hold a line break (SEC-011, KC-354).
    pub const ARGUMENTS_REFUSED: ErrorCode = error_code!("process.arguments_refused");
    /// The location was checked under the rules of another system.
    pub const WRONG_SYSTEM: ErrorCode = error_code!("process.wrong_system");
    /// Nothing is at the location, or it is not a regular file.
    pub const NOT_FOUND: ErrorCode = error_code!("process.not_found");
    /// The location could not be examined.
    pub const UNREADABLE: ErrorCode = error_code!("process.location_unreadable");
    /// The program could not be started.
    pub const START_FAILED: ErrorCode = error_code!("process.start_failed");
    /// A stream passed its limit, and the program was ended (SEC-061).
    pub const OUTPUT_LIMIT: ErrorCode = error_code!("process.output_limit");
    /// The time limit was reached, and the program was ended (SEC-119).
    pub const TIME_LIMIT: ErrorCode = error_code!("process.time_limit");
    /// The run was cancelled, and the program was ended (ARC-037, SEC-119).
    pub const CANCELLED: ErrorCode = error_code!("process.cancelled");
    /// The program could not be waited for or read.
    pub const FAILED: ErrorCode = error_code!("process.failed");
}

/// Checks a run before anything is started: the path to start, the real path the caller judged
/// ([`Run::location`]), was made under `system`'s rules, and the arguments are one of
/// [`ALLOWED_ARGUMENTS`], none holding a line break, which the standard library refuses for a
/// batch file (KC-354) and which would end a command line.
///
/// # Errors
///
/// `InvalidInput` with [`codes::WRONG_SYSTEM`] or [`codes::ARGUMENTS_REFUSED`].
pub fn check_run(system: HostSystem, run: &Run) -> Result<(), Error> {
    if run.location.system() != system {
        return Err(Error::new(Category::InvalidInput, codes::WRONG_SYSTEM));
    }
    let fixed = ALLOWED_ARGUMENTS.contains(&run.args);
    let breaks = run
        .args
        .iter()
        .any(|argument| argument.contains(['\r', '\n']));
    if !fixed || breaks {
        return Err(Error::new(Category::InvalidInput, codes::ARGUMENTS_REFUSED));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
