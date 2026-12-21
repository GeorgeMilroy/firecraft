//! # The nightly cross-origin canary (QA-053, KC-003, KC-014, KC-497)
//!
//! The web build calls Google's hosts straight from the browser, so each of them must answer a
//! cross-origin preflight. Google documents only that its APIs "support CORS by default"; what
//! each host answers was seen by experiment, and may change without notice. This command sends,
//! for every host of the egress allow list that a browser reaches, the preflight a browser would
//! send before the request the web build makes, and judges the answer's CORS headers.
//!
//! The probes are data ([`PROBES`]). The hosts come from `crates/ports/src/egress.rs`, read as
//! the content security policy reads them, and a unit test fails when a host there has no probe
//! and is not marked in [`NOT_PROBED`] with its reason.
//!
//! Nothing a probe sends names this project, its owner or its repository, and none carries a
//! credential or a cookie: the origin is [`ORIGIN`], the client name is [`USER_AGENT`], and a path
//! that needs a project names [`PROJECT`], a demo project's ID. The requests go
//! through `curl` with every option written out ([`curl_args`]); xtask has no HTTP library.
//!
//! Exit codes: 0 when every probe passed, 1 when one failed or was not reached (or the table does
//! not cover the allow list), 2 when `curl` could not be run (or the command was misused).

use std::fmt::Write as _;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use crate::web::policy::{self, Hosts};
use crate::{annotations, process, repo};

/// The origin every preflight is sent from. `.invalid` is reserved (RFC 2606) and names no one.
pub const ORIGIN: &str = "https://canary.invalid";

/// The client name sent as `User-Agent`: generic, so that it names neither this project nor the
/// tool that sends it.
pub const USER_AGENT: &str = "cors-preflight-check";

/// The project ID in the paths that need one, in the form Firebase gives demo projects, which
/// exist only in the emulators (KC-322), and naming nothing of this project.
pub const PROJECT: &str = "demo-canary";

/// The name used under a wildcard entry. It starts with a digit and is longer than 30 characters,
/// so it is not a project ID (KC-400), and therefore not the name of a default or legacy Realtime
/// Database instance, which are made from the project ID (`<project>-default-rtdb`,
/// `<project>`).
pub const WILDCARD_NAME: &str = "0-canary-name-no-instance-can-take";

/// Seconds `curl` may take to connect, and in all, for one probe.
const CONNECT_SECONDS: &str = "10";
const TOTAL_SECONDS: &str = "20";

/// How long to wait before the one retry of a probe that was not reached.
const RETRY_WAIT: Duration = Duration::from_secs(5);

/// One preflight: the address, the method asked for (`Access-Control-Request-Method`), the
/// headers asked for (`Access-Control-Request-Headers`), the allow-list entry it covers as
/// `egress.rs` writes it (a wildcard suffix with `*.` in front), and the register entry it
/// guards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub entry: &'static str,
    pub url: &'static str,
    pub method: &'static str,
    pub headers: &'static [&'static str],
    pub guards: &'static str,
}

impl Probe {
    /// Whether the answer must repeat the origin exactly. A request that carries `authorization`
    /// needs the echo: the Fetch standard never lets `*` in `Access-Control-Allow-Headers` stand
    /// for `authorization`, and the register records the echo for every such preflight (KC-014,
    /// KC-297, KC-497). Without it, the web build's requests (sent with `credentials: "omit"`)
    /// also pass a `*`.
    pub fn strict(&self) -> bool {
        self.headers
            .iter()
            .any(|header| header.eq_ignore_ascii_case("authorization"))
    }

    /// The host of [`Self::url`].
    pub fn host(&self) -> &'static str {
        let rest = self.url.strip_prefix("https://").unwrap_or(self.url);
        rest.split(['/', '?']).next().unwrap_or(rest)
    }
}

/// An allow-list entry that gets no preflight, with the reason: a host that only the desktop app
/// calls. Today the web build reaches every entry (spec 003, section 6; the revocation and
/// token-information paths of `oauth2.googleapis.com` are desktop only, but the host's token
/// path is not).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotProbed {
    pub entry: &'static str,
    pub reason: &'static str,
}

/// The entries that get no preflight. Empty: a browser reaches every host of the allow list.
pub const NOT_PROBED: &[NotProbed] = &[];

const AUTHORIZATION: &[&str] = &["authorization"];
/// What a Firestore write from the browser asks for (KC-497).
const FIRESTORE_WRITE: &[&str] = &["authorization", "content-type", "x-goog-user-project"];

