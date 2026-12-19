//! Build paths in release artifacts (SEC-089, KC-204).
//!
//! A release build embeds absolute paths of the machine that built it: the Cargo registry and the
//! toolchain under the user's home directory, and the workspace. `--remap-path-prefix` rewrites
//! those three prefixes to fixed names ([`rustflags`]); the profile setting that would do it
//! (`trim-paths`) is not stable in Rust 1.100. The release builds that `cargo xtask` runs, of the
//! browser app and of the desktop app, use these flags, and [`run`] then searches the binaries
//! for any path of this machine that is left, so that a dependency or a new build step that
//! brings one back fails the check.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ci::Ran;
use crate::{process, web};

/// The desktop app, whose release binary is searched.
const DESKTOP_PACKAGE: &str = "firecraft";

/// The paths of this machine that a release artifact must not contain.
#[derive(Debug, Clone)]
pub struct Machine {
    pub home: PathBuf,
    pub cargo_home: PathBuf,
    pub sysroot: PathBuf,
    pub workspace: PathBuf,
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
        Ok(Self {
            home,
            cargo_home,
            sysroot: PathBuf::from(sysroot),
            workspace,
        })
    }
}

/// The value of `CARGO_ENCODED_RUSTFLAGS` for a release build: the three remappings of KC-204.
/// When prefixes nest, rustc applies the last one that matches, so the workspace, the most likely
/// to sit inside another, comes last.
pub fn rustflags(machine: &Machine) -> String {
    [
        (&machine.cargo_home, "/cargo"),
        (&machine.sysroot, "/rustc-sysroot"),
        (&machine.workspace, "/firecraft"),
    ]
    .iter()
    .map(|(from, to)| format!("--remap-path-prefix={}={to}", from.display()))
    .collect::<Vec<_>>()
    .join("\u{1f}")
}

/// The byte strings searched for: each path of `machine` with either separator, lower-cased,
/// as UTF-8 and as UTF-16 (Windows keeps some strings in that form). A path with fewer than two
/// named components, such as `/root`, is too short to search for without false matches, and is
/// left out.
pub fn needles(machine: &Machine) -> Vec<(String, Vec<u8>)> {
    let mut found: Vec<(String, Vec<u8>)> = Vec::new();
    for path in [
        &machine.home,
        &machine.workspace,
        &machine.cargo_home,
        &machine.sysroot,
    ] {
        let text = path.display().to_string().to_ascii_lowercase();
        // Counted on the text with both separators, so that the rule is the same whichever
        // system runs it; a drive (`c:`) is not a named component.
        let named = text
            .split(['/', '\\'])
            .filter(|part| !part.is_empty() && !part.ends_with(':'))
            .count();
        if named < 2 {
            continue;
        }
        for form in [text.replace('\\', "/"), text.replace('/', "\\")] {
            let utf16: Vec<u8> = form.encode_utf16().flat_map(u16::to_le_bytes).collect();
            for bytes in [form.as_bytes().to_vec(), utf16] {
                if !found.iter().any(|(_, existing)| *existing == bytes) {
                    found.push((form.clone(), bytes));
                }
            }
        }
    }
    found
}

/// How often `needle` occurs in `haystack`, which is already lower-cased.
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

/// The paths of this machine found in `bytes`, with how often each occurs.
pub fn scan(bytes: &[u8], needles: &[(String, Vec<u8>)]) -> Vec<(String, usize)> {
    let haystack = bytes.to_ascii_lowercase();
    let mut found: Vec<(String, usize)> = Vec::new();
    for (form, needle) in needles {
        let count = occurrences(&haystack, needle);
        if count > 0 {
            match found.iter_mut().find(|(existing, _)| existing == form) {
                Some((_, total)) => *total = total.saturating_add(count),
                None => found.push((form.clone(), count)),
            }
        }
    }
    found
}

/// `cargo xtask wasm paths`, and the `build paths` row of `cargo xtask ci`: builds the browser app
/// and the desktop app for release with the remappings, and fails if either still contains a path
/// of this machine.
pub fn run() -> Result<Ran, String> {
    let machine = Machine::here()?;
    let needles = needles(&machine);
    if needles.is_empty() {
        return Ok(Ran::NotRun(String::from(
            "the home directory and the workspace paths are too short to search for",
        )));
    }

    let web = web::build()?;
    let flags = rustflags(&machine);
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

    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| machine.workspace.join("target"));
    let mut artifacts: Vec<PathBuf> = vec![
        target
            .join("release")
            .join(format!("{DESKTOP_PACKAGE}{}", std::env::consts::EXE_SUFFIX)),
    ];
    if web == Ran::Passed {
        artifacts.extend(web::files_on_disk()?);
    }

    let mut problems = Vec::new();
    for artifact in &artifacts {
        let bytes = std::fs::read(artifact)
            .map_err(|error| format!("cannot read {}: {error}", artifact.display()))?;
        let found = scan(&bytes, &needles);
        let shown = shown(artifact, &machine.workspace);
        if found.is_empty() {
            println!("{shown}: {} bytes, no path of this machine", bytes.len());
        }
        for (form, count) in found {
            problems.push(format!("{shown} contains {form} ({count} times)"));
        }
    }
    if !problems.is_empty() {
        return Err(format!(
            "a release artifact contains a path of the machine that built it (SEC-089):\n  {}",
            problems.join("\n  ")
        ));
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
    use super::{Machine, needles, rustflags, scan};
    use firecraft_testkit::covers;
    use std::path::PathBuf;

    fn windows_machine() -> Machine {
        Machine {
            home: PathBuf::from(r"C:\Users\Builder"),
            cargo_home: PathBuf::from(r"C:\Users\Builder\.cargo"),
            sysroot: PathBuf::from(r"C:\Users\Builder\.rustup\toolchains\stable"),
            workspace: PathBuf::from(r"D:\work\firecraft"),
        }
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
    fn finds_a_path_of_the_machine_in_any_case_separator_and_encoding() {
        covers!("SEC-089");
        let needles = needles(&windows_machine());
        let clean = b"panicked at /cargo/registry/src/x/lib.rs and /firecraft/src/main.rs";
        assert!(scan(clean, &needles).is_empty());
        for dirty in [
            b"at C:\\Users\\Builder\\.cargo\\registry\\src\\lib.rs".to_vec(),
            b"at c:/users/builder/.cargo/registry/src/lib.rs".to_vec(),
            b"file d:\\WORK\\firecraft\\target\\release\\deps\\x.pdb".to_vec(),
            r"C:\Users\Builder"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
        ] {
            assert!(
                !scan(&dirty, &needles).is_empty(),
                "{}",
                String::from_utf8_lossy(&dirty)
            );
        }
    }

    #[test]
    fn counts_every_occurrence_once() {
        covers!("SEC-089");
        let needles = needles(&windows_machine());
        let found = scan(b"D:/work/firecraft/a D:/work/firecraft/b", &needles);
        assert_eq!(found, [(String::from("d:/work/firecraft"), 2)]);
    }

    #[test]
    fn a_home_directory_too_short_to_search_for_is_left_out() {
        covers!("SEC-089");
        let machine = Machine {
            home: PathBuf::from("/root"),
            cargo_home: PathBuf::from("/root/.cargo"),
            sysroot: PathBuf::from("/root/.rustup/toolchains/stable"),
            workspace: PathBuf::from("/src"),
        };
        let needles = needles(&machine);
        assert!(
            needles
                .iter()
                .all(|(form, _)| form.starts_with("/root/.") || form.starts_with("\\root\\."))
        );
        assert!(scan(b"/root/bin and /src/lib.rs", &needles).is_empty());
    }
}
