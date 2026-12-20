//! Build paths in release artifacts (SEC-089, KC-204).
//!
//! A release build embeds absolute paths of the machine that built it: the Cargo registry and the
//! toolchain under the user's home directory, the workspace, and the target directory, where build
//! scripts write generated sources. `--remap-path-prefix` rewrites those prefixes to fixed names
//! ([`rustflags`]); the profile setting that would do it (`trim-paths`) is not stable in Rust
//! 1.100. The release builds that `cargo xtask` runs, of the browser app and of the desktop app,
//! use these flags, and the build of the browser app (`cargo xtask wasm`) and [`run`] then search
//! the artifacts for any path of this machine that is left, so that a dependency or a new build
//! step that brings one back fails the build.
//!
//! How it searches ([`scan`]): each file is read four ways, as 8-bit text, as 8-bit text with
//! every percent-encoded byte (`%XX`) decoded once, as in a `file:` URL, and as UTF-16
//! little-endian from an even and from an odd byte (Windows keeps some strings in that form).
//! In each reading ASCII letters are lower-cased and every run of separators becomes one `/`: a
//! separator is `/`, `\`, and their percent-encoded forms once or twice over (`%2F`, `%5C`,
//! `%252F`, `%255C`). So `D:\work\firecraft`, `D:/work/firecraft`, `D:\work/firecraft`,
//! `D:\\\\work\\\\firecraft` (escaped twice), `D:%5Cwork%5Cfirecraft`, `/d/work/firecraft` (Git
//! Bash, MSYS), `/mnt/d/work/firecraft` (WSL), and `/D:/my%20work/firecraft` for a component
//! `my work` all read as `…/work/firecraft` or `…/my work/firecraft`.
//!
//! What is searched for ([`needles`]), in that reading:
//!
//! - each path of the machine (home, Cargo home, toolchain, workspace, target directory) by its
//!   named components after the root, joined by `/` and starting with one (`/work/firecraft`): a
//!   drive (`d:`), a verbatim or device prefix (`\\?\`, `\\.\`, and with them the `UNC` of
//!   `\\?\UNC\server\share`) and the root are left out, so that every way of writing what comes
//!   before them is found (a share is then found as `\\server\share` too);
//! - the 8.3 short name Windows may give each long component of those paths (`/progra~1`), with
//!   the suffixes `~1` to `~4`;
//! - the user name and the host name as a path component on their own (`/name/`), which also
//!   finds a home directory elsewhere than the one this process sees;
//! - the host name alone, when it is distinctive: at least eight characters with a digit or `-`.
//!
//! The host name is what the `hostname` program prints (it exists on Windows, macOS and Linux;
//! at most 256 bytes are read, and no shell runs it), else `COMPUTERNAME`, `HOSTNAME` or
//! `/etc/hostname`. Whatever is not searched for is said in the output ([`Search::notes`]);
//! with nothing at all to search for, the check reports that it did not run.
//!
//! Not searched for, and why:
//!
//! - the user name alone, and a short or plain host name alone: such a word (`runner`, `build`)
//!   also occurs in the remapped source paths and symbol names of dependencies (eframe's
//!   `WebRunner`), so the check would fail clean builds. Generic names ([`GENERIC_NAMES`]) and
//!   names under three characters are not searched for even as a component, for the same reason;
//! - a path with fewer than two named components, such as `/root`: too short to search for;
//! - 8.3 names past `~4`, which Windows makes from a hash of the long name that only the file
//!   system can tell (reading it needs the Windows API, and so `unsafe`);
//! - a case difference in a non-ASCII letter; separators escaped in other ways (`\u005c`,
//!   `\x5c`, HTML references, percent-encoding three times over); percent-encoding in UTF-16;
//!   other encodings (UTF-16 big-endian, UTF-32, a legacy code page) and compressed data: none
//!   of the build's tools writes paths that way. A path split across two strings, or with its
//!   components in another order, is not found either.

use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::ci::Ran;
use crate::{process, web};

/// The desktop app, whose release binary is searched.
const DESKTOP_PACKAGE: &str = "firecraft";

/// The most read of what `hostname` prints.
const MAX_HOST_OUTPUT: u64 = 256;

/// User and host names too common to search for, even as a path component: each is also the
/// name of a directory in some crate's sources, or of a build account.
pub const GENERIC_NAMES: &[&str] = &[
    "admin",
    "administrator",
    "build",
    "builder",
    "ci",
    "default",
    "dev",
    "docker",
    "home",
    "localhost",
    "root",
    "runner",
    "src",
    "target",
    "test",
    "ubuntu",
    "user",
    "users",
    "vagrant",
    "work",
];

/// The paths and names of this machine that a release artifact must not contain.
#[derive(Debug, Clone)]
pub struct Machine {
    pub home: PathBuf,
    pub cargo_home: PathBuf,
    pub sysroot: PathBuf,
    pub workspace: PathBuf,
    /// Cargo's target directory: `CARGO_TARGET_DIR`, or `target` in the workspace.
    pub target: PathBuf,
    /// The user name: the last component of the home directory.
    pub user: Option<String>,
    /// The host name: see the module documentation.
    pub host: Option<String>,
}