/// The preflights, one or more for each entry of the allow list. The addresses are those the
/// register records for each service (KC-003, KC-014, KC-497), with [`PROJECT`] and
/// [`WILDCARD_NAME`] in place of real names.
pub const PROBES: &[Probe] = &[
    // KC-003: the token exchange of a service account key, a form `POST` that needs no header.
    Probe {
        entry: "oauth2.googleapis.com",
        url: "https://oauth2.googleapis.com/token",
        method: "POST",
        headers: &[],
        guards: "KC-003",
    },
    // KC-014: each service's REST root, asked for `authorization`.
    Probe {
        entry: "firebase.googleapis.com",
        url: "https://firebase.googleapis.com/v1beta1/projects",
        method: "GET",
        headers: AUTHORIZATION,
        guards: "KC-014",
    },
    Probe {
        entry: "firestore.googleapis.com",
        url: "https://firestore.googleapis.com/v1/projects/demo-canary/databases",
        method: "GET",
        headers: AUTHORIZATION,
        guards: "KC-014",
    },
    // KC-497: the writes, on a document path.
    Probe {
        entry: "firestore.googleapis.com",
        url: "https://firestore.googleapis.com/v1/projects/demo-canary/databases/(default)/documents/canary/probe",
        method: "PATCH",
        headers: FIRESTORE_WRITE,
        guards: "KC-497",
    },
    Probe {
        entry: "firestore.googleapis.com",
        url: "https://firestore.googleapis.com/v1/projects/demo-canary/databases/(default)/documents/canary/probe",
        method: "DELETE",
        headers: FIRESTORE_WRITE,
        guards: "KC-497",
    },
    Probe {
        entry: "firestore.googleapis.com",
        url: "https://firestore.googleapis.com/v1/projects/demo-canary/databases/(default)/documents/canary/probe",
        method: "POST",
        headers: FIRESTORE_WRITE,
        guards: "KC-497",
    },
    Probe {
        entry: "identitytoolkit.googleapis.com",
        url: "https://identitytoolkit.googleapis.com/v1/projects/demo-canary/accounts:batchGet",
        method: "GET",
        headers: AUTHORIZATION,
        guards: "KC-014",
    },
    Probe {
        entry: "firebasedatabase.googleapis.com",
        url: "https://firebasedatabase.googleapis.com/v1beta/projects/demo-canary/locations/-/instances",
        method: "GET",
        headers: AUTHORIZATION,
        guards: "KC-014",
    },
    // KC-014: the Cloud Storage JSON API's list, download with `Range`, and resumable upload.
    Probe {
        entry: "storage.googleapis.com",
        url: "https://storage.googleapis.com/storage/v1/b/demo-canary.firebasestorage.app/o",
        method: "GET",
        headers: AUTHORIZATION,
        guards: "KC-014",
    },
    Probe {
        entry: "storage.googleapis.com",
        url: "https://storage.googleapis.com/storage/v1/b/demo-canary.firebasestorage.app/o/canary?alt=media",
        method: "GET",
        headers: &["authorization", "range"],
        guards: "KC-014",
    },
    Probe {
        entry: "storage.googleapis.com",
        url: "https://storage.googleapis.com/upload/storage/v1/b/demo-canary.firebasestorage.app/o?uploadType=resumable&name=canary",
        method: "POST",
        headers: &["authorization", "content-type"],
        guards: "KC-014",
    },
    Probe {
        entry: "firebasestorage.googleapis.com",
        url: "https://firebasestorage.googleapis.com/v1beta/projects/demo-canary/buckets",
        method: "GET",
        headers: AUTHORIZATION,
        guards: "KC-014",
    },
    // KC-014: Realtime Database REST on both wildcard entries, a regional name with two labels.
    Probe {
        entry: "*.firebaseio.com",
        url: "https://0-canary-name-no-instance-can-take.firebaseio.com/canary.json",
        method: "GET",
        headers: AUTHORIZATION,
        guards: "KC-014",
    },
    Probe {
        entry: "*.firebasedatabase.app",
        url: "https://0-canary-name-no-instance-can-take.europe-west1.firebasedatabase.app/canary.json",
        method: "GET",
        headers: AUTHORIZATION,
        guards: "KC-014",
    },
];

/// The entries of the allow list, as [`Probe::entry`] writes them.
fn entries(hosts: &Hosts) -> Vec<String> {
    hosts
        .fixed
        .iter()
        .cloned()
        .chain(
            hosts
                .wildcard_suffixes
                .iter()
                .map(|suffix| format!("*.{suffix}")),
        )
        .collect()
}

