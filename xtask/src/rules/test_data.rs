//! QA-071: test data is synthetic. Every tracked file (and every new file Git does not ignore)
//! is scanned, line by line, for three kinds of real-looking identifiers:
//!
//! - **E-mail addresses.** The domain must be reserved for examples (`example.com`,
//!   `example.org`, `example.net` and names under them, any name under the `.example`, `.test`,
//!   `.invalid` and `.localhost` top-level domains, and `localhost`), or the exact address must be
//!   on [`ADDRESS_EXCEPTIONS`] for that file, with a reason. The user and password of a URL
//!   (`https://user:pass@host`) are not an address and are not read as one.
//! - **Google Cloud project IDs**, where the text says it is one: after `projects/`, in front of
//!   `.firebaseapp.com`, `.appspot.com`, `.web.app`, `.firebasestorage.app` and
//!   `-default-rtdb.`, as the value of a `project_id` or `projectId` key, and in a service-account
//!   address (`…@<project>.iam.gserviceaccount.com`). Only text shaped like a project ID counts
//!   (6 to 30 lower-case letters, digits and hyphens, starting with a letter), so placeholders
//!   such as `{project}` or `PROJECT_ID` do not. The ID must be synthetic: a `demo-` ID, which
//!   Firebase keeps for projects that exist only in the emulators and which the test kit
//!   generates (`demo-fc-…`), or one of the made-up names of [`SYNTHETIC_PROJECTS`].
//! - **Firebase web API keys**, by the shape `cargo xtask secrets` knows (shared through
//!   [`secrets::scan`], not copied). The tests never write one: they assemble a key from pieces
//!   when they run, so no form of the shape is accepted in a file.
//!
//! Skipped: `Cargo.lock`, whose `name@version` and URLs are crate metadata, not test data; and
//! binary files, those with a NUL byte in their first 8,000 bytes as Git decides, such as the
//! fonts and snapshot images. That also skips a text file saved as UTF-16; `cargo xtask secrets`
//! still reads those for credentials. Nothing else is skipped: documents, workflows and this
//! check's own source are held to the rule too, which is why the samples in its tests are
//! assembled at run time.
//!
//! What it cannot show: that a name or address in the reserved forms was not copied from real
//! data, and what reaches the logs of continuous integration at run time (SEC-040 and review).

use super::{Finding, finding};
use crate::repo;
use crate::secrets::{self, Kind};

const ID: &str = "QA-071";

/// An address outside the reserved domains, accepted in one file, with the reason.
pub struct AllowedAddress<'a> {
    pub path: &'a str,
    pub address: &'a str,
    pub reason: &'a str,
}

/// The reviewed exceptions. A license or policy file that must name a real contact (a
/// `SECURITY.md` contact, a `noreply` address of a hosting service) is added here with the
/// reason, by a reviewed change. An evidence record is not changed once it is written
/// (`docs/evidence/README.md`), so a record that quotes something shaped like an address is
/// excepted here and not reworded.
pub const ADDRESS_EXCEPTIONS: &[AllowedAddress<'static>] = &[
    AllowedAddress {
        path: "docs/evidence/QA-071/2026-12-20.md",
        // Put together here, so that this file does not hold the text it excepts.
        address: concat!("pass", "@", "firestore.googleapis.com"),
        reason: "the record quotes the password-and-host part of a URL from the egress tests \
                 (`https://user:pass@firestore.googleapis.com/`) without its start; it is no \
                 address",
    },
    AllowedAddress {
        path: "xtask/src/cross_pr.rs",
        address: concat!("git", "@", "github.com"),
        reason: "the SSH form of a github.com remote, the user `git` at the host followed by \
                 `:owner/name.git`, from which the cross-PR report names the repository; it is \
                 the user name of SSH, no address",
    },
];

