//! The proof of QA-058: the pinned emulators start, each answers one real request sent through
//! the app's own HTTP adapter, their data resets, and stopping leaves no process and no open port.
//!
//! "Nothing is left" is checked here independently of the harness's own bookkeeping, by code
//! written in this file: every port the suite configured, and every port its processes were seen
//! listening on (the Firestore emulator opens two more than it is given), refuses connections,
//! and a fresh listing of the machine's processes shows none whose command line names the suite's
//! unique directory or project ID. The listing is first shown to find the suite's processes while
//! it runs, so that an empty listing cannot pass by finding nothing at all.
//!
//! Needs Java 21 and the pinned Firebase CLI, so it is ignored in the ordinary test run; see
//! `firecraft_testkit::emulators` for the command that runs it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    reason = "test code; a failed assumption fails the test"
)]

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// Discovery and the connection test of `firecraft-clients` against the suite
// (`emulators/discovery.rs`).
#[path = "emulators/discovery.rs"]
mod discovery;

// The Firestore emulator experiments E1 to E19 of `docs/research/firestore-emulator-experiments.md`
// (`emulators/firestore_facts.rs`).
#[path = "emulators/firestore_facts.rs"]
mod firestore_facts;

// The Firestore client of `firecraft-clients` against the suite (`emulators/firestore_client.rs`).
#[path = "emulators/firestore_client.rs"]
mod firestore_client;

// The query calls of `firecraft-clients` against the suite, and the local filter and sort of the
// query model compared with the emulator (`emulators/firestore_queries.rs`).
#[path = "emulators/firestore_queries.rs"]
mod firestore_queries;

// The engine's Firestore read commands and its meter against the suite
// (`emulators/firestore_engine.rs`).
#[path = "emulators/firestore_engine.rs"]
mod firestore_engine;
#[path = "emulators/firestore_engine_queries.rs"]
mod firestore_engine_queries;

// The acceptance scenarios of the Firestore specification, played in the desktop interface over
// the engine and the suite (`emulators/scenarios.rs`).
#[path = "emulators/scenarios.rs"]
mod scenarios;

use firecraft_platform_native::NativeHttpClient;
use firecraft_ports::{
    Destination, DestinationClass, EgressPolicy, HttpClient, HttpRequest, Method, Url,
};
use firecraft_testkit::emulators::{ADMIN_TOKEN, EmulatorSuite, Service, drop_errors};
use serde_json::{Value, json};

/// A process of the machine, as this file lists it.
#[derive(Clone, Debug)]
struct Listed {
    pid: u32,
    parent: u32,
    /// The start time as the listing shows it: with the ID it identifies the process.
    started: String,
    /// The executable's name, lower-cased, without `.exe`.
    name: String,
    command_line: String,
}

impl Listed {
    fn same_process(&self, other: &Self) -> bool {
        self.pid == other.pid && self.started == other.started
    }

    /// Whether `self` can be a child of `parent`. Windows does not re-parent orphans, so a parent
    /// ID may name an earlier process with the same ID: a child cannot have started before its
    /// parent. macOS and Linux re-parent orphans, so the parent ID is always current there.
    fn child_of(&self, parent: &Self) -> bool {
        if self.parent != parent.pid || self.pid == parent.pid {
            return false;
        }
        if cfg!(windows) {
            let (Ok(child), Ok(parent)) =
                (self.started.parse::<u64>(), parent.started.parse::<u64>())
            else {
                return false;
            };
            child != 0 && child >= parent
        } else {
            true
        }
    }
}

