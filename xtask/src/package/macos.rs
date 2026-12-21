//! The macOS disk image (REL-010): one universal image, unsigned for distribution, holding
//! `FireCraft.app` with the desktop app and the CLI inside the bundle, the notices, and a link to
//! `/Applications` to drag the app onto. Only Apple's own tools are used, all of which the
//! runner image has: `lipo`, `codesign`, `plutil` and `hdiutil`.
//!
//! 1. The apps are built for `x86_64-apple-darwin` and `aarch64-apple-darwin` with
//!    `MACOSX_DEPLOYMENT_TARGET` at the minimum system version, and joined with `lipo`.
//! 2. `FireCraft.app` is assembled: `Contents/Info.plist` from `packaging/macos/Info.plist`,
//!    `Contents/MacOS/FireCraft` (the desktop app, see [`EXECUTABLE`]) and `firecraft-cli`,
//!    `Contents/Resources/FireCraft.icns` and the notices.
//! 3. The CLI, then the bundle, are signed ad hoc (`codesign --force --sign -`). Apple silicon
//!    runs no code without a signature; an ad hoc one names no developer, so Gatekeeper still
//!    treats the app as unsigned, and the release notes say so (REL-014). The SHA-256 of every
//!    file of the signed folder is recorded in the work folder ([`SIGNED_RECORD`]).
//! 4. `hdiutil create` writes a compressed image (UDZO) of the folder.
//!
//! `package verify dmg` mounts the image read-only, checks both architectures with `lipo
//! -archs`, the signature with `codesign --verify --deep --strict`, the files and the notices
//! against what was built and every file against the record of what was signed, reads the
//! deployment target each architecture of both programs records and refuses one above
//! [`MINIMUM_SYSTEM_VERSION`] (PRD-062, [`super::macho`]), runs the
//! self-test and the CLI from the mounted volume, searches every file for a path of this machine,
//! and detaches the image whatever happened. `package verify mac-app` then drives the app's
//! window, menu bar and shortcuts from the mounted image ([`super::mac_app`]).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::third_party::Scope;
use super::zip::Entries;
use super::{APP_ID, CLI_APP, Names, OUT_DIR, PRODUCT, PROGRAMS, Tool};
use crate::ci::Ran;
use crate::repo;

/// The two targets joined into the universal binaries.
pub const TARGETS: &[&str] = &["x86_64-apple-darwin", "aarch64-apple-darwin"];
/// The architectures `lipo -archs` must show, in its order.
const ARCHS: &[&str] = &["x86_64", "arm64"];
/// The minimum macOS version (PRD-062: macOS 11, where the toolchain allows; KC-200).
pub const MINIMUM_SYSTEM_VERSION: &str = "11.0";
/// The Info.plist template.
pub const PLIST_TEMPLATE: &str = "packaging/macos/Info.plist";
/// The app icon.
pub const ICNS: &str = "apps/firecraft/assets/icon/FireCraft.icns";
/// The bundle's folder name.
pub const APP: &str = "FireCraft.app";
/// The file name of the desktop app inside the bundle (`CFBundleExecutable`). The Cargo binary is
/// `firecraft`, but a Mac app's process takes its name from this file, and the menu the window
/// toolkit builds titles its items with that name ("About FireCraft", "Hide FireCraft", "Quit
/// FireCraft"). Beside it is `firecraft-cli`: the default file system of macOS ignores case, so
/// no other program in the folder may be named `firecraft` in any case.
pub const EXECUTABLE: &str = super::PRODUCT;

/// The Info.plist of a version.
pub fn plist(template: &str, version: &str) -> Result<String, String> {
    for placeholder in ["@VERSION@", "@MINIMUM_SYSTEM_VERSION@"] {
        if !template.contains(placeholder) {
            return Err(format!("{PLIST_TEMPLATE} lacks {placeholder}"));
        }
    }
    let text = template
        .replace("@VERSION@", version)
        .replace("@MINIMUM_SYSTEM_VERSION@", MINIMUM_SYSTEM_VERSION);
    if text.contains('@') {
        return Err(format!(
            "{PLIST_TEMPLATE} has a placeholder this program does not fill"
        ));
    }
    Ok(text)
}

