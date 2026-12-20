use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{
    EntryFacts, HostSystem, LocationRefusal, Owner, OwnershipRefusal, OwnershipVerdict,
    ProgramLocation, candidates, check_location, confirms, judge_ownership, working_directory,
};

fn paths(found: &[ProgramLocation]) -> Vec<&str> {
    found.iter().map(ProgramLocation::as_str).collect()
}

#[test]
fn windows_searches_path_for_gcloud_cmd_and_skips_empty_and_relative_entries() {
    covers!("CON-125");
    let path = r#"C:\Windows\system32;;relative\bin;.;C:\Tools\;"C:\Program Files\Google\Cloud SDK\google-cloud-sdk\bin";\\server\share\bin;C:drive-relative;\rooted;c:\tools"#;
    assert_eq!(
        paths(&candidates(
            HostSystem::Windows,
            Some(path),
            Some(r"C:\Users\someone")
        )),
        [
            r"C:\Windows\system32\gcloud.cmd",
            r"C:\Tools\gcloud.cmd",
            r"C:\Program Files\Google\Cloud SDK\google-cloud-sdk\bin\gcloud.cmd",
        ]
    );
    // No fixed install folder is searched on Windows (KC-349).
    assert!(candidates(HostSystem::Windows, None, Some(r"C:\Users\someone")).is_empty());
}

/// Asking whether `\\host\share\gcloud.cmd` exists would contact that host, so such entries
/// are dropped before the adapter sees them; they hide nothing that comes after them.
#[test]
fn entries_not_on_a_local_drive_are_skipped_and_hide_no_later_entry() {
    covers!("CON-125", "SEC-126");
    let path = r"\\attacker.example\share;\\?\UNC\host\s;\\.\pipe\x;\??\C:\x;//host/share;C:\Program Files\gcloud\bin";
    assert_eq!(
        paths(&candidates(HostSystem::Windows, Some(path), None)),
        [r"C:\Program Files\gcloud\bin\gcloud.cmd"]
    );
    for system in [HostSystem::Linux, HostSystem::MacOs] {
        let found = candidates(system, Some("//server/share/bin:/usr/bin"), None);
        assert_eq!(
            paths(&found).first(),
            Some(&"/usr/bin/gcloud"),
            "{system:?}"
        );
        assert!(found.iter().all(|c| !c.as_str().starts_with("//")));
    }
    // An entry whose path the rules refuse for another reason is skipped as well.
    let path = "C:\\a%b\\bin;C:\\x\u{202e}y;C:\\ok";
    assert_eq!(
        paths(&candidates(HostSystem::Windows, Some(path), None)),
        [r"C:\ok\gcloud.cmd"]
    );
}

#[test]
fn macos_searches_path_then_the_homebrew_and_installer_locations() {
    covers!("CON-125");
    let found = candidates(
        HostSystem::MacOs,
        Some("/usr/bin::bin:/usr/local/bin:./x:/opt/tools/"),
        Some("/Users/someone/"),
    );
    assert_eq!(
        paths(&found),
        [
            "/usr/bin/gcloud",
            "/usr/local/bin/gcloud",
            "/opt/tools/gcloud",
            "/opt/homebrew/bin/gcloud",
            "/opt/homebrew/share/google-cloud-sdk/bin/gcloud",
            "/usr/local/share/google-cloud-sdk/bin/gcloud",
            "/Users/someone/google-cloud-sdk/bin/gcloud",
        ]
    );
    // Without a `PATH` the fixed places are still searched; a relative home is not.
    assert_eq!(
        candidates(HostSystem::MacOs, None, Some("someone")).len(),
        4
    );
}

#[test]
fn linux_searches_path_only() {
    covers!("CON-125");
    assert_eq!(
        paths(&candidates(
            HostSystem::Linux,
            Some("/usr/bin:lib::/snap/bin"),
            Some("/home/someone")
        )),
        ["/usr/bin/gcloud", "/snap/bin/gcloud"]
    );
    assert!(candidates(HostSystem::Linux, Some(""), None).is_empty());
}