/// Every process of the machine, from a fresh listing made without the harness's code:
/// PowerShell's `Win32_Process` on Windows, `/proc` on Linux, `ps` on macOS.
#[expect(
    clippy::disallowed_methods,
    reason = "the test lists the machine's processes with the system's own tools, without the \
              harness's code"
)]
fn all_processes() -> Vec<Listed> {
    if cfg!(windows) {
        let output = Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-CimInstance Win32_Process | ForEach-Object { $t = 0; \
                 if ($_.CreationDate) { $t = $_.CreationDate.ToFileTimeUtc() }; \
                 '{0}{5}{1}{5}{2}{5}{3}{5}{4}' -f $_.ProcessId, $_.ParentProcessId, $t, $_.Name, \
                 $_.CommandLine, [char]9 }",
            ])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let mut fields = line.splitn(5, '\t');
                Some(Listed {
                    pid: fields.next()?.trim().parse().ok()?,
                    parent: fields.next()?.parse().ok()?,
                    started: fields.next()?.to_owned(),
                    name: fields.next()?.to_ascii_lowercase().replace(".exe", ""),
                    command_line: fields.next().unwrap_or_default().to_owned(),
                })
            })
            .collect()
    } else if cfg!(target_os = "linux") {
        std::fs::read_dir("/proc")
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let pid = entry.file_name().to_str()?.parse().ok()?;
                // `pid (comm) state ppid ...`, field 22 the start time in ticks since boot.
                let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
                let after = &stat[stat.rfind(')')? + 1..];
                let fields: Vec<&str> = after.split_whitespace().collect();
                let raw = std::fs::read(entry.path().join("cmdline")).ok()?;
                let args: Vec<String> = raw
                    .split(|byte| *byte == 0)
                    .filter(|arg| !arg.is_empty())
                    .map(|arg| String::from_utf8_lossy(arg).into_owned())
                    .collect();
                Some(Listed {
                    pid,
                    parent: fields.get(1)?.parse().ok()?,
                    started: (*fields.get(19)?).to_owned(),
                    name: args.first()?.rsplit('/').next()?.to_owned(),
                    command_line: args.join(" "),
                })
            })
            .collect()
    } else {
        let output = Command::new("ps")
            .args(["-A", "-ww", "-o", "pid=,ppid=,lstart=,args="])
            .env("TZ", "UTC")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                let args = fields.get(7..)?.join(" ");
                Some(Listed {
                    pid: fields.first()?.parse().ok()?,
                    parent: fields.get(1)?.parse().ok()?,
                    started: fields.get(2..7)?.join(" "),
                    name: fields.get(7)?.rsplit('/').next()?.to_owned(),
                    command_line: args,
                })
            })
            .collect()
    }
}

/// The processes whose command line contains one of `markers`, in `all`.
fn naming(all: &[Listed], markers: &[String]) -> Vec<Listed> {
    let me = std::process::id();
    all.iter()
        .filter(|process| process.pid != me)
        .filter(|process| {
            markers
                .iter()
                .any(|marker| process.command_line.contains(marker.as_str()))
        })
        .cloned()
        .collect()
}

/// The suite's processes: those whose command line names one of `markers` (the CLI and the
/// Firestore emulator do), and every process descended from one of them (the Database and
/// Storage rules emulators, whose command lines name neither).
fn suite_processes(markers: &[String]) -> Vec<Listed> {
    let all = all_processes();
    let mut found = naming(&all, markers);
    let mut index = 0;
    while let Some(parent) = found.get(index).cloned() {
        for process in &all {
            if process.child_of(&parent) && !found.iter().any(|known| known.same_process(process)) {
                found.push(process.clone());
            }
        }
        index += 1;
    }
    found
}

