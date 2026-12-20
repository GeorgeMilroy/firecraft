//! Property tests of ARC-004 for the source locations of log records and crash notes: whatever
//! path the compiler recorded, the shortened file names no folder of the machine that built the
//! program (SEC-043, SEC-089), and a location is shown on one line.
//!
//! The paths here stand for the build machine's: every folder that belongs to it holds the marker
//! `SECRET`, and no folder that may be kept does, so a marker in the result is a leak.

use firecraft_testkit::covers;
use firecraft_testkit::property::proptest;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};

use super::{SourceLocation, shorten};
use crate::must_escape;

const MARKER: &str = "SECRET";

/// Text matching `pattern`, a regular expression built at run time.
fn matching(pattern: &str) -> impl Strategy<Value = String> + use<> {
    proptest::string::string_regex(pattern).unwrap()
}

/// The start of an absolute path on some machine, or of a path that leaves the workspace.
fn machine_prefix() -> impl Strategy<Value = String> {
    (
        prop::sample::select(
            &[
                "/home/{}/",
                "/Users/{}/",
                "C:\\Users\\{}\\",
                "c:/{}/",
                "D:{}\\",
                "\\\\?\\C:\\{}\\",
                "\\\\{}\\share\\",
                "//{}/share/",
                "/{}/",
                "../{}/",
                "./{}/",
                "..\\{}\\",
                "/rustc/{}/",
                "{}:/",
                "/tmp/../{}/",
            ][..],
        ),
        prop::collection::vec(
            (any::<bool>(), "[a-zA-Z0-9 ._~-]{0,6}").prop_map(|(slash, name)| {
                format!("{MARKER}{name}{}", if slash { '/' } else { '\\' })
            }),
            0..4,
        ),
        "[a-z0-9]{0,4}",
    )
        .prop_map(|(shape, deeper, tag)| {
            format!(
                "{}{}",
                shape.replace("{}", &format!("{MARKER}{tag}")),
                deeper.concat()
            )
        })
}

/// Versions a registry folder may carry: the first five are `<major>.<minor>.<patch>` with an
/// optional pre-release or build part, as semantic versioning writes them and as SEC-043's
/// "the crate's name and version" means; the others are not.
const VERSIONS: [&str; 10] = [
    "1.0.0",
    "0.2.15",
    "10.20.30",
    "1.0.0-alpha.1",
    "1.0.0+build.5",
    "1.0",
    "1",
    "1.0.0.",
    "1.0.x",
    "",
];

/// How many of [`VERSIONS`], from the first, are real versions.
const REAL_VERSIONS: usize = 5;

/// A folder named as a registry names a crate, or almost, and whether it is a real crate folder.
fn crate_folder() -> impl Strategy<Value = (String, bool)> {
    ("[a-z][a-z0-9_-]{0,8}", 0..VERSIONS.len()).prop_map(|(name, version)| {
        (
            format!("{name}-{}", VERSIONS[version]),
            version < REAL_VERSIONS,
        )
    })
}

/// The steps inside a crate: never a folder of the machine. A step with a colon (`D:`, `x:y`)
/// is drawn as well: no crate's own folder has one, so a path with one is not kept.
fn inside() -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(
        prop_oneof![
            4 => "[a-z_][a-z0-9_]{0,8}",
            1 => Just(String::from(".")),
            1 => Just(String::from("..")),
            1 => Just(String::from("")),
            1 => Just(String::from("src")),
            1 => Just(String::from("registry")),
            1 => Just(String::from("library")),
            1 => "[a-zA-Z]{0,2}:[a-z0-9]{0,2}",
        ],
        0..5,
    )
}