/// The file of the repository that carries the trademark notice, and the heading it stands under.
pub const README: &str = "README.md";
const TRADEMARKS_HEADING: &str = "## Trademarks";
/// The file in the bundle's resources whose content the system's About panel shows (KC-259).
pub const CREDITS: &str = "Credits.html";

/// The trademark notice of PRD-041 as `readme` carries it: the one paragraph under the
/// Trademarks heading, on one line. The app's own About shows the same sentences; the bundle
/// takes them from here, so that the system's About panel shows them too.
pub fn trademark_notice(readme: &str) -> Result<String, String> {
    let mut lines = readme
        .lines()
        .skip_while(|line| line.trim_end() != TRADEMARKS_HEADING)
        .skip(1)
        .skip_while(|line| line.trim().is_empty());
    let mut words: Vec<&str> = Vec::new();
    for line in lines.by_ref() {
        if line.trim().is_empty() || line.starts_with('#') {
            break;
        }
        words.extend(line.split_whitespace());
    }
    let notice = words.join(" ");
    if notice.contains("trademarks of") && notice.contains("not affiliated") {
        Ok(notice)
    } else {
        Err(format!(
            "{README} has no paragraph under \"{TRADEMARKS_HEADING}\" that says whose the \
             trademarks are and that the project is not affiliated (PRD-041): found {notice:?}"
        ))
    }
}

/// The bundle's credits file: the trademark notice as a small HTML document. The application
/// menu's About item opens the system's About panel, which shows this file (KC-259); without it
/// that panel would be an About screen without the notice (PRD-041).
pub fn credits(notice: &str) -> String {
    let text = notice
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <title>{PRODUCT}</title>\n</head>\n<body>\n<p style=\"font: 11px -apple-system, \
         sans-serif; text-align: center\">{text}</p>\n</body>\n</html>\n"
    )
}

/// The credits file made from the repository's README.
fn credits_file() -> Result<String, String> {
    Ok(credits(&trademark_notice(&repo::read(README)?)?))
}