/// The TCP ports on which any of `pids` listens, from the operating system's own listing:
/// `Get-NetTCPConnection` on Windows, `ss` on Linux, `lsof` on macOS.
#[expect(
    clippy::disallowed_methods,
    reason = "the test lists the ports the suite's processes listen on with the system's own tools"
)]
fn listening_ports(pids: &[u32]) -> BTreeSet<u16> {
    if pids.is_empty() {
        return BTreeSet::new();
    }
    let list = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let output = if cfg!(windows) {
        Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "Get-NetTCPConnection -State Listen | Where-Object {{ @({list}) -contains \
                     $_.OwningProcess }} | ForEach-Object {{ $_.LocalPort }}"
                ),
            ])
            .stdin(Stdio::null())
            .output()
            .unwrap()
    } else if cfg!(target_os = "linux") {
        Command::new("ss")
            .args(["-H", "-l", "-t", "-n", "-p"])
            .stdin(Stdio::null())
            .output()
            .unwrap()
    } else {
        Command::new("lsof")
            .args(["-nP", "-a", "-iTCP", "-sTCP:LISTEN", "-p", &list, "-F", "n"])
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let port_of = |address: &str| -> Option<u16> { address.rsplit(':').next()?.parse().ok() };
    if cfg!(windows) {
        assert!(output.status.success(), "{output:?}");
        text.lines()
            .filter_map(|line| line.trim().parse().ok())
            .collect()
    } else if cfg!(target_os = "linux") {
        assert!(output.status.success(), "{output:?}");
        // `LISTEN 0 50 127.0.0.1:8080 0.0.0.0:* users:(("java",pid=123,fd=45))`
        text.lines()
            .filter(|line| pids.iter().any(|pid| line.contains(&format!("pid={pid},"))))
            .filter_map(|line| port_of(line.split_whitespace().nth(3)?))
            .collect()
    } else {
        // `lsof` exits with 1 when nothing matches, which is a valid answer here.
        text.lines()
            .filter_map(|line| line.strip_prefix('n'))
            .filter_map(port_of)
            .collect()
    }
}

/// Whether something accepts a connection on `127.0.0.1:port`.
fn accepts(port: u16) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    #[expect(
        clippy::disallowed_methods,
        reason = "a bare connection attempt to a loopback port of the suite, to show whether \
                  something listens there"
    )]
    let connected = TcpStream::connect_timeout(&address, Duration::from_secs(2));
    connected.is_ok()
}

/// What a running suite looks like from outside the harness.
struct Seen {
    markers: Vec<String>,
    processes: Vec<Listed>,
    ports: BTreeSet<u16>,
}

/// Lists the suite's processes and ports while it runs, and checks that the listing finds them.
fn observe(suite: &EmulatorSuite) -> Seen {
    let markers = vec![
        suite.project_id().to_owned(),
        suite.directory().to_string_lossy().into_owned(),
    ];
    let processes = suite_processes(&markers);
    let names: Vec<&str> = processes.iter().map(|p| p.name.as_str()).collect();
    assert!(
        names.iter().filter(|name| **name == "java").count() >= 3,
        "expected the Firestore, Database and Storage rules JVMs among {processes:#?}"
    );
    let pids: Vec<u32> = processes.iter().map(|p| p.pid).collect();
    let mut ports = listening_ports(&pids);
    let configured = suite.configured_ports();
    for port in configured {
        assert!(
            accepts(port),
            "configured port {port} does not accept connections"
        );
    }
    // The CLI's own ports are configured; the Firestore JVM opens more.
    ports.extend(configured);
    eprintln!(
        "the suite runs as {} processes ({}) listening on ports {ports:?}",
        processes.len(),
        names.join(", "),
    );
    Seen {
        markers,
        processes,
        ports,
    }
}

