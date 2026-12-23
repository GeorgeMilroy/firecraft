//! Build paths in release artifacts (SEC-089, KC-204).
//!
//! A release build embeds absolute paths of the machine that built it: the Cargo registry and the
//! toolchain under the user's home directory, the workspace, and the target directory, where build
//! scripts write generated sources. `--remap-path-prefix` rewrites those prefixes to fixed names
//! ([`rustflags`]); the profile setting that would do it (`trim-paths`) is not stable in Rust
//! 1.100. The flags reach `rustc` only: C code (`aws-lc-sys`) keeps its source file names in what
//! `__FILE__` gives. GCC and Clang get `-ffile-prefix-map` from that crate's build script; `cl`,
//! on an MSVC Windows target, gets `/d1trimfile` for the same prefixes from [`c_trim_env`]. The
//! release builds that `cargo xtask` runs, of the browser app and of every program a release
//! ships ([`build_programs`]), use these, and the build of the browser app (`cargo xtask wasm`)
//! and [`run`] then search the artifacts for any path of this machine that is left, so that a
//! dependency or a new build step that brings one back fails the build.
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

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::ci::Ran;
use crate::{process, web};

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
    remaps(machine)
        .iter()
        .map(|(from, to)| format!("--remap-path-prefix={}={to}", from.display()))
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

/// The prefixes a release build takes out of what it embeds, and the fixed name each becomes in
/// Rust code ([`rustflags`]): the Cargo home, the toolchain, the target directory when it is
/// outside the workspace, and the workspace, last. The C compiler of an MSVC target trims the
/// same prefixes ([`c_trim_env`]), so that the two cannot drift apart.
fn remaps(machine: &Machine) -> Vec<(&Path, &'static str)> {
    let mut remaps = vec![
        (machine.cargo_home.as_path(), "/cargo"),
        (machine.sysroot.as_path(), "/rustc-sysroot"),
    ];
    if !machine.target.starts_with(&machine.workspace) {
        remaps.push((machine.target.as_path(), "/target"));
    }
    remaps.push((machine.workspace.as_path(), "/firecraft"));
    remaps
}

/// The MSVC Windows targets whose C code the `cc` crate compiles with `cl`, and so whose
/// `__FILE__` only `/d1trimfile` trims: 64-bit and 32-bit x86. On 64-bit Arm,
/// `aws-lc-sys` compiles with `clang-cl` instead, which is not known to read the option; no
/// release is built for it.
pub fn compiles_c_with_cl(target: &str) -> bool {
    matches!(target, "x86_64-pc-windows-msvc" | "i686-pc-windows-msvc")
}

/// This machine's target triple when it is one of [`compiles_c_with_cl`]'s: the target of a build
/// without `--target`. xtask is built for the machine it runs on.
pub const HOST_CL_TARGET: Option<&str> =
    if cfg!(all(windows, target_env = "msvc", target_arch = "x86_64")) {
        Some("x86_64-pc-windows-msvc")
    } else if cfg!(all(windows, target_env = "msvc", target_arch = "x86")) {
        Some("i686-pc-windows-msvc")
    } else {
        None
    };

/// The option of `cl` that takes `prefix` off the start of the source file names it embeds
/// (`__FILE__`, which the C sources of `aws-lc-sys` put in the error records a program carries),
/// as an item of a flags variable of the `cc` crate. `cl` matches the prefix whatever the case of
/// its letters and whichever separators it is written with; it is written here with backslashes,
/// as Windows writes it, and without a trailing separator. A prefix with a space or a quote is
/// quoted, which `cc` reads as one item only with `CC_SHELL_ESCAPED_FLAGS` set ([`c_trim_env`]);
/// it then reads a backslash inside quotes as an escape, so every backslash is doubled.
fn d1trimfile(prefix: &Path) -> (String, bool) {
    let text = prefix.display().to_string().replace('/', "\\");
    let text = text.trim_end_matches('\\');
    let flag = format!("/d1trimfile:{text}");
    if flag.contains([' ', '"', '\'', '\t']) {
        (
            format!("\"{}\"", flag.replace('\\', "\\\\").replace('"', "\\\"")),
            true,
        )
    } else {
        (flag, false)
    }
}

