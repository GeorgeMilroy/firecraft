//! QA-033: each acceptance scenario of a specification exists as an end-to-end test that carries
//! its name. The scenarios are read from the "Acceptance scenarios" section of every
//! specification, in either of the two forms the specifications use:
//!
//! - a numbered item whose title is bold: `1. **Service account, end to end.** …`;
//! - a bold paragraph that starts with the scenario's label: `**A1 · Nested data with a missing
//!   parent.** …`.
//!
//! A scenario's test is the test function whose name is the title in snake case
//! (`service_account_end_to_end`), anywhere in the workspace's Rust sources. A scenario that is
//! not due yet, or that another kind of test plays, is listed in [`NOT_YET`] with the reason;
//! the check fails when one of those gains a test, so that the list never hides one. Scenarios of
//! several specifications may have one title: there are then as many tests of the name as there are
//! of them that are not listed.

/// One acceptance scenario.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scenario {
    /// The specification's file name.
    pub spec: String,
    /// Its number or label as the specification writes it: `1`, `A1`.
    pub label: String,
    /// Its title, without the closing full stop.
    pub title: String,
}

impl Scenario {
    /// The name its test carries: the title in snake case, with only ASCII letters and digits.
    pub fn test_name(&self) -> String {
        snake_case(&self.title)
    }
}

/// `title` in lower case, with every run of characters other than ASCII letters and digits
/// replaced by one `_`, and none at either end.
pub fn snake_case(title: &str) -> String {
    let mut name = String::new();
    for character in title.chars() {
        if character.is_ascii_alphanumeric() {
            name.push(character.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('_') {
            name.push('_');
        }
    }
    name.trim_end_matches('_').to_owned()
}

/// The scenarios of the "Acceptance scenarios" section of `text`, the specification `spec`.
pub fn scenarios(spec: &str, text: &str) -> Vec<Scenario> {
    let mut found = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            inside = heading.ends_with("Acceptance scenarios");
            continue;
        }
        if !inside {
            continue;
        }
        if let Some((label, title)) = numbered(line).or_else(|| labelled(line)) {
            found.push(Scenario {
                spec: spec.to_owned(),
                label,
                title,
            });
        }
    }
    found
}

/// `1. **Title.** …`
fn numbered(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start();
    let (number, rest) = trimmed.split_once(". **")?;
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (title, _) = rest.split_once("**")?;
    Some((number.to_owned(), title.trim_end_matches('.').to_owned()))
}

/// `**A1 · Title.** …`
fn labelled(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("**")?;
    let (label, rest) = rest.split_once(" · ")?;
    if label.is_empty() || !label.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let (title, _) = rest.split_once("**")?;
    Some((label.to_owned(), title.trim_end_matches('.').to_owned()))
}

/// Scenarios without a test of their name yet, each with the reason: the specification, the
/// labels (`*` for all of them) and why.
pub const NOT_YET: &[(&str, &[&str], &str)] = &[
    (
        "005-connections.md",
        &["7", "8"],
        "the web app: browser tests (W) play them, which the web package adds",
    ),
    // The others are played in the desktop interface. That the web app plays them too (FS-170) is
    // for browser tests (W) of its own to prove, which the web package adds.
    (
        "007-firestore.md",
        &["A10"],
        "renaming a collection with nested data is due in M3",
    ),
    (
        "008-authentication.md",
        &["*"],
        "Authentication's screens are due in M4",
    ),
    (
        "009-storage.md",
        &["*"],
        "Cloud Storage's screens are due in M5",
    ),
    (
        "010-realtime-database.md",
        &["*"],
        "Realtime Database's screens are due in M6",
    ),
];

/// Whether `scenario` is listed in `not_yet`.
pub fn excused(scenario: &Scenario, not_yet: &[(&str, &[&str], &str)]) -> bool {
    not_yet.iter().any(|(spec, labels, _)| {
        *spec == scenario.spec
            && labels
                .iter()
                .any(|label| *label == "*" || *label == scenario.label)
    })
}

/// How many test functions named `name` there are in `sources`: a `fn` item among whose attributes,
/// on the lines just above it, is one that ends in `test]` (`#[test]`, `#[tokio::test]`,
/// `#[wasm_bindgen_test]`).
pub fn tests_named(sources: &[String], name: &str) -> usize {
    let wanted = format!("fn {name}(");
    let in_text = |text: &String| {
        let lines: Vec<&str> = text.lines().collect();
        let of_name = lines.iter().enumerate().filter(|(index, line)| {
            let item = line.trim_start();
            (item.starts_with(&wanted) || item.starts_with(&format!("async {wanted}")))
                && lines[..*index]
                    .iter()
                    .rev()
                    .map(|above| above.trim_start())
                    .take_while(|above| above.starts_with("#[") || above.starts_with("//"))
                    .any(|above| above.starts_with("#[") && above.ends_with("test]"))
        });
        of_name.count()
    };
    sources.iter().map(in_text).sum()
}