/// Checks, without the harness, that nothing of the suite is left: no process names the suite,
/// none of the processes seen while it ran still exists, and no port it used accepts
/// connections.
fn assert_nothing_left(seen: &Seen) {
    // Windows reports a terminated process for a moment after the job is empty.
    let started = Instant::now();
    let left = loop {
        let all = all_processes();
        let mut left = naming(&all, &seen.markers);
        left.extend(
            all.iter()
                .filter(|process| seen.processes.iter().any(|p| p.same_process(process)))
                .cloned(),
        );
        if left.is_empty() || started.elapsed() > Duration::from_secs(5) {
            break left;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    assert!(
        left.is_empty(),
        "left running: {left:#?} (of {:#?})",
        seen.processes
    );
    let open: Vec<u16> = seen
        .ports
        .iter()
        .copied()
        .filter(|port| accepts(*port))
        .collect();
    assert!(open.is_empty(), "still accepting connections: {open:?}");
}

/// Java takes `user.home` from the operating system, not from `HOME` or `USERPROFILE`, so the
/// harness sets it with `JAVA_TOOL_OPTIONS`. Shown twice: Java run in the
/// environment the CLI gets reports the suite's home, and every Java emulator the CLI started
/// logged that it took the option (the Firestore and Database emulators into their logs, the
/// Storage rules runtime into the CLI's output).
fn assert_java_home_is_the_suites(suite: &EmulatorSuite) {
    let home = suite.directory().join("home");
    let output = suite
        .command("java")
        .args(["-XshowSettings:properties", "-version"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let settings = String::from_utf8_lossy(&output.stderr);
    let user_home = settings
        .lines()
        .find_map(|line| line.trim().strip_prefix("user.home = "))
        .unwrap_or_else(|| panic!("no user.home in {settings}"));
    assert_eq!(Path::new(user_home), home, "{settings}");
    let notice = format!(
        "Picked up JAVA_TOOL_OPTIONS: -Duser.home=\"{}\"",
        home.display()
    );
    for log in [
        "firestore-debug.log",
        "database-debug.log",
        "cli-output.log",
    ] {
        let text = std::fs::read_to_string(suite.directory().join(log)).unwrap_or_default();
        assert!(
            text.contains(&notice),
            "{log} does not show `{notice}`:\n{text}"
        );
    }
}

/// Sends one request through the desktop adapter and returns the status and body. Every URL is
/// first checked to be loopback: the policy also admits the Google hosts, and this test must
/// reach nothing but the emulators.
async fn send(
    client: &NativeHttpClient,
    method: Method,
    url: &str,
    content_type: &str,
    body: Vec<u8>,
) -> (u16, Vec<u8>) {
    let (url, destination): (Url, Destination) = EgressPolicy::fixed().parse(url).unwrap();
    assert_eq!(destination, Destination::Loopback, "{url}");
    let request = HttpRequest::new(DestinationClass::Emulator, method, url)
        .unwrap()
        .with_header("authorization", format!("Bearer {ADMIN_TOKEN}"))
        .unwrap()
        .with_header("content-type", content_type)
        .unwrap()
        .with_body(body);
    let described = format!("{method:?} {}", url_text_of(&request));
    let mut response = client
        .send(request)
        .await
        .unwrap_or_else(|error| panic!("{described}: {error:?}"));
    let mut bytes = Vec::new();
    while let Some(chunk) = response.body.next_chunk().await.unwrap() {
        bytes.extend_from_slice(&chunk);
    }
    (response.status, bytes)
}

async fn send_json(
    client: &NativeHttpClient,
    method: Method,
    url: &str,
    body: &Value,
) -> (u16, Value) {
    let payload = if body.is_null() {
        Vec::new()
    } else {
        serde_json::to_vec(body).unwrap()
    };
    let (status, bytes) = send(client, method, url, "application/json", payload).await;
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

/// The URL without its query, for a failure message.
fn url_text_of(request: &HttpRequest) -> String {
    let mut url = request.url().clone();
    url.set_query(None);
    url.to_string()
}

/// A name nobody else uses, for synthetic data (QA-071).
fn generated(prefix: &str, suite: &EmulatorSuite) -> String {
    format!(
        "{prefix}-{}",
        suite.project_id().trim_start_matches("demo-")
    )
}

#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn the_pinned_emulators_start_answer_reset_and_stop() {
    firecraft_testkit::covers!(C: "QA-058", "QA-050");
    let started = Instant::now();
    let suite = EmulatorSuite::start().unwrap();
    eprintln!("the suite was ready after {:?}", started.elapsed());
    assert_java_home_is_the_suites(&suite);
    let client = NativeHttpClient::new(EgressPolicy::fixed()).unwrap();
    let project = suite.project_id().to_owned();

    // Firestore: create a document, read it back (KC-020).
    let firestore = suite.endpoint(Service::Firestore).origin();
    let documents = format!("{firestore}/v1/projects/{project}/databases/(default)/documents");
    let name = generated("name", &suite);
    let (status, _) = send_json(
        &client,
        Method::Post,
        &format!("{documents}/things?documentId=first"),
        &json!({ "fields": { "name": { "stringValue": name } } }),
    )
    .await;
    assert_eq!(status, 200);
    let document_url = format!("{documents}/things/first");
    let (status, document) = send_json(&client, Method::Get, &document_url, &Value::Null).await;
    assert_eq!(status, 200, "{document}");
    assert_eq!(document["fields"]["name"]["stringValue"], name.as_str());

    // Authentication: create an account and look it up (KC-057), as an administrator.
    let auth = suite.endpoint(Service::Auth).origin();
    let accounts = format!("{auth}/identitytoolkit.googleapis.com/v1/projects/{project}/accounts");
    let email = format!("{}@example.com", generated("user", &suite));
    let (status, created) = send_json(
        &client,
        Method::Post,
        &accounts,
        &json!({ "email": email, "password": generated("password", &suite) }),
    )
    .await;
    assert_eq!(status, 200, "{created}");
    let uid = created["localId"].as_str().unwrap().to_owned();
    let lookup = format!("{accounts}:lookup");
    let (status, found) =
        send_json(&client, Method::Post, &lookup, &json!({ "localId": [uid] })).await;
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["users"][0]["email"], email.as_str());

    // Realtime Database: write a value and read it back, selecting the instance with `ns`
    // (KC-066).
    let database = suite.endpoint(Service::Database).origin();
    let value_url = format!(
        "{database}/things/first.json?ns={}",
        suite.database_namespace()
    );
    let (status, _) = send_json(&client, Method::Put, &value_url, &json!({ "name": name })).await;
    assert_eq!(status, 200);
    let (status, value) = send_json(&client, Method::Get, &value_url, &Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(value, json!({ "name": name }));

    // Cloud Storage: upload a small object and download it again (KC-073).
    let storage = suite.endpoint(Service::Storage).origin();
    let bucket = suite.storage_bucket();
    let content = format!("generated content for {name}").into_bytes();
    let (status, uploaded) = send(
        &client,
        Method::Post,
        &format!(
            "{storage}/upload/storage/v1/b/{bucket}/o?uploadType=media&name=things%2Ffirst.txt"
        ),
        "text/plain",
        content.clone(),
    )
    .await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&uploaded));
    let object_url = format!("{storage}/storage/v1/b/{bucket}/o/things%2Ffirst.txt?alt=media");
    let (status, downloaded) =
        send(&client, Method::Get, &object_url, "text/plain", Vec::new()).await;
    assert_eq!(status, 200);
    assert_eq!(downloaded, content);

    // Reset, and every value is gone.
    suite.reset_all().unwrap();
    let (status, _) = send_json(&client, Method::Get, &document_url, &Value::Null).await;
    assert_eq!(status, 404);
    let (status, found) =
        send_json(&client, Method::Post, &lookup, &json!({ "localId": [uid] })).await;
    assert_eq!(status, 200);
    assert!(found.get("users").is_none(), "{found}");
    let (status, value) = send_json(&client, Method::Get, &value_url, &Value::Null).await;
    assert_eq!((status, value), (200, Value::Null));
    let (status, _) = send(&client, Method::Get, &object_url, "text/plain", Vec::new()).await;
    assert_eq!(status, 404);

    // Stop: no process of the suite is left, and no port it used is open.
    let seen = observe(&suite);
    let directory = suite.directory().to_path_buf();
    let stopping = Instant::now();
    suite.stop().unwrap();
    eprintln!("stopped in {:?}", stopping.elapsed());
    assert_nothing_left(&seen);
    assert!(!directory.exists(), "the suite's directory is left behind");
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn a_test_that_panics_leaves_no_process_no_port_and_no_directory() {
    firecraft_testkit::covers!(C: "QA-055");
    let observed = std::sync::Mutex::new(None);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let suite = EmulatorSuite::start().unwrap();
        let seen = observe(&suite);
        *observed.lock().unwrap() = Some((seen, suite.directory().to_path_buf()));
        panic!("a deliberate failure while the suite runs");
    }));
    assert!(outcome.is_err());
    let (seen, directory) = observed.into_inner().unwrap().unwrap();
    assert_nothing_left(&seen);
    assert!(!directory.exists(), "the suite's directory is left behind");
    // The drop's own stop reported no failure: a drop can only print its errors, and the job's
    // kill-on-close would hide a failed stop from the checks above on Windows.
    let errors = drop_errors();
    assert!(errors.is_empty(), "the drop failed: {errors:?}");
}