/// Made-up project IDs that tests use, with the reason they are not real. Prefer a `demo-` ID in
/// new tests.
pub const SYNTHETIC_PROJECTS: &[(&str, &str)] = &[
    (
        "my-project",
        "a placeholder name in the egress policy's tests of Realtime Database host names",
    ),
    (
        "secret-project",
        "a made-up name in the HTTP request tests, chosen to show it never reaches a log",
    ),
    (
        "wombat-ledger-5150",
        "a made-up name in the HTTP request tests, shaped like a generated project ID to show it \
         never reaches a log",
    ),
];

/// The files that are not test data at all.
const SKIPPED: &[&str] = &["Cargo.lock"];

/// How much of a file Git looks at to decide that it is binary.
const BINARY_SNIFF: usize = 8000;

/// What a PDF document starts with. Its content is compressed, so by chance its bytes read as
/// addresses, and the first zero byte may come after [`BINARY_SNIFF`].
const PDF: &[u8] = b"%PDF-";

/// Whether a file is skipped, by its path and its first bytes.
pub fn skipped(path: &str, head: &[u8]) -> bool {
    SKIPPED.contains(&path)
        || head.starts_with(PDF)
        || head.iter().take(BINARY_SNIFF).any(|byte| *byte == 0)
}

fn is_local_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}

fn is_domain_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-')
}

/// Whether a domain is reserved for examples (RFC 2606, RFC 6761).
fn is_reserved(domain: &str) -> bool {
    let domain = domain.to_ascii_lowercase();
    let under = |parent: &str| {
        domain == parent
            || domain
                .strip_suffix(parent)
                .is_some_and(|rest| rest.ends_with('.'))
    };
    ["example.com", "example.org", "example.net", "localhost"]
        .into_iter()
        .any(under)
        || [".example", ".test", ".invalid", ".localhost"]
            .into_iter()
            .any(|tld| domain.ends_with(tld))
}

/// The e-mail addresses of a line: `local@domain`, where the domain has a dot and ends in a
/// label of letters, or is `localhost`. The user information of a URL is left out.
pub fn addresses(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (at, _) in line.match_indices('@') {
        let before = line.get(..at).unwrap_or_default();
        let after = line.get(at.saturating_add(1)..).unwrap_or_default();
        let local_len: usize = before
            .chars()
            .rev()
            .take_while(|c| is_local_char(*c))
            .map(char::len_utf8)
            .sum();
        let local_start = before.len().saturating_sub(local_len);
        let local = before
            .get(local_start..)
            .unwrap_or_default()
            .trim_start_matches('.');
        let domain_len: usize = after
            .chars()
            .take_while(|c| is_domain_char(*c))
            .map(char::len_utf8)
            .sum();
        let domain = after
            .get(..domain_len)
            .unwrap_or_default()
            .trim_end_matches(['.', '-']);
        if local.is_empty() {
            continue;
        }
        let tld_is_word = domain
            .rsplit_once('.')
            .is_some_and(|(_, tld)| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()));
        if !(tld_is_word || domain.eq_ignore_ascii_case("localhost")) {
            continue;
        }
        // `scheme://user:password@host`: the text from the last space or quote up to here holds
        // `://`, so this is a URL's user information, not an address.
        let word_start = before
            .get(..local_start)
            .unwrap_or_default()
            .rfind(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | '<' | '['))
            .map_or(0, |index| index.saturating_add(1));
        if before
            .get(word_start..local_start)
            .is_some_and(|prefix| prefix.contains("://"))
        {
            continue;
        }
        found.push(format!("{local}@{domain}"));
    }
    found
}

/// Whether `text` is shaped like a Google Cloud project ID.
fn is_project_id(text: &str) -> bool {
    let length_ok = (6..=30).contains(&text.len());
    let first_ok = text.bytes().next().is_some_and(|b| b.is_ascii_lowercase());
    let last_ok = text.bytes().last().is_some_and(|b| b != b'-');
    let chars_ok = text
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    length_ok && first_ok && last_ok && chars_ok
}