/// What the environment of a release build reads from this machine, given as values so that the
/// tests read nothing: a variable of the environment, and the 8.3 short form of a path.
pub struct Lookups<'a> {
    pub var: &'a dyn Fn(&str) -> Option<OsString>,
    pub short: &'a dyn Fn(&Path) -> Option<PathBuf>,
}

impl Lookups<'static> {
    /// This machine's environment and file system.
    pub fn here() -> Self {
        Self {
            var: &|name| std::env::var_os(name),
            short: &short_form,
        }
    }
}

/// The 8.3 short form of `path`, as Windows gives it (`C:\Users\AVERYB~1\CARGO~1`), when it differs
/// from `path` and is an existing folder. `aws-lc-sys` hands `cl` its sources by that form
/// (its build script shortens its own folder, against the 260-character limit of a path), so a
/// prefix is trimmed in both forms. Asked of `cmd`, whose `%~s` gives the short form, since the
/// Windows function that does needs `unsafe`; the path travels in a variable, not in the command,
/// and the answer comes back in UTF-16 (`/u`), so that no character is lost to a code page.
#[cfg(windows)]
fn short_form(path: &Path) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt as _;
    let output = Command::new("cmd.exe")
        .raw_arg(r#"/d /u /c for %I in ("%FIRECRAFT_SHORT_PATH%") do @echo %~sI"#)
        .env("FIRECRAFT_SHORT_PATH", path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let units: Vec<u16> = output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let text = String::from_utf16(&units).ok()?;
    let short = PathBuf::from(text.lines().next()?.trim());
    (short.is_absolute() && short != path && short.is_dir()).then_some(short)
}

/// Only Windows gives a path an 8.3 short form.
#[cfg(not(windows))]
fn short_form(_path: &Path) -> Option<PathBuf> {
    None
}

/// The variables that make the C compiler of a release build for `target` trim the prefixes of
/// [`remaps`] from what it embeds (SEC-089): for a target of [`compiles_c_with_cl`],
/// `CFLAGS_<target>` with a `/d1trimfile` for each prefix and for its 8.3 short form, after what
/// the variable holds already (the `cc` crate reads it and adds it to every other `CFLAGS` form,
/// for that target only, so a build script's own compiler for another target and the browser
/// build are not touched); and `CC_SHELL_ESCAPED_FLAGS=1` when a prefix had to be quoted. Nothing
/// for any other target: GCC and Clang get `-ffile-prefix-map` from the build script of
/// `aws-lc-sys`.
pub fn c_trim_env(
    machine: &Machine,
    target: &str,
    lookups: &Lookups<'_>,
) -> Vec<(String, OsString)> {
    if !compiles_c_with_cl(target) {
        return Vec::new();
    }
    let variable = format!("CFLAGS_{target}");
    let mut items: Vec<String> = (lookups.var)(&variable)
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.trim().is_empty())
        .into_iter()
        .collect();
    let mut escaped = false;
    // `cl` applies the first option whose prefix matches, `rustc` the last remapping: the same
    // prefix wins in both when the order is reversed.
    for (prefix, _) in remaps(machine).into_iter().rev() {
        let short = (lookups.short)(prefix);
        for form in std::iter::once(prefix).chain(short.as_deref()) {
            let (flag, quoted) = d1trimfile(form);
            escaped |= quoted;
            if !items.contains(&flag) {
                items.push(flag);
            }
        }
    }
    let mut env = vec![(variable, OsString::from(items.join(" ")))];
    if escaped {
        env.push((String::from("CC_SHELL_ESCAPED_FLAGS"), OsString::from("1")));
    }
    env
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

/// The variables a release build of the programs of [`crate::package::PROGRAMS`] for `target`
/// (this machine when there is none) is run with: `CARGO_ENCODED_RUSTFLAGS` of
/// [`desktop_rustflags`], and the C compiler's options of [`c_trim_env`], with `lookups`.
/// Every release build of these programs that `cargo xtask` starts goes through
/// [`build_programs`], which takes them from here.
pub fn release_env(
    machine: &Machine,
    target: Option<&str>,
    lookups: &Lookups<'_>,
) -> Vec<(String, OsString)> {
    let mut env = vec![(
        String::from("CARGO_ENCODED_RUSTFLAGS"),
        OsString::from(desktop_rustflags(machine, target)),
    )];
    if let Some(c_target) = target.or(HOST_CL_TARGET) {
        env.extend(c_trim_env(machine, c_target, lookups));
    }
    env
}

/// The arguments of `cargo` for the release build of every program a release ships, for
/// `target` or for this machine: one build of them all, so that the features of their shared
/// dependencies are the same in each row that builds them and cargo finds one row's build up to
/// date in the next.
pub fn release_build_args(target: Option<&str>) -> Vec<&str> {
    let mut args = vec!["build", "--release", "--locked"];
    if let Some(target) = target {
        args.extend(["--target", target]);
    }
    for program in crate::package::PROGRAMS {
        args.extend(["--package", program]);
    }
    args.push("--message-format=json-render-diagnostics");
    args
}

/// The arguments of `cargo` for the release build of the desktop program that is not released
/// ([`crate::e2e::UNRELEASED_PROGRAM`]), with the feature its self-test reads a frame back with.
/// A build of its own, so that none of its features reaches the programs of
/// [`release_build_args`].
pub const UNRELEASED_BUILD_ARGS: &[&str] = &[
    "build",
    "--release",
    "--locked",
    "--package",
    crate::package::DESKTOP_APP,
    "--bin",
    crate::e2e::UNRELEASED_PROGRAM,
    "--features",
    "gpui-readback",
    "--message-format=json-render-diagnostics",
];

/// Builds that program for release for this machine, as [`build_programs`] builds those that
/// ship, and returns its path. Only the `desktop` row of `cargo xtask ci` does.
pub fn build_unreleased() -> Result<PathBuf, String> {
    let messages = release_build(UNRELEASED_BUILD_ARGS, None, &[])?;
    crate::e2e::executable_of(&messages, crate::e2e::UNRELEASED_PROGRAM)
}

/// Runs the release build `args` for `target`, or for this machine when there is none, with
/// [`release_env`] and `env` added, and returns cargo's messages.
fn release_build(
    args: &[&str],
    target: Option<&str>,
    env: &[(&str, &OsStr)],
) -> Result<String, String> {
    let machine = Machine::here()?;
    let release = release_env(&machine, target, &Lookups::here());
    let mut all_env: Vec<(&str, &OsStr)> = release
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_os_str()))
        .collect();
    all_env.extend_from_slice(env);
    // Cargo's messages name each program it built, so no path under `target` is guessed. Its
    // diagnostics pass through inside a region where no line is read as a workflow command.
    let _commands_off = process::CommandsOff::start();
    let messages = process::cargo_output_with_env(args, &all_env)?;
    Ok(String::from_utf8_lossy(&messages).into_owned())
}