/// The files of the disk image's folder other than the programs and the `/Applications` link,
/// by path from that folder: the bundle's Info.plist, icon, credits and notices, and the notices
/// beside the bundle.
pub fn layout(
    plist: &str,
    icns: &[u8],
    credits: &str,
    notices: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Entries {
    let mut files = Entries::new();
    files.insert(
        format!("{APP}/Contents/Info.plist"),
        plist.as_bytes().to_vec(),
    );
    files.insert(format!("{APP}/Contents/PkgInfo"), b"APPL????".to_vec());
    files.insert(
        format!("{APP}/Contents/Resources/{PRODUCT}.icns"),
        icns.to_vec(),
    );
    files.insert(
        format!("{APP}/Contents/Resources/{CREDITS}"),
        credits.as_bytes().to_vec(),
    );
    for (name, bytes) in notices {
        files.insert(format!("{APP}/Contents/Resources/{name}"), bytes.clone());
        files.insert(name.clone(), bytes.clone());
    }
    files
}

/// The programs inside the bundle, by path from the image's folder.
fn program_paths() -> [String; 2] {
    [
        format!("{APP}/Contents/MacOS/{EXECUTABLE}"),
        format!("{APP}/Contents/MacOS/{CLI_APP}"),
    ]
}

/// The record of what was signed, beside the image's folder in the work folder: one line per file
/// of that folder once both signatures are written, `<SHA-256>  <path from the folder>`.
/// `codesign` changes the programs and writes `Contents/_CodeSignature/`, so those files cannot
/// be compared with what was built; `package verify dmg` compares them with this record instead,
/// byte for byte through the hash, which `hdiutil` does not change.
const SIGNED_RECORD: &str = "macos-signed.sha256";

/// The account of the keychain item the app's self-test writes, reads and deletes under the
/// release service on a runner (QA-054; `SELF_TEST_ACCOUNT` of
/// `crates/platform-native/src/vault/keychain.rs`). Never the account of the device key.
const SELF_TEST_ACCOUNT: &str = "self-test/v1";

/// The arguments of `security` that delete the self-test's item from the keychain of the user
/// running it: the release service (the app identifier) and the self-test's account, both exact.
const SELF_TEST_ITEM_REMOVAL: [&str; 5] = [
    "delete-generic-password",
    "-s",
    APP_ID,
    "-a",
    SELF_TEST_ACCOUNT,
];

/// After the self-test, on a runner only, where the self-test was asked for its keychain round
/// trip: deletes the self-test's item, so that a run that stopped between writing and deleting
/// it leaves nothing on the runner. The app deletes its own item before and after the round
/// trip, so after a self-test that passed there is none, and finding one is a problem; when
/// `security` deletes nothing (no such item, or it could not), that is said and is no failure.
/// Never on a developer's machine, whose keychain is the user's own.
fn remove_self_test_item(self_test_passed: bool) -> Option<String> {
    super::self_test_variables(crate::annotations::in_a_workflow())?;
    match Tool::new(
        "verify dmg: remove the self-test's keychain item",
        "security",
    )
    .args(SELF_TEST_ITEM_REMOVAL)
    .run()
    {
        Ok(_) => self_test_passed.then(|| {
            format!(
                "verify dmg: the self-test passed but left its keychain item (account \
                 {SELF_TEST_ACCOUNT}) behind; it is removed now"
            )
        }),
        Err(_) => {
            println!(
                "verify dmg: security deleted no keychain item of the self-test (none was left, \
                 or it could not be deleted; its output is above)"
            );
            None
        }
    }
}

/// The record's path.
fn signed_record_path() -> Result<PathBuf, String> {
    repo::path(&format!("{}/{SIGNED_RECORD}", super::WORK_DIR))
}

/// The record of `files`, by path, as [`SIGNED_RECORD`] holds it.
fn render_record(files: &Entries) -> String {
    files
        .iter()
        .map(|(path, bytes)| format!("{}  {path}\n", super::sums::sha256_hex(bytes)))
        .collect()
}

/// The SHA-256 of each path of a record written by [`render_record`].
fn parse_record(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut record = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let number = index.saturating_add(1);
        let (hash, path) = line
            .split_once("  ")
            .ok_or_else(|| format!("{SIGNED_RECORD} line {number} is not `<SHA-256>  <path>`"))?;
        let is_hash = hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !is_hash || path.is_empty() {
            return Err(format!(
                "{SIGNED_RECORD} line {number} is not `<SHA-256>  <path>`"
            ));
        }
        if record.insert(path.to_owned(), hash.to_owned()).is_some() {
            return Err(format!("{SIGNED_RECORD} names {path} twice"));
        }
    }
    Ok(record)
}

/// What differs between the files of the mounted volume, `found`, and the record of what was
/// signed: every file recorded must be there with the hash recorded, nothing else may be there,
/// and the record must name both programs, so that an empty or partial record cannot pass.
fn check_record(record: &BTreeMap<String, String>, found: &Entries) -> Vec<String> {
    let mut problems = Vec::new();
    for program in program_paths() {
        if !record.contains_key(&program) {
            problems.push(format!("{SIGNED_RECORD} names no {program}"));
        }
    }
    for (path, expected) in record {
        match found.get(path) {
            None => problems.push(format!(
                "{path} was signed into the image's folder but is not on the mounted volume"
            )),
            Some(bytes) => {
                let read = super::sums::sha256_hex(bytes);
                if &read != expected {
                    problems.push(format!(
                        "{path} on the mounted volume has the SHA-256 {read}, but {SIGNED_RECORD} \
                         recorded {expected} when it was signed"
                    ));
                }
            }
        }
    }
    for path in found.keys() {
        if !record.contains_key(path) {
            problems.push(format!(
                "{path} is on the mounted volume but was not in the folder that was signed"
            ));
        }
    }
    problems
}

/// What the system writes at the root of a volume on its own, which `package verify dmg` leaves
/// out of its comparison and its search: the file-system event log (`.fseventsd`), the trash
/// (`.Trashes`), the Spotlight index (`.Spotlight-V100`), the folders of temporary files and of
/// document versions (`.TemporaryItems`, `.DocumentRevisions-V100`), and the journal of an HFS+
/// volume with its private folder of hard links (`.journal`, `.journal_info_block`,
/// `.HFS+ Private Directory Data` followed by a carriage return). Any other entry at the root,
/// a dot-file included, is compared with the image's folder and searched for paths.
const VOLUME_METADATA: &[&str] = &[
    ".fseventsd",
    ".Trashes",
    ".Spotlight-V100",
    ".TemporaryItems",
    ".DocumentRevisions-V100",
    ".journal",
    ".journal_info_block",
    ".HFS+ Private Directory Data\r",
];

