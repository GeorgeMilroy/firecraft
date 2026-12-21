//! `cargo xtask release-notes <version | unreleased | rehearsal>`: the notes of a release
//! (REL-013, REL-014, REL-015), printed. In order:
//!
//! 1. the changelog's section of that version (`unreleased` takes the Unreleased section);
//! 2. the known problems, from [`KNOWN_PROBLEMS`], a file of their own (REL-013);
//! 3. what the unsigned builds make each system show and how to go on (REL-014);
//! 4. what FireCraft keeps in the system's keychain, and what macOS may ask after an update
//!    (REL-015), naming the item as the desktop vault's sources define it;
//! 5. how to check a download against `SHA256SUMS`.
//!
//! `rehearsal` writes the notes a release made now would carry, for the `main` workflow, which
//! runs it on every commit so that a broken notes step shows on the commit that broke it rather
//! than on the day of a release: the Unreleased section when it has entries, otherwise (right
//! after a release, when the Unreleased section is empty) the section of the workspace version.
//!
//! The wording of the system warnings follows Microsoft's and Apple's own pages, checked on
//! 2026-12-20: "SmartScreen reputation for Windows app developers" (Microsoft Learn), "Smart App
//! Control: frequently asked questions" (Microsoft Support), "Safely open apps on your Mac"
//! (Apple Support, 102445) and "Open a Mac app from an unknown developer" (macOS User Guide,
//! mh40616). Smart App Control first asks Microsoft's cloud service and runs an app it believes
//! safe; it blocks an unsigned app only when the service cannot tell, and no single app can be
//! allowed. Apple's guide offers Open Anyway for about an hour after the attempt to open the app.
//!
//! The keychain part states what is known and nothing more. Known: the release build keeps the
//! device key in the system keychain, as one item (SEC-002), creates it only when neither the
//! item nor a store exists (LOC-062), and on Windows writes it for this computer only (KC-327);
//! on macOS it is in the file-based login keychain, which iCloud Keychain does not synchronize
//! (KC-331); a process reads an item it created itself without a prompt (KC-358); a refused or
//! unanswered keychain leaves the store unread and unchanged, with a retry (LOC-016, SEC-122).
//! Not known (KC-093, Open): whether macOS asks after an update of a build signed ad hoc,
//! whether "Always Allow" is then remembered, and whether the separate CLI is asked. So the notes
//! say "may" for each of those. The paragraph is tied to the code, not to its own words: it
//! names the item from the constants of the vault's sources, and the notes cannot be written when
//! the release build stops keeping its key in the system keychain, so that the paragraph is
//! rewritten then rather than left false.

use crate::repo;

const CHANGELOG: &str = "CHANGELOG.md";

/// The known problems of the next release, kept apart from the changelog: the changelog records
/// what each version changed and is not edited once released, while this file says what is known
/// to be wrong at the time of the release, and is edited whenever a problem is found or fixed
/// (REL-013). It lives with the packaging because it is part of what a release ships.
pub const KNOWN_PROBLEMS: &str = "packaging/known-problems.md";

/// The line in [`KNOWN_PROBLEMS`] after which the text for users begins; what comes before it is
/// for the maintainers and is not copied.
const KNOWN_PROBLEMS_START: &str = "---";

/// What [`KNOWN_PROBLEMS`] says when no problem is known: a line written on purpose, so that an
/// empty or truncated file is never taken to mean "none".
pub const NONE_KNOWN: &str = "None known.";

/// The desktop vault's sources, from which the keychain item is named.
const VAULT_SOURCE: &str = "crates/platform-native/src/vault/keychain.rs";
const STORE_SETUP_SOURCE: &str = "crates/platform-native/src/store_setup.rs";

/// What a release build's store setup holds when it keeps the device key in the system keychain.
const RELEASE_USES_SYSTEM_KEYCHAIN: &str = "keychain: Keeper::System";

/// The keychain item a release build keeps (SEC-002), as the vault's sources define it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeychainItem {
    pub service: String,
    pub account: String,
}

/// The fixed part of every set of notes while builds are unsigned (REL-014), up to the keychain.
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
";

/// The fixed part after the keychain: how to check a download.
pub const VERIFY: &str = "\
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

