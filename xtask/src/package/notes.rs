//! `cargo xtask release-notes <version | unreleased>`: the notes of a release (REL-013,
//! REL-014), printed: the changelog's section of that version (`unreleased` takes the Unreleased
//! section, for a dry run), then what the unsigned builds make each system show and how to go
//! on, then how to check a download against `SHA256SUMS`.
//!
//! The wording of the system warnings follows Microsoft's and Apple's own pages, checked on
//! 2026-12-20: "SmartScreen reputation for Windows app developers" (Microsoft Learn), "Smart App
//! Control: frequently asked questions" (Microsoft Support), "Safely open apps on your Mac"
//! (Apple Support, 102445) and "Open a Mac app from an unknown developer" (macOS User Guide,
//! mh40616). Smart App Control first asks Microsoft's cloud service and runs an app it believes
//! safe; it blocks an unsigned app only when the service cannot tell, and no single app can be
//! allowed. Apple's guide offers Open Anyway for about an hour after the attempt to open the app.
//! The keychain paragraph states what is known:
//! FireCraft saves nothing in the keychain yet, and how macOS treats an item after an update of
//! an unsigned build is still to be settled (KC-093).

use crate::repo;

const CHANGELOG: &str = "CHANGELOG.md";

/// The fixed part of every set of notes while builds are unsigned (REL-014).
pub const UNSIGNED: &str = "\
## These builds are not signed

FireCraft's Windows and macOS builds are not yet signed with a code-signing certificate, so \
Windows and macOS cannot tell who made them and warn you before the first start. The builds are \
made only by this project's release workflow from the tagged commit; check your download against \
`SHA256SUMS` as described below before you open it, which shows that it is complete and is the \
file this release lists (but is not a signature). Signing is planned for a later version; \
until then, the notes of every release say so here.

### Windows

The installer and the app in the portable archive are unsigned. When you start one, Microsoft \
Defender SmartScreen may show **Windows protected your PC**. Check that the file is the one you \
downloaded from this page; the dialog then lets you choose **Run anyway**. Each new version \
starts again without a reputation, so the warning can come back after an update.

On Windows 11 with **Smart App Control** turned on, Windows first asks Microsoft's cloud service \
whether the app is known to be safe, and runs it if the service believes so. When the service \
cannot tell, Smart App Control blocks an unsigned app, and there is no way to allow a single app \
anyway. If it blocks FireCraft, use the web app instead, or run FireCraft on a computer where \
Smart App Control is off. Your organization's policy can also prevent running an unrecognized app.

The installer installs for your user account only and does not ask for administrator rights.

### macOS

FireCraft is built to start on macOS 11 (Big Sur) and later, on Apple silicon and on Intel. \
Continuous integration tests it on macOS 15 only: **macOS 11 and 12 are untested**. If it does \
not start there, please report it.

`FireCraft.app` is signed ad hoc only, which lets it run on Apple silicon at all; it is not \
signed with an Apple Developer ID and not notarized by Apple. The first time you open it, macOS \
shows a warning that Apple cannot check \u{201c}FireCraft\u{201d} for malicious software, and \
does not open it. To open it anyway, on macOS 15 and later:

1. Try to open FireCraft once, and close the warning (choose **Done**, not **Move to Trash**).
2. Open **System Settings**, go to **Privacy & Security**, and scroll down to **Security**.
3. Next to the message about FireCraft, click **Open Anyway**, and confirm with your password if \
asked. The button is offered for about an hour after you tried to open the app; if it is gone, \
start again at step 1.
4. When the warning appears again, click **Open**.

macOS remembers this choice for this copy of the app. A new version needs it again.

**Keychain.** This version saves nothing in your keychain. Versions that save connections will \
keep their secrets in the keychain; because an unsigned build changes its signature with every \
version, macOS may then ask after an update whether FireCraft may use the item it saved before. \
Allow it only for a copy you downloaded from this page and checked.

## Verify your download

`SHA256SUMS` lists the SHA-256 checksum of every file of this release. Download it to the same \
folder as your file, then compare:

- Windows (PowerShell): `Get-FileHash .\\<file> -Algorithm SHA256`, and compare the hash it \
prints with the line of `SHA256SUMS` that names the file (case does not matter).
- macOS: `shasum -a 256 <file>`, and compare with the line of `SHA256SUMS` that names the file.
- Linux: `sha256sum --check --ignore-missing SHA256SUMS`, which checks every listed file that \
is present.

If the checksums differ, do not open the file: download it again, and report the difference if \
it persists.

A matching checksum shows that your download is complete and is the file this release lists. It \
is not a signature: `SHA256SUMS` comes from the same release as the files, so someone who could \
replace the files of this release could replace the list too.
";