/// Whether `name`, a path from the root of the mounted volume, is in [`VOLUME_METADATA`].
fn is_volume_metadata(name: &str) -> bool {
    VOLUME_METADATA.contains(&name)
}

pub(super) fn only_on_macos(what: &str) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        Ok(())
    } else {
        Err(format!("{what} runs on macOS only"))
    }
}

/// The universal programs joined by `package macos`.
fn universal_dir() -> Result<PathBuf, String> {
    repo::path("target/package/work/macos-universal")
}

/// `package macos`.
pub fn package(names: &Names) -> Result<(), String> {
    only_on_macos("`cargo xtask package macos`")?;
    // A record left by an earlier run must not stand for this image if this run fails before
    // writing its own.
    let record = signed_record_path()?;
    if let Err(error) = std::fs::remove_file(&record)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(format!("cannot remove the old {SIGNED_RECORD}: {error}"));
    }
    let mut built = Vec::new();
    for target in TARGETS {
        built.push(super::build_desktop(
            target,
            &[(
                "MACOSX_DEPLOYMENT_TARGET",
                OsStr::new(MINIMUM_SYSTEM_VERSION),
            )],
        )?);
    }
    let universal = super::fresh_work_dir("macos-universal")?;
    for program in PROGRAMS {
        let mut lipo = Tool::new("disk image: lipo", "lipo")
            .arg("-create")
            .arg("-output")
            .arg(universal.join(program));
        for programs in &built {
            let path = programs
                .get(program)
                .ok_or_else(|| format!("the build reported no program {program}"))?;
            lipo = lipo.arg(path);
        }
        lipo.run()?;
    }

    let root = super::fresh_work_dir("macos-image")?;
    let template = repo::read(PLIST_TEMPLATE)?;
    let icns = super::read(&repo::path(ICNS)?, ICNS)?;
    let notices = super::notice_files(names, Scope::MacOs)?;
    let credits = credits_file()?;
    for (name, bytes) in layout(
        &plist(&template, &names.version)?,
        &icns,
        &credits,
        &notices,
    ) {
        let mut path = root.clone();
        path.extend(name.split('/'));
        super::write(&path, &bytes, &name)?;
    }
    for (program, path) in PROGRAMS.iter().zip(program_paths()) {
        let mut target = root.clone();
        target.extend(path.split('/'));
        super::write(
            &target,
            &super::read(&universal.join(program), program)?,
            &path,
        )?;
        make_executable(&target)?;
    }
    link_applications(&root)?;
    let app = root.join(APP);
    Tool::new("disk image: plutil", "plutil")
        .arg("-lint")
        .arg(app.join("Contents").join("Info.plist"))
        .run()?;
    // The nested program first: signing the bundle refuses unsigned code inside it.
    Tool::new("disk image: sign the CLI ad hoc", "codesign")
        .args(["--force", "--sign", "-", "--timestamp=none"])
        .arg(app.join("Contents").join("MacOS").join(CLI_APP))
        .run()?;
    Tool::new("disk image: sign the app ad hoc", "codesign")
        .args(["--force", "--sign", "-", "--timestamp=none", "--identifier"])
        .arg(super::APP_ID)
        .arg(&app)
        .run()?;
    Tool::new("disk image: check the signature", "codesign")
        .args(["--verify", "--deep", "--strict", "--verbose=2"])
        .arg(&app)
        .run()?;
    let signed = super::windows::files_under(&root, &|name, kind| {
        name == "Applications" && kind.is_symlink()
    })?;
    super::write(
        &record,
        render_record(&signed).as_bytes(),
        &format!("{}/{SIGNED_RECORD}", super::WORK_DIR),
    )?;
    let dmg = super::out_dir()?.join(names.dmg());
    Tool::new("disk image: hdiutil create", "hdiutil")
        .arg("create")
        .arg("-volname")
        .arg(format!("{PRODUCT} {}", names.version))
        .arg("-srcfolder")
        .arg(&root)
        .args(["-fs", "HFS+", "-format", "UDZO", "-ov", "-quiet"])
        .arg(&dmg)
        .run()?;
    println!("wrote {OUT_DIR}/{}", names.dmg());
    Ok(())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("cannot mark a program executable: {error}"))
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> Result<(), String> {
    Err(String::from("the disk image is made on macOS only"))
}