/// Builds every program a release ships ([`crate::package::PROGRAMS`]) for release for `target`,
/// or for this machine when there is none, with [`release_env`] and `env` added, and returns the
/// path of each program's binary, as cargo reports it, by package. The `build paths` and
/// `desktop` rows of `cargo xtask ci` and `cargo xtask package` all build through here, so that
/// what is searched is what is shipped.
pub fn build_programs(
    target: Option<&str>,
    env: &[(&str, &OsStr)],
) -> Result<BTreeMap<&'static str, PathBuf>, String> {
    let programs = crate::package::PROGRAMS.join(" and ");
    let on = target.unwrap_or("this machine");
    println!("Building {programs} for release for {on}, build paths remapped (KC-204)");
    let messages = release_build(&release_build_args(target), target, env)
        .map_err(|error| format!("release build for {on}: {error}"))?;
    let mut built = BTreeMap::new();
    for program in crate::package::PROGRAMS {
        let path = crate::e2e::executable_of(&messages, program)
            .map_err(|error| format!("release build for {on}: {error}"))?;
        built.insert(*program, path);
    }
    Ok(built)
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

/// The artifacts [`run`] searches: the binary of every program a release ships, from `built` (by
/// package, as [`build_programs`] returns them), in the order of [`crate::package::PROGRAMS`],
/// and every file of the web build. A program the build did not report is an error, so that none
/// is left unsearched.
fn artifacts(
    built: &BTreeMap<&'static str, PathBuf>,
    web_files: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    let mut artifacts = Vec::new();
    for program in crate::package::PROGRAMS {
        let path = built
            .get(program)
            .ok_or_else(|| format!("the release build reported no program {program}"))?;
        artifacts.push(path.clone());
    }
    artifacts.extend_from_slice(web_files);
    Ok(artifacts)
}