/// What is wrong between the allow list and the tables: an entry neither probed nor marked, an
/// entry both probed and marked, a probe or a mark for an entry that is not on the list, and a
/// probe whose address is not under its entry. Empty when the tables cover the list exactly.
pub fn coverage(hosts: &Hosts, probes: &[Probe], not_probed: &[NotProbed]) -> Vec<String> {
    let entries = entries(hosts);
    let mut problems = Vec::new();
    for entry in &entries {
        let probed = probes.iter().any(|probe| probe.entry == entry);
        let marked = not_probed.iter().any(|mark| mark.entry == entry);
        match (probed, marked) {
            (false, false) => problems.push(format!(
                "`{entry}` is on the egress allow list, and no probe covers it; add a preflight \
                 for the request the web build makes there, or mark it as a host that only the \
                 desktop app calls, with the reason"
            )),
            (true, true) => {
                problems.push(format!("`{entry}` is both probed and marked as not probed"))
            }
            _ => {}
        }
    }
    for probe in probes {
        if !entries.iter().any(|entry| entry == probe.entry) {
            problems.push(format!(
                "a probe covers `{}`, which is not on the egress allow list",
                probe.entry
            ));
        }
        let host = probe.host();
        let under = match probe.entry.strip_prefix("*.") {
            Some(suffix) => host
                .strip_suffix(suffix)
                .is_some_and(|name| name.len() > 1 && name.ends_with('.')),
            None => host == probe.entry,
        };
        if !under || !probe.url.starts_with("https://") {
            problems.push(format!(
                "the probe of `{}` sends to {}, which is not an HTTPS address under that entry",
                probe.entry, probe.url
            ));
        }
    }
    for mark in not_probed {
        if !entries.iter().any(|entry| entry == mark.entry) {
            problems.push(format!(
                "`{}` is marked as not probed, and is not on the egress allow list",
                mark.entry
            ));
        }
        if mark.reason.trim().is_empty() {
            problems.push(format!(
                "`{}` is marked as not probed without a reason",
                mark.entry
            ));
        }
    }
    problems
}

/// The null device, where `curl` writes the body.
const NULL_DEVICE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

/// The arguments of `curl` for one probe. `-q` first, so that no configuration file is read;
/// redirects are never followed (no `--location`, and none allowed); HTTPS only, TLS 1.2 or
/// later; a time limit to connect and one in all; the headers written to standard output and the
/// body discarded. No cookie, no user, no `.netrc`.
pub fn curl_args(probe: &Probe) -> Vec<String> {
    let mut args: Vec<String> = [
        "-q",
        "--silent",
        "--show-error",
        "--globoff",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--max-redirs",
        "0",
        "--connect-timeout",
        CONNECT_SECONDS,
        "--max-time",
        TOTAL_SECONDS,
        "--user-agent",
        USER_AGENT,
        "--request",
        "OPTIONS",
        "--header",
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect();
    args.push(format!("Origin: {ORIGIN}"));
    args.push(String::from("--header"));
    args.push(format!("Access-Control-Request-Method: {}", probe.method));
    if !probe.headers.is_empty() {
        args.push(String::from("--header"));
        args.push(format!(
            "Access-Control-Request-Headers: {}",
            probe.headers.join(",")
        ));
    }
    for arg in ["--dump-header", "-", "--output", NULL_DEVICE, probe.url] {
        args.push(arg.to_owned());
    }
    args
}

/// An answer's status and headers, names in lower case, a repeated header's values joined by
/// `,`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Reads the header text `curl --dump-header` writes. Of several blocks (an interim `1xx`
/// answer, a proxy's `CONNECT` answer) the last one is the answer. `None` when no block has a
/// status line.
pub fn parse_headers(text: &str) -> Option<Answer> {
    let text = text.replace("\r\n", "\n");
    let mut answer = None;
    for block in text.split("\n\n") {
        let mut lines = block.lines().skip_while(|line| line.trim().is_empty());
        let Some(status_line) = lines.next() else {
            continue;
        };
        let Some(status) = status_line
            .strip_prefix("HTTP/")
            .and_then(|rest| rest.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
        else {
            continue;
        };
        let mut headers: Vec<(String, String)> = Vec::new();
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            if let Some((_, known)) = headers.iter_mut().find(|(known, _)| *known == name) {
                known.push(',');
                known.push_str(value);
            } else {
                headers.push((name, value.to_owned()));
            }
        }
        answer = Some(Answer { status, headers });
    }
    answer
}

/// The items of a comma-separated header value, trimmed, without empty ones.
fn items(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
}

/// What the answer lacks for `probe` to pass; empty when it passes. The status must be 200 or
/// 204; `Access-Control-Allow-Origin` the origin sent, or `*` for a probe that is not
/// [strict](Probe::strict); `Access-Control-Allow-Methods` must hold the method asked for and
/// `Access-Control-Allow-Headers` every header asked for, header names compared without case,
/// `*` again only for a probe that is not strict.
pub fn judge(probe: &Probe, answer: &Answer) -> Vec<String> {
    let mut missing = Vec::new();
    if !matches!(answer.status, 200 | 204) {
        missing.push(format!("status {}, not 200 or 204", answer.status));
    }
    let wildcard = |value: &str| !probe.strict() && items(value).any(|item| item == "*");
    match answer.header("access-control-allow-origin") {
        None => missing.push(String::from("no Access-Control-Allow-Origin")),
        Some(value) if value == ORIGIN || (value == "*" && !probe.strict()) => {}
        Some(value) => missing.push(format!(
            "Access-Control-Allow-Origin is `{value}`, not the origin sent ({ORIGIN})"
        )),
    }
    let methods = answer
        .header("access-control-allow-methods")
        .unwrap_or_default();
    if !wildcard(methods) && !items(methods).any(|method| method == probe.method) {
        missing.push(format!(
            "Access-Control-Allow-Methods does not hold {} (`{methods}`)",
            probe.method
        ));
    }
    let allowed = answer
        .header("access-control-allow-headers")
        .unwrap_or_default();
    if !wildcard(allowed) {
        for header in probe.headers {
            if !items(allowed).any(|item| item.eq_ignore_ascii_case(header)) {
                missing.push(format!(
                    "Access-Control-Allow-Headers does not hold {header} (`{allowed}`)"
                ));
            }
        }
    }
    missing
}

/// What sending one probe gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// `curl` ran and wrote this header text.
    Answered(String),
    /// `curl` ran and reached no answer (no name, no connection, a TLS failure, the time limit).
    Unreached(String),
    /// `curl` could not be started.
    NotRunnable(String),
}