/// The changelog's section for `version` (`X.Y.Z`), or for Unreleased with `None`: the lines
/// after its `## [...]` heading, up to the next `## ` heading.
pub fn section(changelog: &str, version: Option<&str>) -> Result<String, String> {
    let wanted = match version {
        Some(version) => format!("## [{version}]"),
        None => String::from("## [Unreleased]"),
    };
    let mut lines = changelog
        .lines()
        .skip_while(|line| !line.starts_with(&wanted));
    if lines.next().is_none() {
        return Err(format!("{CHANGELOG} has no section `{wanted}`"));
    }
    let body: Vec<&str> = lines.take_while(|line| !line.starts_with("## ")).collect();
    let body = body.join("\n").trim().to_owned();
    if body.is_empty() {
        return Err(format!("the section `{wanted}` of {CHANGELOG} is empty"));
    }
    Ok(body)
}

/// The notes for `version`, or for a dry run from Unreleased with `None`.
pub fn render(changelog: &str, version: Option<&str>) -> Result<String, String> {
    let body = section(changelog, version)?;
    let title = match version {
        Some(version) => format!("# FireCraft {version}"),
        None => String::from("# FireCraft (unreleased; dry run)"),
    };
    Ok(format!("{title}\n\n{body}\n\n{UNSIGNED}"))
}

/// `cargo xtask release-notes <version | unreleased>`.
pub fn run(args: &[&str]) -> Result<(), String> {
    let version = match args {
        ["unreleased"] => None,
        [version] => {
            let version = version.strip_prefix('v').unwrap_or(version);
            let plain = version.split('.').count() == 3
                && version
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
            if !plain {
                return Err(format!("`{version}` is not a version X.Y.Z"));
            }
            Some(version)
        }
        _ => {
            return Err(String::from(
                "usage: cargo xtask release-notes <X.Y.Z | vX.Y.Z | unreleased>",
            ));
        }
    };
    print!("{}", render(&repo::read(CHANGELOG)?, version)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{UNSIGNED, render, section};
    use firecraft_testkit::covers;

    const CHANGELOG: &str = "# Changelog\n\nIntro.\n\n## [Unreleased]\n\n### Added\n\n- New \
                             thing.\n\n## [0.0.1] - 2026-12-20\n\n### Added\n\n- First.\n";

    #[test]
    fn takes_the_section_of_the_version_or_unreleased() {
        covers!("REL-014");
        assert_eq!(
            section(CHANGELOG, None).unwrap(),
            "### Added\n\n- New thing."
        );
        assert_eq!(
            section(CHANGELOG, Some("0.0.1")).unwrap(),
            "### Added\n\n- First."
        );
        assert!(section(CHANGELOG, Some("0.0.2")).is_err());
        assert!(section("## [Unreleased]\n\n## [0.0.1]\n", None).is_err());
    }

    #[test]
    fn the_notes_say_the_builds_are_unsigned_and_how_to_open_and_verify_them() {
        covers!("REL-014", "PRD-062");
        let notes = render(CHANGELOG, Some("0.0.1")).unwrap();
        assert!(notes.starts_with("# FireCraft 0.0.1\n\n### Added\n\n- First.\n\n"));
        assert!(notes.ends_with(UNSIGNED));
        for needed in [
            "not signed",
            "Windows protected your PC",
            "Run anyway",
            "Smart App Control",
            "Developer ID",
            "notarized",
            "Privacy & Security",
            "Open Anyway",
            "keychain",
            "SHA256SUMS",
            "Get-FileHash",
            "shasum -a 256",
            "sha256sum --check",
            // Smart App Control asks the cloud first and blocks only when it cannot tell.
            "first asks Microsoft's cloud service",
            "When the service cannot tell, Smart App Control blocks an unsigned app",
            "no way to allow a single app",
            // How long macOS offers the button.
            "about an hour",
            // What the checksums prove, and what they do not.
            "is complete and is the file this release lists",
            "is not a signature",
            "could replace the list too",
        ] {
            assert!(notes.contains(needed), "the notes lack {needed}");
        }
        // PRD-062: the floor the packaging builds for, and the versions no run has tested.
        assert!(notes.contains("built to start on macOS 11 (Big Sur) and later"));
        assert!(notes.contains("**macOS 11 and 12 are untested**"));
        assert_eq!(
            crate::package::macos::MINIMUM_SYSTEM_VERSION,
            "11.0",
            "the notes name the floor the packaging builds for"
        );
        // An unsigned app is not said to be blocked in every case.
        assert!(!notes.contains("an unsigned app is blocked"));
        assert!(
            render(CHANGELOG, None)
                .unwrap()
                .starts_with("# FireCraft (unreleased")
        );
    }
}