/// The problems of QA-033: every due scenario without its test, and every excused one that has
/// one, as one line each.
pub fn problems(scenarios: &[Scenario], sources: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for scenario in scenarios {
        let name = scenario.test_name();
        let tests = tests_named(sources, &name);
        let due = scenarios
            .iter()
            .filter(|other| other.test_name() == name && !excused(other, NOT_YET))
            .count();
        match excused(scenario, NOT_YET) {
            false if tests < due => problems.push(format!(
                "{} scenario {} \"{}\" has no test named `{name}` (QA-033)",
                scenario.spec, scenario.label, scenario.title
            )),
            true if tests > due => problems.push(format!(
                "{} scenario {} has a test named `{name}`: remove it from NOT_YET in \
                 xtask/src/scenarios.rs",
                scenario.spec, scenario.label
            )),
            _ => {}
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use firecraft_testkit::covers;

    use super::{Scenario, problems, scenarios, snake_case};

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    /// Every Rust source of the workspace's crates, apps and tasks.
    fn sources() -> Vec<String> {
        let mut found = Vec::new();
        let mut pending: Vec<PathBuf> = ["apps", "crates", "xtask"]
            .iter()
            .map(|folder| root().join(folder))
            .collect();
        while let Some(next) = pending.pop() {
            for entry in std::fs::read_dir(&next).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    found.push(std::fs::read_to_string(&path).unwrap());
                }
            }
        }
        found
    }

    fn specifications() -> Vec<Scenario> {
        let folder = root().join("docs").join("specs");
        let mut names: Vec<PathBuf> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
            .collect();
        names.sort();
        names
            .iter()
            .flat_map(|path| {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                scenarios(&name, &std::fs::read_to_string(path).unwrap())
            })
            .collect()
    }

    #[test]
    fn every_due_acceptance_scenario_has_a_test_of_its_name() {
        covers!("QA-033");
        let found = specifications();
        // The specifications that have the section today; one more, or one fewer, is noticed.
        let mut specs: Vec<&str> = found
            .iter()
            .map(|scenario| scenario.spec.as_str())
            .collect();
        specs.dedup();
        assert_eq!(
            specs,
            [
                "005-connections.md",
                "007-firestore.md",
                "008-authentication.md",
                "009-storage.md",
                "010-realtime-database.md"
            ]
        );
        assert_eq!(
            found
                .iter()
                .filter(|scenario| scenario.spec == "005-connections.md")
                .count(),
            11
        );
        let problems = problems(&found, &sources());
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn both_forms_of_a_scenario_are_read() {
        covers!("QA-033");
        let text = "# 1\n\n## 11. Acceptance scenarios\n\nIntro.\n\n\
                    1. **Service account, end to end.** *Given* a key.\n\
                    10. **`gcloud` not signed in.** *Given* nothing.\n\
                    **A1 · Nested data with a missing parent.** Given a path.\n\
                    Proves FS-005.\n\n## 12. Next\n\n2. **Not a scenario.** Elsewhere.\n";
        let found = scenarios("005.md", text);
        let names: Vec<(String, String)> = found
            .iter()
            .map(|scenario| (scenario.label.clone(), scenario.test_name()))
            .collect();
        assert_eq!(
            names,
            [
                ("1".to_owned(), "service_account_end_to_end".to_owned()),
                ("10".to_owned(), "gcloud_not_signed_in".to_owned()),
                (
                    "A1".to_owned(),
                    "nested_data_with_a_missing_parent".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn scenarios_of_one_title_have_a_test_each_once_they_are_due() {
        covers!("QA-033");
        let scenario = |spec: &str, label: &str| Scenario {
            spec: spec.to_owned(),
            label: label.to_owned(),
            title: "Write and take back".to_owned(),
        };
        let test = format!("#[test]\nfn {}() {{}}\n", "write_and_take_back");
        let found = |scenarios: &[Scenario], tests: usize| {
            problems(scenarios, &vec![test.clone(); tests]).len()
        };
        // The second is not due yet: the one test is that of the first.
        let one = [
            scenario("005-connections.md", "1"),
            scenario("010-realtime-database.md", "5"),
        ];
        assert_eq!([0, 1, 2].map(|tests| found(&one, tests)), [1, 0, 1]);
        // Both are due: one test is not that of both.
        let both = [
            scenario("005-connections.md", "1"),
            scenario("005-connections.md", "5"),
        ];
        assert_eq!([1, 2].map(|tests| found(&both, tests)), [2, 0]);
    }

    #[test]
    fn a_scenario_without_its_test_is_a_problem_and_an_excused_one_with_a_test_too() {
        covers!("QA-033");
        let due = Scenario {
            spec: "005-connections.md".to_owned(),
            label: "1".to_owned(),
            title: "Service account, end to end".to_owned(),
        };
        assert_eq!(problems(std::slice::from_ref(&due), &[]).len(), 1);
        // Put together here, so that this file does not hold the function it describes.
        let tested = vec![format!(
            "#[test]\nfn {}() {{}}",
            "service_account_end_to_end"
        )];
        let helper = vec![format!("fn {}() {{}}", "service_account_end_to_end")];
        assert_eq!(
            problems(std::slice::from_ref(&due), &helper).len(),
            1,
            "not a test"
        );
        assert!(problems(std::slice::from_ref(&due), &tested).is_empty());
        let later = Scenario {
            spec: "009-storage.md".to_owned(),
            label: "2".to_owned(),
            title: "Upload with conflict".to_owned(),
        };
        assert!(problems(std::slice::from_ref(&later), &[]).is_empty());
        let early = vec![format!(
            "#[tokio::test]\nasync fn {}() {{}}",
            "upload_with_conflict"
        )];
        assert_eq!(problems(&[later], &early).len(), 1);
        assert_eq!(snake_case("  Don't -- stop! "), "don_t_stop");
    }
}
