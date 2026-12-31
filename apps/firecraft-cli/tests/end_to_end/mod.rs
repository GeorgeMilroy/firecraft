//! What the end-to-end tests of the scenarios, the store and the safety policy share: a machine
//! of the test's own, the stand-ins for Google's endpoints, the built CLI run on them, and keys
//! and searches for secrets.
//!
//! A machine is one temporary folder with three folders in it: `data`, which the test build
//! takes as its store directory (`FIRECRAFT_TEST_DATA_DIR`); `home`, at which every variable that
//! names a user folder points (home, application data, configuration, cache and the temporary
//! folder), so that nothing of this computer's user is read or written; and `params`, where the
//! parameters of each run are written, outside the store directory, so that a search of the
//! store directory finds only what the CLI wrote there.
//!
//! When a machine is dropped at the end of a test that has not failed otherwise, it reads the
//! egress record of every run and fails the test if any request went to a host outside the allow
//! list or carried a header or query parameter whose name is not on the lists of SEC-090
//! ([`check_egress`]): every test that runs the CLI on a machine gets the check of QA-046 and
//! SEC-090 without asking for it.

#![allow(
    dead_code,
    reason = "each test binary uses the part of the kit it needs"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use base64::Engine as _;
use firecraft_platform_native::store_setup::TEST_DATA_VARIABLE;
use firecraft_platform_native::test_browser::SIGN_IN_VARIABLE;
use firecraft_platform_native::test_clock::WAIT_LIMIT_VARIABLE;
use firecraft_ports::EgressPolicy;
use firecraft_ports::routing::{ROUTING_VARIABLE, RoutingTable, TestRouting};
use firecraft_testkit::standins::apis::GoogleApis;
use firecraft_testkit::standins::oauth::OAuth;
use firecraft_testkit::standins::{
    EgressEntry, assert_only_allowed_hosts, assert_only_allowed_names, read_record,
};
use firecraft_testkit::{TempDir, profiles};
use rcgen::{KeyPair, PKCS_RSA_SHA256};
use serde_json::{Value, json};

/// The variables that name a user's folders, each pointed at the machine's `home`.
const USER_FOLDERS: &[&str] = &[
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "TEMP",
    "TMP",
    "TMPDIR",
];

/// A machine of the test's own (see the module documentation).
pub struct Machine {
    root: TempDir,
    /// Variables set for every run, after the machine's own.
    extra: BTreeMap<String, String>,
    /// The routing of every request, as JSON; none sends every request where it names.
    routing: Option<String>,
    /// The `PATH` of every run; none keeps an empty one, so that no program of this computer is
    /// found.
    path: Option<PathBuf>,
    /// The folder every run starts in; none keeps the test's own.
    folder: Option<PathBuf>,
}

impl Machine {
    pub fn new(name: &str) -> Self {
        let root = TempDir::new_in(Path::new(env!("CARGO_TARGET_TMPDIR")), name).unwrap();
        for folder in ["data", "home", "params"] {
            std::fs::create_dir_all(root.path().join(folder)).unwrap();
        }
        Self {
            root,
            extra: BTreeMap::new(),
            routing: None,
            path: None,
            folder: None,
        }
    }

    /// The store directory of the test build.
    pub fn data(&self) -> PathBuf {
        self.root.path().join("data")
    }

    /// The folder every user-folder variable names.
    pub fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    /// The whole machine.
    pub fn root(&self) -> &Path {
        self.root.path()
    }

    /// Sends every request to the stand-ins of `routing`, and has each run append what it sent
    /// to the machine's egress record ([`Machine::egress`]).
    pub fn route(&mut self, routing: &RoutingTable) {
        self.routing = Some(
            TestRouting {
                routes: routing.clone(),
                record_path: Some(self.record_path().to_string_lossy().into_owned()),
            }
            .to_json(),
        );
    }

    /// The egress record file every run appends to.
    pub fn record_path(&self) -> PathBuf {
        self.root.path().join("egress.jsonl")
    }