/// The result of one probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    /// Answered without what the browser needs.
    Lacking(Vec<String>),
    /// Not reached, after one retry.
    NotReached(String),
}

/// The result of a run: one line per probe, the annotations of its failures, the exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub lines: Vec<String>,
    /// (title, text) of each failure.
    pub failures: Vec<(String, String)>,
    pub code: u8,
}

/// Describes a probe in one line: method, address, headers asked for, register entry.
fn describe(probe: &Probe) -> String {
    let headers = if probe.headers.is_empty() {
        String::from("no header")
    } else {
        probe.headers.join(",")
    };
    format!(
        "{} {} [{}] ({})",
        probe.method, probe.url, headers, probe.guards
    )
}

/// Sends every probe through `send`, retrying once after `wait` a probe that was not reached,
/// and judges each answer. Stops at once, with exit code 2, when `curl` cannot be started.
pub fn run_probes(
    probes: &[Probe],
    send: &mut dyn FnMut(&Probe) -> Sent,
    wait: &mut dyn FnMut(),
) -> Outcome {
    let mut lines = Vec::new();
    let mut failures = Vec::new();
    let (mut passed, mut lacking, mut unreached) = (0_usize, 0_usize, 0_usize);
    for probe in probes {
        let mut sent = send(probe);
        if matches!(sent, Sent::Unreached(_)) {
            wait();
            sent = send(probe);
        }
        let verdict = match sent {
            Sent::NotRunnable(reason) => {
                lines.push(format!("curl could not be run: {reason}"));
                failures.push((
                    String::from("canary: curl could not be run"),
                    format!("No probe was judged: {reason}"),
                ));
                return Outcome {
                    lines,
                    failures,
                    code: 2,
                };
            }
            Sent::Unreached(reason) => Verdict::NotReached(reason),
            Sent::Answered(text) => match parse_headers(&text) {
                Some(answer) => {
                    let missing = judge(probe, &answer);
                    if missing.is_empty() {
                        Verdict::Passed
                    } else {
                        Verdict::Lacking(missing)
                    }
                }
                None => Verdict::Lacking(vec![String::from("no HTTP status line in the answer")]),
            },
        };
        let host = probe.host();
        match verdict {
            Verdict::Passed => {
                passed = passed.saturating_add(1);
                lines.push(format!("ok           {}", describe(probe)));
            }
            Verdict::Lacking(missing) => {
                lacking = lacking.saturating_add(1);
                lines.push(format!(
                    "FAILED       {}: {}",
                    describe(probe),
                    missing.join("; ")
                ));
                failures.push((
                    format!(
                        "canary: {host} answered a {} preflight without the headers ({})",
                        probe.method, probe.guards
                    ),
                    format!(
                        "{}\nMissing: {}\nThe register entry {} records what the browser \
                         needs; check it again before the web build relies on it.",
                        describe(probe),
                        missing.join("; "),
                        probe.guards
                    ),
                ));
            }
            Verdict::NotReached(reason) => {
                unreached = unreached.saturating_add(1);
                lines.push(format!("NOT REACHED  {}: {reason}", describe(probe)));
                failures.push((
                    format!(
                        "canary: {host} not reached for a {} preflight ({})",
                        probe.method, probe.guards
                    ),
                    format!(
                        "{}\nNot reached twice, five seconds apart: {reason}\nThis says \
                         nothing yet of {}: run the job again.",
                        describe(probe),
                        probe.guards
                    ),
                ));
            }
        }
    }
    let mut summary = format!(
        "canary: {} probes, {passed} passed, {lacking} answered without the headers, \
         {unreached} not reached",
        probes.len()
    );
    if lacking == 0 && unreached == 0 {
        summary.push_str("; every host answers the browser's preflights");
    }
    lines.push(summary);
    let code = u8::from(lacking > 0 || unreached > 0);
    Outcome {
        lines,
        failures,
        code,
    }
}

