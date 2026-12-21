//! First run (UX-165) and the privacy statement in the app (SEC-093): when first run shows and
//! when it does not, how it is left, what it says, and the statement held to the egress policy
//! and to `PRIVACY.md`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a test reports a failed unwrap or a panic as its failure"
)]

mod common;

use std::collections::BTreeSet;

use common::home::{ACCOUNT, HomeRig};
use common::{Rig, Saved, Shell, activate_label, click, has, settle, shows};
use egui::accesskit::Role;
use egui::{Key, Theme};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::connections::view::Tag;
use firecraft_ports::egress::{FIXED_HOSTS, LOOPBACK_NAME, WILDCARD_SUFFIXES};
use firecraft_ports::fakes::block_on;
use firecraft_ports::{ConditionalHosts, EgressPolicy, InstanceLock as _, PlatformKind};
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::press;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::privacy;
use firecraft_ui::app::{Destination, page};
use firecraft_ui::appearance::ThemeChoice;

const WELCOME: &str = "Welcome to FireCraft";
const WIDE: f32 = 1280.0;
const NARROW: f32 = 360.0;
const HIGH: f32 = 2400.0;

/// The app over `saved`, with first run shown when the store calls for it.
fn rig_over(saved: &Saved) -> Rig {
    let mut rig = Rig::with_saved(saved);
    rig.first_run = true;
    rig
}

fn mount(rig: &Rig, width: f32) -> Shell {
    let mut harness = rig.mount_at(width, HIGH);
    settle(rig, &mut harness);
    harness
}

/// Every label and text in the tree, in the order of the tree.
fn labels(harness: &Shell) -> Vec<String> {
    harness
        .root()
        .children_recursive()
        .filter_map(|node| {
            let node = node.accesskit_node();
            node.label().or_else(|| node.value())
        })
        .collect()
}

/// The label of the control that has the keyboard focus.
fn focused_label(harness: &Shell) -> Option<String> {
    harness
        .root()
        .children_recursive()
        .find(|node| node.is_focused())
        .and_then(|node| node.accesskit_node().label())
}

/// Where `label` first comes in the tree.
fn position(harness: &Shell, label: &str) -> usize {
    labels(harness)
        .iter()
        .position(|each| each == label)
        .unwrap_or_else(|| panic!("{label} is not in the tree: {:#?}", labels(harness)))
}

/// Erases all data from Settings, Data, as the user does.
fn erase_all(rig: &Rig, harness: &mut Shell) {
    click(harness, "Settings");
    settle(rig, harness);
    harness
        .get_by_role_and_label(Role::Group, "Data")
        .scroll_to_me();
    harness.run_ok();
    click(harness, "Erase all data");
    settle(rig, harness);
    let field = harness.get_by_role_and_label(Role::TextInput, "Type erase to confirm");
    field.focus();
    field.type_text("erase");
    harness.run_ok();
    harness
        .query_all_by_role(Role::Button)
        .rfind(|node| node.accesskit_node().label().as_deref() == Some("Erase all data"))
        .unwrap()
        .click();
    harness.run_ok();
    settle(rig, harness);
}

#[test]
fn first_run_shows_on_an_empty_store_and_not_on_a_store_with_a_connection() {
    covers!(UI: "UX-165", "UX-160");
    let saved = Saved::new();
    let harness = mount(&rig_over(&saved), WIDE);
    assert!(shows(&harness, WELCOME), "{:#?}", labels(&harness));
    assert!(!shows(&harness, "No projects yet"));
    assert_eq!(harness.state().0.destination(), Destination::Start);

    let mut home = HomeRig::new();
    home.rig.first_run = true;
    let _ = home.add_key("Alpha", ACCOUNT, 3, Tag::Development);
    let harness = home.mount(WIDE, HIGH);
    assert!(!shows(&harness, WELCOME));
    assert!(shows(&harness, "Projects"));
}

#[test]
fn first_run_follows_the_system_theme() {
    covers!(UI: "UX-165", "UX-060");
    let saved = Saved::new();
    let mut harness = mount(&rig_over(&saved), WIDE);
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::System);
    for (system, dark) in [
        (Theme::Dark, true),
        (Theme::Light, false),
        (Theme::Dark, true),
    ] {
        harness.input_mut().system_theme = Some(system);
        harness.run_ok();
        assert!(shows(&harness, WELCOME));
        assert_eq!(
            harness.ctx.global_style().visuals.dark_mode,
            dark,
            "{system:?}"
        );
    }
}

