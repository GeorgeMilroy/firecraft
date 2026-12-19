//! ARC-003: the workspace builds with one stable toolchain, declared as `rust-version`.
//!
//! - `channel` in `rust-toolchain.toml` is a full released version, `1.100.1`: never `stable`,
//!   `beta` or `nightly`, a dated channel, or a version without its patch number, each of which
//!   lets the toolchain change without a pull request.
//! - `rust-version` in `[workspace.package]` of the root manifest is that version's minor,
//!   `1.100`, so that the declared minimum and the toolchain in use cannot drift apart.
//! - Every workspace member takes `rust-version`, `edition` and its lints from the workspace
//!   (`rust-version.workspace = true`, `edition.workspace = true`, `[lints] workspace = true`, and
//!   no lint table of its own), so that one crate cannot quietly build to an older standard.
//!
//! What it cannot show: that the pinned version is the latest stable release. That is a fact
//! about the outside world, recorded in the knowledge register and rechecked there (KC-080).

use super::{Finding, Manifest, ROOT_MANIFEST, finding, line_of, manifests};
use crate::repo;

pub const TOOLCHAIN: &str = "rust-toolchain.toml";
const ID: &str = "ARC-003";

/// The keys every member must inherit from `[workspace.package]`.
const INHERITED: &[&str] = &["rust-version", "edition"];

/// `1.100.1` as `(1, 100)`, when `channel` is a full released version.
fn released_version(channel: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = channel.split('.').collect();
    let [major, minor, patch] = parts.as_slice() else {
        return None;
    };
    let number = |part: &str| -> Option<u32> {
        let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        let canonical = part == "0" || !part.starts_with('0');
        (digits && canonical).then(|| part.parse().ok()).flatten()
    };
    number(patch)?;
    Some((number(major)?, number(minor)?))
}

fn parse(path: &str, text: &str, out: &mut Vec<Finding>) -> Option<toml::Table> {
    match text.parse::<toml::Table>() {
        Ok(table) => Some(table),
        Err(error) => {
            out.push(finding(path, 1, ID, format!("not valid TOML: {error}")));
            None
        }
    }
}

/// Whether `value` is exactly `{ workspace = true }`.
fn is_inherited(value: Option<&toml::Value>) -> bool {
    value.and_then(toml::Value::as_table).is_some_and(|table| {
        table.len() == 1 && table.get("workspace") == Some(&toml::Value::Boolean(true))
    })
}

pub fn check(root: &str, toolchain: &str, members: &[Manifest]) -> Vec<Finding> {
    let mut out = Vec::new();
    let channel = parse(TOOLCHAIN, toolchain, &mut out).and_then(|table| {
        let channel = table
            .get("toolchain")
            .and_then(|toolchain| toolchain.get("channel"))
            .and_then(toml::Value::as_str)
            .map(str::to_owned);
        if channel.is_none() {
            out.push(finding(
                TOOLCHAIN,
                1,
                ID,
                "`[toolchain] channel` is missing; it must name a released version such as \
                 `1.100.1`",
            ));
        }
        channel
    });
    let version = channel.as_deref().and_then(|channel| {
        let version = released_version(channel);
        if version.is_none() {
            out.push(finding(
                TOOLCHAIN,
                line_of(toolchain, "channel"),
                ID,
                format!(
                    "`channel = \"{channel}\"` is not a full released version such as `1.100.1`: \
                     `stable`, `beta`, `nightly`, a date or a version without its patch number \
                     would let the toolchain change without a pull request"
                ),
            ));
        }
        version
    });
    if let Some(table) = parse(ROOT_MANIFEST, root, &mut out) {
        let declared = table
            .get("workspace")
            .and_then(|workspace| workspace.get("package"))
            .and_then(|package| package.get("rust-version"))
            .and_then(toml::Value::as_str);
        match (declared, version) {
            (None, _) => out.push(finding(
                ROOT_MANIFEST,
                line_of(root, "[workspace.package]"),
                ID,
                "`[workspace.package]` declares no `rust-version`",
            )),
            (Some(declared), Some((major, minor))) if declared != format!("{major}.{minor}") => {
                out.push(finding(
                    ROOT_MANIFEST,
                    line_of(root, "rust-version"),
                    ID,
                    format!(
                        "`rust-version = \"{declared}\"` is not `{major}.{minor}`, the minor \
                         version of the toolchain pinned in {TOOLCHAIN}; raise both in one pull \
                         request"
                    ),
                ));
            }
            _ => {}
        }
    }
    for member in members {
        let Some(table) = parse(&member.path, &member.text, &mut out) else {
            continue;
        };
        let package = table.get("package");
        if package.is_none() {
            out.push(finding(
                &member.path,
                1,
                ID,
                "the manifest has no `[package]`",
            ));
            continue;
        }
        for key in INHERITED {
            if !is_inherited(package.and_then(|package| package.get(*key))) {
                out.push(finding(
                    &member.path,
                    line_of(&member.text, key),
                    ID,
                    format!(
                        "`{key}` is not taken from the workspace: write `{key}.workspace = true`"
                    ),
                ));
            }
        }
        if !is_inherited(table.get("lints")) {
            out.push(finding(
                &member.path,
                line_of(&member.text, "lints"),
                ID,
                "the lints are not exactly the workspace's: write `[lints]` with `workspace = \
                 true` and nothing else",
            ));
        }
    }
    out
}