    /// What every run sent, by host and names, from the egress record of the test build.
    pub fn egress(&self) -> Vec<EgressEntry> {
        read_record(&self.record_path()).unwrap()
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.extra.insert(name.to_owned(), value.to_owned());
    }

    pub fn search_path(&mut self, path: &Path) {
        self.path = Some(path.to_path_buf());
    }

    pub fn start_in(&mut self, folder: &Path) {
        self.folder = Some(folder.to_path_buf());
    }

    /// Runs the CLI with `args`.
    pub fn cli(&self, args: &[&str]) -> Output {
        self.prepare(args).output().expect("the CLI runs")
    }

    /// Starts the CLI with `args`, its output captured, and returns at once.
    pub fn command(&self, args: &[&str]) -> std::process::Child {
        Self::start(&mut self.prepare(args))
    }

    /// The same for a run that the test kills.
    pub fn command_to_kill(&self, args: &[&str]) -> std::process::Child {
        Self::start(profiles::leaves_none(&mut self.prepare(args)))
    }

    fn start(command: &mut Command) -> std::process::Child {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the CLI starts")
    }

    fn prepare(&self, args: &[&str]) -> Command {
        #[expect(
            clippy::disallowed_methods,
            reason = "the test starts the CLI it tests"
        )]
        let mut command = Command::new(env!("CARGO_BIN_EXE_firecraft-cli"));
        command.args(args).env(TEST_DATA_VARIABLE, self.data());
        for name in USER_FOLDERS {
            command.env(name, self.home());
        }
        match &self.routing {
            Some(routing) => command.env(ROUTING_VARIABLE, routing),
            None => command.env_remove(ROUTING_VARIABLE),
        };
        command.env("PATH", self.path.clone().unwrap_or_default());
        command
            .env_remove("GOOGLE_APPLICATION_CREDENTIALS")
            .env_remove("CLOUDSDK_CONFIG")
            .env_remove("FIRECRAFT_CLI_CRASH_TEST")
            .env_remove(SIGN_IN_VARIABLE)
            .env_remove(WAIT_LIMIT_VARIABLE);
        for name in [
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
            "ALL_PROXY",
            "all_proxy",
            "NO_PROXY",
            "no_proxy",
        ] {
            command.env_remove(name);
        }
        for (name, value) in &self.extra {
            command.env(name, value);
        }
        if let Some(folder) = &self.folder {
            command.current_dir(folder);
        }
        command
    }

    /// Runs `id` with `params` read from a file outside the store directory, and `--confirm`
    /// when given.
    pub fn run(&self, id: &str, params: &Value, confirm: Option<&str>) -> Output {
        let file = self.root.path().join("params").join(format!("{id}.json"));
        std::fs::write(&file, params.to_string()).unwrap();
        let path = file.to_string_lossy().into_owned();
        let mut args = vec!["run", id, "--params-file", &path];
        if let Some(confirm) = confirm {
            args.extend(["--confirm", confirm]);
        }
        let output = self.cli(&args);
        std::fs::remove_file(&file).unwrap();
        output
    }

    /// Runs `id` and returns its result; fails the test unless it succeeded.
    pub fn ok(&self, id: &str, params: &Value) -> Value {
        ok(&self.run(id, params, None))
    }

    /// Runs `id` with `--confirm` and returns its result.
    pub fn confirmed(&self, id: &str, params: &Value, confirm: &str) -> Value {
        ok(&self.run(id, params, Some(confirm)))
    }

    /// Runs `id` and returns its error; fails the test unless it failed.
    pub fn fails(&self, id: &str, params: &Value) -> Value {
        failed(&self.run(id, params, None))
    }

    /// The saved connections, as `connections.list` gives them.
    pub fn connections(&self) -> Vec<Value> {
        self.ok("connections.list", &json!({}))["connections"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// How many records the family `family` holds, as `data.summary` counts them.
    pub fn records(&self, family: &str) -> u64 {
        let summary = self.ok("data.summary", &json!({}));
        summary["families"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["family"] == family)
            .unwrap_or_else(|| panic!("no family {family} in {summary}"))["records"]
            .as_u64()
            .unwrap()
    }
}

/// The check of QA-046 and SEC-090 at the end of every test: no request of the CLI runs on the
/// machine went to a host outside the allow list, and none carried a name that is not listed.
/// Skipped when the test is failing already, so that its own message is the one shown.
impl Drop for Machine {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let entries = read_record(&self.record_path())
            .unwrap_or_else(|error| panic!("the egress record cannot be read: {error}"));
        check_egress(&EgressPolicy::fixed(), &entries);
    }
}