/// What the compiler may record as a file: a machine prefix, then the start of a registry crate,
/// of the standard library or of neither, then the path inside and a file name. With it, what
/// SEC-043 says the note keeps of it: for a real crate folder of a registry, followed by a path
/// without `.` or `..` steps, the crate's folder and the path inside it.
fn recorded_path() -> impl Strategy<Value = (String, Option<String>)> {
    (
        machine_prefix(),
        prop_oneof![
            Just((String::new(), None)),
            (
                matching(&format!("[a-z0-9.-]{{0,8}}{MARKER}[a-z0-9-]{{0,8}}")),
                crate_folder()
            )
                .prop_map(|(index, (krate, real))| {
                    (
                        format!("registry/src/{index}/{krate}/"),
                        real.then_some(krate),
                    )
                }),
            crate_folder().prop_map(|(krate, real)| {
                (
                    format!("cargo/registry/src/{MARKER}/{krate}/"),
                    real.then_some(krate),
                )
            }),
            // A folder of the machine that looks like a registry crate, before a real one: only
            // the last such place starts the crate, so the folders between the two are never
            // kept. (Were the later one not a real crate folder, the earlier one would be the
            // only crate the path names, and its folders would be kept as the crate's.)
            (crate_folder(), "[a-z][a-z0-9_-]{0,8}", 0..REAL_VERSIONS).prop_map(
                |((decoy, _), name, version)| {
                    let krate = format!("{name}-{}", VERSIONS[version]);
                    (
                        format!("registry/src/i/{decoy}/{MARKER}/registry/src/{MARKER}/{krate}/"),
                        Some(krate),
                    )
                }
            ),
        ],
        inside(),
        "[a-z_]{1,8}\\.rs",
        any::<bool>(),
    )
        .prop_map(|(prefix, (middle, krate), inside, file, slashes)| {
            let separator = if slashes { "/" } else { "\\" };
            let mut path = format!("{prefix}{middle}");
            for step in &inside {
                path.push_str(step);
                path.push_str(separator);
            }
            path.push_str(&file);
            let plain = inside
                .iter()
                .all(|step| step != "." && step != ".." && !step.contains(':'));
            let kept = krate.filter(|_| plain).map(|krate| {
                std::iter::once(krate.as_str())
                    .chain(
                        inside
                            .iter()
                            .map(String::as_str)
                            .filter(|step| !step.is_empty()),
                    )
                    .chain([file.as_str()])
                    .collect::<Vec<_>>()
                    .join("/")
            });
            (path, kept)
        })
}

/// A standard library path as the compiler records it, `/rustc/<commit>/library/<crate>/…`,
/// with a commit that may or may not look like one, and what SEC-043 keeps of it: for a commit
/// of at least seven hexadecimal digits (the shortest abbreviation git writes), a crate name of
/// lower-case letters and `_`, and a path without `.` or `..` steps, the crate and the path
/// inside it. Commits of exactly seven and six digits are drawn on purpose: the boundary.
fn library_path() -> impl Strategy<Value = (String, Option<String>)> {
    (
        prop_oneof![
            matching("[0-9a-f]{7,40}").prop_map(|commit| (commit, true)),
            matching("[0-9a-f]{7}").prop_map(|commit| (commit, true)),
            matching("[0-9a-f]{6}").prop_map(|commit| (commit, false)),
            matching(&format!("{MARKER}[0-9a-f]{{0,8}}")).prop_map(|commit| (commit, false)),
            matching("[0-9a-f]{0,6}").prop_map(|commit| (commit, false)),
        ],
        prop_oneof![
            matching("[a-z_]{1,6}").prop_map(|krate| (krate, true)),
            matching(&format!("{MARKER}[a-z]{{0,3}}")).prop_map(|krate| (krate, false)),
        ],
        inside(),
        "[a-z_]{1,8}\\.rs",
    )
        .prop_map(|((commit, commit_ok), (krate, krate_ok), inside, file)| {
            let mut path = format!("/rustc/{commit}/library/{krate}/");
            for step in &inside {
                path.push_str(step);
                path.push('/');
            }
            path.push_str(&file);
            let plain = inside
                .iter()
                .all(|step| step != "." && step != ".." && !step.contains(':'));
            let kept = (commit_ok && krate_ok && plain).then(|| {
                std::iter::once(krate.as_str())
                    .chain(
                        inside
                            .iter()
                            .map(String::as_str)
                            .filter(|step| !step.is_empty()),
                    )
                    .chain([file.as_str()])
                    .collect::<Vec<_>>()
                    .join("/")
            });
            (path, kept)
        })
}

/// The non-empty steps of a path, with either separator.
fn steps(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|step| !step.is_empty())
        .collect()
}