/// What the `hostname` program prints, trimmed: its first line, at most [`MAX_HOST_OUTPUT`]
/// bytes read. The program is stopped, by its handle, once that much is read.
fn hostname_program() -> Option<String> {
    let mut child = Command::new("hostname")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = Vec::new();
    let read = child
        .stdout
        .take()
        .map(|stdout| stdout.take(MAX_HOST_OUTPUT).read_to_end(&mut output));
    let _ = child.kill();
    let status = child.wait().ok()?;
    if !status.success() || !matches!(read, Some(Ok(_))) {
        return None;
    }
    host_from(&String::from_utf8_lossy(&output))
}

/// The host name in `text`: its first line without the space around it, if any is left.
fn host_from(text: &str) -> Option<String> {
    let line = text.lines().next().unwrap_or("");
    let name = line.trim_matches(|c: char| c.is_ascii_whitespace());
    (!name.is_empty()).then(|| name.to_owned())
}

impl Machine {
    pub fn here() -> Result<Self, String> {
        let home = std::env::home_dir()
            .filter(|home| !home.as_os_str().is_empty())
            .ok_or_else(|| String::from("cannot find the home directory"))?;
        let cargo_home = std::env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cargo"));
        let workspace = process::workspace_root()?;
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(|dir| workspace.join(dir))
            .unwrap_or_else(|| workspace.join("target"));
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| OsString::from("rustc"));
        let output = Command::new(rustc)
            .args(["--print", "sysroot"])
            .current_dir(&workspace)
            .output()
            .map_err(|error| format!("could not start `rustc --print sysroot`: {error}"))?;
        let sysroot = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !output.status.success() || sysroot.is_empty() {
            return Err(String::from("`rustc --print sysroot` failed"));
        }
        let user = home
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let host = hostname_program()
            .or_else(|| {
                ["COMPUTERNAME", "HOSTNAME"]
                    .iter()
                    .find_map(|variable| std::env::var(variable).ok())
                    .and_then(|host| host_from(&host))
            })
            .or_else(|| {
                std::fs::read_to_string("/etc/hostname")
                    .ok()
                    .and_then(|host| host_from(&host))
            });
        Ok(Self {
            home,
            cargo_home,
            sysroot: PathBuf::from(sysroot),
            workspace,
            target,
            user,
            host,
        })
    }
}

