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
//!    treats the app as unsigned, and the release notes say so (REL-014).
//! 4. `hdiutil create` writes a compressed image (UDZO) of the folder.
//!
//! `package verify dmg` mounts the image read-only, checks both architectures with `lipo
//! -archs`, the signature with `codesign --verify --strict`, the files and the notices, runs the
//! self-test and the CLI from the mounted volume, searches every file for a path of this machine,
//! and detaches the image whatever happened. `package verify mac-app` then drives the app's
//! window, menu bar and shortcuts from the mounted image ([`super::mac_app`]).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::third_party::Scope;
use super::zip::Entries;
use super::{CLI_APP, DESKTOP_APP, Names, OUT_DIR, PRODUCT, Tool};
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

/// The files of the disk image's folder other than the programs and the `/Applications` link,
/// by path from that folder: the bundle's Info.plist, icon and notices, and the notices beside
/// the bundle.
pub fn layout(
    plist: &str,
    icns: &[u8],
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
    for program in [DESKTOP_APP, CLI_APP] {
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
    for (name, bytes) in layout(&plist(&template, &names.version)?, &icns, &notices) {
        let mut path = root.clone();
        path.extend(name.split('/'));
        super::write(&path, &bytes, &name)?;
    }
    for (program, path) in [DESKTOP_APP, CLI_APP].iter().zip(program_paths()) {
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
        .args(["--verify", "--strict", "--verbose=2"])
        .arg(&app)
        .run()?;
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
pub fn verify(names: &Names) -> Result<(), String> {
    only_on_macos("`cargo xtask package verify dmg`")?;
    let dmg = repo::path(OUT_DIR)?.join(names.dmg());
    super::scan_for_paths([(names.dmg(), super::read(&dmg, &names.dmg())?.as_slice())])?;
    let work = super::fresh_work_dir("dmg-test")?;
    let mounted = mount(names, &work, "verify dmg: hdiutil attach")?;
    let volume = mounted.point.clone();
    let app = volume.join(APP);

    // The link to /Applications is checked below, not followed; what the file system keeps at
    // the root of a volume (`.fseventsd`, `.Trashes`, a journal) is not part of the image.
    let found = super::windows::files_under(&volume, &|name, kind| {
        (name == "Applications" && kind.is_symlink())
            || (!name.contains('/') && name.starts_with('.'))
    })?;
    let template = repo::read(PLIST_TEMPLATE)?;
    let icns = super::read(&repo::path(ICNS)?, ICNS)?;
    let notices = super::notice_files(names, Scope::MacOs)?;
    let mut expected = layout(&plist(&template, &names.version)?, &icns, &notices);
    let universal = universal_dir()?;
    for (program, path) in [DESKTOP_APP, CLI_APP].iter().zip(program_paths()) {
        expected.insert(path, super::read(&universal.join(program), program)?);
    }
    // `codesign` writes the signature into the programs and adds `_CodeSignature`; the
    // programs are therefore compared by their architectures and signature, not their bytes.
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
    }
    Tool::new("verify dmg: codesign --verify", "codesign")
        .args(["--verify", "--strict", "--verbose=2"])
        .arg(&app)
        .run()?;
    super::scan_for_paths(
        found
            .iter()
            .map(|(name, bytes)| (format!("{}: {name}", names.dmg()), bytes.as_slice())),
    )?;
    let macos = app.join("Contents").join("MacOS");
    Tool::new("verify dmg: self-test", macos.join(EXECUTABLE))
        .arg("--self-test")
        .current_dir(&work)
        .run()?;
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
    println!(
        "{}: universal ({}), signed ad hoc, the expected files, no path of this machine; the \
         self-test passed from the mounted image",
        names.dmg(),
        ARCHS.join(" and ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        APP, EXECUTABLE, MINIMUM_SYSTEM_VERSION, PLIST_TEMPLATE, layout, plist, program_paths,
    };
    use firecraft_testkit::covers;
    use std::collections::BTreeMap;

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
        let files = layout("plist", b"icns", &notices);
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "FireCraft.app/Contents/Info.plist",
                "FireCraft.app/Contents/PkgInfo",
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
}