proptest! {
    #![proptest_config(config(3_000))]

    /// A path outside the workspace keeps no folder of the build machine, whatever its shape:
    /// Unix and Windows prefixes, drive-relative and UNC paths, `..` steps, and registry or
    /// standard library folders that are real, almost real or placed after a machine folder.
    #[test]
    fn a_shortened_location_never_names_a_folder_of_the_build_machine(
        (path, kept, exact) in prop_oneof![
            recorded_path().prop_map(|(path, kept)| (path, kept, false)),
            library_path().prop_map(|(path, kept)| (path, kept, true)),
        ],
    ) {
        covers!(P: "ARC-004");
        let short = shorten(&path);
        // A file of a crate from a registry is named by the crate's folder, `<name>-<version>`,
        // and the path inside it, and a file of the standard library by its crate and the path
        // inside it (SEC-043).
        if let Some(kept) = &kept {
            prop_assert_eq!(&short, kept, "{:?}", path);
        }
        // A standard library path that is not kept keeps its file name alone.
        if exact && kept.is_none() {
            prop_assert_eq!(Some(short.as_str()), steps(&path).last().copied(), "{:?}", path);
        }
        prop_assert!(!short.contains(MARKER), "{path:?} became {short:?}");
        prop_assert!(!short.starts_with('/'), "{path:?} became {short:?}");
        prop_assert!(!short.contains('\\'), "{path:?} became {short:?}");
        // What is kept is the end of the path, step for step.
        let kept = steps(&short);
        let all = steps(&path);
        prop_assert!(all.ends_with(&kept), "{path:?} became {short:?}");
        prop_assert_eq!(kept.last(), all.last());
    }

    /// A relative path without `.` or `..` steps is a file of the workspace and is kept whole,
    /// with `/` between its steps.
    #[test]
    fn a_workspace_path_is_kept_whole(
        inside in prop::collection::vec("[a-zA-Z0-9_-][a-zA-Z0-9_.-]{0,8}", 1..6),
        slashes in any::<bool>(),
    ) {
        covers!(P: "ARC-004");
        prop_assume!(inside.iter().all(|step| step != "." && step != ".."));
        let path = inside.join(if slashes { "/" } else { "\\" });
        prop_assert_eq!(shorten(&path), inside.join("/"));
    }

    /// Any text at all, as a file, shortens without a panic to the end of its steps, and the
    /// location shows on one line with nothing that must be escaped.
    #[test]
    fn any_location_shows_on_one_line(
        file in hostile_text(48),
        line in any::<u32>(),
        column in any::<u32>(),
    ) {
        covers!(P: "ARC-004");
        let short = shorten(&file);
        prop_assert!(steps(&file).ends_with(&steps(&short)), "{file:?} became {short:?}");
        let location = SourceLocation { file: short, line, column };
        let shown = location.to_string();
        prop_assert!(!shown.chars().any(must_escape), "{shown:?}");
        prop_assert!(shown.ends_with(&format!(":{line}:{column}")), "{shown:?}");
        let record = super::Record::new(crate::Level::Error, crate::text!("crashed"))
            .with_location(location);
        prop_assert_eq!(record.to_string().lines().count(), 1);
    }
}

/// The standard library paths reach both sides of every rule that decides whether a path is
/// kept: commits of exactly seven and of six digits, each with a path that is kept otherwise,
/// a step with a colon in a path that is kept otherwise, and paths kept and not kept.
#[test]
fn the_generated_library_paths_reach_both_sides_of_every_rule() {
    covers!("ARC-004");
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for (path, kept) in firecraft_testkit::property::draw(&library_path(), 3_000) {
        let commit = path.split('/').nth(2).unwrap_or_default();
        let hex = commit.bytes().all(|byte| byte.is_ascii_hexdigit());
        let rest_kept = path.split('/').nth(4).is_some_and(|krate| {
            !krate.is_empty() && krate.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        }) && !path.split('/').any(|step| step == "." || step == "..");
        let colon = path.split('/').skip(5).any(|step| step.contains(':'));
        let mut hit = |shape: &'static str| {
            let count = counts.entry(shape).or_default();
            *count = count.saturating_add(1);
        };
        hit(if kept.is_some() {
            "kept"
        } else {
            "file name only"
        });
        if hex && rest_kept && !colon && commit.len() == 7 {
            hit("a seven-digit commit");
        }
        if hex && rest_kept && !colon && commit.len() == 6 {
            hit("a six-digit commit");
        }
        if hex && rest_kept && colon && commit.len() >= 7 {
            hit("a step with a colon");
        }
    }
    for shape in [
        "kept",
        "file name only",
        "a seven-digit commit",
        "a six-digit commit",
        "a step with a colon",
    ] {
        assert!(
            counts.get(shape).copied().unwrap_or(0) >= 50,
            "{shape}: {counts:?}"
        );
    }
}

/// The recorded paths reach registry crates that are kept, folders that only look like one, and
/// a machine folder that looks like a registry crate before the real one.
#[test]
fn the_generated_recorded_paths_reach_every_kind_of_registry_place() {
    covers!("ARC-004");
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for (path, kept) in firecraft_testkit::property::draw(&recorded_path(), 3_000) {
        let places = steps(&path)
            .windows(2)
            .filter(|pair| pair == &["registry", "src"])
            .count();
        let mut hit = |shape: &'static str| {
            let count = counts.entry(shape).or_default();
            *count = count.saturating_add(1);
        };
        match (places, kept.is_some()) {
            (0, _) => hit("no registry"),
            (1, true) => hit("a registry crate kept"),
            (1, false) => hit("a folder that only looks like a registry crate"),
            (_, true) => hit("a look-alike before a registry crate"),
            (_, false) => {}
        }
    }
    for shape in [
        "no registry",
        "a registry crate kept",
        "a folder that only looks like a registry crate",
        "a look-alike before a registry crate",
    ] {
        assert!(
            counts.get(shape).copied().unwrap_or(0) >= 50,
            "{shape}: {counts:?}"
        );
    }
}