/// One answer of an emulator, read from a bare connection so that every header is seen as it was
/// sent: the header names in lower case, the body as text.
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Sends `head`, a whole request, to a loopback port of the suite and reads the answer.
fn ask(port: u16, head: &str) -> Answer {
    use std::io::{Read as _, Write as _};
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    #[expect(
        clippy::disallowed_methods,
        reason = "a bare request to a loopback port of the suite: the test must see the answer's \
                  headers exactly as the emulator sent them"
    )]
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream.write_all(head.as_bytes()).unwrap();
    // An emulator may keep the connection open whatever the request asks, so the answer ends
    // where its `content-length` says, and otherwise where the emulator closes or stops sending.
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let complete = std::str::from_utf8(&bytes).ok().is_some_and(|text| {
            text.split_once("\r\n\r\n").is_some_and(|(top, body)| {
                top.to_ascii_lowercase()
                    .split("\r\n")
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|length| length.trim().parse::<usize>().ok())
                    .is_some_and(|length| body.len() >= length)
            })
        });
        if complete {
            break;
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => bytes.extend(buffer.iter().take(read)),
            Err(error) => {
                assert!(!bytes.is_empty(), "port {port} sent nothing: {error}");
                break;
            }
        }
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (top, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
    let mut lines = top.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status line in the answer of port {port}: {text:?}"));
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    Answer {
        status,
        headers,
        body: body.to_owned(),
    }
}