#[test]
fn skipping_ends_on_home_and_first_run_is_not_shown_again() {
    covers!(UI: "UX-165", "UX-362");
    let saved = Saved::new();
    let rig = rig_over(&saved);
    let mut harness = mount(&rig, WIDE);
    click(&mut harness, "Skip");
    settle(&rig, &mut harness);
    assert!(!shows(&harness, WELCOME));
    assert!(shows(&harness, "No projects yet"));
    assert_eq!(focused_label(&harness).as_deref(), Some("Add project"));
    assert!(harness.state().0.preferences().first_run_completed);
    // Kept on the device: the next start opens on Home.
    let again = rig_over(&saved.after_restart());
    let harness = mount(&again, WIDE);
    assert!(!shows(&harness, WELCOME), "{:#?}", labels(&harness));
    assert!(shows(&harness, "No projects yet"));
}

#[test]
fn escape_leaves_first_run_for_home() {
    covers!(UI: "UX-165", "UX-121");
    let saved = Saved::new();
    let rig = rig_over(&saved);
    let mut harness = mount(&rig, WIDE);
    assert!(shows(&harness, WELCOME));
    press(&mut harness, Key::Escape);
    settle(&rig, &mut harness);
    assert!(!shows(&harness, WELCOME));
    assert!(shows(&harness, "No projects yet"));
    assert_eq!(focused_label(&harness).as_deref(), Some("Add project"));
}

#[test]
fn erasing_all_data_brings_first_run_back() {
    covers!(UI: "UX-165");
    let saved = Saved::new();
    let rig = rig_over(&saved);
    let mut harness = mount(&rig, WIDE);
    click(&mut harness, "Skip");
    settle(&rig, &mut harness);
    assert!(harness.state().0.preferences().first_run_completed);
    erase_all(&rig, &mut harness);
    assert_eq!(harness.state().0.destination(), Destination::Start);
    assert!(shows(&harness, WELCOME), "{:#?}", labels(&harness));
    assert!(!harness.state().0.preferences().first_run_completed);
}

#[test]
fn first_run_says_in_short_what_leaves_the_device_and_opens_the_whole_statement_in_place() {
    covers!(UI: "UX-165", "SEC-093", "SEC-025");
    let saved = Saved::new();
    let rig = rig_over(&saved);
    let mut harness = mount(&rig, WIDE);
    for sentence in privacy::short_statement() {
        assert!(shows(&harness, &sentence), "{sentence}");
    }
    assert!(shows(&harness, &privacy::release_check_sentence()));
    // The release check arrives later: no control stands for it.
    for role in [
        Role::CheckBox,
        Role::Switch,
        Role::RadioButton,
        Role::ComboBox,
    ] {
        assert!(
            harness.query_all_by_role(role).next().is_none(),
            "a {role:?} on first run"
        );
    }
    assert!(!shows(&harness, "What FireCraft sends"));
    activate_label(&mut harness, "Read the whole privacy statement");
    settle(&rig, &mut harness);
    assert!(shows(&harness, WELCOME), "the statement left first run");
    for text in privacy::statement_texts() {
        assert!(shows(&harness, &text), "{text}");
    }
}

#[test]
fn first_run_leads_to_add_connection_with_the_emulators_first() {
    covers!(UI: "UX-165", "CON-001");
    let saved = Saved::new();
    let rig = rig_over(&saved);
    let mut harness = mount(&rig, WIDE);
    assert!(shows(
        &harness,
        "The Firebase emulators run on this computer with data of their own, so nothing you do \
         in them can change a real project. It is the risk-free way to try FireCraft."
    ));
    assert!(
        position(&harness, "Connect to the emulators") < position(&harness, "Add project"),
        "the emulators come first"
    );
    click(&mut harness, "Connect to the emulators");
    settle(&rig, &mut harness);
    assert!(has(&harness, Role::Dialog, "Add connection"));
    // It opens at the emulators method, not at the chooser.
    assert!(shows(
        &harness,
        "An emulator connection is always tagged Local, and the tag cannot be changed."
    ));
    assert!(!shows(&harness, WELCOME));
    assert!(harness.state().0.preferences().first_run_completed);

    // Add project leads to the chooser of methods.
    let saved = Saved::new();
    let rig = rig_over(&saved);
    let mut harness = mount(&rig, WIDE);
    click(&mut harness, "Add project");
    settle(&rig, &mut harness);
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert!(!shows(
        &harness,
        "An emulator connection is always tagged Local, and the tag cannot be changed."
    ));
    assert!(!shows(&harness, WELCOME));
}