/// The keychain section (REL-015, SEC-002, LOC-016, KC-093): what is kept, under which name, and
/// what macOS may ask after an update of a build signed ad hoc.
pub fn keychain_section(item: &KeychainItem) -> String {
    let KeychainItem { service, account } = item;
    format!(
        "\
## What FireCraft keeps in your keychain

The desktop app encrypts what it saves on your computer (your connections and settings) with a \
key of its own, and keeps that key in your system's keychain: one item, under the name \
`{service}` and the account `{account}`. It creates the item when it first sets up its \
store on your computer, and never writes a second one while that item exists. Nothing else of yours is kept \
in the keychain. The web app does not use the system's keychain.

- **Windows:** the item is a generic credential in **Credential Manager** (under **Windows \
Credentials**, **Generic Credentials**), whose name contains `{service}`. It is kept for this \
computer only and does not travel with your Windows profile to other computers. Windows does \
not ask you before FireCraft uses it.
- **macOS:** the item is a password in your **login** keychain, which you can see in **Keychain \
Access**. iCloud Keychain does not copy it to your other devices.

**After an update on macOS.** Because each version of FireCraft is signed ad hoc, with a \
signature of its own rather than a Developer ID, macOS may not recognize a new version as the \
app that created the item. After you replace FireCraft with a new version, macOS may therefore \
ask whether FireCraft may use the item `{service}`. The command-line program `firecraft-cli` \
may be asked separately. Whether macOS asks, and whether it remembers your answer, has not yet \
been confirmed on a Mac. Answer only for a copy you downloaded from this page and checked \
against `SHA256SUMS`.

- **Always Allow:** FireCraft opens your saved data. macOS may ask again after a later update.
- **Allow:** FireCraft opens your saved data this time. macOS may ask again the next time.
- **Deny:** FireCraft cannot read the key. It says that your saved data cannot be read and why, \
offers **Try again**, and changes nothing. Your data stays on your computer, unreadable, until \
you allow FireCraft to use the item: choose **Try again** and answer the prompt with **Allow** \
or **Always Allow**.

If nobody answers the prompt, for example one asked of `firecraft-cli` in a script, FireCraft \
gives up after about 30 seconds and says so, again changing nothing. \
Do not use **Erase all data** to get past a keychain prompt: it deletes your saved connections \
and settings for good, and nothing can recover them without the key.
"
    )
}

/// The item a release build keeps in the system keychain, from the sources of the store setup
/// and of the vault. An error when the release build no longer uses the system keychain, or the
/// item's names cannot be found: the keychain section would then be false or empty.
pub fn kept_item(store_setup: &str, vault: &str) -> Result<KeychainItem, String> {
    if !store_setup.contains(RELEASE_USES_SYSTEM_KEYCHAIN) {
        return Err(format!(
            "{STORE_SETUP_SOURCE} no longer holds `{RELEASE_USES_SYSTEM_KEYCHAIN}`: the release \
             notes say that the desktop app keeps its key in the system keychain (REL-015); \
             rewrite their keychain section for what the release build does now"
        ));
    }
    let constant = |name: &str| -> Result<String, String> {
        let prefix = format!("pub const {name}: &str = \"");
        vault
            .lines()
            .find_map(|line| {
                line.trim()
                    .strip_prefix(&prefix)
                    .and_then(|rest| rest.strip_suffix("\";"))
            })
            .filter(|value| !value.is_empty() && !value.contains(['"', '\\', '`']))
            .map(str::to_owned)
            .ok_or_else(|| {
                format!(
                    "{VAULT_SOURCE} defines no `{name}` as a plain string, so the release notes \
                     cannot name the keychain item (REL-015)"
                )
            })
    };
    Ok(KeychainItem {
        service: constant("SERVICE")?,
        account: constant("ACCOUNT")?,
    })
}

