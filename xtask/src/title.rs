//! `cargo xtask title`: the pull request title is a Conventional Commits title (QA-102), because
//! pull requests are squash-merged and the title becomes the commit message.
//!
//! The title is read from the environment variable `XTASK_PR_TITLE`, never from the command line,
//! so that no shell quoting is involved and the shell never reads it as code. No workflow runs the
//! command (ADR-0020): the maintainer runs it on the title of an outside pull request before merging. The title is text that whoever opened the pull
//! request chose, so an error message never repeats a control character from it.

/// The variable the title is read from.
pub const VARIABLE: &str = "XTASK_PR_TITLE";

/// The commit types of CONTRIBUTING.md, section "Commit and pull request titles". A test compares
/// the two lists, so that they cannot drift.
pub const TYPES: &[&str] = &[
    "feat", "fix", "docs", "test", "refactor", "perf", "build", "ci", "chore",
];

/// The longest title, in characters, that CONTRIBUTING.md allows.
pub const MAX_LENGTH: usize = 72;

pub fn run() -> Result<(), String> {
    let title = match std::env::var(VARIABLE) {
        Ok(title) => title,
        Err(std::env::VarError::NotPresent) => {
            return Err(format!(
                "{VARIABLE} is not set; set it to the pull request's title"
            ));
        }
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(format!("{VARIABLE} is not valid UTF-8"));
        }
    };
    check(&title)?;
    println!("title: a Conventional Commits title (QA-102)");
    Ok(())
}

/// Whether a character must not appear in a title: control characters (line breaks, tabs,
/// terminal escapes) and the invisible characters that reorder or hide text.
fn hidden(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}'
        )
}

/// Checks a title. The error names the rule that failed; it repeats parts of the title only once
/// the title is known to hold no hidden character.
pub fn check(title: &str) -> Result<(), String> {
    let rules = format!(
        "a title is `type(scope)!: subject`, with a type from {}, an optional scope of lower-case \
         letters, digits and hyphens, an optional `!`, and a subject that does not start with an \
         upper-case letter or end with a full stop, at most {MAX_LENGTH} characters in all \
         (CONTRIBUTING.md, QA-102)",
        TYPES.join(", ")
    );
    let fail = |problem: &str| Err(format!("{problem}; {rules}"));
    if title.chars().any(hidden) {
        return fail(
            "the title contains a control or invisible character (a line break, a tab or a \
             terminal escape, for example); it must be one line of plain text",
        );
    }
    let length = title.chars().count();
    if length > MAX_LENGTH {
        return fail(&format!(
            "the title is {length} characters long, more than {MAX_LENGTH}"
        ));
    }
    if title.trim() != title {
        return fail("the title starts or ends with a space");
    }
    let Some((head, subject)) = title.split_once(':') else {
        return fail("the title has no `:` after its type");
    };
    let (head, _breaking) = match head.strip_suffix('!') {
        Some(head) => (head, true),
        None => (head, false),
    };
    let (kind, scope) = match head.split_once('(') {
        Some((kind, rest)) => match rest.strip_suffix(')') {
            Some(scope) => (kind, Some(scope)),
            None => return fail("the scope is not closed by `)` right before `:` or `!:`"),
        },
        None => (head, None),
    };
    if !TYPES.contains(&kind) {
        return fail(&format!(
            "`{}` is not one of the types",
            kind.chars().take(20).collect::<String>()
        ));
    }
    if let Some(scope) = scope {
        let valid = !scope.is_empty()
            && scope
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !valid {
            return fail("the scope must be lower-case letters, digits and hyphens");
        }
    }
    let Some(subject) = subject.strip_prefix(' ') else {
        return fail("the `:` must be followed by one space");
    };
    let Some(first) = subject.chars().next() else {
        return fail("the subject is empty");
    };
    if first.is_whitespace() {
        return fail("the `:` must be followed by exactly one space");
    }
    if first.is_uppercase() {
        return fail("the subject starts with an upper-case letter");
    }
    if subject.ends_with('.') {
        return fail("the subject ends with a full stop");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TYPES, check};
    use firecraft_testkit::covers;

    #[test]
    fn accepts_conventional_commits_titles() {
        covers!("QA-102");
        for title in [
            "feat(firestore): add OR groups to the query builder",
            "fix(auth): refresh the access token before it expires",
            "docs(specs): clarify undo behavior for batched writes",
            "ci: run the emulator tests on Windows, macOS and Linux",
            "feat(engine)!: rename the command registry",
            "refactor!: drop the old store",
            "chore(deps-2): update serde to 1.0.230",
            // Exactly 72 characters.
            "fix: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert_eq!(check(title), Ok(()), "{title}");
        }
    }

    fn refused(title: &str) -> String {
        match check(title) {
            Ok(()) => panic!("accepted {title:?}"),
            Err(message) => message,
        }
    }

    #[test]
    fn refuses_titles_that_break_a_rule_and_says_which() {
        covers!("QA-102");
        for (title, rule) in [
            ("feature: add a thing", "`feature` is not one of the types"),
            ("Feat: add a thing", "`Feat` is not one of the types"),
            ("add a thing", "no `:`"),
            ("feat(Firestore): add a thing", "scope must be lower-case"),
            ("feat(): add a thing", "scope must be lower-case"),
            ("feat(auth: add a thing", "not closed"),
            ("feat(a b): add a thing", "scope must be lower-case"),
            ("feat:add a thing", "followed by one space"),
            ("feat:  add a thing", "exactly one space"),
            ("feat: ", "starts or ends with a space"),
            ("feat:", "followed by one space"),
            ("feat: Add a thing", "upper-case letter"),
            ("feat: add a thing.", "full stop"),
            (" feat: add a thing", "starts or ends with a space"),
            (
                "fix: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "73 characters long",
            ),
        ] {
            let message = refused(title);
            assert!(message.contains(rule), "{title:?}: {message}");
        }
    }

    #[test]
    fn a_line_break_or_terminal_escape_is_refused_without_being_repeated() {
        covers!("QA-102");
        for title in [
            "feat: add a thing\nBREAKING CHANGE: nothing",
            "feat: add a thing\r",
            "feat: \u{1b}]0;owned\u{7}add a thing",
            "feat: \u{1b}[31mred",
            "fix: \u{202e}gnirts desrever",
            "fix:\tadd a thing",
        ] {
            let message = refused(title);
            assert!(
                message.contains("control or invisible character"),
                "{message}"
            );
            assert!(
                !message.chars().any(|c| c.is_control() || c == '\u{202e}'),
                "{message:?}"
            );
            assert!(!message.contains("owned") && !message.contains("red"));
        }
    }

    #[test]
    fn the_types_are_the_ones_contributing_lists() {
        covers!("QA-102");
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../CONTRIBUTING.md");
        let text = std::fs::read_to_string(path).unwrap();
        let line = text
            .lines()
            .find(|line| line.starts_with("Types: "))
            .expect("CONTRIBUTING.md lists the types on a line that starts with `Types: `");
        let listed: Vec<&str> = line
            .split('`')
            .skip(1)
            .step_by(2)
            .take_while(|word| *word != "!")
            .collect();
        assert_eq!(listed, TYPES);
    }
}