/// Fails the test when any of `entries` went to a host that `policy` does not admit (QA-046,
/// SEC-090) or carried a header or a query parameter whose name is not on the lists kept beside
/// the check (SEC-090, `firecraft_testkit::standins::ALLOWED_HEADER_NAMES` and
/// `ALLOWED_QUERY_NAMES`). Loopback, where the emulators run, is allowed.
pub fn check_egress(policy: &EgressPolicy, entries: &[EgressEntry]) {
    assert_only_allowed_hosts(policy, entries);
    assert_only_allowed_names(entries);
}

pub fn ok(output: &Output) -> Value {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

pub fn failed(output: &Output) -> Value {
    assert_eq!(
        output.status.code(),
        Some(1),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty(), "{output:?}");
    serde_json::from_slice::<Value>(&output.stderr).unwrap()["error"].clone()
}

pub fn fact<'a>(error: &'a Value, name: &str) -> Option<&'a Value> {
    error["facts"]
        .as_array()?
        .iter()
        .find(|fact| fact["name"] == name)
        .map(|fact| &fact["value"])
}

/// The stand-ins for Google's token endpoint and APIs.
pub struct Google {
    pub oauth: OAuth,
    pub apis: GoogleApis,
}

impl Google {
    pub fn start() -> Self {
        Self {
            oauth: OAuth::start().unwrap(),
            apis: GoogleApis::start().unwrap(),
        }
    }

    pub fn routing(&self) -> RoutingTable {
        self.oauth
            .routing()
            .unwrap()
            .merged(&self.apis.routing().unwrap())
            .unwrap()
    }

    /// How many requests reached the token endpoint.
    pub fn token_requests(&self) -> usize {
        self.oauth
            .received()
            .iter()
            .filter(|request| request.path() == "/token")
            .count()
    }

    /// Every request either stand-in received.
    pub fn requests(&self) -> usize {
        self.oauth.received().len() + self.apis.received().len()
    }
}

/// A machine whose requests all go to `google`.
pub fn routed_machine(name: &str, google: &Google) -> Machine {
    let mut machine = Machine::new(name);
    machine.route(&google.routing());
    machine
}

/// A service account key made for the test, and its file.
pub struct ServiceKey {
    pub pair: KeyPair,
    pub account: String,
}

impl ServiceKey {
    /// A new key of the account `name@demo-project.iam.gserviceaccount.com`.
    pub fn new(name: &str) -> Self {
        Self {
            pair: KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap(),
            account: format!("{name}@demo-project.iam.gserviceaccount.com"),
        }
    }

    /// The PKCS #8 DER form of the private key.
    pub fn der(&self) -> Vec<u8> {
        self.pair.serialize_der()
    }

    /// The PKCS #8 PEM form of the private key.
    pub fn pem(&self) -> String {
        let body = base64::engine::general_purpose::STANDARD.encode(self.der());
        let lines: Vec<&str> = body
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        // The armour is put together here so that the source holds no key-shaped line.
        let dashes = "-".repeat(5);
        let label = "PRIVATE KEY";
        format!(
            "{dashes}BEGIN {label}{dashes}\n{}\n{dashes}END {label}{dashes}\n",
            lines.join("\n")
        )
    }

