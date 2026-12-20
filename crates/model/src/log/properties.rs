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

/// The steps inside a crate: never a folder of the machine.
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
            let plain = inside.iter().all(|step| step != "." && step != "..");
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
/// with a commit that may or may not look like one.
fn library_path() -> impl Strategy<Value = String> {
    (
        prop_oneof![
            matching("[0-9a-f]{7,40}"),
            matching(&format!("{MARKER}[0-9a-f]{{0,8}}")),
            matching("[0-9a-f]{0,6}"),
        ],
        prop_oneof![
            matching("[a-z_]{1,6}"),
            matching(&format!("{MARKER}[a-z]{{0,3}}"))
        ],
        inside(),
        "[a-z_]{1,8}\\.rs",
    )
        .prop_map(|(commit, krate, inside, file)| {
            let mut path = format!("/rustc/{commit}/library/{krate}/");
            for step in inside {
                path.push_str(&step);
                path.push('/');
            }
            path.push_str(&file);
            path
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
        (path, kept) in prop_oneof![recorded_path(), library_path().prop_map(|path| (path, None))],
    ) {
        covers!(P: "ARC-004");
        let short = shorten(&path);
        // A file of a crate from a registry is named by the crate's folder, `<name>-<version>`,
        // and the path inside it (SEC-043).
        if let Some(kept) = kept {
            prop_assert_eq!(&short, &kept, "{:?}", path);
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
        let record = super::Record::new(crate::Level::Error, crate::text!("crashed"))
            .with_location(location);
        prop_assert_eq!(record.to_string().lines().count(), 1);
    }
}