pub fn run() -> Result<Vec<Finding>, String> {
    let (root, members) = manifests()?;
    Ok(check(&root.text, &repo::read(TOOLCHAIN)?, &members))
}

#[cfg(test)]
mod tests {
    use super::{Manifest, check, released_version, run};
    use firecraft_testkit::covers;

    const ROOT: &str = "[workspace]\nmembers = [\"crates/a\"]\n\n[workspace.package]\n\
                        edition = \"2024\"\nrust-version = \"1.100\"\n";
    const TOOLCHAIN: &str = "[toolchain]\nchannel = \"1.100.1\"\n";
    const MEMBER: &str = "[package]\nname = \"a\"\nversion.workspace = true\n\
                          edition.workspace = true\nrust-version = { workspace = true }\n\n\
                          [lints]\nworkspace = true\n";

    fn member(text: &str) -> Vec<Manifest> {
        vec![Manifest {
            path: "crates/a/Cargo.toml".to_owned(),
            text: text.to_owned(),
        }]
    }

    fn messages(root: &str, toolchain: &str, text: &str) -> Vec<String> {
        check(root, toolchain, &member(text))
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_pinned_release_and_inherited_settings_pass() {
        covers!("ARC-003");
        assert_eq!(messages(ROOT, TOOLCHAIN, MEMBER), Vec::<String>::new());
        assert_eq!(released_version("1.100.1"), Some((1, 100)));
        assert_eq!(released_version("1.0.0"), Some((1, 0)));
    }

    #[test]
    fn a_moving_or_partial_channel_is_refused() {
        covers!("ARC-003");
        for channel in [
            "stable",
            "beta",
            "nightly",
            "nightly-2026-12-01",
            "2026-12-01",
            "1.100",
            "1.100.1-beta.1",
            "1.100.01",
            "stable-x86_64-pc-windows-msvc",
        ] {
            let toolchain = format!("[toolchain]\nchannel = \"{channel}\"\n");
            let found = messages(ROOT, &toolchain, MEMBER);
            assert_eq!(found.len(), 1, "{channel}: {found:?}");
            assert!(
                found[0].starts_with("rust-toolchain.toml:2: `channel = "),
                "{found:?}"
            );
            assert!(found[0].ends_with("[ARC-003]"), "{found:?}");
        }
        assert_eq!(
            messages(ROOT, "[toolchain]\nprofile = \"minimal\"\n", MEMBER),
            [
                "rust-toolchain.toml:1: `[toolchain] channel` is missing; it must name a released \
                 version such as `1.100.1` [ARC-003]"
            ]
        );
    }

    #[test]
    fn rust_version_must_be_the_minor_of_the_channel() {
        covers!("ARC-003");
        let root = ROOT.replace("\"1.100\"", "\"1.99\"");
        assert_eq!(
            messages(&root, TOOLCHAIN, MEMBER),
            [
                "Cargo.toml:6: `rust-version = \"1.99\"` is not `1.100`, the minor version of the \
                 toolchain pinned in rust-toolchain.toml; raise both in one pull request [ARC-003]"
            ]
        );
        let root = ROOT.replace("\"1.100\"", "\"1.100.1\"");
        assert_eq!(messages(&root, TOOLCHAIN, MEMBER).len(), 1);
        let root = ROOT.replace("rust-version = \"1.100\"\n", "");
        assert_eq!(
            messages(&root, TOOLCHAIN, MEMBER),
            ["Cargo.toml:4: `[workspace.package]` declares no `rust-version` [ARC-003]"]
        );
    }

    #[test]
    fn a_member_must_inherit_rust_version_edition_and_lints() {
        covers!("ARC-003");
        let own_version = MEMBER.replace(
            "rust-version = { workspace = true }",
            "rust-version = \"1.80\"",
        );
        assert_eq!(
            messages(ROOT, TOOLCHAIN, &own_version),
            [
                "crates/a/Cargo.toml:5: `rust-version` is not taken from the workspace: write \
                 `rust-version.workspace = true` [ARC-003]"
            ]
        );
        let own_edition = MEMBER.replace("edition.workspace = true", "edition = \"2021\"");
        assert_eq!(messages(ROOT, TOOLCHAIN, &own_edition).len(), 1);
        let no_edition = MEMBER.replace("edition.workspace = true\n", "");
        assert_eq!(messages(ROOT, TOOLCHAIN, &no_edition).len(), 1);
        let no_lints = MEMBER.replace("\n[lints]\nworkspace = true\n", "");
        assert_eq!(
            messages(ROOT, TOOLCHAIN, &no_lints),
            [
                "crates/a/Cargo.toml:1: the lints are not exactly the workspace's: write `[lints]` \
                 with `workspace = true` and nothing else [ARC-003]"
            ]
        );
        // A lint table of the crate's own beside the workspace's would change what applies.
        let extra = format!("{MEMBER}\n[lints.rust]\nunsafe_code = \"allow\"\n");
        assert_eq!(messages(ROOT, TOOLCHAIN, &extra).len(), 1);
        let off = MEMBER.replace("[lints]\nworkspace = true", "[lints]\nworkspace = false");
        assert_eq!(messages(ROOT, TOOLCHAIN, &off).len(), 1);
    }

    #[test]
    fn the_repository_pins_its_toolchain_and_every_crate_inherits_it() {
        covers!("ARC-003");
        let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(found, Vec::<String>::new());
    }
}