#[test]
fn windows_refuses_the_characters_the_command_interpreter_acts_on() {
    covers!("SEC-117");
    for c in ['%', '^', '&', '|', '<', '>', '"', '!'] {
        let location = format!(r"C:\Tools{c}x\gcloud.cmd");
        assert_eq!(
            check_location(HostSystem::Windows, &location),
            Err(LocationRefusal::ForbiddenCharacter(c)),
            "{c:?}"
        );
    }
    // A control character ends a command line, and disguises a path on every system.
    for c in ['\n', '\r', '\u{0}'] {
        let location = format!(r"C:\Tools{c}x\gcloud.cmd");
        assert_eq!(
            check_location(HostSystem::Windows, &location),
            Err(LocationRefusal::DisguisingCharacter),
            "{c:?}"
        );
    }
    // The same characters are allowed elsewhere, where no interpreter reads the path.
    assert_eq!(
        check_location(HostSystem::MacOs, "/opt/a%b!c/gcloud"),
        Ok(())
    );
    let error = LocationRefusal::ForbiddenCharacter('%').to_error();
    assert_eq!(error.code().as_str(), "auth.gcloud.location_character");
    assert_eq!(error.fact("character").and_then(|v| v.as_text()), Some("%"));
}

#[test]
fn a_location_must_be_absolute_on_a_local_drive() {
    covers!("SEC-126");
    assert_eq!(
        LocationRefusal::NotLocalAbsolute.to_error().code().as_str(),
        "auth.gcloud.location_not_local"
    );
    for location in [
        r"\\server\share\gcloud.cmd",
        r"\\?\C:\Tools\gcloud.cmd",
        r"\\.\C:\Tools\gcloud.cmd",
        r"\??\C:\Tools\gcloud.cmd",
        r"//server/share/gcloud.cmd",
        r"Tools\gcloud.cmd",
        r"C:Tools\gcloud.cmd",
        r"\Tools\gcloud.cmd",
        "",
    ] {
        assert_eq!(
            check_location(HostSystem::Windows, location),
            Err(LocationRefusal::NotLocalAbsolute),
            "{location}"
        );
    }
    for location in ["usr/bin/gcloud", "./gcloud", "//server/gcloud", ""] {
        for system in [HostSystem::MacOs, HostSystem::Linux] {
            assert_eq!(
                check_location(system, location),
                Err(LocationRefusal::NotLocalAbsolute),
                "{location}"
            );
        }
    }
}

#[test]
fn a_location_must_name_gcloud_itself() {
    covers!("SEC-126");
    for location in [
        r"C:\Tools\gcloud.cmd",
        r"C:\Tools\GCLOUD.CMD",
        r"c:/tools/GCloud.Cmd",
    ] {
        assert_eq!(
            check_location(HostSystem::Windows, location),
            Ok(()),
            "{location}"
        );
    }
    for location in [
        r"C:\Tools\gcloud.ps1",
        r"C:\Tools\gcloud",
        r"C:\Tools\gcloud.cmd.",
        r"C:\Tools\gcloud.cmd ",
        r"C:\Tools\gcloud.bat",
        r"C:\Tools\",
        r"C:\Tools\not-gcloud.cmd",
    ] {
        assert_eq!(
            check_location(HostSystem::Windows, location),
            Err(LocationRefusal::WrongFileName),
            "{location}"
        );
    }
    for system in [HostSystem::MacOs, HostSystem::Linux] {
        assert_eq!(check_location(system, "/usr/bin/gcloud"), Ok(()));
        for location in [
            "/usr/bin/GCLOUD",
            "/usr/bin/gcloud.cmd",
            "/usr/bin/",
            "/usr/bin/gcloud2",
        ] {
            assert_eq!(
                check_location(system, location),
                Err(LocationRefusal::WrongFileName),
                "{location}"
            );
        }
    }
    assert_eq!(
        LocationRefusal::WrongFileName.to_error().code().as_str(),
        "auth.gcloud.location_file_name"
    );
}