/// The text of [`KNOWN_PROBLEMS`] for users: what follows the line [`KNOWN_PROBLEMS_START`],
/// which must be [`NONE_KNOWN`] alone, or a list whose items each begin with `- `.
pub fn known_problems(file: &str) -> Result<String, String> {
    let mut lines = file.lines();
    if !lines.any(|line| line.trim_end() == KNOWN_PROBLEMS_START) {
        return Err(format!(
            "{KNOWN_PROBLEMS} has no line `{KNOWN_PROBLEMS_START}` before the text for users \
             (REL-013)"
        ));
    }
    let text = lines.collect::<Vec<_>>().join("\n").trim().to_owned();
    if text.is_empty() {
        return Err(format!(
            "{KNOWN_PROBLEMS} says nothing after `{KNOWN_PROBLEMS_START}`; list the known \
             problems, or write `{NONE_KNOWN}` when there are none (REL-013)"
        ));
    }
    if text == NONE_KNOWN {
        return Ok(text);
    }
    if text.contains(NONE_KNOWN) {
        return Err(format!(
            "{KNOWN_PROBLEMS} lists problems and also says `{NONE_KNOWN}` (REL-013)"
        ));
    }
    if !text.starts_with("- ") {
        return Err(format!(
            "{KNOWN_PROBLEMS}: the text for users is `{NONE_KNOWN}` or a list whose items begin \
             with `- ` (REL-013)"
        ));
    }
    if text.lines().any(|line| line.trim() == "-") {
        return Err(format!("{KNOWN_PROBLEMS} has an empty item (REL-013)"));
    }
    Ok(text)
}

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

/// Which notes to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notes<'a> {
    /// The release of this version.
    Release(&'a str),
    /// A dry run from the Unreleased section.
    Unreleased,
}

/// Everything the notes are made from, besides the changelog.
pub struct Parts<'a> {
    /// The file [`KNOWN_PROBLEMS`], as it is.
    pub known_problems: &'a str,
    /// The item the release build keeps in the keychain.
    pub item: &'a KeychainItem,
}

/// The notes.
pub fn render(changelog: &str, notes: Notes<'_>, parts: &Parts<'_>) -> Result<String, String> {
    let (title, body) = match notes {
        Notes::Release(version) => (
            format!("# FireCraft {version}"),
            section(changelog, Some(version))?,
        ),
        Notes::Unreleased => (
            String::from("# FireCraft (unreleased; dry run)"),
            section(changelog, None)?,
        ),
    };
    let problems = known_problems(parts.known_problems)?;
    let keychain = keychain_section(parts.item);
    Ok(format!(
        "{title}\n\n{body}\n\n## Known problems\n\n{problems}\n\n{UNSIGNED}\n{keychain}\n{VERIFY}"
    ))
}

/// The notes a release made now would carry, for the `main` workflow's rehearsal: from the
/// Unreleased section when it has entries, otherwise from the section of `version`, the
/// workspace version, which a release has just moved the entries to.
pub fn rehearsal(changelog: &str, version: &str, parts: &Parts<'_>) -> Result<String, String> {
    match render(changelog, Notes::Unreleased, parts) {
        Ok(notes) => Ok(notes),
        Err(unreleased) => render(changelog, Notes::Release(version), parts).map_err(|release| {
            format!("no release could be made now: {unreleased}, and {release}")
        }),
    }
}