/// Sends one probe through `curl`.
fn send_with_curl(probe: &Probe) -> Sent {
    let mut command = Command::new("curl");
    process::remove_variables(&mut command);
    let output = command
        .args(curl_args(probe))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();
    match output {
        Err(error) => Sent::NotRunnable(format!("curl could not be started ({error})")),
        Ok(output) if output.status.success() => {
            Sent::Answered(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(output) => Sent::Unreached(format!(
            "curl ended with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

/// The first line of `curl --version`, which names the version and the TLS library.
fn curl_version() -> Result<String, String> {
    let mut command = Command::new("curl");
    process::remove_variables(&mut command);
    let output = command
        .args(["-q", "--version"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("curl could not be started ({error})"))?;
    if !output.status.success() {
        return Err(format!("`curl --version` ended with {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned())
}

/// The table of probes and of entries not probed, as `--list` prints it, with the `curl` command
/// line of the first probe.
pub fn listing(probes: &[Probe], not_probed: &[NotProbed]) -> String {
    let mut text = String::from("Preflights (sent from ");
    let _ = writeln!(
        text,
        "{ORIGIN}, as {USER_AGENT}, with no credential; project {PROJECT}, and {WILDCARD_NAME} \
         under a wildcard entry):"
    );
    for probe in probes {
        let _ = writeln!(text, "  {:<32} {}", probe.entry, describe(probe));
    }
    if not_probed.is_empty() {
        text.push_str("Allow-list entries not probed: none\n");
    } else {
        text.push_str("Allow-list entries not probed:\n");
        for mark in not_probed {
            let _ = writeln!(text, "  {:<32} {}", mark.entry, mark.reason);
        }
    }
    if let Some(first) = probes.first() {
        let _ = writeln!(
            text,
            "Each is sent as, for the first:\n  curl {}",
            quoted(&curl_args(first))
        );
    }
    text.push_str("Nothing was sent.");
    text
}

/// The arguments as a shell would take them, for reading.
fn quoted(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.contains([' ', '(', ')', '&', '?', '*']) {
                format!("'{arg}'")
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The usage error of a wrong argument.
const USAGE: &str = "usage: cargo xtask canary [--list]";

/// The command. With `--list`, prints the probes and sends nothing. The probe lines are printed
/// as the probes run; the annotations of the failures are returned for `main` to print once
/// workflow commands are read again.
pub fn run(args: &[&str]) -> (Vec<String>, ExitCode) {
    let hosts = match repo::read(policy::EGRESS_SOURCE).and_then(|source| policy::hosts(&source)) {
        Ok(hosts) => hosts,
        Err(message) => {
            eprintln!("error: {message}");
            return (Vec::new(), ExitCode::FAILURE);
        }
    };
    let problems = coverage(&hosts, PROBES, NOT_PROBED);
    if !problems.is_empty() {
        for problem in &problems {
            eprintln!("error: {problem}");
        }
        let notes = if annotations::in_a_workflow() {
            annotations::errors(vec![(
                String::from("canary: the probe table does not cover the allow list"),
                problems.join("\n"),
            )])
        } else {
            Vec::new()
        };
        return (notes, ExitCode::FAILURE);
    }
    match args {
        ["--list"] => {
            println!("{}", listing(PROBES, NOT_PROBED));
            (Vec::new(), ExitCode::SUCCESS)
        }
        [] => {
            // Which curl sends the probes, for the log; and exit code 2 at once without one.
            match curl_version() {
                Ok(version) => println!("{version}"),
                Err(reason) => {
                    eprintln!("error: {reason}");
                    let notes = if annotations::in_a_workflow() {
                        annotations::errors(vec![(
                            String::from("canary: curl could not be run"),
                            format!("No probe was sent: {reason}"),
                        )])
                    } else {
                        Vec::new()
                    };
                    return (notes, ExitCode::from(2));
                }
            }
            let mut send = |probe: &Probe| {
                let sent = send_with_curl(probe);
                if let Sent::Unreached(reason) = &sent {
                    println!("retrying    {}: {reason}", describe(probe));
                }
                sent
            };
            let mut wait = || std::thread::sleep(RETRY_WAIT);
            let outcome = run_probes(PROBES, &mut send, &mut wait);
            for line in &outcome.lines {
                println!("{line}");
            }
            let notes = if annotations::in_a_workflow() {
                annotations::errors(outcome.failures)
            } else {
                Vec::new()
            };
            (notes, ExitCode::from(outcome.code))
        }
        _ => {
            eprintln!("{USAGE}");
            (Vec::new(), ExitCode::from(2))
        }
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::{
        Answer, NOT_PROBED, NotProbed, ORIGIN, PROBES, PROJECT, Probe, Sent, USER_AGENT,
        WILDCARD_NAME, coverage, curl_args, judge, listing, parse_headers, run_probes,
    };
    use crate::repo;
    use crate::web::policy::{self, Hosts};

    /// The answer KC-497 records for a Firestore write preflight, written by hand.
    const FIRESTORE_WRITE_ANSWER: &str = "HTTP/2 200 \r\n\
        access-control-allow-origin: https://canary.invalid\r\n\
        vary: origin\r\n\
        vary: referer\r\n\
        vary: x-origin\r\n\
        access-control-allow-credentials: true\r\n\
        access-control-allow-methods: DELETE,GET,HEAD,OPTIONS,PATCH,POST,PUT\r\n\
        access-control-allow-headers: authorization,content-type,x-goog-user-project\r\n\
        access-control-max-age: 3600\r\n\
        content-length: 0\r\n\
        \r\n";

    fn probe(method: &'static str, headers: &'static [&'static str]) -> Probe {
        Probe {
            entry: "firestore.googleapis.com",
            url: "https://firestore.googleapis.com/v1/projects/demo-canary/databases",
            method,
            headers,
            guards: "KC-014",
        }
    }

    fn answer(text: &str) -> Answer {
        parse_headers(text).unwrap()
    }

    #[test]
    fn every_allow_listed_host_has_a_probe_or_a_reason() {
        covers!("QA-053");
        let hosts = policy::hosts(&repo::read(policy::EGRESS_SOURCE).unwrap()).unwrap();
        assert_eq!(coverage(&hosts, PROBES, NOT_PROBED), Vec::<String>::new());
        // A host added to the allow list without a probe fails the table, until it is marked
        // with a reason.
        let mut grown = hosts.clone();
        grown.fixed.push(String::from("newservice.googleapis.com"));
        let problems = coverage(&grown, PROBES, NOT_PROBED);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("`newservice.googleapis.com`"),
            "{problems:?}"
        );
        let marked = [NotProbed {
            entry: "newservice.googleapis.com",
            reason: "called by the desktop app only",
        }];
        assert_eq!(coverage(&grown, PROBES, &marked), Vec::<String>::new());
        let unreasoned = [NotProbed {
            entry: "newservice.googleapis.com",
            reason: " ",
        }];
        assert_eq!(coverage(&grown, PROBES, &unreasoned).len(), 1);
        // A new wildcard entry too.
        let mut wild = hosts.clone();
        wild.wildcard_suffixes.push(String::from("example.app"));
        assert_eq!(coverage(&wild, PROBES, NOT_PROBED).len(), 1);
        // A probe of a host that left the list, or one marked as well as probed, is stale.
        let shrunk = Hosts {
            fixed: hosts.fixed.iter().skip(1).cloned().collect(),
            ..hosts.clone()
        };
        assert!(!coverage(&shrunk, PROBES, NOT_PROBED).is_empty());
        let both = [NotProbed {
            entry: "oauth2.googleapis.com",
            reason: "x",
        }];
        assert_eq!(coverage(&hosts, PROBES, &both).len(), 1);
    }

    #[test]
    fn a_probe_must_send_under_its_entry() {
        covers!("QA-053");
        let hosts = Hosts {
            fixed: vec![String::from("firestore.googleapis.com")],
            wildcard_suffixes: vec![String::from("firebaseio.com")],
            loopback_name: String::from("localhost"),
        };
        let wrong = [
            Probe {
                url: "https://firestore.googleapis.com.example.com/v1",
                ..probe("GET", &[])
            },
            Probe {
                entry: "*.firebaseio.com",
                url: "https://firebaseio.com/a.json",
                ..probe("GET", &[])
            },
            Probe {
                entry: "*.firebaseio.com",
                url: "https://xfirebaseio.com/a.json",
                ..probe("GET", &[])
            },
            Probe {
                url: "http://firestore.googleapis.com/v1",
                ..probe("GET", &[])
            },
        ];
        for one in wrong {
            assert!(
                !coverage(&hosts, &[one, probe("GET", &[])], &[]).is_empty(),
                "{one:?}"
            );
        }
        let good = [
            probe("GET", &[]),
            Probe {
                entry: "*.firebaseio.com",
                url: "https://a.b.firebaseio.com/a.json",
                ..probe("GET", &[])
            },
        ];
        assert_eq!(coverage(&hosts, &good, &[]), Vec::<String>::new());
    }

    #[test]
    fn the_probes_name_nothing_real_and_follow_the_register() {
        covers!("QA-053");
        for probe in PROBES {
            assert!(probe.url.starts_with("https://"), "{probe:?}");
            if probe.url.contains("/projects/") {
                assert!(
                    probe.url.contains(&format!("/projects/{PROJECT}/"))
                        || probe.url.ends_with("/projects"),
                    "{probe:?}"
                );
            }
            if probe.entry.starts_with("*.") {
                assert!(
                    probe.host().starts_with(&format!("{WILDCARD_NAME}.")),
                    "{probe:?}"
                );
            }
            assert!(
                !probe
                    .headers
                    .iter()
                    .any(|h| h.eq_ignore_ascii_case("cookie"))
            );
        }
        assert!(WILDCARD_NAME.len() > 30);
        assert!(WILDCARD_NAME.starts_with(|c: char| c.is_ascii_digit()));
        assert!(PROJECT.starts_with("demo-"));
        // KC-003: the token endpoint, for POST.
        assert!(
            PROBES
                .iter()
                .any(|p| p.url == "https://oauth2.googleapis.com/token"
                    && p.method == "POST"
                    && p.guards == "KC-003")
        );
        // KC-497: PATCH, DELETE and POST on Firestore with the three headers.
        for method in ["PATCH", "DELETE", "POST"] {
            assert!(
                PROBES.iter().any(|p| p.guards == "KC-497"
                    && p.method == method
                    && p.headers == ["authorization", "content-type", "x-goog-user-project"]),
                "{method}"
            );
        }
        // KC-014: every other entry is asked for `authorization`.
        assert!(
            PROBES
                .iter()
                .filter(|p| p.guards == "KC-014")
                .all(|p| p.headers.contains(&"authorization"))
        );
        assert_eq!(ORIGIN, "https://canary.invalid");
        assert_eq!(USER_AGENT, "cors-preflight-check");
    }

    #[test]
    fn curl_is_told_everything_and_sends_no_credential() {
        covers!("QA-053");
        let firestore = PROBES.iter().find(|p| p.method == "PATCH").unwrap();
        let args = curl_args(firestore);
        assert_eq!(
            args[0], "-q",
            "no configuration file is read: -q comes first"
        );
        let joined = args.join(" ");
        for expected in [
            "--proto =https",
            "--tlsv1.2",
            "--max-redirs 0",
            "--connect-timeout 10",
            "--max-time 20",
            "--request OPTIONS",
            "--user-agent cors-preflight-check",
            "Origin: https://canary.invalid",
            "Access-Control-Request-Method: PATCH",
            "Access-Control-Request-Headers: authorization,content-type,x-goog-user-project",
            "--dump-header -",
            "--globoff",
        ] {
            assert!(joined.contains(expected), "{expected} in {joined}");
        }
        assert_eq!(args.last().map(String::as_str), Some(firestore.url));
        for refused in [
            "--location",
            "-L",
            "--cookie",
            "-b",
            "--user",
            "-u",
            "--netrc",
            "-n",
            "--insecure",
            "-k",
            "--oauth2-bearer",
            "--config",
            "-K",
        ] {
            assert!(!args.iter().any(|arg| arg == refused), "{refused}");
        }
        assert!(
            !joined.to_ascii_lowercase().contains("firecraft"),
            "{joined}"
        );
        // A probe without headers asks for none.
        let token = PROBES.iter().find(|p| p.guards == "KC-003").unwrap();
        assert!(
            !curl_args(token)
                .join(" ")
                .contains("Access-Control-Request-Headers")
        );
        let listed = listing(PROBES, NOT_PROBED);
        assert!(
            listed.contains("Allow-list entries not probed: none"),
            "{listed}"
        );
        assert!(
            listed.contains("--header 'Origin: https://canary.invalid'"),
            "{listed}"
        );
        assert!(listed.ends_with("Nothing was sent."), "{listed}");
    }

    #[test]
    fn the_recorded_answers_pass_and_what_a_browser_would_refuse_fails() {
        covers!("QA-053");
        // KC-497, for each of its methods.
        for method in ["PATCH", "DELETE", "POST"] {
            let write = probe(
                method,
                &["authorization", "content-type", "x-goog-user-project"],
            );
            assert_eq!(
                judge(&write, &answer(FIRESTORE_WRITE_ANSWER)),
                Vec::<String>::new()
            );
        }
        // Header names and listed headers compare without case; 204 passes too.
        let mixed = "HTTP/1.1 204 No Content\nAccess-Control-Allow-Origin: https://canary.invalid\n\
                     Access-Control-Allow-Methods: GET, POST\nAccess-Control-Allow-Headers: \
                     Authorization\n\n";
        assert_eq!(
            judge(&probe("GET", &["authorization"]), &answer(mixed)),
            Vec::<String>::new()
        );
        // A wildcard origin passes only where no `authorization` is asked for.
        let wild = "HTTP/2 200\r\naccess-control-allow-origin: *\r\naccess-control-allow-methods: \
                    *\r\naccess-control-allow-headers: *\r\n\r\n";
        assert_eq!(
            judge(&probe("POST", &[]), &answer(wild)),
            Vec::<String>::new()
        );
        assert_eq!(
            judge(&probe("GET", &["authorization"]), &answer(wild)).len(),
            3
        );
        // Each fault is named.
        let faults = [
            (
                "HTTP/2 403\r\naccess-control-allow-origin: https://canary.invalid\r\n\
              access-control-allow-methods: GET\r\naccess-control-allow-headers: authorization\r\n\r\n",
                "status 403",
            ),
            (
                "HTTP/2 200\r\naccess-control-allow-methods: GET\r\naccess-control-allow-headers: \
              authorization\r\n\r\n",
                "no Access-Control-Allow-Origin",
            ),
            (
                "HTTP/2 200\r\naccess-control-allow-origin: https://example.com\r\n\
              access-control-allow-methods: GET\r\naccess-control-allow-headers: authorization\r\n\r\n",
                "not the origin sent",
            ),
            (
                "HTTP/2 200\r\naccess-control-allow-origin: https://canary.invalid\r\n\
              access-control-allow-methods: POST\r\naccess-control-allow-headers: authorization\r\n\r\n",
                "does not hold GET",
            ),
            (
                "HTTP/2 200\r\naccess-control-allow-origin: https://canary.invalid\r\n\
              access-control-allow-methods: GET\r\naccess-control-allow-headers: \
              authorizationx\r\n\r\n",
                "does not hold authorization",
            ),
        ];
        for (text, expected) in faults {
            let missing = judge(&probe("GET", &["authorization"]), &answer(text));
            assert_eq!(missing.len(), 1, "{text}: {missing:?}");
            assert!(missing[0].contains(expected), "{missing:?}");
        }
    }

    #[test]
    fn the_header_text_is_read_as_curl_writes_it() {
        covers!("QA-053");
        // A proxy's answer to CONNECT, then an interim answer, then the answer itself.
        let text = "HTTP/1.1 200 Connection established\r\n\r\nHTTP/1.1 100 Continue\r\n\r\n\
                    HTTP/2 204 \r\nVary: Origin\r\nvary: Referer\r\nAccess-Control-Allow-Origin: \
                    https://canary.invalid\r\n\r\n";
        let parsed = parse_headers(text).unwrap();
        assert_eq!(parsed.status, 204);
        assert_eq!(
            parsed.headers,
            [
                (String::from("vary"), String::from("Origin,Referer")),
                (
                    String::from("access-control-allow-origin"),
                    String::from("https://canary.invalid")
                ),
            ]
        );
        assert_eq!(parse_headers(""), None);
        assert_eq!(parse_headers("garbage\r\n\r\n"), None);
    }

    #[test]
    fn a_probe_not_reached_is_retried_once_and_named_apart() {
        covers!("QA-053");
        let probes = [
            probe("GET", &["authorization"]),
            probe("POST", &["authorization"]),
        ];
        let good = "HTTP/2 200\r\naccess-control-allow-origin: https://canary.invalid\r\n\
                    access-control-allow-methods: GET,POST\r\naccess-control-allow-headers: \
                    authorization\r\n\r\n";
        // Reached at the second try: passes, after one wait.
        let mut calls = 0_u32;
        let mut waits = 0_u32;
        let outcome = run_probes(
            &probes[..1],
            &mut |_| {
                calls = calls.saturating_add(1);
                if calls == 1 {
                    Sent::Unreached(String::from("timeout"))
                } else {
                    Sent::Answered(good.to_owned())
                }
            },
            &mut || waits = waits.saturating_add(1),
        );
        assert_eq!((outcome.code, calls, waits), (0, 2, 1), "{outcome:?}");
        assert!(outcome.failures.is_empty());
        // Never reached: fails, named "not reached", and a second probe that lacks a header is
        // named apart.
        let mut sends = 0_u32;
        let outcome = run_probes(
            &probes,
            &mut |p| {
                sends = sends.saturating_add(1);
                if p.method == "GET" {
                    Sent::Unreached(String::from("Could not resolve host"))
                } else {
                    Sent::Answered(good.replace("authorization", "range"))
                }
            },
            &mut || {},
        );
        assert_eq!(outcome.code, 1);
        assert_eq!(sends, 3, "one retry for the unreached probe only");
        assert_eq!(outcome.failures.len(), 2);
        assert!(outcome.failures[0].0.contains("not reached"), "{outcome:?}");
        assert!(outcome.failures[0].0.contains("firestore.googleapis.com"));
        assert!(outcome.failures[0].0.contains("KC-014"));
        assert!(
            outcome.failures[1].0.contains("without the headers"),
            "{outcome:?}"
        );
        assert!(
            outcome.failures[1]
                .1
                .contains("does not hold authorization")
        );
        assert!(
            outcome
                .lines
                .last()
                .unwrap()
                .contains("2 probes, 0 passed, 1 answered without the headers, 1 not reached")
        );
        // No curl: exit code 2, and nothing more is sent.
        let mut tried = 0_u32;
        let outcome = run_probes(
            &probes,
            &mut |_| {
                tried = tried.saturating_add(1);
                Sent::NotRunnable(String::from("not found"))
            },
            &mut || {},
        );
        assert_eq!((outcome.code, tried), (2, 1));
    }
}