#[test]
fn gcloud_starts_in_the_folder_that_holds_it() {
    covers!("SEC-126");
    let cases = [
        (
            HostSystem::Windows,
            r"C:\Tools\bin\gcloud.cmd",
            Some(r"C:\Tools\bin"),
        ),
        (HostSystem::Windows, r"C:\gcloud.cmd", Some(r"C:\")),
        (
            HostSystem::Windows,
            r"C:\Program Files\Cloud SDK\gcloud.cmd",
            Some(r"C:\Program Files\Cloud SDK"),
        ),
        (
            HostSystem::MacOs,
            "/opt/homebrew/bin/gcloud",
            Some("/opt/homebrew/bin"),
        ),
        (HostSystem::Linux, "/gcloud", Some("/")),
        (HostSystem::Linux, "relative/gcloud", None),
    ];
    for (system, location, folder) in cases {
        assert_eq!(
            working_directory(system, location).as_deref(),
            folder,
            "{location}"
        );
    }
}

fn entry(owner: Owner, everyone: bool, group: bool) -> EntryFacts {
    EntryFacts {
        owner,
        writable_by_everyone: everyone,
        writable_by_group: group,
    }
}

#[test]
fn a_location_owned_or_writable_by_others_is_refused() {
    covers!("SEC-126");
    let mine = entry(Owner::User, false, false);
    let roots = entry(Owner::Root, false, false);
    let fine = Ok(OwnershipVerdict {
        group_can_write: false,
    });
    assert_eq!(judge_ownership(mine, &[mine, roots, roots]), fine);
    assert_eq!(judge_ownership(roots, &[roots]), fine);
    // Another account owns the file, or any folder above it.
    for folders in [
        vec![entry(Owner::Other, false, false), roots],
        vec![mine, roots, entry(Owner::Other, false, false)],
    ] {
        assert_eq!(
            judge_ownership(mine, &folders),
            Err(OwnershipRefusal::OwnedByAnotherAccount)
        );
    }
    assert_eq!(
        judge_ownership(entry(Owner::Other, false, false), &[roots]),
        Err(OwnershipRefusal::OwnedByAnotherAccount)
    );
    // Everyone can write to the file, or to a folder above it, even the root.
    assert_eq!(
        judge_ownership(entry(Owner::User, true, false), &[roots]),
        Err(OwnershipRefusal::WritableByEveryone)
    );
    assert_eq!(
        judge_ownership(mine, &[mine, entry(Owner::Root, true, false)]),
        Err(OwnershipRefusal::WritableByEveryone)
    );
    assert_eq!(
        OwnershipRefusal::WritableByEveryone
            .to_error()
            .code()
            .as_str(),
        "auth.gcloud.location_writable"
    );
    assert_eq!(
        OwnershipRefusal::OwnedByAnotherAccount
            .to_error()
            .code()
            .as_str(),
        "auth.gcloud.location_owner"
    );
}

#[test]
fn a_group_that_can_write_the_file_or_its_folder_is_named_in_the_confirmation() {
    covers!("SEC-126");
    let roots = entry(Owner::Root, false, false);
    let noted = Ok(OwnershipVerdict {
        group_can_write: true,
    });
    assert_eq!(
        judge_ownership(entry(Owner::User, false, true), &[roots]),
        noted
    );
    assert_eq!(
        judge_ownership(roots, &[entry(Owner::Root, false, true), roots]),
        noted
    );
    // A group that can write a folder further up is not the folder that holds the file.
    assert_eq!(
        judge_ownership(roots, &[roots, entry(Owner::Root, false, true)]),
        Ok(OwnershipVerdict {
            group_can_write: false
        })
    );
}

#[test]
fn only_the_full_path_confirms_a_location() {
    // The function the CLI's `--confirm` will call; the CLI's own refusal (SEC-124) is proved
    // where the CLI is built.
    covers!("SEC-126");
    let location = r"C:\Tools\gcloud.cmd";
    assert!(confirms(location, location));
    for other in [
        r"c:\tools\gcloud.cmd",
        r"C:\Tools\gcloud.cmd ",
        "",
        "yes",
        r"C:\Tools",
    ] {
        assert!(!confirms(location, other), "{other:?}");
    }
    assert!(!confirms("", ""));
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn every_candidate_found_is_absolute_and_ends_in_the_file_name(
        path in "[a-zA-Z0-9:;/\\\\. \"%!_-]{0,80}",
        system in prop_oneof![Just(HostSystem::Windows), Just(HostSystem::MacOs), Just(HostSystem::Linux)],
    ) {
        covers!(P: "CON-125", "SEC-117", "SEC-126");
        for candidate in candidates(system, Some(&path), Some("/home/someone")) {
            // Every candidate passed the rules before the adapter may see it.
            prop_assert!(check_location(system, candidate.as_str()).is_ok());
            let candidate = candidate.as_str();
            match system {
                HostSystem::Windows => {
                    prop_assert!(candidate.ends_with("gcloud.cmd"));
                    let accepted = check_location(system, candidate).is_ok();
                    // A candidate the rules accept holds no character the interpreter reads.
                    if accepted {
                        prop_assert!(!candidate.contains(['%', '!', '"', '&', '|', '^', '<', '>']));
                    }
                }
                HostSystem::MacOs | HostSystem::Linux => {
                    prop_assert!(candidate.starts_with('/'));
                    prop_assert!(candidate.ends_with("/gcloud"));
                }
            }
        }
    }
}