    /// The key file, with `token_uri` as given.
    pub fn file_with_token_uri(&self, token_uri: &str) -> String {
        let mut file = json!({
            "project_id": "demo-project",
            "private_key_id": "0123456789abcdef",
            "private_key": self.pem(),
            "client_email": self.account,
            "client_id": "100000000000000000001",
            "auth_uri": "https://accounts.google.com/o/oauth2/auth",
            "token_uri": token_uri,
            "universe_domain": "googleapis.com",
        });
        // Set apart from the literal so that the source holds no key-file-shaped line.
        file["type"] = Value::from("service_account");
        file.to_string()
    }

    /// The key file as Google's console gives it.
    pub fn file(&self) -> String {
        self.file_with_token_uri("https://oauth2.googleapis.com/token")
    }

    /// The forms in which the private key must never be found in clear: the PEM text, the DER
    /// bytes, and each in base64 (the PEM's own body is the DER in base64, so its first line is
    /// searched as well, which any copy of it, wrapped or not, begins with).
    pub fn forms(&self) -> Vec<(String, Vec<u8>)> {
        let pem = self.pem();
        let der = self.der();
        let standard = base64::engine::general_purpose::STANDARD;
        let body: String = pem.lines().filter(|line| !line.starts_with('-')).collect();
        vec![
            (String::from("PEM"), pem.clone().into_bytes()),
            (
                String::from("PEM as JSON"),
                serde_json::to_string(&pem).unwrap().into_bytes(),
            ),
            (
                String::from("PEM in base64"),
                standard.encode(&pem).into_bytes(),
            ),
            (String::from("DER"), der.clone()),
            (String::from("DER in base64"), body.clone().into_bytes()),
            (
                String::from("first line of DER in base64"),
                body.as_bytes()[..64].to_vec(),
            ),
            // A run of the DER from its middle: a copy of the key's numbers alone.
            (
                String::from("middle of DER"),
                der[der.len() / 2..der.len() / 2 + 32].to_vec(),
            ),
        ]
    }

    /// The public key, as the token endpoint's stand-in verifies assertions with it.
    pub fn public(&self) -> &[u8] {
        self.pair.public_key_raw()
    }
}

/// Every file under `dir`.
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The files under `dir` that hold `secret`, a byte run, in clear or in base64 (standard and
/// URL-safe, padded or not).
pub fn holders(dir: &Path, secret: &[u8]) -> Vec<PathBuf> {
    let standard = base64::engine::general_purpose::STANDARD.encode(secret);
    let url = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(secret);
    // A base64 text without its last four characters, which padding and the alphabet change.
    let trimmed = |text: &str| {
        let bytes = text.as_bytes();
        bytes[..bytes.len().saturating_sub(4)].to_vec()
    };
    let needles: Vec<Vec<u8>> = vec![secret.to_vec(), trimmed(&standard), trimmed(&url)];
    files_under(dir)
        .into_iter()
        .filter(|file| {
            let bytes = std::fs::read(file).unwrap();
            needles.iter().any(|needle| {
                !needle.is_empty() && bytes.windows(needle.len()).any(|part| part == needle)
            })
        })
        .collect()
}

/// Fails the test when any file under `dir` holds any of `secrets`, naming each.
pub fn assert_nowhere(dir: &Path, secrets: &[(String, Vec<u8>)]) {
    let found: Vec<String> = secrets
        .iter()
        .flat_map(|(name, secret)| {
            holders(dir, secret)
                .into_iter()
                .map(move |file| format!("{name} in {}", file.display()))
        })
        .collect();
    assert!(found.is_empty(), "secrets in clear: {found:?}");
}

/// The four probe outcomes of a connection test, by service.
pub fn outcomes(test: &Value) -> BTreeMap<String, String> {
    test["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|service| {
            (
                service["service"].as_str().unwrap_or_default().to_owned(),
                service["outcome"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}