/// The value of `CARGO_ENCODED_RUSTFLAGS` for a release build: the remappings of KC-204, and the
/// target directory's when it is outside the workspace. When prefixes nest, rustc applies the last
/// one that matches, so the workspace, the most likely to sit inside another, comes last.
pub fn rustflags(machine: &Machine) -> String {
    let mut remaps = vec![
        (&machine.cargo_home, "/cargo"),
        (&machine.sysroot, "/rustc-sysroot"),
    ];
    if !machine.target.starts_with(&machine.workspace) {
        remaps.push((&machine.target, "/target"));
    }
    remaps.push((&machine.workspace, "/firecraft"));
    remaps
        .iter()
        .map(|(from, to)| format!("--remap-path-prefix={}={to}", from.display()))
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

/// The flag that links the C runtime into a Windows program, so that it starts on a PC without
/// the Visual C++ Redistributable (REL-011).
pub const CRT_STATIC: &str = "-Ctarget-feature=+crt-static";

/// Whether a build for `target` links the C runtime statically: only an MSVC Windows target has
/// a C runtime that a PC may lack.
pub fn links_crt_statically(target: &str) -> bool {
    target.ends_with("-windows-msvc")
}

/// Whether this machine, the target of a build without `--target`, is an MSVC Windows: xtask is
/// built for the machine it runs on.
pub const HOST_IS_WINDOWS_MSVC: bool = cfg!(all(windows, target_env = "msvc"));

/// The value of `CARGO_ENCODED_RUSTFLAGS` for a release build of the desktop app and the CLI for
/// `target`, or for this machine when there is none: the remappings of [`rustflags`], and on an
/// MSVC Windows [`CRT_STATIC`], so that the programs import no DLL of the Visual C++
/// Redistributable ([`crate::pe`] checks it). Rust reads the flags from one place only: an
/// environment `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` replaces `rustflags` of
/// `.cargo/config.toml`, so the flag is joined here with the remappings, not written there. The
/// browser app's build uses [`rustflags`] alone. Every release build of these programs that
/// `cargo xtask` starts (`package`, the `build paths` and `desktop` rows) passes this value, so
/// that cargo finds one row's build up to date in the next.
pub fn desktop_rustflags(machine: &Machine, target: Option<&str>) -> String {
    let static_crt = target.map_or(HOST_IS_WINDOWS_MSVC, links_crt_statically);
    let mut flags = rustflags(machine);
    if static_crt {
        flags.push('\u{1f}');
        flags.push_str(CRT_STATIC);
    }
    flags
}

/// The 8.3 short-name stem Windows gives a long file name: the name without dots, spaces and
/// characters a short name cannot hold, cut to six characters. `None` when the name is a valid
/// short name already, and so has no other.
fn short_stem(component: &str) -> Option<String> {
    let (base, extension) = match component.rsplit_once('.') {
        Some((base, extension)) if !base.is_empty() => (base, extension),
        _ => (component, ""),
    };
    let valid = |text: &str| {
        text.chars()
            .all(|c| c.is_ascii_alphanumeric() || "!#$%&'()-@^_`{}~".contains(c))
    };
    let fits = !base.is_empty()
        && base.len() <= 8
        && extension.len() <= 3
        && valid(base)
        && valid(extension);
    if fits {
        return None;
    }
    let stem: String = base
        .chars()
        .filter(|c| *c != '.' && *c != ' ')
        .map(|c| {
            if c.is_ascii_alphanumeric() || "!#$%&'()-@^_`{}~".contains(c) {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(6)
        .collect();
    (!stem.is_empty()).then_some(stem)
}

/// What is searched for, as [`scan`] reads a file, and what is not and why.
#[derive(Debug, Clone, Default)]
pub struct Search {
    /// Each in the reading [`scan`] makes of a file: lower case, separators as one `/`.
    pub needles: Vec<String>,
    /// What is not searched for, for the output.
    pub notes: Vec<String>,
}

/// The named components of a path's text, lower-cased: a drive, a verbatim prefix and the root
/// are left out. Counted on the text with both separators, so that the rule is the same whichever
/// system runs it.
fn components(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let parts: Vec<&str> = lower
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    // `\\?\UNC\server\share` is the verbatim form of `\\server\share`: its `UNC` is not a
    // component of the path.
    let skip = match parts.as_slice() {
        ["?" | ".", "unc", ..] => 2,
        _ => 0,
    };
    parts
        .into_iter()
        .skip(skip)
        .filter(|part| !part.ends_with(':') && !matches!(*part, "?" | "."))
        .map(str::to_owned)
        .collect()
}

/// The strings searched for: see the module documentation.
pub fn needles(machine: &Machine) -> Search {
    let mut search = Search::default();
    let mut add = |needle: String| {
        if !search.needles.contains(&needle) {
            search.needles.push(needle);
        }
    };
    for (what, path) in [
        ("home directory", &machine.home),
        ("workspace", &machine.workspace),
        ("Cargo home", &machine.cargo_home),
        ("toolchain", &machine.sysroot),
        ("target directory", &machine.target),
    ] {
        let components = components(&path.display().to_string());
        if components.len() < 2 {
            search.notes.push(format!(
                "the {what} has fewer than two named components, too few to search for"
            ));
            continue;
        }
        add(format!("/{}", components.join("/")));
        for component in &components {
            if let Some(stem) = short_stem(component) {
                for number in 1..=4 {
                    add(format!("/{stem}~{number}"));
                }
            }
        }
    }
    for (what, name, alone) in [
        ("user name", machine.user.as_deref(), false),
        ("host name", machine.host.as_deref(), true),
    ] {
        let Some(name) = name.map(str::to_ascii_lowercase) else {
            search
                .notes
                .push(format!("the {what} is unknown, so it is not searched for"));
            continue;
        };
        // A host name given with its domain is also searched for by its first label.
        let mut names = vec![name.clone()];
        if alone && let Some((label, _)) = name.split_once('.') {
            names.push(label.to_owned());
        }
        for name in names {
            if name.chars().count() < 3 || GENERIC_NAMES.contains(&name.as_str()) {
                search.notes.push(format!(
                    "the {what} {name:?} is too short or too common to search for"
                ));
                continue;
            }
            add(format!("/{name}/"));
            let distinctive =
                name.chars().count() >= 8 && name.chars().any(|c| c.is_ascii_digit() || c == '-');
            if alone && distinctive {
                add(name);
            }
        }
    }
    search
}

/// The separators [`reading`] turns into `/`, longest first, in lower case.
const SEPARATORS: &[&[u8]] = &[b"%255c", b"%252f", b"%5c", b"%2f", b"/", b"\\"];

/// `text` lower-cased in ASCII, with every run of separators as one `/`.
fn reading(text: &[u8]) -> Vec<u8> {
    reading_with_origins(text).0
}

/// [`reading`] of `text`, and for each byte of it the offset in `text` where it comes from, with
/// `text.len()` at the end: a run of separators comes from where the run starts.
fn reading_with_origins(text: &[u8]) -> (Vec<u8>, Vec<usize>) {
    let mut out = Vec::with_capacity(text.len());
    let mut origins = Vec::with_capacity(text.len().saturating_add(1));
    let mut at = 0_usize;
    while let Some(&byte) = text.get(at) {
        let separator = matches!(byte, b'/' | b'\\' | b'%')
            .then(|| {
                SEPARATORS.iter().find(|separator| {
                    text.get(at..at.saturating_add(separator.len()))
                        .is_some_and(|here| here.eq_ignore_ascii_case(separator))
                })
            })
            .flatten();
        match separator {
            Some(separator) => {
                if out.last() != Some(&b'/') {
                    out.push(b'/');
                    origins.push(at);
                }
                at = at.saturating_add(separator.len());
            }
            None => {
                out.push(byte.to_ascii_lowercase());
                origins.push(at);
                at = at.saturating_add(1);
            }
        }
    }
    origins.push(text.len());
    (out, origins)
}

/// A path of this machine as [`spans`] finds it: for each named component (see [`needles`]), the
/// ways it is written in [`reading`]: its long name, and the 8.3 short names of a long one.
#[derive(Debug, Clone)]
pub struct Pattern {
    components: Vec<Vec<String>>,
}

impl Pattern {
    /// The pattern of `path`, or `None` when it has no named component.
    pub fn of(path: &str) -> Option<Self> {
        let components: Vec<Vec<String>> = components(path)
            .into_iter()
            .map(|component| {
                let mut forms = vec![component.clone()];
                if let Some(stem) = short_stem(&component) {
                    forms.extend((1..=4).map(|number| format!("{stem}~{number}")));
                }
                forms
            })
            .collect();
        (!components.is_empty()).then_some(Self { components })
    }

    /// The length in [`reading`] of a match of components `from..` at `at`, the separator before
    /// each included, if they match there.
    fn match_at(&self, reading: &[u8], at: usize, from: usize) -> Option<usize> {
        let Some(forms) = self.components.get(from) else {
            // After the last component, the match must end with the component: a longer name
            // (`firecraft2` for `firecraft`) is another path.
            let next = reading.get(at);
            return (!next.is_some_and(|byte| byte.is_ascii_alphanumeric())).then_some(0);
        };
        if reading.get(at) != Some(&b'/') {
            return None;
        }
        let start = at.saturating_add(1);
        forms.iter().find_map(|form| {
            let end = start.saturating_add(form.len());
            if reading.get(start..end) != Some(form.as_bytes()) {
                return None;
            }
            self.match_at(reading, end, from.saturating_add(1))
                .map(|rest| rest.saturating_add(end.saturating_sub(at)))
        })
    }
}

/// Where `text` holds a path of `pattern`, as byte ranges of `text`, in the reading [`scan`] makes
/// of it: in any case, with any separators the reading knows, and with its components in long or
/// 8.3 short form. A drive in front of the match (`D:`, `D%3A`, the `/d` of Git Bash and MSYS and
/// the `/mnt/d` of WSL) belongs to it.
pub fn spans(text: &str, pattern: &Pattern) -> Vec<std::ops::Range<usize>> {
    let (reading, origins) = reading_with_origins(text.as_bytes());
    let mut found = Vec::new();
    let mut at = 0_usize;
    while at < reading.len() {
        let Some(length) = pattern.match_at(&reading, at, 0) else {
            at = at.saturating_add(1);
            continue;
        };
        let end = at.saturating_add(length);
        if let (Some(&start), Some(&stop)) = (origins.get(at), origins.get(end)) {
            found.push(with_drive(text, start)..stop);
        }
        at = end.max(at.saturating_add(1));
    }
    found
}

/// Where a path that starts at `start` in `text` starts with its drive, if it has one there.
fn with_drive(text: &str, start: usize) -> usize {
    let before = text.as_bytes().get(..start).unwrap_or_default();
    let ends_with = |suffix: &[u8]| {
        before.len() >= suffix.len()
            && before
                .get(before.len().saturating_sub(suffix.len())..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
    };
    // A letter that starts a word, so that `docs:` in `docs:/x` is not read as a drive.
    let letter_at = |index: usize| {
        before.get(index).is_some_and(u8::is_ascii_alphabetic)
            && index
                .checked_sub(1)
                .and_then(|previous| before.get(previous))
                .is_none_or(|byte| !byte.is_ascii_alphanumeric())
    };
    for colon in [&b":"[..], b"%3a"] {
        if ends_with(colon) {
            let letter = before.len().saturating_sub(colon.len()).checked_sub(1);
            if let Some(letter) = letter.filter(|&letter| letter_at(letter)) {
                return letter;
            }
        }
    }
    // `/d` before the path, and `/mnt` before that.
    let Some(letter) = before
        .len()
        .checked_sub(1)
        .filter(|&letter| letter_at(letter))
    else {
        return start;
    };
    let Some(slash) = letter
        .checked_sub(1)
        .filter(|&slash| matches!(before.get(slash), Some(b'/' | b'\\')))
    else {
        return start;
    };
    let mount = slash.saturating_sub(4);
    if slash >= 4
        && before
            .get(mount..slash)
            .is_some_and(|word| word.eq_ignore_ascii_case(b"/mnt"))
    {
        mount
    } else {
        slash
    }
}

/// `bytes` with every `%` followed by two hexadecimal digits replaced by the byte they encode,
/// once: `%20` by a space, `%C5%81` by the two bytes of `Ł` in UTF-8. `%255C` becomes `%5C`,
/// which [`reading`] then reads as a separator.
fn percent_decoded(bytes: &[u8]) -> Vec<u8> {
    let hex = |byte: u8| {
        char::from(byte)
            .to_digit(16)
            .and_then(|digit| u8::try_from(digit).ok())
    };
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0_usize;
    while let Some(&byte) = bytes.get(at) {
        let encoded = (byte == b'%')
            .then(|| {
                let high = hex(*bytes.get(at.saturating_add(1))?)?;
                let low = hex(*bytes.get(at.saturating_add(2))?)?;
                Some(high.wrapping_shl(4) | low)
            })
            .flatten();
        match encoded {
            Some(decoded) => {
                out.push(decoded);
                at = at.saturating_add(3);
            }
            None => {
                out.push(byte);
                at = at.saturating_add(1);
            }
        }
    }
    out
}

/// `bytes` read as UTF-16 little-endian from `offset`, as UTF-8; a unit that is no character
/// becomes U+FFFD.
fn utf16(bytes: &[u8], offset: usize) -> Vec<u8> {
    let units = bytes
        .get(offset..)
        .unwrap_or_default()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair));
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut buffer = [0_u8; 4];
    for c in char::decode_utf16(units) {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
    }
    out
}

/// How often `needle` occurs in `haystack`.
fn occurrences(haystack: &[u8], needle: &[u8]) -> usize {
    let Some((&first, rest)) = needle.split_first() else {
        return 0;
    };
    let mut count = 0_usize;
    let mut from = 0_usize;
    while let Some(offset) = haystack
        .get(from..)
        .and_then(|tail| tail.iter().position(|&byte| byte == first))
    {
        let at = from.saturating_add(offset).saturating_add(1);
        if haystack.get(at..at.saturating_add(rest.len())) == Some(rest) {
            count = count.saturating_add(1);
        }
        from = at;
    }
    count
}

/// The paths of this machine found in `bytes`, with how often each occurs, in the four readings
/// of the module documentation.
pub fn scan(bytes: &[u8], search: &Search) -> Vec<(String, usize)> {
    let readings = [
        reading(bytes),
        reading(&percent_decoded(bytes)),
        reading(&utf16(bytes, 0)),
        reading(&utf16(bytes, 1)),
    ];
    let mut found = Vec::new();
    for needle in &search.needles {
        let [plain, decoded, even, odd] = readings
            .each_ref()
            .map(|haystack| occurrences(haystack, needle.as_bytes()));
        // An occurrence that the plain and the decoded reading both find is one occurrence: the
        // larger of their two counts is taken.
        let count = plain.max(decoded).saturating_add(even).saturating_add(odd);
        if count > 0 {
            found.push((needle.clone(), count));
        }
    }
    found
}

/// What [`scan`] finds in each of `files`, as one line per path and file.
pub fn scan_files<'a>(
    files: impl IntoIterator<Item = (String, &'a [u8])>,
    search: &Search,
) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, bytes) in files {
        for (form, count) in scan(bytes, search) {
            problems.push(format!("{name} contains {form} ({count} times)"));
        }
    }
    problems
}

/// Prints what is not searched for, so that nothing is left out silently.
pub fn print_notes(search: &Search) {
    for note in &search.notes {
        println!("build-path search: {note}");
    }
}

/// The message for paths found in release artifacts.
pub fn failure(problems: &[String]) -> String {
    format!(
        "a release artifact contains a path of the machine that built it (SEC-089):\n  {}",
        problems.join("\n  ")
    )
}

/// The artifacts [`run`] searches: the desktop binary in `target`, and every file of the web
/// build.
fn artifacts(target: &Path, web_files: &[PathBuf]) -> Vec<PathBuf> {
    let mut artifacts = vec![
        target
            .join("release")
            .join(format!("{DESKTOP_PACKAGE}{}", std::env::consts::EXE_SUFFIX)),
    ];
    artifacts.extend_from_slice(web_files);
    artifacts
}

/// `cargo xtask wasm paths`, and the `build paths` row of `cargo xtask ci`: builds the browser app
/// (whose build searches its own files) and the desktop app for release with the remappings, and
/// fails if either still contains a path of this machine. With nothing to search for, it reports
/// that it did not run.
pub fn run() -> Result<Ran, String> {
    let machine = Machine::here()?;
    let search = needles(&machine);
    print_notes(&search);
    if search.needles.is_empty() {
        return Ok(Ran::NotRun(String::from(
            "nothing to search for: every path of this machine is too short and its user and \
             host names are unknown or too common",
        )));
    }

    let web = web::build()?;
    let flags = desktop_rustflags(&machine, None);
    println!("Building {DESKTOP_PACKAGE} for release with the build paths remapped (KC-204)");
    let status = process::cargo_command(&[
        "build",
        "--release",
        "--locked",
        "--package",
        DESKTOP_PACKAGE,
    ])?
    .env("CARGO_ENCODED_RUSTFLAGS", &flags)
    .status()
    .map_err(|error| format!("could not start the release build: {error}"))?;
    if !status.success() {
        return Err(format!(
            "the release build of {DESKTOP_PACKAGE} failed ({status})"
        ));
    }

    let web_files = if web == Ran::Passed {
        web::files_on_disk()?
    } else {
        Vec::new()
    };
    let mut read = Vec::new();
    for artifact in artifacts(&machine.target, &web_files) {
        let bytes = std::fs::read(&artifact)
            .map_err(|error| format!("cannot read {}: {error}", artifact.display()))?;
        read.push((shown(&artifact, &machine.workspace), bytes));
    }
    let problems = scan_files(
        read.iter()
            .map(|(name, bytes)| (name.clone(), bytes.as_slice())),
        &search,
    );
    if !problems.is_empty() {
        return Err(failure(&problems));
    }
    for (name, bytes) in &read {
        println!("{name}: {} bytes, no path of this machine", bytes.len());
    }
    // The program the `desktop` row then tests must start on any supported Windows, also one
    // without the Visual C++ Redistributable (REL-011).
    if HOST_IS_WINDOWS_MSVC && let Some((name, bytes)) = read.first() {
        crate::pe::check_program(name, bytes)?;
    }
    Ok(match web {
        Ran::Passed => Ran::Passed,
        Ran::NotRun(reason) => Ran::NotRun(format!(
            "the desktop app has no build path, but the browser app was not built: {reason}"
        )),
    })
}

/// A path for the output, relative to the workspace where it is inside it, so that the check's own
/// output does not print a path of this machine for no reason.
fn shown(path: &Path, workspace: &Path) -> String {
    path.strip_prefix(workspace)
        .unwrap_or(path)
        .display()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        Machine, artifacts, desktop_rustflags, host_from, needles, rustflags, scan, scan_files,
        short_stem,
    };
    use firecraft_testkit::covers;
    use std::path::{Path, PathBuf};

    fn windows_machine() -> Machine {
        Machine {
            home: PathBuf::from(r"C:\Users\Builder"),
            cargo_home: PathBuf::from(r"C:\Users\Builder\.cargo"),
            sysroot: PathBuf::from(r"C:\Users\Builder\.rustup\toolchains\stable"),
            workspace: PathBuf::from(r"D:\work\firecraft"),
            // Joined, not written out: only Windows reads `\` as a separator, and on the other
            // systems a target written with it would not count as inside the workspace.
            target: PathBuf::from(r"D:\work\firecraft").join("target"),
            user: Some(String::from("Builder")),
            host: None,
        }
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn remaps_the_registry_the_toolchain_and_the_workspace() {
        covers!("SEC-089");
        let flags = rustflags(&windows_machine());
        let flags: Vec<&str> = flags.split('\u{1f}').collect();
        assert_eq!(
            flags,
            [
                r"--remap-path-prefix=C:\Users\Builder\.cargo=/cargo",
                r"--remap-path-prefix=C:\Users\Builder\.rustup\toolchains\stable=/rustc-sysroot",
                r"--remap-path-prefix=D:\work\firecraft=/firecraft",
            ]
        );
    }

    #[test]
    fn the_windows_programs_link_the_c_runtime_in_and_nothing_else_does() {
        covers!("REL-011");
        let machine = windows_machine();
        let remaps = rustflags(&machine);
        let windows = desktop_rustflags(&machine, Some("x86_64-pc-windows-msvc"));
        assert_eq!(
            windows,
            format!("{remaps}\u{1f}-Ctarget-feature=+crt-static")
        );
        assert_eq!(
            desktop_rustflags(&machine, Some("aarch64-pc-windows-msvc")),
            windows
        );
        for other in [
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "x86_64-unknown-linux-gnu",
            "x86_64-pc-windows-gnu",
        ] {
            assert_eq!(desktop_rustflags(&machine, Some(other)), remaps, "{other}");
        }
        // Without a target, the build is for this machine.
        let host = desktop_rustflags(&machine, None);
        assert_eq!(host == windows, cfg!(all(windows, target_env = "msvc")));
    }

    #[test]
    fn remaps_and_searches_a_target_directory_outside_the_workspace() {
        covers!("SEC-089");
        let machine = Machine {
            target: PathBuf::from(r"E:\cache\cargo-target"),
            ..windows_machine()
        };
        let flags = rustflags(&machine);
        let flags: Vec<&str> = flags.split('\u{1f}').collect();
        assert_eq!(
            flags[2],
            r"--remap-path-prefix=E:\cache\cargo-target=/target"
        );
        assert_eq!(
            flags[3],
            r"--remap-path-prefix=D:\work\firecraft=/firecraft"
        );
        let needles = needles(&machine);
        assert!(
            !scan(
                br"E:\cache\cargo-target\release\build\x\out\gen.rs",
                &needles
            )
            .is_empty()
        );
    }

    #[test]
    fn finds_a_path_of_the_machine_in_any_case_separator_escape_and_encoding() {
        covers!("SEC-089");
        let needles = needles(&windows_machine());
        let clean = b"panicked at /cargo/registry/src/x/lib.rs and /firecraft/src/main.rs";
        assert!(scan(clean, &needles).is_empty());
        for dirty in [
            b"at C:\\Users\\Builder\\.cargo\\registry\\src\\lib.rs".to_vec(),
            b"at c:/users/builder/.cargo/registry/src/lib.rs".to_vec(),
            b"file d:\\WORK\\firecraft\\target\\release\\deps\\x.pdb".to_vec(),
            // Escaped, as `Debug` or JSON writes a Windows path.
            br#"{"path":"D:\\work\\firecraft\\src"}"#.to_vec(),
            utf16(r"C:\Users\Builder"),
        ] {
            assert!(
                !scan(&dirty, &needles).is_empty(),
                "{}",
                String::from_utf8_lossy(&dirty)
            );
        }
    }

    #[test]
    fn finds_a_non_ascii_path_in_utf_16() {
        covers!("SEC-089");
        // `Ł` is U+0141: its UTF-16 code unit holds the byte of `A`, which lower-casing the
        // haystack byte by byte turns into `a`.
        let machine = Machine {
            home: PathBuf::from(r"C:\Users\Łukasz"),
            cargo_home: PathBuf::from(r"C:\Users\Łukasz\.cargo"),
            sysroot: PathBuf::from(r"C:\Users\Łukasz\.rustup\toolchains\stable"),
            user: Some(String::from("Łukasz")),
            ..windows_machine()
        };
        let needles = needles(&machine);
        assert!(!scan(&utf16(r"C:\Users\Łukasz\AppData"), &needles).is_empty());
        assert!(!scan(r"C:\Users\Łukasz\AppData".as_bytes(), &needles).is_empty());
    }

    #[test]
    fn finds_a_short_name_of_a_long_component() {
        covers!("SEC-089");
        assert_eq!(short_stem("Workshops").as_deref(), Some("worksh"));
        assert_eq!(short_stem(".rustup").as_deref(), Some("rustup"));
        assert_eq!(short_stem("My Files").as_deref(), Some("myfile"));
        assert_eq!(short_stem("Builder"), None);
        assert_eq!(short_stem("notes.txt"), None);
        let machine = Machine {
            workspace: PathBuf::from(r"D:\Workshops\firecraft"),
            target: PathBuf::from(r"D:\Workshops\firecraft").join("target"),
            ..windows_machine()
        };
        let needles = needles(&machine);
        for dirty in [
            br"D:\WORKSH~1\firecraft\src\main.rs".as_slice(),
            br"C:\Users\Builder\RUSTUP~1\toolchains".as_slice(),
            br"D:/worksh~2/firecr~1".as_slice(),
        ] {
            assert!(
                !scan(dirty, &needles).is_empty(),
                "{}",
                String::from_utf8_lossy(dirty)
            );
        }
    }

    #[test]
    fn finds_the_user_and_host_name_on_their_own_but_not_a_generic_one() {
        covers!("SEC-089");
        let machine = Machine {
            user: Some(String::from("Avery")),
            host: Some(String::from("DESKTOP-7Q2X9")),
            ..windows_machine()
        };
        let needles = needles(&machine);
        for dirty in [
            br"\\fileserver\homes\avery\notes".as_slice(),
            br"/mnt/c/Users/Avery/src".as_slice(),
            br#""E:\\Avery\\x""#.as_slice(),
            b"built on desktop-7q2x9 at noon".as_slice(),
        ] {
            assert!(
                !scan(dirty, &needles).is_empty(),
                "{}",
                String::from_utf8_lossy(dirty)
            );
        }
        // The user name alone is not searched for.
        assert!(scan(b"AveryWidget::new", &needles).is_empty());
        let generic = Machine {
            user: Some(String::from("runner")),
            host: Some(String::from("build")),
            ..windows_machine()
        };
        let generic_needles = super::needles(&generic);
        assert!(
            scan(
                b"/cargo/registry/src/x/src/runner/mod.rs and src/build/x.rs",
                &generic_needles
            )
            .is_empty()
        );
    }

    #[test]
    fn finds_the_workspace_written_without_its_drive_or_with_other_separators() {
        covers!("SEC-089");
        // None of these was found when the search looked for the path
        // with its drive and one kind of separator.
        let search = needles(&windows_machine());
        for dirty in [
            "/d/work/firecraft/src/main.rs",
            "/mnt/d/work/firecraft/src/main.rs",
            r"D:\work/firecraft/src/main.rs",
            r"D:/work\firecraft",
            "D:%5Cwork%5Cfirecraft",
            "d%3A%2Fwork%2ffirecraft",
            "D:%255Cwork%255Cfirecraft",
            r"D:\\\\work\\\\firecraft",
            r"\\?\D:\work\firecraft\src",
            r"D:\/work\/firecraft",
            "C://Users//Builder//.cargo",
        ] {
            assert!(!scan(dirty.as_bytes(), &search).is_empty(), "{dirty}");
            assert!(!scan(&utf16(dirty), &search).is_empty(), "UTF-16 {dirty}");
            // UTF-16 from an odd byte, as inside a binary.
            let odd = [b"x".as_slice(), &utf16(dirty)].concat();
            assert!(!scan(&odd, &search).is_empty(), "UTF-16, odd {dirty}");
        }
        // Generic single names are still not searched for: `work` and `firecraft` alone pass.
        assert!(scan(b"/firecraft/src/work/x.rs and work/firecraft-ui", &search).is_empty());
    }

    #[test]
    fn finds_a_percent_encoded_component_and_a_verbatim_unc_path() {
        covers!("SEC-089");
        let machine = Machine {
            home: PathBuf::from(r"C:\Users\Łukasz"),
            cargo_home: PathBuf::from(r"C:\Users\Łukasz\.cargo"),
            sysroot: PathBuf::from(r"C:\Users\Łukasz\.rustup\toolchains\stable"),
            workspace: PathBuf::from(r"D:\my work\firecraft"),
            target: PathBuf::from(r"D:\my work\firecraft").join("target"),
            user: Some(String::from("Łukasz")),
            ..windows_machine()
        };
        let search = needles(&machine);
        for dirty in [
            "file:///D:/my%20work/firecraft/src/main.rs",
            "file:///C:/Users/%C5%81ukasz/.cargo/registry",
            "file:///c:/users/%c5%81ukasz/AppData",
            "D:%5Cmy%20work%5Cfirecraft",
        ] {
            assert!(!scan(dirty.as_bytes(), &search).is_empty(), "{dirty}");
        }
        // A workspace on a share, as the verbatim path `\\?\UNC\…` names it, is found in its
        // plain form as well.
        let share = Machine {
            workspace: PathBuf::from(r"\\?\UNC\fileserver\work\firecraft"),
            target: PathBuf::from(r"\\?\UNC\fileserver\work\firecraft").join("target"),
            ..windows_machine()
        };
        let search = needles(&share);
        assert!(
            search
                .needles
                .contains(&String::from("/fileserver/work/firecraft")),
            "{:?}",
            search.needles
        );
        for dirty in [
            r"\\fileserver\work\firecraft\src\main.rs",
            r"\\?\UNC\fileserver\work\firecraft\src",
            "//fileserver/work/firecraft",
        ] {
            assert!(!scan(dirty.as_bytes(), &search).is_empty(), "{dirty}");
        }
        // A `%` that encodes nothing, or a percent-encoded text that names no path, is not found.
        assert!(scan(b"100% done, %zz, %4", &search).is_empty());
        assert!(scan(b"/firecraft/src%2Fmain.rs", &search).is_empty());
    }

    #[test]
    fn says_what_it_does_not_search_for() {
        covers!("SEC-089");
        // Nothing is left out silently.
        let unknown = Machine {
            user: None,
            host: None,
            ..windows_machine()
        };
        let notes = needles(&unknown).notes;
        assert!(
            notes
                .iter()
                .any(|note| note.contains("user name is unknown")),
            "{notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|note| note.contains("host name is unknown")),
            "{notes:?}"
        );
        let short = Machine {
            home: PathBuf::from("/root"),
            cargo_home: PathBuf::from("/c"),
            sysroot: PathBuf::from("/s"),
            workspace: PathBuf::from("/w"),
            target: PathBuf::from("/t"),
            user: Some(String::from("ab")),
            host: Some(String::from("runner")),
        };
        let search = needles(&short);
        assert!(search.needles.is_empty(), "{:?}", search.needles);
        assert!(
            search
                .notes
                .iter()
                .any(|note| note.contains("home directory has fewer")),
            "{:?}",
            search.notes
        );
        assert!(
            search
                .notes
                .iter()
                .any(|note| note.contains("\"runner\" is too short or too common")),
            "{:?}",
            search.notes
        );
        let domain = Machine {
            host: Some(String::from("build-7q2x9.corp.example")),
            ..windows_machine()
        };
        let search = needles(&domain);
        assert!(search.needles.contains(&String::from("build-7q2x9")));
        assert!(
            search
                .needles
                .contains(&String::from("/build-7q2x9.corp.example/"))
        );
    }

    #[test]
    fn reads_the_host_name_from_the_first_line_printed() {
        covers!("SEC-089");
        assert_eq!(
            host_from("DESKTOP-7Q2X9\r\n").as_deref(),
            Some("DESKTOP-7Q2X9")
        );
        assert_eq!(
            host_from("  ci-host-01\nmore\n").as_deref(),
            Some("ci-host-01")
        );
        assert_eq!(host_from("\n"), None);
        assert_eq!(host_from(""), None);
    }

    #[test]
    fn counts_every_occurrence_once() {
        covers!("SEC-089");
        let needles = needles(&windows_machine());
        let found = scan(b"D:/work/firecraft/a D:/work/firecraft/b", &needles);
        assert_eq!(found, [(String::from("/work/firecraft"), 2)]);
    }

    #[test]
    fn a_home_directory_too_short_to_search_for_is_left_out() {
        covers!("SEC-089");
        let machine = Machine {
            home: PathBuf::from("/root"),
            cargo_home: PathBuf::from("/root/.cargo"),
            sysroot: PathBuf::from("/root/.rustup/toolchains/stable"),
            workspace: PathBuf::from("/src"),
            target: PathBuf::from("/src/target"),
            user: Some(String::from("root")),
            host: None,
        };
        let needles = needles(&machine);
        assert!(scan(b"/root/bin and /src/lib.rs", &needles).is_empty());
        assert!(!scan(b"/root/.cargo/registry", &needles).is_empty());
    }

    #[test]
    fn searches_the_desktop_binary_and_every_file_of_the_web_build() {
        covers!("SEC-089");
        let web = [
            PathBuf::from("dist/index.html"),
            PathBuf::from("dist/app-0123456789abcdef.js"),
            PathBuf::from("dist/app-0123456789abcdef_bg.wasm"),
        ];
        let chosen = artifacts(Path::new("target"), &web);
        for file in &web {
            assert!(
                chosen.contains(file),
                "{file:?} is not searched: {chosen:?}"
            );
        }
        assert!(chosen[0].starts_with("target/release"));
        let needles = needles(&windows_machine());
        let files: Vec<(String, &[u8])> = vec![
            (String::from("index.html"), b"clean".as_slice()),
            (String::from("app.js"), b"clean".as_slice()),
            (
                String::from("app_bg.wasm"),
                br"C:\Users\Builder\.cargo\x".as_slice(),
            ),
        ];
        let problems = scan_files(files, &needles);
        assert!(!problems.is_empty());
        assert!(
            problems
                .iter()
                .all(|problem| problem.starts_with("app_bg.wasm contains ")),
            "{problems:?}"
        );
    }
}