/// `cargo xtask wasm paths`, and the `build paths` row of `cargo xtask ci`: builds the browser app
/// (whose build searches its own files) and every program a release ships for release with the
/// remappings ([`build_programs`]), and fails if any still contains a path of this machine. With
/// nothing to search for, it reports that it did not run.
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
    let built = build_programs(None, &[])?;

    let web_files = if web == Ran::Passed {
        web::files_on_disk()?
    } else {
        Vec::new()
    };
    let mut read = Vec::new();
    for artifact in artifacts(&built, &web_files)? {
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
    // The programs a release ships, the first files read, must start on any supported Windows,
    // also one without the Visual C++ Redistributable (REL-011).
    if HOST_IS_WINDOWS_MSVC {
        for (name, bytes) in read.iter().take(crate::package::PROGRAMS.len()) {
            crate::pe::check_program(name, bytes)?;
        }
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
        Lookups, Machine, artifacts, c_trim_env, desktop_rustflags, host_from, needles,
        release_build_args, release_env, rustflags, scan, scan_files, short_stem,
    };
    use firecraft_testkit::covers;
    use std::collections::BTreeMap;
    use std::ffi::OsString;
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
    fn searches_every_program_a_release_ships_and_every_file_of_the_web_build() {
        covers!("SEC-089");
        let web = [
            PathBuf::from("dist/index.html"),
            PathBuf::from("dist/app-0123456789abcdef.js"),
            PathBuf::from("dist/app-0123456789abcdef_bg.wasm"),
        ];
        let built: BTreeMap<&'static str, PathBuf> = [
            (
                "firecraft-cli",
                PathBuf::from("target/release/firecraft-cli.exe"),
            ),
            ("firecraft", PathBuf::from("target/release/firecraft.exe")),
        ]
        .into_iter()
        .collect();
        let chosen = artifacts(&built, &web).unwrap();
        for file in built.values().chain(&web) {
            assert!(
                chosen.contains(file),
                "{file:?} is not searched: {chosen:?}"
            );
        }
        // The programs come first, the desktop app before the CLI, as the release ships them.
        assert_eq!(
            chosen[..2],
            [
                PathBuf::from("target/release/firecraft.exe"),
                PathBuf::from("target/release/firecraft-cli.exe"),
            ]
        );
        // A program the build did not report is never left out silently.
        let mut without_cli = built.clone();
        without_cli.remove("firecraft-cli");
        let error = artifacts(&without_cli, &web).unwrap_err();
        assert!(error.contains("firecraft-cli"), "{error}");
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

    /// Lookups that find no variable and no short form.
    const NOTHING: Lookups<'static> = Lookups {
        var: &|_| None,
        short: &|_| None,
    };

    /// What `CFLAGS_<target>` and `CC_SHELL_ESCAPED_FLAGS` are set to, by name, with `existing` in
    /// `CFLAGS_<target>` already and no short form of any path.
    fn c_env(machine: &Machine, target: &str, existing: Option<&str>) -> Vec<(String, String)> {
        let existing = existing.map(OsString::from);
        let variable = format!("CFLAGS_{target}");
        let var = |name: &str| (name == variable).then(|| existing.clone()).flatten();
        let lookups = Lookups {
            var: &var,
            short: &|_| None,
        };
        strings(c_trim_env(machine, target, &lookups))
    }

    fn strings(env: Vec<(String, OsString)>) -> Vec<(String, String)> {
        env.into_iter()
            .map(|(name, value)| (name, value.to_string_lossy().into_owned()))
            .collect()
    }

    #[test]
    fn the_short_form_of_a_prefix_is_trimmed_as_well() {
        covers!("SEC-089");
        // `aws-lc-sys` gives `cl` its sources under the 8.3 short form of its folder, so that
        // form of a prefix is trimmed too, after the long one; a form given twice is given once.
        let machine = Machine {
            home: PathBuf::from(r"C:\Users\Avery Builder"),
            cargo_home: PathBuf::from(r"C:\Users\Avery Builder\.cargo"),
            sysroot: PathBuf::from(r"C:\Users\Avery Builder\.rustup\toolchains\stable"),
            ..windows_machine()
        };
        let short = |path: &Path| match path.to_str() {
            Some(r"C:\Users\Avery Builder\.cargo") => {
                Some(PathBuf::from(r"C:\Users\AVERYB~1\CARGO~1"))
            }
            Some(r"D:\work\firecraft") => Some(PathBuf::from(r"D:\work\firecraft")),
            _ => None,
        };
        let lookups = Lookups {
            var: &|_| None,
            short: &short,
        };
        let env = strings(c_trim_env(&machine, "x86_64-pc-windows-msvc", &lookups));
        assert_eq!(
            env[0].1,
            r#"/d1trimfile:D:\work\firecraft "/d1trimfile:C:\\Users\\Avery Builder\\.rustup\\toolchains\\stable" "/d1trimfile:C:\\Users\\Avery Builder\\.cargo" /d1trimfile:C:\Users\AVERYB~1\CARGO~1"#
        );
        assert_eq!(
            env[1],
            (String::from("CC_SHELL_ESCAPED_FLAGS"), String::from("1"))
        );
    }

    #[test]
    fn the_short_form_of_a_folder_has_no_space_or_is_nothing() {
        covers!("SEC-089");
        // A folder that does not exist gives nothing; one with a long name gives, on Windows, a
        // form without a space, unless 8.3 names are turned off for the volume. Other systems
        // have no such form and give nothing.
        let dir = std::env::temp_dir().join(format!("firecraft paths {}", std::process::id()));
        let long = dir.join("a folder with a long name");
        std::fs::create_dir_all(&long).unwrap();
        let found = super::short_form(&long);
        let missing = super::short_form(&dir.join("missing"));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(missing.is_none(), "{missing:?}");
        if let Some(short) = found {
            assert!(short.is_absolute(), "{short:?}");
            assert!(!short.to_string_lossy().contains(' '), "{short:?}");
        }
    }

    #[test]
    fn the_c_compiler_of_an_msvc_target_trims_the_prefixes_rust_remaps() {
        covers!("SEC-089");
        let machine = windows_machine();
        // One option per prefix of the Rust remappings, written with backslashes and without a
        // trailing separator, as `cl` matches it.
        let expected = [(
            String::from("CFLAGS_x86_64-pc-windows-msvc"),
            String::from(
                r"/d1trimfile:D:\work\firecraft /d1trimfile:C:\Users\Builder\.rustup\toolchains\stable /d1trimfile:C:\Users\Builder\.cargo",
            ),
        )];
        assert_eq!(c_env(&machine, "x86_64-pc-windows-msvc", None), expected);
        let slashes = Machine {
            cargo_home: PathBuf::from(r"C:/Users/Builder/.cargo/"),
            ..windows_machine()
        };
        assert_eq!(c_env(&slashes, "x86_64-pc-windows-msvc", None), expected);
        // A target directory outside the workspace is trimmed as well.
        let outside = Machine {
            target: PathBuf::from(r"E:\cache\cargo-target"),
            ..windows_machine()
        };
        let (_, flags) = &c_env(&outside, "i686-pc-windows-msvc", None)[0];
        assert!(
            flags.contains(r"/d1trimfile:E:\cache\cargo-target "),
            "{flags}"
        );
        // What the variable held already is kept, before the options.
        let (_, flags) = &c_env(&machine, "x86_64-pc-windows-msvc", Some("/W3"))[0];
        assert!(
            flags.starts_with(r"/W3 /d1trimfile:D:\work\firecraft "),
            "{flags}"
        );
    }

    #[test]
    fn a_prefix_with_a_space_is_quoted_and_read_as_one_item() {
        covers!("SEC-089");
        let machine = Machine {
            home: PathBuf::from(r"C:\Users\Avery Builder"),
            cargo_home: PathBuf::from(r"C:\Users\Avery Builder\.cargo"),
            sysroot: PathBuf::from(r"C:\Users\Avery Builder\.rustup\toolchains\stable"),
            ..windows_machine()
        };
        let env = c_env(&machine, "x86_64-pc-windows-msvc", None);
        assert_eq!(
            env,
            [
                (
                    String::from("CFLAGS_x86_64-pc-windows-msvc"),
                    String::from(
                        r#"/d1trimfile:D:\work\firecraft "/d1trimfile:C:\\Users\\Avery Builder\\.rustup\\toolchains\\stable" "/d1trimfile:C:\\Users\\Avery Builder\\.cargo""#,
                    ),
                ),
                (String::from("CC_SHELL_ESCAPED_FLAGS"), String::from("1")),
            ]
        );
    }

    #[test]
    fn nothing_for_a_target_whose_c_compiler_is_not_cl() {
        covers!("SEC-089");
        let machine = windows_machine();
        for target in [
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "x86_64-unknown-linux-gnu",
            "x86_64-pc-windows-gnu",
            "aarch64-pc-windows-msvc",
            "wasm32-unknown-unknown",
        ] {
            assert!(c_env(&machine, target, None).is_empty(), "{target}");
            let env = release_env(&machine, Some(target), &NOTHING);
            assert_eq!(
                env,
                [(
                    String::from("CARGO_ENCODED_RUSTFLAGS"),
                    OsString::from(desktop_rustflags(&machine, Some(target)))
                )],
                "{target}"
            );
        }
        let windows = release_env(&machine, Some("x86_64-pc-windows-msvc"), &NOTHING);
        let names: Vec<&str> = windows.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["CARGO_ENCODED_RUSTFLAGS", "CFLAGS_x86_64-pc-windows-msvc"]
        );
        // Without a target the build is for this machine.
        let host = release_env(&machine, None, &NOTHING);
        assert_eq!(
            host.len() == 2,
            cfg!(all(
                windows,
                target_env = "msvc",
                any(target_arch = "x86_64", target_arch = "x86")
            ))
        );
    }

    #[test]
    fn the_release_build_builds_every_program_the_packaging_ships() {
        covers!("SEC-089");
        assert_eq!(
            crate::package::PROGRAMS,
            [crate::package::DESKTOP_APP, crate::package::CLI_APP]
        );
        let args = release_build_args(Some("x86_64-pc-windows-msvc"));
        let packages: Vec<&str> = args
            .windows(2)
            .filter(|pair| pair[0] == "--package")
            .map(|pair| pair[1])
            .collect();
        assert_eq!(packages, crate::package::PROGRAMS);
        for expected in [
            "--release",
            "--locked",
            "--target",
            "x86_64-pc-windows-msvc",
        ] {
            assert!(args.contains(&expected), "{args:?}");
        }
        assert!(!release_build_args(None).contains(&"--target"));
    }
}
