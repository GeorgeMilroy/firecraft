//! The privacy statement held to the network policy and to the repository's `PRIVACY.md`
//! (SEC-093): both name the same hosts and say the same, and a host is named as one that is asked
//! exactly when the policy admits it. That the statement speaks of everything the code sends is
//! held by `crates/testkit/tests/privacy.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test reports a failed unwrap or a panic as its failure"
)]

use std::collections::BTreeSet;

use firecraft_ports::egress::{FIXED_HOSTS, LOOPBACK_NAME, WILDCARD_SUFFIXES};
use firecraft_ports::{ConditionalHosts, EgressPolicy};
use firecraft_testkit::covers;
use firecraft_ui_core::app::privacy;

/// The words of `texts`, without the punctuation around them.
fn words(texts: &[String]) -> Vec<String> {
    texts
        .iter()
        .flat_map(|text| {
            text.split(|c: char| c.is_whitespace() || ",;()`".contains(c))
                .map(|word| {
                    word.trim_end_matches(|c: char| ".,:;!?".contains(c))
                        .trim_start_matches('.')
                        .to_owned()
                })
                .collect::<Vec<_>>()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// Whether `word` is written as a host name or an IPv4 address is: lower-case letters, digits,
/// `-`, `*` and at least one dot.
fn is_host(word: &str) -> bool {
    word.contains('.')
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || ".*-".contains(c))
}

/// The hosts named in `texts`.
fn hosts_in(texts: &[String]) -> BTreeSet<String> {
    words(texts)
        .into_iter()
        .filter(|word| is_host(word))
        .collect()
}

/// The release API: admitted only once the user turns the release check on (SEC-025), which
/// arrives in a later version, so the policy of this version refuses it.
const RELEASE_HOST: &str = "api.github.com";

/// The policy as this version builds it.
fn policy() -> EgressPolicy {
    EgressPolicy::with_conditional(ConditionalHosts::none())
}

/// Whether the policy admits `host`, a wildcard standing for one label.
fn admitted(policy: &EgressPolicy, host: &str) -> bool {
    policy
        .parse(&format!("https://{}/", host.replace('*', "one")))
        .is_ok()
}

#[test]
fn every_host_in_the_apps_statement_is_written_where_the_tests_read_it() {
    covers!("SEC-093");
    // The app writes a host as a word of its own, in lower case. A word that joins letters with
    // a dot in any other form (a capital, a host glued to other text) would escape the two tests
    // below, as a host written outside code would escape the repository's test.
    for word in words(&privacy::statement_texts()) {
        let dotted = word
            .as_bytes()
            .windows(3)
            .any(|w| w[0].is_ascii_alphanumeric() && w[1] == b'.' && w[2].is_ascii_alphanumeric());
        assert!(
            !dotted || is_host(&word),
            "{word} reads as a host but is not one"
        );
    }
}

/// The systems a text names.
fn systems_in(text: &str) -> Vec<&'static str> {
    ["Windows", "macOS", "Linux"]
        .into_iter()
        .filter(|system| text.contains(system))
        .collect()
}

#[test]
fn the_short_statement_names_no_host_and_the_systems_the_whole_one_names() {
    covers!("SEC-093");
    let short: Vec<String> = privacy::short_statement()
        .into_iter()
        .chain([privacy::release_check_sentence()])
        .collect();
    // The short form says in words who is asked; the hosts are the whole statement's to name,
    // where the tests below hold them to the policy.
    for word in words(&short) {
        let dotted = word
            .as_bytes()
            .windows(3)
            .any(|w| w[0].is_ascii_alphanumeric() && w[1] == b'.' && w[2].is_ascii_alphanumeric());
        assert!(!dotted, "{word} reads as a host in the short statement");
    }
    // The search at start is said of the same systems in both: where the whole statement
    // leaves a system out, the short one does not say it of every desktop.
    let whole = privacy::statement_texts();
    let in_whole = whole
        .iter()
        .find(|text| text.contains("once at start"))
        .expect("the whole statement says when this machine is asked");
    let in_short = short
        .iter()
        .find(|text| text.contains("when it starts"))
        .expect("the short statement says that emulators are looked for at start");
    assert!(!systems_in(in_whole).is_empty());
    assert_eq!(systems_in(in_short), systems_in(in_whole));
}

#[test]
fn the_apps_statement_names_as_requested_exactly_the_hosts_the_policy_can_admit() {
    covers!("SEC-093", "SEC-020");
    let sent = privacy::sent_texts();
    let named = hosts_in(&sent);
    let mut expected: BTreeSet<String> =
        FIXED_HOSTS.iter().map(|host| (*host).to_owned()).collect();
    expected.extend(WILDCARD_SUFFIXES.iter().map(|suffix| format!("*.{suffix}")));
    expected.insert(String::from(RELEASE_HOST));
    expected.insert(String::from("127.0.0.1"));
    assert_eq!(named, expected);
    // The other two names of this machine, which have no dot.
    let all = words(&sent);
    for loopback in ["::1", LOOPBACK_NAME] {
        assert!(
            all.iter().any(|word| word == loopback),
            "{loopback} is not named"
        );
    }
    let policy = policy();
    for host in &named {
        assert_eq!(
            admitted(&policy, host),
            host != RELEASE_HOST,
            "{host} is named and refused, or the release check is on"
        );
    }
}

#[test]
fn the_hosts_the_apps_statement_opens_in_the_browser_are_refused_by_the_policy() {
    covers!("SEC-093", "SEC-020");
    let opened = hosts_in(&privacy::browser_texts());
    assert!(opened.contains("accounts.google.com"), "{opened:?}");
    let policy = policy();
    for host in opened.iter().filter(|host| host.as_str() != "127.0.0.1") {
        assert!(
            !admitted(&policy, host),
            "{host} is only opened, yet admitted"
        );
    }
}

#[test]
fn the_apps_statement_and_the_repositorys_name_the_same_hosts() {
    covers!("SEC-093");
    let repository = include_str!("../../../PRIVACY.md");
    // The text of a section of the repository's statement, from its heading to the next.
    let section = |heading: &str| -> Vec<String> {
        let title = format!("## {heading}");
        let lines: Vec<&str> = repository
            .lines()
            .skip_while(|line| *line != title)
            .skip(1)
            .take_while(|line| !line.starts_with("## "))
            .collect();
        assert!(!lines.is_empty(), "no section {heading}");
        vec![lines.join("\n")]
    };
    assert_eq!(
        hosts_in(&privacy::sent_texts()),
        hosts_in(&section("What FireCraft sends")),
        "the hosts FireCraft requests"
    );
    assert_eq!(
        hosts_in(&privacy::browser_texts()),
        hosts_in(&section("What FireCraft opens in your browser")),
        "the hosts FireCraft opens in the browser"
    );
    // And no other host in either.
    assert_eq!(
        hosts_in(&privacy::statement_texts()),
        hosts_in(&[repository.to_owned()]),
    );
}

/// The repository's statement as the blocks the app shows: headings, paragraphs, list items and
/// the cells of the table of hosts, in order, without Markdown's marks.
fn repository_blocks(repository: &str) -> Vec<String> {
    let mut blocks: Vec<String> = Vec::new();
    let mut open = false;
    for line in repository.lines() {
        if line.starts_with("# ") {
            open = false;
        } else if let Some(heading) = line.strip_prefix("## ") {
            blocks.push(heading.to_owned());
            open = false;
        } else if line.starts_with('|') {
            let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
            let rule = cells.iter().all(|cell| cell.chars().all(|c| c == '-'));
            if !rule && cells.first() != Some(&"Host") {
                blocks.extend(cells.into_iter().map(str::to_owned));
            }
            open = false;
        } else if let Some(item) = line.strip_prefix("- ") {
            blocks.push(item.to_owned());
            open = true;
        } else if line.trim().is_empty() {
            open = false;
        } else if open && let Some(last) = blocks.last_mut() {
            last.push(' ');
            last.push_str(line.trim());
        } else {
            blocks.push(line.trim().to_owned());
            open = true;
        }
    }
    blocks
}

/// A block as it is compared: no Markdown marks, single spaces, no full stop at its end (a cell
/// of the table has none in the file).
fn compared(block: &str) -> String {
    let plain = block.replace(['`'], "").replace("**", "");
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    plain.trim_end_matches('.').to_owned()
}

#[test]
fn the_apps_statement_says_what_the_repositorys_says_block_for_block() {
    covers!("SEC-093");
    // What the app words differently, each on purpose: it is a statement, not a page; it names
    // a place in Settings in words; an empty cell is said; and it links to no file.
    const DIFFERENCES: &[(&str, &str)] = &[
        ("This page lists", "This statement lists"),
        (
            "unless this page says otherwise; before it is turned on, this page will say so",
            "unless this statement says otherwise; before it is turned on, this statement will \
             say so",
        ),
        (
            "Settings → Data → Erase all data removes",
            "Erase all data, under Data in Settings, removes",
        ),
        (
            "Settings → Data shows the answer",
            "Data in Settings shows the answer",
        ),
        (
            ", and the specification behind this page is \
             [docs/specs/003-security-privacy.md](docs/specs/003-security-privacy.md)",
            "",
        ),
    ];
    let repository: Vec<String> = repository_blocks(include_str!("../../../PRIVACY.md"))
        .iter()
        .map(|block| {
            let mut block = compared(block);
            for (theirs, ours) in DIFFERENCES {
                block = block.replace(theirs, ours);
            }
            if block == "—" {
                block = String::from("Never in this version");
            }
            block
        })
        .collect();
    let app: Vec<String> = privacy::statement_texts()
        .iter()
        .map(|text| compared(text))
        .collect();
    for (index, (theirs, ours)) in repository.iter().zip(&app).enumerate() {
        assert_eq!(ours, theirs, "block {index} of the statement differs");
    }
    assert_eq!(app.len(), repository.len(), "one statement is longer");
    // Each difference above is one the file still has, or the list has gone stale.
    let file = compared(include_str!("../../../PRIVACY.md"));
    for (theirs, _) in DIFFERENCES {
        assert!(file.contains(&compared(theirs)), "{theirs}");
    }
}
