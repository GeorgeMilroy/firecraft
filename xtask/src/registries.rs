//! `cargo xtask registries`: the append-only registries of QA-022.
//!
//! Each file holds one identifier per line; lines starting with `#` are comments and blank lines
//! are ignored. The check fails on a duplicate, on a command ID that does not have the form
//! ARC-031 states, and on any change to the identifiers that existed at the merge base with
//! `origin/main` other than new ones appended at the end. Comments may change: they allocate
//! nothing.
//!
//! Without a merge base (no remote, a shallow clone) the append-only part cannot be checked and
//! is reported "not run" with the reason, never "passed".

use std::collections::BTreeMap;

use crate::catalog::Problem;
use crate::ci::Ran;
use crate::{process, repo};

/// What an identifier in a registry must look like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// A command ID (ARC-031).
    Command,
    /// A store schema version, `<family id>/v<version>` (LOC-020).
    StoreSchema,
}

pub const REGISTRIES: [(&str, Form); 2] = [
    ("registries/commands.txt", Form::Command),
    ("registries/store-schemas.txt", Form::StoreSchema),
];

/// An identifier and its line number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub line: usize,
    pub id: &'a str,
}

/// The identifiers of a registry file, in order.
pub fn entries(text: &str) -> Vec<Entry<'_>> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .map(|(index, id)| Entry {
            line: index.saturating_add(1),
            id,
        })
        .collect()
}

/// Problems with the identifiers themselves: form and duplicates.
pub fn check_form(path: &str, text: &str, form: Form) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in entries(text) {
        if entry.id.trim() != entry.id {
            problems.push(Problem::new(
                path,
                entry.line,
                format!("`{}` has spaces around it", entry.id),
            ));
        }
        let id = entry.id.trim();
        let well_formed = match form {
            Form::Command => is_command_id(id),
            Form::StoreSchema => is_store_schema(id),
        };
        if !well_formed {
            problems.push(Problem::new(
                path,
                entry.line,
                match form {
                    Form::Command => format!(
                        "`{id}` is not a command ID: two or three dot-separated segments, each \
                         a lower-case letter followed by lower-case letters, digits and single \
                         underscores between words (ARC-031)"
                    ),
                    Form::StoreSchema => format!(
                        "`{id}` is not `<family id>/v<version>`: a family id of lower-case \
                         letters, digits and underscores starting with a letter, and a positive \
                         version without a leading zero that fits in 32 bits (LOC-020)"
                    ),
                },
            ));
        }
        if let Some(first) = seen.get(id) {
            problems.push(Problem::new(
                path,
                entry.line,
                format!("`{id}` is already registered on line {first}"),
            ));
        } else {
            seen.insert(id, entry.line);
        }
    }
    problems
}

/// The command ID form of ARC-031, such as `auth.users.revoke_sessions`.
pub fn is_command_id(id: &str) -> bool {
    let segments: Vec<&str> = id.split('.').collect();
    (2..=3).contains(&segments.len())
        && segments.iter().all(|segment| {
            segment.starts_with(|c: char| c.is_ascii_lowercase())
                && segment.split('_').all(|word| {
                    !word.is_empty()
                        && word
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                })
        })
}

/// Problems with the order of a store schema registry: each family's versions start at 1 and
/// grow by one, so that no released version is missing from it (LOC-020). Only identifiers of
/// the right form are judged, each the first time it appears.
pub fn check_versions(path: &str, text: &str) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut last: BTreeMap<&str, u32> = BTreeMap::new();
    let mut seen: Vec<&str> = Vec::new();
    for entry in entries(text) {
        let id = entry.id.trim();
        if !is_store_schema(id) || seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let Some((family, version)) = id.split_once("/v") else {
            continue;
        };
        let Ok(version) = version.parse::<u32>() else {
            continue;
        };
        let expected = last.get(family).map_or(Some(1), |last| last.checked_add(1));
        if Some(version) != expected {
            problems.push(Problem::new(
                path,
                entry.line,
                match last.get(family) {
                    None => format!(
                        "`{id}` is the first version of `{family}`, which must be 1 (LOC-020)"
                    ),
                    Some(previous) => format!(
                        "`{id}` follows `{family}/v{previous}`: a family's versions grow by one \
                         (LOC-020)"
                    ),
                },
            ));
        }
        last.insert(family, version);
    }
    problems
}

/// Whether `id` is `<family id>/v<version>` as LOC-020 fixes it.
pub fn is_store_schema(id: &str) -> bool {
    let Some((family, version)) = id.split_once("/v") else {
        return false;
    };
    let family_ok = family.starts_with(|c: char| c.is_ascii_lowercase())
        && family
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    let version_ok = version.starts_with(|c: char| ('1'..='9').contains(&c))
        && version.chars().all(|c| c.is_ascii_digit())
        && version.parse::<u32>().is_ok();
    family_ok && version_ok
}

/// Problems with how the file changed since the merge base: every identifier there must still be
/// in the same place, and new ones may only follow them.
pub fn check_append_only(path: &str, base: &str, current: &str) -> Vec<Problem> {
    let before = entries(base);
    let after = entries(current);
    let mut problems = Vec::new();
    for (index, old) in before.iter().enumerate() {
        match after.get(index) {
            Some(new) if new.id == old.id => {}
            Some(new) => problems.push(Problem::new(
                path,
                new.line,
                format!(
                    "`{}` stands where the merge base has `{}` (line {}); registered identifiers \
                     are never edited, removed or reordered, and new ones go at the end",
                    new.id, old.id, old.line
                ),
            )),
            None => problems.push(Problem::new(
                path,
                0,
                format!(
                    "`{}` (line {} at the merge base) was removed; registered identifiers are \
                     permanent",
                    old.id, old.line
                ),
            )),
        }
    }
    problems
}

