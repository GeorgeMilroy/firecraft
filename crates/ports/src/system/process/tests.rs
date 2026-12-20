use std::time::Duration;

use firecraft_testkit::covers;

use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{
    ALLOWED_ARGUMENTS, HostSystem, LocationRefusal, PRINT_TOKEN_ARGS, ProgramLocation, Run,
    VERSION_ARGS, check_location, check_run, codes, is_local_absolute, windows_real_path,
};

const SYSTEMS: [HostSystem; 3] = [HostSystem::Windows, HostSystem::MacOs, HostSystem::Linux];

fn location_on(system: HostSystem) -> &'static str {
    match system {
        HostSystem::Windows => r"C:\To{}ols\gcloud.cmd",
        HostSystem::MacOs | HostSystem::Linux => "/opt/{}tools/gcloud",
    }
}

#[test]
fn characters_that_disguise_a_path_are_refused_on_every_system() {
    covers!("SEC-126");
    // Both ends of each range of format characters (Cf, Unicode 16.0, as the model's list of
    // characters escaped in shown text gives them), the controls, and the separators.
    let disguising = [
        '\u{0}',
        '\u{1F}',
        '\u{7F}',
        '\u{80}',
        '\u{9F}',
        '\n',
        '\r',
        '\t',
        '\u{AD}',
        '\u{600}',
        '\u{605}',
        '\u{61C}',
        '\u{6DD}',
        '\u{70F}',
        '\u{890}',
        '\u{891}',
        '\u{8E2}',
        '\u{180E}',
        '\u{200B}',
        '\u{200F}',
        '\u{202A}',
        '\u{202E}',
        '\u{2060}',
        '\u{2064}',
        '\u{2066}',
        '\u{206F}',
        '\u{FEFF}',
        '\u{FFF9}',
        '\u{FFFB}',
        '\u{110BD}',
        '\u{110CD}',
        '\u{13430}',
        '\u{1343F}',
        '\u{1BCA0}',
        '\u{1BCA3}',
        '\u{1D173}',
        '\u{1D17A}',
        '\u{E0001}',
        '\u{E0020}',
        '\u{E007F}',
        '\u{2028}',
        '\u{2029}',
    ];
    for system in SYSTEMS {
        for c in disguising {
            let location = location_on(system).replace("{}", &c.to_string());
            assert_eq!(
                check_location(system, &location),
                Err(LocationRefusal::DisguisingCharacter),
                "{system:?} {:x}",
                u32::from(c)
            );
        }
        // The neighbours of the ranges are ordinary characters.
        for c in [
            '\u{AC}', '\u{AE}', '\u{5FF}', '\u{606}', '\u{200A}', '\u{2010}', '\u{2027}',
            '\u{202F}', '\u{2065}', '\u{2070}', '\u{FEFE}', '\u{FF00}', 'é', ' ',
        ] {
            let location = location_on(system).replace("{}", &c.to_string());
            assert_eq!(
                check_location(system, &location),
                Ok(()),
                "{system:?} {:x}",
                u32::from(c)
            );
        }
    }
    // The text that would read as another path is refused before the interpreter's characters.
    assert_eq!(
        check_location(HostSystem::Windows, "C:\\x\u{202e}dmc.duolcg\\gcloud.cmd"),
        Err(LocationRefusal::DisguisingCharacter)
    );
    let error = LocationRefusal::DisguisingCharacter.to_error();
    assert_eq!(error.code().as_str(), "auth.gcloud.location_character");
    assert_eq!(
        error.fact("character").and_then(|v| v.as_text()),
        Some("control")
    );
}

#[test]
fn every_refusal_has_its_own_reason() {
    covers!("SEC-117", "SEC-126");
    for (refusal, code, character) in [
        (
            LocationRefusal::ForbiddenCharacter('&'),
            "auth.gcloud.location_character",
            Some("&"),
        ),
        (
            LocationRefusal::ForbiddenCharacter('!'),
            "auth.gcloud.location_character",
            Some("!"),
        ),
        (
            LocationRefusal::NotLocalAbsolute,
            "auth.gcloud.location_not_local",
            None,
        ),
        (
            LocationRefusal::WrongFileName,
            "auth.gcloud.location_file_name",
            None,
        ),
    ] {
        let error = refusal.to_error();
        assert_eq!(error.code().as_str(), code);
        assert_eq!(error.fact("character").and_then(|v| v.as_text()), character);
    }
}