#[test]
fn on_the_web_first_run_says_once_above_the_ways_to_begin_where_production_credentials_are_safer() {
    covers!(UI: "SEC-074");
    let sentence = firecraft_ui::app::capability::safer_choice();
    let mut rig = Rig::new();
    rig.platform = PlatformKind::Web;
    rig.first_run = true;
    let harness = mount(&rig, WIDE);
    assert!(shows(&harness, WELCOME));
    // Its first place is after the welcome: Home's copy of it, above everything, is not shown.
    assert!(
        position(&harness, &sentence) > position(&harness, WELCOME),
        "{:#?}",
        labels(&harness)
    );
    assert!(position(&harness, &sentence) < position(&harness, "Try it with the emulators"));
    // Not on desktop.
    let harness = mount(&rig_over(&Saved::new()), WIDE);
    assert!(shows(&harness, WELCOME));
    assert!(!labels(&harness).contains(&sentence));
}

#[test]
fn the_notices_stay_above_first_run() {
    covers!(UI: "UX-165", "UX-160", "UX-132");
    // The web version in a page that keeps no data: what it cannot do comes before first run.
    let mut rig = Rig::new();
    rig.platform = PlatformKind::Web;
    rig.first_run = true;
    let harness = mount(&rig, WIDE);
    let notice = page::accessibility_notice();
    let kept = "FireCraft keeps nothing in this browser, so it cannot save a project.";
    assert!(
        has(&harness, Role::Status, &notice),
        "{:#?}",
        labels(&harness)
    );
    assert!(has(&harness, Role::Status, kept));
    assert!(position(&harness, &notice) < position(&harness, WELCOME));
    assert!(position(&harness, kept) < position(&harness, WELCOME));
    // Nothing can be added there, and the buttons say so; Skip still leaves.
    for label in ["Connect to the emulators", "Add project"] {
        assert!(
            harness
                .query_all_by_role(Role::Button)
                .filter(|node| node.accesskit_node().label().as_deref() == Some(label))
                .all(|node| node.accesskit_node().is_disabled()),
            "{label}"
        );
    }
    assert!(has(&harness, Role::Button, "Skip"));

    // Another FireCraft holds the store: what it holds is not known, so the notice and Home
    // say why, and first run waits.
    let saved = Saved::new();
    let other = block_on(saved.lock.try_acquire()).unwrap().unwrap();
    let harness = mount(&rig_over(&saved), WIDE);
    assert!(
        has(
            &harness,
            Role::Status,
            "Another FireCraft is using your saved data, so this window changes nothing saved: \
             what you change here lasts until it closes. Close the other FireCraft, then try \
             again."
        ),
        "{:#?}",
        labels(&harness)
    );
    assert!(!shows(&harness, WELCOME));
    drop(other);
}

#[test]
fn settings_privacy_shows_the_statement_in_short_and_in_whole() {
    covers!(UI: "UX-164", "SEC-093");
    let rig = Rig::new();
    let mut harness = mount(&rig, WIDE);
    click(&mut harness, "Settings");
    assert!(shows(
        &harness,
        "There are no privacy settings in this version yet. The privacy statement below says \
         what leaves your device, to which host, and when."
    ));
    for sentence in privacy::short_statement() {
        assert!(shows(&harness, &sentence), "{sentence}");
    }
    activate_label(&mut harness, "Read the whole privacy statement");
    for text in privacy::statement_texts() {
        assert!(shows(&harness, &text), "{text}");
    }
    // A row of the table is a group named by its hosts.
    assert!(has(&harness, Role::Group, "firebase.googleapis.com"));
}

// ----- the hosts the statement names ---------------------------------------------------------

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

// ----- snapshots -----------------------------------------------------------------------------

#[test]
fn first_run_and_settings_privacy_in_both_themes_at_the_narrowest_and_a_wide_width() {
    covers!(UI: "UX-165", "UX-164", "UX-120");
    let mut failures = Vec::new();
    for subject in ["first-run", "settings-privacy"] {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in [NARROW, WIDE] {
                let saved = Saved::new();
                let rig = rig_over(&saved).theme(theme);
                let mut harness = rig.mount_at(width, 900.0);
                settle(&rig, &mut harness);
                let mut preferences = harness.state().0.preferences();
                preferences.theme = theme;
                harness.state_mut().0.set_preferences(preferences);
                settle(&rig, &mut harness);
                if subject == "settings-privacy" {
                    click(&mut harness, "Settings");
                    settle(&rig, &mut harness);
                    // The whole statement, open at its table of hosts.
                    activate_label(&mut harness, "Read the whole privacy statement");
                    settle(&rig, &mut harness);
                    harness
                        .query_all_by_label("What FireCraft sends")
                        .next()
                        .unwrap()
                        .scroll_to_me();
                    harness.run_ok();
                }
                harness.remove_cursor();
                harness.run_ok();
                let problems = firecraft_testkit::ui::tree::problems(&harness);
                assert!(problems.is_empty(), "{subject} {width}: {problems:#?}");
                let name = snapshot_name(subject, &Mount::new(width).theme(theme));
                if let Err(error) = snapshot(&harness, &name) {
                    failures.push(format!("{name}: {error}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}