/// Whether a project ID is one of the synthetic forms.
pub fn is_synthetic_project(id: &str) -> bool {
    id.starts_with("demo-") || SYNTHETIC_PROJECTS.iter().any(|(name, _)| *name == id)
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '{' | '}' | '<' | '>' | '$')
}

/// The run of ID characters ending at byte `end` of `line`.
fn word_before(line: &str, end: usize) -> &str {
    let before = line.get(..end).unwrap_or_default();
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_id_char(*c))
        .last()
        .map_or(end, |(index, _)| index);
    before.get(start..).unwrap_or_default()
}

/// The run of ID characters starting at byte `start` of `line`.
fn word_after(line: &str, start: usize) -> &str {
    let after = line.get(start..).unwrap_or_default();
    let len: usize = after
        .chars()
        .take_while(|c| is_id_char(*c))
        .map(char::len_utf8)
        .sum();
    after.get(..len).unwrap_or_default()
}

/// Host suffixes whose first label is a project ID.
const PROJECT_HOSTS: &[&str] = &[
    ".firebaseapp.com",
    ".appspot.com",
    ".web.app",
    ".firebasestorage.app",
    "-default-rtdb.",
    ".iam.gserviceaccount.com",
];

/// Keys whose value is a project ID.
const PROJECT_KEYS: &[&str] = &["project_id", "projectId"];

/// The project IDs a line names, where its text says that is what they are.
pub fn project_ids(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (at, matched) in line.match_indices("projects/") {
        let before = line.get(..at).and_then(|text| text.chars().next_back());
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        found.push(word_after(line, at.saturating_add(matched.len())));
    }
    for suffix in PROJECT_HOSTS {
        for (at, _) in line.match_indices(suffix) {
            let word = word_before(line, at);
            // A service-account address: the project is the domain's first label.
            found.push(word.rsplit('@').next().unwrap_or(word));
        }
    }
    for key in PROJECT_KEYS {
        for (at, matched) in line.match_indices(key) {
            let rest = line
                .get(at.saturating_add(matched.len())..)
                .unwrap_or_default();
            // Only a quoted value: `let project_id = config::project_id();` is code.
            let value = rest
                .trim_start_matches(['"', '\''])
                .trim_start()
                .strip_prefix([':', '='])
                .and_then(|value| value.trim_start().strip_prefix(['"', '\'']));
            if let Some(value) = value {
                found.push(word_after(value, 0));
            }
        }
    }
    found
        .into_iter()
        .filter(|id| is_project_id(id))
        .map(str::to_owned)
        .collect()
}

/// Checks one file's lines.
pub fn check_file(path: &str, text: &str, exceptions: &[AllowedAddress<'_>]) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut numbered = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let number = index.saturating_add(1);
        numbered.push((number, line));
        for address in addresses(line) {
            let domain = address
                .rsplit('@')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            // An exception without a reason is no review, so it does not count.
            let excepted = exceptions.iter().any(|allowed| {
                allowed.path == path
                    && allowed.address.eq_ignore_ascii_case(&address)
                    && !allowed.reason.trim().is_empty()
            });
            if domain.ends_with(".iam.gserviceaccount.com") {
                // Judged by its project below, with the other project IDs.
                continue;
            }
            if !is_reserved(&domain) && !excepted {
                out.push(finding(
                    path,
                    number,
                    ID,
                    format!(
                        "the e-mail address `{address}` is not in a domain reserved for examples; \
                         test data uses `example.com` and the like (or add a reviewed exception \
                         to ADDRESS_EXCEPTIONS in xtask/src/rules/test_data.rs)"
                    ),
                ));
            }
        }
        for id in project_ids(line) {
            if !is_synthetic_project(&id) {
                out.push(finding(
                    path,
                    number,
                    ID,
                    format!(
                        "`{id}` reads as a real Google Cloud project ID; test data uses a \
                         `demo-` project ID (or a made-up one on SYNTHETIC_PROJECTS in \
                         xtask/src/rules/test_data.rs)"
                    ),
                ));
            }
        }
    }
    for found in secrets::scan(&numbered) {
        if found.kind == Kind::GoogleApiKey {
            out.push(finding(
                path,
                found.line,
                ID,
                "a Firebase web API key is written out; tests assemble a key from pieces when \
                 they run, so that none is ever in a file",
            ));
        }
    }
    out
}