/// The origin of a page on another site, as a browser would send it (a reserved name).
const PAGE: &str = "https://app.example";

fn get(port: u16, path: &str) -> Answer {
    ask(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
    )
}

/// The preflight a browser sends before a page on HTTPS reads from loopback with a token, with
/// or without the request for the private network.
fn preflight(port: u16, path: &str, private_network: bool) -> Answer {
    let private = if private_network {
        "Access-Control-Request-Private-Network: true\r\n"
    } else {
        ""
    };
    ask(
        port,
        &format!(
            "OPTIONS {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
             Origin: {PAGE}\r\nAccess-Control-Request-Method: GET\r\n\
             Access-Control-Request-Headers: authorization\r\n{private}\r\n"
        ),
    )
}

/// What each emulator of the pinned CLI answers to a request that changes nothing, and what it
/// sends to a page of another origin. Discovery recognises an emulator by these answers
/// (CON-119), and the web app can reach an emulator only as these headers allow (CON-030), so
/// the knowledge register records them (KC-022, KC-177, KC-310 to KC-312, KC-318, KC-320) and
/// this test fails when a new CLI changes one.
#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn each_emulator_is_recognised_by_an_answer_that_changes_nothing() {
    firecraft_testkit::covers!(C: "QA-050");
    let suite = EmulatorSuite::start().unwrap();
    let project = suite.project_id().to_owned();

    // Firestore: three bytes at the root, and a preflight that grants the private network.
    let firestore = suite.endpoint(Service::Firestore).port();
    let root = get(firestore, "/");
    assert_eq!(
        (root.status, root.body.trim()),
        (200, "Ok"),
        "{:?}",
        root.body
    );
    let documents = format!("/v1/projects/{project}/databases/(default)/documents");
    let asked = preflight(firestore, &documents, true);
    assert_eq!(asked.status, 200);
    assert_eq!(asked.header("access-control-allow-origin"), Some(PAGE));
    assert_eq!(
        asked.header("access-control-allow-credentials"),
        Some("true")
    );
    assert_eq!(
        asked.header("access-control-allow-headers"),
        Some("authorization")
    );
    assert_eq!(
        asked.header("access-control-allow-private-network"),
        Some("true")
    );
    let plain = preflight(firestore, &documents, false);
    assert_eq!(plain.header("access-control-allow-private-network"), None);

    // Authentication: a document that names the emulator.
    let auth = suite.endpoint(Service::Auth).port();
    let root = get(auth, "/");
    let named: Value = serde_json::from_str(&root.body).unwrap();
    assert_eq!(root.status, 200);
    assert_eq!(named["authEmulator"]["ready"], true, "{named}");
    let asked = preflight(auth, "/", true);
    assert_eq!(asked.status, 204);
    assert_eq!(asked.header("access-control-allow-origin"), Some(PAGE));
    assert_eq!(
        asked.header("access-control-allow-private-network"),
        Some("true")
    );
    assert_eq!(asked.header("access-control-allow-credentials"), None);

    // Realtime Database: a refusal at the root that only this emulator words so, and a preflight
    // that does not grant the private network.
    let database = suite.endpoint(Service::Database).port();
    let root = get(database, "/");
    assert_eq!(root.status, 400);
    assert_eq!(
        root.body.trim(),
        "Append .json to your URL to use the REST API."
    );
    assert_eq!(root.header("access-control-allow-origin"), Some("*"));
    let data = format!("/.json?ns={}", suite.database_namespace());
    let asked = preflight(database, &data, true);
    assert_eq!(asked.status, 200);
    assert_eq!(asked.header("access-control-allow-origin"), Some(PAGE));
    assert_eq!(
        asked.header("access-control-allow-headers"),
        Some("authorization")
    );
    assert_eq!(asked.header("access-control-allow-private-network"), None);
    // The namespace of the suite has the closed rules the harness wrote: no token, no data.
    assert_eq!(get(database, &data).status, 401);
    // A namespace nobody configured starts with open rules: it is read without a token (KC-320).
    let other = format!("/.json?ns={}", generated("other", &suite));
    let unconfigured = get(database, &other);
    assert_eq!(
        (unconfigured.status, unconfigured.body.trim()),
        (200, "null")
    );
    let rules = ask(
        database,
        &format!(
            "GET /.settings/rules.json?ns={} HTTP/1.1\r\nHost: 127.0.0.1:{database}\r\n\
             Connection: close\r\nAuthorization: Bearer {ADMIN_TOKEN}\r\n\r\n",
            generated("other", &suite)
        ),
    );
    let rules: Value = serde_json::from_str(&rules.body).unwrap();
    assert_eq!(rules, json!({ "rules": { ".read": true, ".write": true } }));

    // Storage: a document that names the emulator, and nothing at the root.
    let storage = suite.endpoint(Service::Storage).port();
    let named = get(storage, "/v0");
    assert_eq!(
        (named.status, named.body.trim()),
        (200, r#"{"emulator":"storage"}"#)
    );
    assert_eq!(get(storage, "/").status, 501);
    let asked = preflight(storage, "/v0", true);
    assert_eq!(asked.status, 204);
    assert_eq!(asked.header("access-control-allow-origin"), Some(PAGE));
    assert_eq!(
        asked.header("access-control-allow-private-network"),
        Some("true")
    );

    // The hub: its locator at the root, without a project, and a preflight that ends before the
    // header for the private network is set (KC-022).
    let hub = suite.hub().port();
    let root = get(hub, "/");
    let locator: Value = serde_json::from_str(&root.body).unwrap();
    assert_eq!(root.status, 200);
    assert!(locator["origins"].is_array(), "{locator}");
    assert!(locator["pid"].is_u64(), "{locator}");
    assert!(!root.body.contains(&project), "{locator}");
    let asked = preflight(hub, "/emulators", true);
    assert_eq!(asked.status, 204);
    assert_eq!(asked.header("access-control-allow-origin"), Some(PAGE));
    assert_eq!(asked.header("access-control-allow-private-network"), None);

    suite.stop().unwrap();
}