#[cfg(unix)]
fn link_applications(root: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink("/Applications", root.join("Applications"))
        .map_err(|error| format!("cannot link /Applications: {error}"))
}

#[cfg(not(unix))]
fn link_applications(_: &Path) -> Result<(), String> {
    Err(String::from("the disk image is made on macOS only"))
}

/// Detaches the mounted image when dropped, so that a failed check does not leave it attached.
pub(super) struct Mounted {
    pub(super) point: PathBuf,
}

impl Drop for Mounted {
    fn drop(&mut self) {
        let detached = Tool::new("verify dmg: hdiutil detach", "hdiutil")
            .arg("detach")
            .arg(&self.point)
            .arg("-quiet")
            .run();
        if let Err(error) = detached {
            eprintln!("{error}");
        }
    }
}

/// Mounts the disk image of `names` read-only, without showing it in the Finder, at a folder of
/// `work`. The image is detached when the value returned is dropped, whatever happens after.
pub(super) fn mount(names: &Names, work: &Path, step: &str) -> Result<Mounted, String> {
    let dmg = repo::path(OUT_DIR)?.join(names.dmg());
    let point = work.join("volume");
    Tool::new(step, "hdiutil")
        .args([
            "attach",
            "-readonly",
            "-nobrowse",
            "-noautoopen",
            "-mountpoint",
        ])
        .arg(&point)
        .arg(&dmg)
        .run()?;
    Ok(Mounted { point })
}