/// `cargo xtask release-notes`.
pub fn run(args: &[&str]) -> Result<(), String> {
    let changelog = repo::read(CHANGELOG)?;
    let known = repo::read(KNOWN_PROBLEMS)?;
    let item = kept_item(&repo::read(STORE_SETUP_SOURCE)?, &repo::read(VAULT_SOURCE)?)?;
    let parts = Parts {
        known_problems: &known,
        item: &item,
    };
    let notes = match args {
        ["unreleased"] => render(&changelog, Notes::Unreleased, &parts)?,
        ["rehearsal"] => rehearsal(&changelog, &super::version()?, &parts)?,
        [version] => {
            let version = version.strip_prefix('v').unwrap_or(version);
            let plain = version.split('.').count() == 3
                && version
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
            if !plain {
                return Err(format!("`{version}` is not a version X.Y.Z"));
            }
            render(&changelog, Notes::Release(version), &parts)?
        }
        _ => {
            return Err(String::from(
                "usage: cargo xtask release-notes <X.Y.Z | vX.Y.Z | unreleased | rehearsal>",
            ));
        }
    };
    print!("{notes}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        KNOWN_PROBLEMS, KeychainItem, NONE_KNOWN, Notes, Parts, STORE_SETUP_SOURCE, UNSIGNED,
        VAULT_SOURCE, VERIFY, kept_item, known_problems, rehearsal, render, section,
    };
    use firecraft_testkit::covers;

    const CHANGELOG: &str = "# Changelog\n\nIntro.\n\n## [Unreleased]\n\n### Added\n\n- New \
                             thing.\n\n## [0.0.1] - 2026-12-20\n\n### Added\n\n- First.\n";

    const KNOWN: &str = "For maintainers.\n\n---\n\n- One problem.\n- Another,\n  on two lines.\n";

    fn item() -> KeychainItem {
        KeychainItem {
            service: String::from("io.example.app"),
            account: String::from("key/v9"),
        }
    }

    fn notes(changelog: &str, notes: Notes<'_>) -> Result<String, String> {
        render(
            changelog,
            notes,
            &Parts {
                known_problems: KNOWN,
                item: &item(),
            },
        )
    }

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
        let notes = notes(CHANGELOG, Notes::Release("0.0.1")).unwrap();
        assert!(notes.starts_with("# FireCraft 0.0.1\n\n### Added\n\n- First.\n\n"));
        assert!(notes.contains(UNSIGNED));
        assert!(notes.ends_with(VERIFY));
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
            super::render(
                CHANGELOG,
                Notes::Unreleased,
                &Parts {
                    known_problems: KNOWN,
                    item: &item(),
                },
            )
            .unwrap()
            .starts_with("# FireCraft (unreleased")
        );
    }

    #[test]
    fn the_keychain_section_names_the_item_the_release_build_keeps_and_what_macos_may_ask() {
        // The release build keeps its device key in the system keychain, as the sources of the
        // store setup and the vault say today; the notes name that item from those sources and
        // never say that nothing is kept. Were the setup to stop using the system keychain, the
        // notes could not be written at all, so that their keychain section is rewritten.
        covers!("REL-015", "REL-014", "SEC-002");
        let setup = crate::repo::read(STORE_SETUP_SOURCE).unwrap();
        let vault = crate::repo::read(VAULT_SOURCE).unwrap();
        let kept = kept_item(&setup, &vault).unwrap();
        assert_eq!(
            kept,
            KeychainItem {
                service: crate::package::APP_ID.to_owned(),
                account: String::from("device-key/v1"),
            }
        );
        let notes = render(
            CHANGELOG,
            Notes::Release("0.0.1"),
            &Parts {
                known_problems: KNOWN,
                item: &kept,
            },
        )
        .unwrap();
        for said in [
            "saves nothing",
            "nothing in your keychain",
            "Versions that save connections will",
        ] {
            assert!(
                !notes.contains(said),
                "the notes say `{said}` while the release build keeps an item"
            );
        }
        for needed in [
            "## What FireCraft keeps in your keychain",
            "under the name `io.github.georgemilroy.firecraft` and the account `device-key/v1`",
            "never writes a second one while that item exists",
            "**Credential Manager**",
            "kept for this computer only",
            "your **login** keychain",
            "iCloud Keychain does not copy it",
            // KC-093 is open: what macOS does after an update is said with "may".
            "macOS may therefore ask whether FireCraft may use the item",
            "`firecraft-cli` may be asked separately",
            "has not yet been confirmed on a Mac",
            // What each answer does (LOC-016).
            "- **Always Allow:**",
            "- **Allow:**",
            "- **Deny:** FireCraft cannot read the key",
            "changes nothing",
            "unreadable, until you allow FireCraft to use the item",
            "**Try again**",
            // SEC-122: a prompt nobody answers.
            "gives up after about 30 seconds",
            "Do not use **Erase all data** to get past a keychain prompt",
        ] {
            assert!(notes.contains(needed), "the notes lack {needed}");
        }
        // Nothing the register leaves open is stated as a fact.
        for stated in [
            "macOS will ask",
            "macOS asks whether",
            "macOS remembers your answer",
        ] {
            assert!(!notes.contains(stated), "the notes state `{stated}`");
        }
    }

    #[test]
    fn the_notes_cannot_be_written_when_the_release_build_keeps_no_key_or_the_item_is_unnamed() {
        covers!("REL-015", "REL-014", "SEC-002");
        let vault = "pub const SERVICE: &str = \"io.example.app\";\n\
                     pub const ACCOUNT: &str = \"key/v9\";\n";
        assert_eq!(
            kept_item("keychain: Keeper::System,", vault).unwrap(),
            item()
        );
        // A release setup that keeps the key elsewhere.
        let error = kept_item("keychain: Keeper::File(path),", vault).unwrap_err();
        assert!(error.contains("rewrite their keychain section"), "{error}");
        // A vault whose names are not plain constants.
        for vault in [
            "pub const SERVICE: &str = \"io.example.app\";\n",
            "pub const ACCOUNT: &str = \"key/v9\";\n",
            "pub const SERVICE: &str = \"\";\npub const ACCOUNT: &str = \"key/v9\";\n",
            "pub const SERVICE: &str = \"a`b\";\npub const ACCOUNT: &str = \"key/v9\";\n",
        ] {
            assert!(kept_item("keychain: Keeper::System,", vault).is_err());
        }
    }

    #[test]
    fn the_notes_carry_the_known_problems_and_fail_without_them() {
        covers!("REL-013", "REL-014");
        let notes = notes(CHANGELOG, Notes::Release("0.0.1")).unwrap();
        assert!(notes.contains(
            "- First.\n\n## Known problems\n\n- One problem.\n- Another,\n  on two lines.\n\n\
             ## These builds are not signed"
        ));
        // The maintainers' part is not copied.
        assert!(!notes.contains("For maintainers."));
        // "None known" is a line of its own, written on purpose.
        assert_eq!(
            known_problems(&format!("Intro.\n---\n\n{NONE_KNOWN}\n")).unwrap(),
            NONE_KNOWN
        );
        for broken in [
            // Empty, or truncated before the text for users.
            "",
            "Intro only.\n",
            "Intro.\n---\n",
            "Intro.\n---\n\n   \n",
            // Neither "None known." nor a list.
            "Intro.\n---\nSome prose.\n",
            "Intro.\n---\n- A problem.\n\nNone known.\n",
            "Intro.\n---\n- A problem.\n-\n",
        ] {
            assert!(known_problems(broken).is_err(), "accepted {broken:?}");
            assert!(
                render(
                    CHANGELOG,
                    Notes::Release("0.0.1"),
                    &Parts {
                        known_problems: broken,
                        item: &item(),
                    },
                )
                .is_err()
            );
        }
    }

    #[test]
    fn the_known_problems_file_of_the_repository_is_valid() {
        // The file the release workflow reads is held to the same rules as above.
        covers!("REL-013", "REL-014");
        let file = crate::repo::read(KNOWN_PROBLEMS).unwrap();
        let text = known_problems(&file).unwrap();
        // Written for users: no requirement or register ID.
        assert!(
            !text.contains("KC-") && !text.contains("REL-") && !text.contains("SEC-"),
            "{text}"
        );
    }

    #[test]
    fn the_rehearsal_takes_unreleased_or_after_a_release_the_section_of_the_version() {
        // Run on every commit of main: it must not fail right after a release, when the
        // Unreleased section is empty, and must fail when neither section can be published.
        covers!("REL-013", "REL-014");
        let parts = Parts {
            known_problems: KNOWN,
            item: &item(),
        };
        assert!(
            rehearsal(CHANGELOG, "0.0.1", &parts)
                .unwrap()
                .starts_with("# FireCraft (unreleased; dry run)\n\n### Added\n\n- New thing.")
        );
        let released = "## [Unreleased]\n\n## [0.1.0] - 2027-01-10\n\n### Added\n\n- First.\n";
        assert!(
            rehearsal(released, "0.1.0", &parts)
                .unwrap()
                .starts_with("# FireCraft 0.1.0\n\n### Added\n\n- First.")
        );
        let error = rehearsal(released, "0.2.0", &parts).unwrap_err();
        assert!(
            error.contains("[Unreleased]") && error.contains("[0.2.0]"),
            "{error}"
        );
        // A missing known-problems text fails the rehearsal too.
        let broken = Parts {
            known_problems: "Intro.\n",
            item: &item(),
        };
        assert!(rehearsal(CHANGELOG, "0.0.1", &broken).is_err());
    }
}