pub fn run() -> Result<Vec<Finding>, String> {
    let mut out = Vec::new();
    for path in repo::files()? {
        let bytes = std::fs::read(repo::path(&path)?)
            .map_err(|error| format!("cannot read {path}: {error}"))?;
        if skipped(&path, &bytes) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        out.extend(check_file(&path, &text, ADDRESS_EXCEPTIONS));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        AllowedAddress, addresses, check_file, is_synthetic_project, project_ids, run, skipped,
    };
    use firecraft_testkit::covers;

    /// Builds a sample from pieces, so that this file holds no address or key of its own.
    fn join(parts: &[&str]) -> String {
        parts.concat()
    }

    fn findings(path: &str, text: &str) -> Vec<String> {
        check_file(path, text, &[])
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn addresses_in_reserved_domains_pass() {
        covers!("QA-071");
        for domain in [
            "example.com",
            "mail.example.org",
            "EXAMPLE.NET",
            "evil.example",
            "a.test",
            "x.invalid",
            "localhost",
            "box.localhost",
        ] {
            let text = join(&["let email = \"ana", "@", domain, "\";"]);
            assert_eq!(findings("a.rs", &text), Vec::<String>::new(), "{domain}");
        }
    }

    #[test]
    fn other_addresses_are_refused_unless_excepted() {
        covers!("QA-071");
        let line = join(&["Contact: ana.lima", "@", "gmail.com."]);
        let address = join(&["ana.lima", "@", "gmail.com"]);
        assert_eq!(
            findings("docs/a.md", &format!("Title\n{line}\n")),
            [format!(
                "docs/a.md:2: the e-mail address `{address}` is not in a domain reserved for \
                 examples; test data uses `example.com` and the like (or add a reviewed \
                 exception to ADDRESS_EXCEPTIONS in xtask/src/rules/test_data.rs) [QA-071]"
            )]
        );
        let lookalike = join(&["x", "@", "example.com.evil.net"]);
        assert_eq!(findings("a.rs", &lookalike).len(), 1);
        let address = join(&["security", "@", "corp.net"]);
        let allowed = [AllowedAddress {
            path: "SECURITY.md",
            address: &address,
            reason: "the security contact",
        }];
        assert!(check_file("SECURITY.md", &address, &allowed).is_empty());
        let unexplained = [AllowedAddress {
            path: "SECURITY.md",
            address: &address,
            reason: "",
        }];
        assert_eq!(check_file("SECURITY.md", &address, &unexplained).len(), 1);
        assert_eq!(check_file("README.md", &address, &allowed).len(), 1);
    }

    #[test]
    fn url_credentials_versions_and_patterns_are_not_addresses() {
        covers!("QA-071");
        for line in [
            join(&["https://user:pass", "@", "firestore.googleapis.com/v1"]),
            join(&["\"https://user", "@", "firestore.googleapis.com/\""]),
            join(&[
                "uses: actions/checkout",
                "@",
                "3d3c42e5aac5ba805825da76410c181273ba90b1",
            ]),
            join(&["{ crate = \"x", "@", "1.2.3\" }"]),
            join(&["[\"ci\", flags ", "@", " ..] =>"]),
        ] {
            assert_eq!(addresses(&line), Vec::<String>::new(), "{line}");
        }
        let both = join(&["https://u", "@", "h.com and ", "b", "@", "real.org"]);
        assert_eq!(addresses(&both), [join(&["b", "@", "real.org"])]);
    }

    #[test]
    fn project_ids_must_be_synthetic() {
        covers!("QA-071");
        assert!(is_synthetic_project("demo-fc-0123456789ab"));
        for line in [
            join(&["GET /v1/projects/", "{project}", "/databases"]),
            join(&["https://PROJECT_ID", ".appspot.com"]),
            join(&["https://", "{}", "-default-rtdb.firebaseio.com"]),
            join(&["projects/", "p-123"]),
            join(&["https://", "demo-fc-1a2b3c", ".firebaseapp.com"]),
            join(&["\"project_id\": \"", "demo-test", "\""]),
            join(&["fc-test", "@", "demo-fc.iam.gserviceaccount.com"]),
            join(&["https://", "my-project", "-default-rtdb.firebaseio.com"]),
            join(&["let project_id = config::project_id", "();"]),
        ] {
            assert_eq!(findings("a.rs", &line), Vec::<String>::new(), "{line}");
        }
        for (line, id) in [
            (
                join(&["GET /v1/projects/", "acme-prod-4f2a1", "/databases"]),
                "acme-prod-4f2a1",
            ),
            (join(&["https://", "acme-prod", ".web.app"]), "acme-prod"),
            (
                join(&["https://", "acme-prod", ".firebasestorage.app"]),
                "acme-prod",
            ),
            (
                join(&[
                    "https://",
                    "acme-prod",
                    "-default-rtdb.europe-west1.firebasedatabase.app",
                ]),
                "acme-prod",
            ),
            (
                join(&["  \"project_id\": \"", "acme-prod", "\","]),
                "acme-prod",
            ),
            (join(&["projectId: '", "acme-prod", "'"]), "acme-prod"),
            (join(&["project_id = \"", "acme-prod", "\""]), "acme-prod"),
        ] {
            assert_eq!(project_ids(&line), [id], "{line}");
            let found = findings("a.rs", &line);
            assert_eq!(found.len(), 1, "{line}: {found:?}");
            assert!(
                found[0].contains("reads as a real Google Cloud project ID"),
                "{found:?}"
            );
        }
        let service_account = join(&["deploy", "@", "acme-prod", ".iam.gserviceaccount.com"]);
        assert_eq!(
            findings("a.json", &service_account),
            [
                "a.json:1: `acme-prod` reads as a real Google Cloud project ID; test data uses a \
                 `demo-` project ID (or a made-up one on SYNTHETIC_PROJECTS in \
                 xtask/src/rules/test_data.rs) [QA-071]"
            ]
        );
    }

    #[test]
    fn api_keys_written_out_are_refused() {
        covers!("QA-071");
        let body: String = "aB3_x9-Qz".chars().cycle().take(35).collect();
        let key = join(&["AI", "za", &body]);
        assert_eq!(
            findings(
                "web/config.js",
                &format!("const config = {{\n  apiKey: \"{key}\",\n}};\n")
            ),
            [
                "web/config.js:2: a Firebase web API key is written out; tests assemble a key from \
                 pieces when they run, so that none is ever in a file [QA-071]"
            ]
        );
        let short = join(&["AI", "za", "Sy-placeholder"]);
        assert_eq!(findings("a.rs", &short), Vec::<String>::new());
    }

    #[test]
    fn the_lock_file_and_binary_files_are_skipped() {
        covers!("QA-071");
        assert!(skipped("Cargo.lock", b"name = \"x\""));
        assert!(skipped(
            "crates/ui/tests/snapshots/a.png",
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"
        ));
        assert!(skipped("brand/a.pdf", b"%PDF-1.4\nstream"));
        assert!(!skipped("crates/a/Cargo.lock.md", b"text"));
        assert!(!skipped(
            "brand/a.pdf",
            b"text that only has the name of a PDF"
        ));
        assert!(!skipped("README.md", b"text"));
    }

    #[test]
    fn the_repository_holds_synthetic_test_data_only() {
        covers!("QA-071");
        let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(found, Vec::<String>::new());
    }
}