/// `package verify dmg`.
pub fn verify(names: &Names) -> Result<Ran, String> {
    only_on_macos("`cargo xtask package verify dmg`")?;
    let dmg = repo::path(OUT_DIR)?.join(names.dmg());
    let image_searched =
        super::scan_for_paths([(names.dmg(), super::read(&dmg, &names.dmg())?.as_slice())])?;
    let record_path = signed_record_path()?;
    let record = parse_record(&String::from_utf8_lossy(&super::read(
        &record_path,
        &format!(
            "{}/{SIGNED_RECORD}, which `cargo xtask package macos` writes",
            super::WORK_DIR
        ),
    )?))?;
    let work = super::fresh_work_dir("dmg-test")?;
    let mounted = mount(names, &work, "verify dmg: hdiutil attach")?;
    let volume = mounted.point.clone();
    let app = volume.join(APP);

    // The link to /Applications is checked below, not followed; what the system writes at the
    // root of a volume on its own is not part of the image ([`VOLUME_METADATA`]).
    let found = super::windows::files_under(&volume, &|name, kind| {
        (name == "Applications" && kind.is_symlink()) || is_volume_metadata(name)
    })?;
    let template = repo::read(PLIST_TEMPLATE)?;
    let icns = super::read(&repo::path(ICNS)?, ICNS)?;
    let notices = super::notice_files(names, Scope::MacOs)?;
    let mut expected = layout(
        &plist(&template, &names.version)?,
        &icns,
        &credits_file()?,
        &notices,
    );
    let universal = universal_dir()?;
    for (program, path) in PROGRAMS.iter().zip(program_paths()) {
        expected.insert(path, super::read(&universal.join(program), program)?);
    }
    // `codesign` writes the signature into the programs and adds `_CodeSignature`, so those are
    // compared with the record of what was signed rather than with what was built; every other
    // file is compared both ways.
    let programs = program_paths();
    let problems = super::windows::compare("the disk image", &expected, &found, &|name| {
        name.starts_with(&format!("{APP}/Contents/_CodeSignature/"))
    });
    let problems: Vec<String> = problems
        .into_iter()
        .filter(|problem| {
            !programs
                .iter()
                .any(|program| problem.ends_with(&format!("another {program}")))
        })
        .collect();
    let mut problems = problems;
    let link = volume.join("Applications");
    let points_to_applications =
        std::fs::read_link(&link).is_ok_and(|target| target == Path::new("/Applications"));
    if !points_to_applications {
        problems.push(String::from("the disk image has no link to /Applications"));
    }
    problems.extend(check_record(&record, &found));
    if !problems.is_empty() {
        return Err(format!("verify dmg: {}", problems.join("; ")));
    }
    for program in [EXECUTABLE, CLI_APP] {
        let output = Tool::new("verify dmg: lipo -archs", "lipo")
            .arg("-archs")
            .arg(app.join("Contents").join("MacOS").join(program))
            .run()?;
        let archs: Vec<&str> = output.stdout.split_whitespace().collect();
        if archs != ARCHS {
            return Err(format!(
                "verify dmg: {program} holds the architectures {archs:?}, not {ARCHS:?}"
            ));
        }
        // PRD-062: each architecture starts on the floor, as the program itself records it; a
        // toolchain or a dependency that raised it would otherwise ship unnoticed.
        let path = app.join("Contents").join("MacOS").join(program);
        let problems = super::macho::floor_problems(
            program,
            &super::read(&path, program)?,
            MINIMUM_SYSTEM_VERSION,
        );
        if !problems.is_empty() {
            return Err(format!("verify dmg: {}", problems.join("; ")));
        }
    }
    Tool::new("verify dmg: codesign --verify", "codesign")
        .args(["--verify", "--deep", "--strict", "--verbose=2"])
        .arg(&app)
        .run()?;
    let volume_searched = super::scan_for_paths(
        found
            .iter()
            .map(|(name, bytes)| (format!("{}: {name}", names.dmg()), bytes.as_slice())),
    )?;
    let macos = app.join("Contents").join("MacOS");
    let tested = super::self_test("verify dmg: self-test", macos.join(EXECUTABLE))
        .current_dir(&work)
        .run();
    // Whatever the self-test's outcome, its keychain item is not left on the runner.
    let left = remove_self_test_item(tested.is_ok());
    tested?;
    if let Some(problem) = left {
        return Err(problem);
    }
    let output = Tool::new("verify dmg: CLI version", macos.join(CLI_APP))
        .arg("--version")
        .current_dir(&work)
        .run()?;
    let expected_line = format!("{CLI_APP} {}", names.version);
    if output.stdout.lines().next().map(str::trim) != Some(expected_line.as_str()) {
        return Err(format!(
            "verify dmg: `{CLI_APP} --version` does not start with `{expected_line}`"
        ));
    }
    drop(mounted);
    Ok(super::path_search_outcome(
        image_searched && volume_searched,
        &names.dmg(),
        &format!(
            "{}: universal ({}), each architecture built for macOS {MINIMUM_SYSTEM_VERSION} \
             or earlier as the programs record it, signed ad hoc, the files that were signed, \
             no path of this machine; from the mounted image {}",
            names.dmg(),
            ARCHS.join(" and "),
            super::self_test_scope()
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        APP, EXECUTABLE, MINIMUM_SYSTEM_VERSION, PLIST_TEMPLATE, README, SELF_TEST_ITEM_REMOVAL,
        check_record, credits, is_volume_metadata, layout, parse_record, plist, program_paths,
        render_record, trademark_notice,
    };
    use crate::package::zip::Entries;
    use firecraft_testkit::covers;
    use std::collections::BTreeMap;

    /// The signed folder of a test: both programs, a signature file and a notice.
    fn signed() -> Entries {
        let [app, cli] = program_paths();
        Entries::from([
            (app, b"signed app".to_vec()),
            (cli, b"signed cli".to_vec()),
            (
                format!("{APP}/Contents/_CodeSignature/CodeResources"),
                b"resources".to_vec(),
            ),
            (String::from("NOTICE"), b"notice".to_vec()),
        ])
    }

    #[test]
    fn the_mounted_volume_must_hold_exactly_what_was_signed() {
        covers!("REL-010");
        let record = parse_record(&render_record(&signed())).unwrap();
        assert_eq!(record.len(), 4);
        assert_eq!(check_record(&record, &signed()), Vec::<String>::new());

        // A program that differs from the one signed is named with what was read and recorded.
        let [app, cli] = program_paths();
        let mut changed = signed();
        changed.insert(cli.clone(), b"another cli".to_vec());
        let problems = check_record(&record, &changed);
        assert_eq!(problems.len(), 1);
        let read = crate::package::sums::sha256_hex(b"another cli");
        let expected = crate::package::sums::sha256_hex(b"signed cli");
        assert_eq!(
            problems[0],
            format!(
                "{cli} on the mounted volume has the SHA-256 {read}, but macos-signed.sha256 \
                 recorded {expected} when it was signed"
            )
        );

        // A file that was signed but is missing, and one that was not signed, are both named.
        let mut missing = signed();
        missing.remove(&format!("{APP}/Contents/_CodeSignature/CodeResources"));
        missing.insert(String::from(".hidden"), b"x".to_vec());
        assert_eq!(
            check_record(&record, &missing),
            [
                format!(
                    "{APP}/Contents/_CodeSignature/CodeResources was signed into the image's \
                     folder but is not on the mounted volume"
                ),
                String::from(
                    ".hidden is on the mounted volume but was not in the folder that was signed"
                ),
            ]
        );

        // A record without the programs does not pass, even against a volume without them.
        let mut partial = signed();
        partial.remove(&app);
        let partial_record = parse_record(&render_record(&partial)).unwrap();
        assert_eq!(
            check_record(&partial_record, &partial),
            [format!("macos-signed.sha256 names no {app}")]
        );
    }

    #[test]
    fn a_damaged_record_is_refused() {
        covers!("REL-010");
        let hash = "0".repeat(64);
        assert!(parse_record(&format!("{hash}  a\n")).is_ok());
        assert!(parse_record(&format!("{hash} a\n")).is_err());
        assert!(parse_record(&format!("{}  a\n", "0".repeat(63))).is_err());
        assert!(parse_record(&format!("{}  a\n", "A".repeat(64))).is_err());
        assert!(parse_record(&format!("{hash}  \n")).is_err());
        assert!(parse_record(&format!("{hash}  a\n{hash}  a\n")).is_err());
    }

    #[test]
    fn only_what_the_system_writes_at_the_root_of_a_volume_is_left_out() {
        covers!("REL-010", "SEC-089");
        for name in [".fseventsd", ".Trashes", ".Spotlight-V100", ".journal"] {
            assert!(is_volume_metadata(name), "{name}");
        }
        for name in [
            ".DS_Store",
            ".VolumeIcon.icns",
            ".background",
            ".hidden",
            "FireCraft.app/.fseventsd",
            "NOTICE",
        ] {
            assert!(!is_volume_metadata(name), "{name}");
        }
    }

    #[test]
    fn the_plist_names_the_identifier_the_version_and_the_minimum_system() {
        covers!("REL-010", "PRD-040");
        let template = crate::repo::read(PLIST_TEMPLATE).unwrap();
        let text = plist(&template, "1.2.3").unwrap();
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        let value = |key: &str| {
            let at = lines
                .iter()
                .position(|line| *line == format!("<key>{key}</key>"))
                .unwrap();
            lines[at.saturating_add(1)].to_owned()
        };
        assert_eq!(
            value("CFBundleIdentifier"),
            "<string>io.github.georgemilroy.firecraft</string>"
        );
        assert_eq!(
            value("CFBundleShortVersionString"),
            "<string>1.2.3</string>"
        );
        assert_eq!(value("CFBundleVersion"), "<string>1.2.3</string>");
        assert_eq!(value("CFBundleExecutable"), "<string>FireCraft</string>");
        assert_eq!(
            value("CFBundleExecutable"),
            format!("<string>{EXECUTABLE}</string>")
        );
        assert_eq!(value("CFBundleName"), "<string>FireCraft</string>");
        assert_eq!(value("CFBundleIconFile"), "<string>FireCraft.icns</string>");
        assert_eq!(value("CFBundlePackageType"), "<string>APPL</string>");
        assert_eq!(value("NSHighResolutionCapable"), "<true/>");
        assert_eq!(
            value("LSMinimumSystemVersion"),
            format!("<string>{MINIMUM_SYSTEM_VERSION}</string>")
        );
        assert!(!text.contains('@'));
        assert!(plist("<plist/>", "1.2.3").is_err());
    }

    #[test]
    fn the_image_holds_the_bundle_with_its_notices_and_the_notices_beside_it() {
        covers!("REL-010");
        let notices = BTreeMap::from([
            (String::from("NOTICE"), b"n".to_vec()),
            (String::from("THIRD-PARTY-LICENSES.txt"), b"t".to_vec()),
        ]);
        let files = layout("plist", b"icns", "credits", &notices);
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "FireCraft.app/Contents/Info.plist",
                "FireCraft.app/Contents/PkgInfo",
                "FireCraft.app/Contents/Resources/Credits.html",
                "FireCraft.app/Contents/Resources/FireCraft.icns",
                "FireCraft.app/Contents/Resources/NOTICE",
                "FireCraft.app/Contents/Resources/THIRD-PARTY-LICENSES.txt",
                "NOTICE",
                "THIRD-PARTY-LICENSES.txt",
            ]
        );
        assert!(APP.ends_with(".app"));
    }

    #[test]
    fn the_bundles_credits_carry_the_trademark_notice_of_the_readme() {
        covers!("PRD-041");
        // The repository's own README: the notice the app's About shows as well.
        let readme = crate::repo::read(README).unwrap();
        let notice = trademark_notice(&readme).unwrap();
        assert!(
            notice.starts_with(
                "FireCraft is an independent open-source project. It is not affiliated with"
            ),
            "{notice}"
        );
        assert!(
            notice.ends_with("the services this tool works with."),
            "{notice}"
        );
        assert!(
            !notice.contains('\n') && !notice.contains("  "),
            "{notice:?}"
        );
        let file = credits(&notice);
        assert!(
            file.starts_with("<!DOCTYPE html>\n<html lang=\"en\">"),
            "{file}"
        );
        assert!(file.contains(&format!(">{notice}</p>")), "{file}");

        // Only the paragraph under the heading is taken, on one line.
        let other = "# X\n\n## Trademarks\n\nA is not affiliated with B.\nB's marks are trademarks of B.\n\nMore text.\n\n## Next\n";
        assert_eq!(
            trademark_notice(other).unwrap(),
            "A is not affiliated with B. B's marks are trademarks of B."
        );
        // A README without the heading, or with something else under it, is refused.
        assert!(trademark_notice("# X\n\nNo such heading.\n").is_err());
        assert!(
            trademark_notice("## Trademarks\n\n## Next\n\ntrademarks of, not affiliated\n")
                .is_err()
        );
        assert!(trademark_notice("## Trademarks\n\nSomething else.\n").is_err());
        // Markup in the notice is text in the file.
        assert!(credits("a <b> & c").contains(">a &lt;b&gt; &amp; c</p>"));
    }

    #[test]
    fn the_desktop_app_inside_the_bundle_is_named_as_the_product_and_the_cli_beside_it() {
        covers!("REL-010", "UX-007");
        assert_eq!(
            program_paths(),
            [
                "FireCraft.app/Contents/MacOS/FireCraft",
                "FireCraft.app/Contents/MacOS/firecraft-cli",
            ]
        );
        // The file system of a Mac ignores case: no two programs may differ by case alone.
        let [app, cli] = program_paths().map(|path| path.to_ascii_lowercase());
        assert_ne!(app, cli);
        // The Windows artifacts keep the Cargo binary's name.
        assert_eq!(super::super::DESKTOP_APP, "firecraft");
    }

    #[test]
    fn after_the_self_test_its_own_keychain_item_and_no_other_is_removed() {
        // The removal names exactly the release service and the self-test's account, as the
        // desktop vault defines them; never the device key's account.
        covers!("QA-054");
        assert_eq!(
            SELF_TEST_ITEM_REMOVAL,
            [
                "delete-generic-password",
                "-s",
                "io.github.georgemilroy.firecraft",
                "-a",
                "self-test/v1"
            ]
        );
        let vault = crate::repo::read("crates/platform-native/src/vault/keychain.rs").unwrap();
        assert!(vault.contains(&format!(
            "pub const SERVICE: &str = \"{}\";",
            SELF_TEST_ITEM_REMOVAL[2]
        )));
        assert!(vault.contains(&format!(
            "pub const SELF_TEST_ACCOUNT: &str = \"{}\";",
            SELF_TEST_ITEM_REMOVAL[4]
        )));
        assert!(vault.contains("pub const ACCOUNT: &str = \"device-key/v1\";"));
        assert!(!SELF_TEST_ITEM_REMOVAL.contains(&"device-key/v1"));
    }
}