pub fn run() -> Result<Ran, String> {
    let mut problems = Vec::new();
    let mut texts = Vec::new();
    for (path, form) in REGISTRIES {
        let text = repo::read(path)?;
        problems.extend(check_form(path, &text, form));
        if form == Form::StoreSchema {
            problems.extend(check_versions(path, &text));
        }
        println!("registries: {path}: {} identifier(s)", entries(&text).len());
        texts.push((path, text));
    }
    let not_run = match process::merge_base() {
        Ok(base) => {
            for (path, text) in &texts {
                // A registry that did not exist at the merge base is entirely new. Any other
                // failure of git is an error, never taken for an empty registry.
                let listed = process::git(&["ls-tree", "--name-only", &base, "--", path])?;
                let old = if listed.trim().is_empty() {
                    String::new()
                } else {
                    process::git(&["show", &format!("{base}:{path}")])?
                };
                problems.extend(check_append_only(path, &old, text));
            }
            None
        }
        Err(reason) => Some(reason),
    };
    repo::report("registries", &problems)?;
    match not_run {
        None => {
            println!("registries: passed");
            Ok(Ran::Passed)
        }
        Some(reason) => {
            println!(
                "registries: identifiers are well formed and unique; append-only check not run: {reason}"
            );
            Ok(Ran::NotRun(format!("append-only check: {reason}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Form, check_append_only, check_form, check_versions, is_command_id};
    use firecraft_testkit::covers;

    fn messages(problems: Vec<crate::catalog::Problem>) -> Vec<String> {
        problems.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn accepts_only_command_ids_of_the_stated_form() {
        covers!("QA-022", "ARC-031");
        for id in [
            "firestore.documents.query",
            "auth.users.revoke_sessions",
            "connections.add_emulator",
            "rtdb.v2nodes.get",
        ] {
            assert!(is_command_id(id), "{id}");
        }
        for id in [
            "firestore",
            "a.b.c.d",
            "Firestore.documents.query",
            "firestore..query",
            "firestore.documents.revoke__sessions",
            "firestore.documents._query",
            "firestore.documents.query_",
            "firestore.2documents.query",
            "firestore.documents.query-all",
            "firestore.documents.qüery",
        ] {
            assert!(!is_command_id(id), "{id}");
        }
    }

    #[test]
    fn rejects_malformed_and_duplicate_entries() {
        covers!("QA-022", "LOC-020");
        let text = "# header\n\nauth.users.list\nAuth.Users\n auth.users.get\nauth.users.list\n";
        assert_eq!(
            messages(check_form("r.txt", text, Form::Command)),
            [
                "r.txt:4: `Auth.Users` is not a command ID: two or three dot-separated segments, \
                 each a lower-case letter followed by lower-case letters, digits and single \
                 underscores between words (ARC-031)",
                "r.txt:5: ` auth.users.get` has spaces around it",
                "r.txt:6: `auth.users.list` is already registered on line 3",
            ]
        );
        assert_eq!(
            messages(check_form(
                "s.txt",
                "settings/v1\nlocal store 2\nsettings/v10\nSettings/v1\n1st/v1\nnotes/v0\nnotes/v01\nnotes/2\nnotes-x/v1\n_meta/v1\nnotes/v1x\n",
                Form::StoreSchema
            ))
            .into_iter()
            .map(|message| message.split('`').nth(1).unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
            [
                "local store 2",
                "Settings/v1",
                "1st/v1",
                "notes/v0",
                "notes/v01",
                "notes/2",
                "notes-x/v1",
                "_meta/v1",
                "notes/v1x",
            ]
        );
    }

    #[test]
    fn store_schema_versions_fit_32_bits_start_at_1_and_grow_by_one() {
        covers!("QA-022", "LOC-020");
        let form = |text: &str| messages(check_form("s.txt", text, Form::StoreSchema));
        assert_eq!(form("notes/v4294967295\n"), Vec::<String>::new());
        assert_eq!(form("notes/v4294967296\n").len(), 1);
        assert_eq!(
            messages(check_versions(
                "s.txt",
                "# header\nsettings/v1\nnotes/v1\nsettings/v2\nnotes/v2\nnotes/v3\n"
            )),
            Vec::<String>::new()
        );
        assert_eq!(
            messages(check_versions(
                "s.txt",
                "settings/v2\nnotes/v1\nnotes/v3\njobs/v1\njobs/v1\njobs/v2\nnotes/v2\nbad/v0\n"
            )),
            [
                "s.txt:1: `settings/v2` is the first version of `settings`, which must be 1 \
                 (LOC-020)",
                "s.txt:3: `notes/v3` follows `notes/v1`: a family's versions grow by one \
                 (LOC-020)",
                "s.txt:7: `notes/v2` follows `notes/v3`: a family's versions grow by one \
                 (LOC-020)",
            ]
        );
    }

    #[test]
    fn allows_only_appending() {
        covers!("QA-022");
        let base = "# header\na.b\nc.d\n";
        assert_eq!(
            check_append_only("r.txt", base, "# new header\n\na.b\nc.d\ne.f\n"),
            []
        );
        assert_eq!(check_append_only("r.txt", "", "a.b\n"), []);
        assert_eq!(
            messages(check_append_only("r.txt", base, "a.b\ne.f\nc.d\n")),
            [
                "r.txt:2: `e.f` stands where the merge base has `c.d` (line 3); registered \
                 identifiers are never edited, removed or reordered, and new ones go at the end"
            ]
        );
        assert_eq!(
            messages(check_append_only("r.txt", base, "a.b\n")),
            [
                "r.txt: `c.d` (line 3 at the merge base) was removed; registered identifiers are permanent"
            ]
        );
    }
}