#[test]
fn a_location_is_made_only_from_a_path_the_rules_accept() {
    covers!("SEC-126", "CON-125");
    assert_eq!(
        ProgramLocation::new(HostSystem::Windows, r"\\server\share\gcloud.cmd"),
        Err(LocationRefusal::NotLocalAbsolute)
    );
    let location =
        ProgramLocation::new(HostSystem::Windows, r"C:\Program Files\x\gcloud.cmd").unwrap();
    assert_eq!(location.as_str(), r"C:\Program Files\x\gcloud.cmd");
    assert_eq!(location.folder(), r"C:\Program Files\x");
    assert_eq!(location.system(), HostSystem::Windows);
    let cases = [
        (HostSystem::Windows, r"C:\gcloud.cmd", r"C:\"),
        (HostSystem::Windows, "C:/x/gcloud.cmd", "C:/x"),
        (HostSystem::Linux, "/gcloud", "/"),
        (
            HostSystem::MacOs,
            "/opt/homebrew/bin/gcloud",
            "/opt/homebrew/bin",
        ),
    ];
    for (system, path, folder) in cases {
        assert_eq!(ProgramLocation::new(system, path).unwrap().folder(), folder);
    }
}

#[test]
fn only_the_fixed_arguments_are_run_under_the_rules_of_their_system() {
    covers!("SEC-011", "SEC-126");
    let run = |system, args| Run {
        location: ProgramLocation::new(system, location_on(system).replace("{}", "").as_str())
            .unwrap(),
        args,
        output_limit: 64 * 1024,
        time_limit: Duration::from_secs(30),
    };
    for args in ALLOWED_ARGUMENTS {
        assert_eq!(
            check_run(HostSystem::Linux, &run(HostSystem::Linux, args)),
            Ok(())
        );
    }
    assert_eq!(ALLOWED_ARGUMENTS, [PRINT_TOKEN_ARGS, VERSION_ARGS]);
    for args in [
        &[][..],
        &["version"],
        &["version", "--format=json", "--verbosity=debug"],
        &["auth", "application-default", "login"],
        &["auth", "application-default", "print-access-token\n"],
        &["version", "--format=json\r"],
    ] {
        let error = check_run(HostSystem::Linux, &run(HostSystem::Linux, args)).unwrap_err();
        assert_eq!(error.code(), codes::ARGUMENTS_REFUSED, "{args:?}");
    }
    // A location checked under another system's rules is not started.
    let error = check_run(HostSystem::Windows, &run(HostSystem::Linux, VERSION_ARGS)).unwrap_err();
    assert_eq!(error.code(), codes::WRONG_SYSTEM);
}

/// The final path of a Windows location gives its real path only when it is on a drive: a
/// mapped network drive (`\\?\UNC\…`), a volume GUID, a device or any other form is refused as
/// not on a local drive (SEC-126, CON-125).
#[test]
fn a_windows_final_path_is_a_real_path_only_on_a_drive() {
    covers!("SEC-126", "CON-125");
    assert_eq!(
        windows_real_path(r"\\?\C:\a\gcloud.cmd"),
        Ok(r"C:\a\gcloud.cmd")
    );
    assert_eq!(
        windows_real_path(r"\\?\d:\Program Files\Cloud SDK\bin\GCLOUD.CMD"),
        Ok(r"d:\Program Files\Cloud SDK\bin\GCLOUD.CMD")
    );
    for refused in [
        r"\\?\UNC\host.example\share\sdk\gcloud.cmd",
        r"\\?\unc\host.example\share\gcloud.cmd",
        r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\sdk\gcloud.cmd",
        r"\\?\GLOBALROOT\Device\HarddiskVolume1\gcloud.cmd",
        r"\\.\C:\a\gcloud.cmd",
        r"\\host.example\share\gcloud.cmd",
        r"\??\C:\a\gcloud.cmd",
        r"C:\a\gcloud.cmd",
        r"\\?\C:",
        r"\\?\C:a\gcloud.cmd",
        r"\\?\C:/a/gcloud.cmd",
        r"\\?\1:\a\gcloud.cmd",
        r"\\?\",
        "",
    ] {
        assert_eq!(
            windows_real_path(refused),
            Err(LocationRefusal::NotLocalAbsolute),
            "{refused}"
        );
    }
}

/// Text shaped like the final paths the system gives, and any other.
fn final_path_text() -> impl Strategy<Value = String> {
    let tail = r"[A-Za-z0-9 ._\\/:?{}-]{0,24}";
    prop_oneof![
        2 => (r"[A-Za-z]", tail).prop_map(|(letter, rest)| format!(r"\\?\{letter}:\{rest}")),
        2 => tail.prop_map(|rest| format!(r"\\?\UNC\{rest}")),
        1 => tail.prop_map(|rest| format!(r"\\?\Volume{{{rest}")),
        1 => tail.prop_map(|rest| format!(r"\\.\{rest}")),
        2 => r"[\\?.A-Za-z:/]{0,6}[A-Za-z0-9 ._\\/:?-]{0,24}",
    ]
}

proptest! {
    #![proptest_config(config(512))]

    /// Whatever the final path, the result is a refusal or a path that passes the local-drive
    /// rule; every `\\?\UNC\…` form is refused, and a verbatim drive path keeps its text after the
    /// prefix (SEC-126, CON-125).
    #[test]
    fn a_real_path_from_a_final_path_is_always_on_a_local_drive(path in final_path_text()) {
        covers!(P: "SEC-126", "CON-125");
        match windows_real_path(&path) {
            Ok(real) => {
                prop_assert!(is_local_absolute(HostSystem::Windows, real));
                prop_assert_eq!(format!(r"\\?\{real}"), path.clone());
            }
            Err(refusal) => prop_assert_eq!(refusal, LocationRefusal::NotLocalAbsolute),
        }
        if path.get(..8).is_some_and(|start| start.eq_ignore_ascii_case(r"\\?\UNC\")) {
            prop_assert!(windows_real_path(&path).is_err());
        }
        if !path.starts_with(r"\\?\") {
            prop_assert!(windows_real_path(&path).is_err());
        }
    }
}
