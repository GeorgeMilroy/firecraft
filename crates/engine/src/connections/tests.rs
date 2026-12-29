//! The connection commands on the fakes of the ports: every command and refusal, the marks of
//! the safety gate, the changes told to the interface, a restart on the same store, and what
//! becomes of each secret.
//!
//! Google is played by [`Google`], an HTTP client that answers by host and path: the token
//! endpoint, the Firebase Management API and the probes of the connection test. Every key here
//! is made up when the test runs and signs nothing; the signer is the ports' fake.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the key outline and the counts here are small and fixed by the test"
)]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use firecraft_auth::{Access, ScopeNeed, scopes_for};
use firecraft_model::{Category, Error, SecretBytes, UtcTime};
use firecraft_ports::fakes::{
    FakeClock, FakeLogSink, FakeRandom, FakeSigner, FakeSpawner, block_on,
};
use firecraft_ports::{
    BodyStream, BoxFuture, EgressPolicy, HttpClient, HttpRequest, HttpResponse, Logger,
};
use firecraft_store::keeping::CredentialHome;
use firecraft_store::layout::RECORDS;
use firecraft_store::records::{
    ConnectionRecord, CredentialRecord, Environment, GoogleSignInRecord, Method as Kind, RecordId,
    Secret,
};
use firecraft_store::{Fencing, M1_FAMILIES};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::NetworkPorts;
use crate::commands;
use crate::given::LeadsTo;
use crate::store_tests::{Source, about, new_source, plaintexts};
use crate::{
    CONFIRMATION_REQUIRED, Caller, Engine, Given, Options, Ports, StorePorts, StoreSource,
};

// ----- a synthetic key -------------------------------------------------------------------------

/// A DER element with the shortest length form.
fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let length = content.len();
    if length < 0x80 {
        out.push(u8::try_from(length).unwrap());
    } else {
        let bytes: Vec<u8> = length
            .to_be_bytes()
            .into_iter()
            .skip_while(|byte| *byte == 0)
            .collect();
        out.push(0x80 | u8::try_from(bytes.len()).unwrap());
        out.extend(bytes);
    }
    out.extend_from_slice(content);
    out
}

/// A positive integer of exactly `bits` bits made from `seed`: not a prime, not a key.
fn integer_of_bits(bits: u32, seed: u8) -> Vec<u8> {
    let bytes = usize::try_from(bits.div_ceil(8)).unwrap();
    let mut value: Vec<u8> = (0..bytes)
        .map(|i| seed.wrapping_add(u8::try_from(i % 251).unwrap()) | 1)
        .collect();
    let top_bits = bits - (u32::try_from(bytes).unwrap() - 1) * 8;
    value[0] = (value[0] | 0x80) >> (8 - top_bits);
    value[0] |= 1 << (top_bits - 1);
    if value[0] >= 0x80 {
        value.insert(0, 0);
    }
    der(0x02, &value)
}

/// The PEM of a `PrivateKeyInfo` in outline only, for an RSA "key" of 2048 bits.
fn synthetic_pem(seed: u8) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bits = 2048;
    let mut key = der(0x02, &[0]);
    key.extend(integer_of_bits(bits, seed));
    key.extend(der(0x02, &[0x01, 0x00, 0x01]));
    for (index, size) in [bits, bits / 2, bits / 2, bits / 2, bits / 2, bits / 2]
        .into_iter()
        .enumerate()
    {
        key.extend(integer_of_bits(
            size - 1,
            seed.wrapping_add(u8::try_from(index).unwrap()),
        ));
    }
    let mut algorithm = der(
        0x06,
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01],
    );
    algorithm.extend(der(0x05, &[]));
    let mut info = der(0x02, &[0]);
    info.extend(der(0x30, &algorithm));
    info.extend(der(0x04, &der(0x30, &key)));
    let der = der(0x30, &info);
    let mut text = String::new();
    for chunk in der.chunks(3) {
        let mut group = [0_u8; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let bits = u32::from(group[0]) << 16 | u32::from(group[1]) << 8 | u32::from(group[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                text.push(char::from(ALPHABET[((bits >> (18 - 6 * i)) & 63) as usize]));
            } else {
                text.push('=');
            }
        }
    }
    let lines: Vec<&str> = text
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    let armour = ["PRIVATE", "KEY-----"].join(" ");
    format!(
        "-----BEGIN {armour}\n{}\n-----END {armour}\n",
        lines.join("\n")
    )
}

/// A key file for the service account `account` of `demo-project`. The member names are put
/// together here so that no source line looks like a real key file.
fn key_file(account: &str, seed: u8) -> String {
    let pem = synthetic_pem(seed);
    let mut members = serde_json::Map::new();
    members.insert(
        String::from("type"),
        json!(["service", "account"].join("_")),
    );
    members.insert(String::from("project_id"), json!("demo-project"));
    members.insert(
        ["private", "key", "id"].join("_"),
        json!("0123456789abcdef"),
    );
    members.insert(["private", "key"].join("_"), json!(pem));
    members.insert(String::from("client_email"), json!(account));
    members.insert(String::from("client_id"), json!("100000000000000000001"));
    members.insert(
        String::from("auth_uri"),
        json!("https://accounts.google.com/o/oauth2/auth"),
    );
    members.insert(
        String::from("token_uri"),
        json!("https://oauth2.googleapis.com/token"),
    );
    members.insert(String::from("universe_domain"), json!("googleapis.com"));
    Value::Object(members).to_string()
}

const ACCOUNT: &str = "fc-test@demo-project.iam.gserviceaccount.com";
const OTHER_ACCOUNT: &str = "fc-other@demo-project.iam.gserviceaccount.com";
const PASTED: &str = "synthetic-pasted-token";

// ----- Google, played by a fake ----------------------------------------------------------------

/// A request as Google received it.
#[derive(Clone, Debug)]
struct Received {
    host: String,
    path: String,
    authorization: Option<String>,
    body: String,
}

#[derive(Default)]
struct GoogleState {
    /// The projects Google knows; any other is "not found" everywhere.
    known: BTreeSet<String>,
    /// The token endpoint refuses the key (`invalid_grant`, with `date` as its `Date`).
    refuse_tokens: bool,
    /// The `Date` header of the token endpoint's refusals, if they carry one.
    date: Option<&'static str>,
    /// The token endpoint fails for a reason other than the credential (503).
    fail_tokens: bool,
    /// Every probe is refused for want of a permission.
    deny_probes: bool,
    issued: u32,
    received: Vec<Received>,
}

/// Google's endpoints, answering by host and path.
#[derive(Clone, Default)]
struct Google {
    state: Arc<Mutex<GoogleState>>,
}

struct Body(Option<Vec<u8>>);

impl BodyStream for Body {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.0.take().filter(|chunk| !chunk.is_empty());
        Box::pin(async move { Ok(chunk) })
    }
}

fn response(status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        headers: Vec::new(),
        body: Box::new(Body(Some(body.as_bytes().to_vec()))),
    }
}

const NOT_FOUND: &str = r#"{"error":{"code":404,"status":"NOT_FOUND"}}"#;
const DENIED: &str = r#"{"error":{"code":403,"status":"PERMISSION_DENIED","message":"denied"}}"#;

impl Google {
    fn knowing(projects: &[&str]) -> Self {
        let google = Self::default();
        google.state.lock().unwrap().known = projects.iter().map(|p| (*p).to_owned()).collect();
        google
    }

    fn received(&self) -> Vec<Received> {
        self.state.lock().unwrap().received.clone()
    }

    fn token_requests(&self) -> Vec<Received> {
        self.received()
            .into_iter()
            .filter(|r| r.host == "oauth2.googleapis.com" && r.path == "/token")
            .collect()
    }

    fn set(&self, change: impl FnOnce(&mut GoogleState)) {
        change(&mut self.state.lock().unwrap());
    }

    fn answer(&self, request: &HttpRequest) -> HttpResponse {
        let mut state = self.state.lock().unwrap();
        let url = request.url();
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        let authorization = request
            .headers()
            .iter()
            .find(|header| header.name() == "authorization")
            .map(|header| String::from_utf8_lossy(header.value()).into_owned());
        state.received.push(Received {
            host: host.clone(),
            path: path.clone(),
            authorization,
            body: String::from_utf8_lossy(request.body()).into_owned(),
        });
        if host == "oauth2.googleapis.com" {
            if state.refuse_tokens {
                let mut refusal = response(400, r#"{"error":"invalid_grant"}"#);
                if let Some(date) = state.date {
                    refusal
                        .headers
                        .push(firecraft_ports::Header::new("date", date).unwrap());
                }
                return refusal;
            }
            if state.fail_tokens {
                return response(503, r#"{"error":"backend_error"}"#);
            }
            state.issued += 1;
            return response(
                200,
                &format!(
                    r#"{{"access_token":"synthetic-issued-{}","expires_in":3599,"token_type":"Bearer"}}"#,
                    state.issued
                ),
            );
        }
        if host == "firebase.googleapis.com" && path == "/v1beta1/projects" {
            let results: Vec<String> = state
                .known
                .iter()
                .map(|id| {
                    format!(
                        r#"{{"projectId":"{id}","displayName":"Name of {id}","state":"ACTIVE"}}"#
                    )
                })
                .collect();
            return response(200, &format!(r#"{{"results":[{}]}}"#, results.join(",")));
        }
        if state.deny_probes {
            return response(403, DENIED);
        }
        // The project is the path's segment after `projects/`: an ID, or the number of a known
        // project for the Realtime Database listing.
        let project = path
            .split('/')
            .skip_while(|segment| *segment != "projects")
            .nth(1)
            .unwrap_or_default()
            .to_owned();
        let known = state.known.contains(&project) || project == "123456789012";
        if !known {
            return response(404, NOT_FOUND);
        }
        if host == "firebase.googleapis.com" {
            return response(
                200,
                r#"{"projectId":"demo-project","projectNumber":"123456789012"}"#,
            );
        }
        response(200, "{}")
    }
}

impl HttpClient for Google {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let answered = firecraft_ports::http::admit(&EgressPolicy::fixed(), &request)
            .map(|_| self.answer(&request));
        Box::pin(async move { answered })
    }
}

/// The `scope` claim of the assertion a token request carries.
fn asserted_scopes(request: &Received) -> BTreeSet<String> {
    let assertion = request
        .body
        .split('&')
        .find_map(|pair| pair.strip_prefix("assertion="))
        .unwrap();
    let payload = assertion.split('.').nth(1).unwrap();
    let decoded = base64url(payload);
    let claims: Value = serde_json::from_slice(&decoded).unwrap();
    claims["scope"]
        .as_str()
        .unwrap()
        .split(' ')
        .map(str::to_owned)
        .collect()
}

fn base64url(text: &str) -> Vec<u8> {
    let value = |c: u8| -> u32 {
        match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'-' => 62,
            b'_' => 63,
            _ => panic!("not base64url"),
        }
    };
    let mut out = Vec::new();
    let mut buffer = 0_u32;
    let mut held = 0;
    for c in text.bytes().filter(|c| *c != b'=') {
        buffer = buffer << 6 | value(c);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push(u8::try_from((buffer >> held) & 0xff).unwrap());
        }
    }
    out
}

// ----- the rig ---------------------------------------------------------------------------------

struct Rig {
    spawner: FakeSpawner,
    /// The signer of this run: a restart starts with one that holds nothing.
    signer: FakeSigner,
    /// The engine's clock.
    clock: FakeClock,
    source: Source,
    google: Google,
    engine: Engine,
    logs: FakeLogSink,
    notified: Arc<AtomicUsize>,
}

/// How an engine is made for a test.
struct Made {
    home: CredentialHome,
    network: bool,
    /// Without `network`: the program's network could not be set up.
    network_failed: bool,
}

const WITH_VAULT: Made = Made {
    home: CredentialHome::Vault,
    network: true,
    network_failed: false,
};

fn rig_with(source: &Source, google: &Google, made: &Made) -> Rig {
    rig_through(source, Arc::new(source.clone()), google, made)
}

/// As [`rig_with`], with `source` reached through `adapters`.
fn rig_through(
    source: &Source,
    adapters: Arc<dyn StoreSource>,
    google: &Google,
    made: &Made,
) -> Rig {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let logs = FakeLogSink::new();
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(logs.clone()), Arc::new(clock.clone())),
    };
    let store = StorePorts {
        source: adapters,
        random: Arc::new(FakeRandom::with_seed(7)),
        clock: Arc::new(FakeClock::default()),
        // Only the web keeps credentials for the session, and only there an epoch fences.
        fencing: match made.home {
            CredentialHome::Vault => Fencing::Exclusive,
            CredentialHome::Session | CredentialHome::Passphrase => Fencing::Epoch,
        },
        credentials: made.home,
    };
    let signer = FakeSigner::new();
    let network = made.network.then(|| NetworkPorts {
        http: Arc::new(google.clone()),
        signer: Arc::new(signer.clone()),
        policy: EgressPolicy::fixed(),
        google: None,
        gcloud: None,
        emulators: crate::connections::emulators::EmulatorReach::without_locators(
            firecraft_ports::PlatformKind::Desktop,
        ),
    });
    let notified = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&notified);
    let notify: Arc<dyn crate::Notify> = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    let registry = commands::registry(about()).unwrap();
    Rig {
        engine: if made.network_failed {
            Engine::with_network_failure(registry, ports, Some(store), Some(notify))
        } else {
            Engine::with_network(registry, ports, Some(store), network, Some(notify))
        },
        spawner,
        signer,
        clock: clock.clone(),
        source: source.clone(),
        google: google.clone(),
        logs,
        notified,
    }
}

fn rig() -> Rig {
    rig_with(
        &new_source(),
        &Google::knowing(&["demo-project", "demo-other"]),
        &WITH_VAULT,
    )
}

impl Rig {
    /// The same store and the same Google, as the next run of the program finds them.
    fn restarted(self, made: &Made) -> Self {
        let source = self.source.clone();
        let google = self.google.clone();
        drop(self);
        rig_with(&source, &google, made)
    }

    fn run_as(
        &self,
        caller: Caller,
        id: &str,
        params: &Value,
        confirm: Option<&str>,
    ) -> Result<Value, Error> {
        let options = Options {
            confirm: confirm.map(str::to_owned),
        };
        let mut given = Given::from(options);
        if caller == Caller::Interface
            && let Some(place) = self.place_of_marks(id, params)
        {
            given = given.prepared_for(place);
        }
        let mut invocation = self.engine.by(caller).invoke_confirming(id, params, given);
        self.spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    }

    /// Where the connection of `params` leads, when `id` is a command that changes the marks of its
    /// databases: the interface has to say so, as nothing else tells two projects apart.
    fn place_of_marks(&self, id: &str, params: &Value) -> Option<LeadsTo> {
        let states = [
            "connections.read_only_marks.set",
            "connections.resources.remove",
        ];
        if !states.contains(&id) {
            return None;
        }
        let of = self
            .list()
            .into_iter()
            .find(|one| one["id"] == params["connection"])?;
        Some(LeadsTo::real(of["project_id"].as_str()?))
    }

    fn run(&self, id: &str, params: &Value) -> Result<Value, Error> {
        self.run_as(Caller::Interface, id, params, None)
    }

    fn confirmed(&self, id: &str, params: &Value, confirm: &str) -> Result<Value, Error> {
        self.run_as(Caller::Interface, id, params, Some(confirm))
    }

    fn add_key(&self, extra: &Value) -> Value {
        let mut params = json!({
            "key": key_file(ACCOUNT, 11),
            "environment": "development",
        });
        merge(&mut params, extra);
        self.run("connections.add_service_account", &params)
            .unwrap()
    }

    fn add_token(&self, extra: &Value) -> Value {
        let mut params = json!({
            "token": PASTED,
            "project_id": "demo-project",
            "environment": "staging",
        });
        merge(&mut params, extra);
        self.run("connections.add_access_token", &params).unwrap()
    }

    fn list(&self) -> Vec<Value> {
        self.run("connections.list", &json!({})).unwrap()["connections"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn write_probe(&self, connection: &str) -> Result<Value, Error> {
        let params = json!({ "connection": connection });
        self.run_as(Caller::Cli, "testkit.probes.write", &params, None)
    }

    /// How many records of `family` the store holds.
    fn stored(&self, family: &str) -> usize {
        let prefix = format!("{family}/");
        self.source
            .kv
            .entries(RECORDS)
            .iter()
            .filter(|(key, _)| key.starts_with(prefix.as_bytes()))
            .count()
    }

    fn logged(&self) -> String {
        format!("{:?}", self.logs.records())
    }
}

fn merge(params: &mut Value, extra: &Value) {
    if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
        for (name, value) in extra {
            params.insert(name.clone(), value.clone());
        }
    }
}

fn id_of(added: &Value) -> String {
    added["connection"]["id"].as_str().unwrap().to_owned()
}

fn code(result: Result<Value, Error>) -> &'static str {
    result.unwrap_err().code().as_str()
}

// ----- adding with a service account key -------------------------------------------------------

/// A key is imported, the connection tested and saved with the tag chosen; it is ready, named
/// by the key's account, and nothing of the key is in the output or the log (CON-002, CON-010,
/// CON-012, SEC-005, SEC-040).
#[test]
fn a_service_account_key_is_imported_tested_and_saved() {
    covers!(
        "CON-002", "CON-010", "CON-011", "CON-012", "SEC-005", "SEC-040"
    );
    let rig = rig();
    let added = rig.add_key(&json!({ "pasted": true }));
    let connection = &added["connection"];
    assert_eq!(connection["name"], "demo-project");
    assert_eq!(connection["project_id"], "demo-project");
    assert_eq!(connection["method"], "service_account_key");
    assert_eq!(connection["environment"], "development");
    assert_eq!(connection["principal"]["shown"], ACCOUNT);
    assert_eq!(connection["state"], json!({"state": "ready"}));
    assert_eq!(connection["read_only"], false);
    assert_eq!(
        connection["quota_project"],
        json!({"kind": "connection_project"})
    );
    assert_eq!(connection["default_database"], "(default)");
    assert!(added["not_saved"].is_null());
    assert_eq!(
        added["notices"],
        json!(["key_is_long_lived", "clear_clipboard"])
    );
    let services: Vec<&str> = added["test"]["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["outcome"].as_str().unwrap())
        .collect();
    assert_eq!(services, ["reachable"; 4]);
    assert_eq!(added["test"]["project_unknown"], false);
    // One token for each scope set the probes need, each asked once.
    assert!(!rig.google.token_requests().is_empty());
    assert_eq!(rig.stored("connections"), 1);
    assert_eq!(rig.stored("credentials"), 1);
    let shown = added.to_string();
    let logged = rig.logged();
    let pem_line = synthetic_pem(11).lines().nth(1).unwrap().to_owned();
    for text in [&shown, &logged] {
        assert!(!text.contains(&pem_line), "no part of the key");
        assert!(!text.contains("synthetic-issued"), "no token");
    }
    assert!(!logged.contains(ACCOUNT), "no account in the log");
    let changes = rig.engine.take_changes();
    assert!(changes.connections.appeared.contains(&id_of(&added)));
    assert!(rig.notified.load(Ordering::SeqCst) > 0);
}

/// The limit the interface shows is the one the engine applies to a key file and to a client
/// file (CON-010, CON-129, SEC-061).
#[test]
fn the_key_file_limit_is_the_engines_own() {
    covers!("CON-010", "SEC-061");
    assert_eq!(crate::MAX_KEY_FILE_BYTES, 64 * 1024);
    let rig = rig();
    let too_large = " ".repeat(crate::MAX_KEY_FILE_BYTES + 1);
    for (command, params) in [
        (
            "connections.add_service_account",
            json!({ "key": too_large.clone() }),
        ),
        (
            "connections.google_client.check",
            json!({ "file": too_large.clone() }),
        ),
    ] {
        let refused = rig.run(command, &params).unwrap_err();
        assert_eq!(
            refused.fact("limit_bytes"),
            Some(u64::try_from(crate::MAX_KEY_FILE_BYTES).unwrap().into()),
            "{command}"
        );
    }
    // A file of exactly the limit is not refused for its size.
    let mut padded = key_file(ACCOUNT, 11);
    padded.push_str(&" ".repeat(crate::MAX_KEY_FILE_BYTES - padded.len()));
    let read = rig
        .run("connections.add_service_account", &json!({ "key": padded }))
        .unwrap();
    assert_eq!(read["not_saved"], "environment_needed");
}

/// Without a tag the key is checked, nothing is sent and nothing is saved; a project Google does
/// not know is not saved either; Local is the emulators' tag. Nothing is left in the driver or
/// the store, and a write to the connection is refused as unknown (CON-003, CON-102, CON-033).
#[test]
fn a_connection_is_not_saved_without_a_tag_or_for_an_unknown_project() {
    covers!("CON-033", "CON-003", "CON-010", "SEC-128");
    let rig = rig();
    let untagged = rig
        .run(
            "connections.add_service_account",
            &json!({ "key": key_file(ACCOUNT, 11) }),
        )
        .unwrap();
    assert_eq!(untagged["not_saved"], "environment_needed");
    assert!(untagged["connection"].is_null());
    assert!(untagged["test"].is_null(), "no test without a tag");
    // What the key names, for the screen to show before a tag is chosen (CON-003, CON-010).
    assert_eq!(
        untagged["key"],
        json!({
            "project_id": crate::connections::view::Shown::of("demo-project"),
            "principal": crate::connections::view::Shown::of(ACCOUNT),
        })
    );
    // An address with a hidden character is named cleaned (SEC-128).
    let hostile = "fc\u{202e}test@demo-project.iam.gserviceaccount.com";
    let named = rig
        .run(
            "connections.add_service_account",
            &json!({ "key": key_file(hostile, 11) }),
        )
        .unwrap();
    assert_eq!(
        named["key"]["principal"],
        json!(crate::connections::view::Shown::of(hostile))
    );
    assert_ne!(named["key"]["principal"]["details"], hostile);
    assert!(rig.google.received().is_empty(), "nothing was sent");
    let unknown = rig
        .run(
            "connections.add_service_account",
            &json!({
                "key": key_file(ACCOUNT, 11),
                "project_id": "demo-gone",
                "environment": "production",
            }),
        )
        .unwrap();
    assert_eq!(unknown["not_saved"], "project_unknown");
    assert!(unknown["key"].is_null());
    assert_eq!(unknown["test"]["project_unknown"], true);
    let local = rig.run(
        "connections.add_service_account",
        &json!({ "key": key_file(ACCOUNT, 11), "environment": "local" }),
    );
    assert_eq!(code(local), "connections.local_is_for_emulators");
    assert_eq!(rig.stored("connections"), 0);
    assert_eq!(rig.stored("credentials"), 0);
    assert!(rig.list().is_empty());
    assert!(rig.engine.take_changes().connections.appeared.is_empty());
}

/// Every command that adds a connection tests it, and none saves one for a project Google does
/// not know: no parameter skips the test (CON-002, CON-102).
#[test]
fn no_adding_command_saves_a_connection_its_test_did_not_check() {
    covers!("CON-002");
    let rig = rig();
    let from = id_of(&rig.add_key(&json!({})));
    let saved = rig.stored("connections");
    let adding = [
        (
            "connections.add_service_account",
            json!({ "key": key_file(ACCOUNT, 11), "project_id": "demo-gone",
                    "environment": "production" }),
        ),
        (
            "connections.add_access_token",
            json!({ "token": PASTED, "project_id": "demo-gone", "environment": "production" }),
        ),
        (
            "connections.add_project",
            json!({ "from": from, "project_id": "demo-gone", "environment": "production" }),
        ),
    ];
    for (id, params) in &adding {
        let added = rig.run(id, params).unwrap();
        assert_eq!(added["not_saved"], "project_unknown", "{id}");
        assert_eq!(added["test"]["project_unknown"], true, "{id}");
        // Asking to skip the test is refused before anything is sent or kept.
        let mut untested = params.clone();
        merge(&mut untested, &json!({ "test": false }));
        let refused = rig.run(id, &untested).unwrap_err();
        assert_eq!(refused.category(), Category::InvalidInput, "{id}");
    }
    assert_eq!(rig.stored("connections"), saved);
    assert_eq!(rig.list().len(), 1);
}

/// A file that is not a key, a typed project ID that is not one, and a program with no network
/// are each refused before anything is kept.
#[test]
fn a_key_that_is_not_one_and_a_program_without_network_are_refused() {
    covers!("CON-010", "SEC-061");
    let rig = rig();
    let not_a_key = rig.run(
        "connections.add_service_account",
        &json!({ "key": "{\"type\":\"authorized_user\"}", "environment": "staging" }),
    );
    let error = not_a_key.unwrap_err();
    assert_eq!(error.category(), Category::InvalidInput);
    let bad_project = rig.run(
        "connections.add_service_account",
        &json!({ "key": key_file(ACCOUNT, 11), "project_id": "Not A Project", "environment": "staging" }),
    );
    assert_eq!(bad_project.unwrap_err().category(), Category::InvalidInput);
    assert_eq!(rig.stored("credentials"), 0);
    let offline = rig_with(
        &new_source(),
        &Google::default(),
        &Made {
            home: CredentialHome::Vault,
            network: false,
            network_failed: false,
        },
    );
    let refused = offline.run(
        "connections.add_service_account",
        &json!({ "key": key_file(ACCOUNT, 11), "environment": "staging" }),
    );
    assert_eq!(code(refused), "connections.network_unavailable");
    assert!(offline.list().is_empty());
}

/// A network that could not be set up is not shown as a build without a network: the saved
/// connections say that their network failed, and a request is refused with that reason
/// (CON-002, ARC-051).
#[test]
fn a_network_that_failed_to_start_is_said_as_such() {
    covers!("CON-002");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let reason_in = |rig: &Rig| rig.list()[0]["state"].clone();
    let offline = Made {
        home: CredentialHome::Vault,
        network: false,
        network_failed: false,
    };
    let rig = rig.restarted(&offline);
    assert_eq!(
        reason_in(&rig),
        json!({ "state": "unavailable", "reason": "no_network" })
    );
    let failed = Made {
        network_failed: true,
        ..offline
    };
    let rig = rig.restarted(&failed);
    assert_eq!(
        reason_in(&rig),
        json!({ "state": "unavailable", "reason": "network_setup_failed" })
    );
    let refused = rig
        .run("projects.list", &json!({ "connection": id }))
        .unwrap_err();
    assert_eq!(refused.code().as_str(), "connections.network_unavailable");
    assert_eq!(
        refused.fact("reason"),
        Some(firecraft_model::text!("network_setup_failed").into())
    );
}

// ----- the safety gate -------------------------------------------------------------------------

/// The marks of the safety policy follow each connection's read-only setting: a write to a
/// read-only connection is refused before its body runs, one to a writable connection runs, one
/// to an ID the engine does not know is refused as unknown, and so is one to a connection that
/// was removed (SEC-050, ARC-033, QA-057).
#[test]
fn the_gate_refuses_writes_to_read_only_and_unknown_connections() {
    covers!("SEC-050", "ARC-033", "QA-057");
    let rig = rig();
    let read_only = id_of(&rig.add_key(&json!({ "read_only": true })));
    let writable = id_of(&rig.add_key(&json!({ "project_id": "demo-other" })));
    assert_eq!(
        code(rig.write_probe(&read_only)),
        crate::safety::READ_ONLY.as_str()
    );
    assert_eq!(rig.write_probe(&writable).unwrap(), json!({"runs": 1}));
    assert_eq!(
        code(rig.write_probe("33333333-0000-4000-8000-000000000009")),
        crate::safety::UNKNOWN_CONNECTION.as_str()
    );
    // Changing the setting changes the mark at once.
    rig.confirmed(
        "connections.update",
        &json!({ "connection": read_only, "read_only": false }),
        "demo-project",
    )
    .unwrap();
    assert_eq!(rig.write_probe(&read_only).unwrap(), json!({"runs": 2}));
    rig.confirmed(
        "connections.update",
        &json!({ "connection": writable, "read_only": true }),
        "demo-other",
    )
    .unwrap();
    assert_eq!(
        code(rig.write_probe(&writable)),
        crate::safety::READ_ONLY.as_str()
    );
    // A removed connection is unknown.
    rig.confirmed(
        "connections.remove",
        &json!({ "connection": read_only }),
        "demo-project",
    )
    .unwrap();
    assert_eq!(
        code(rig.write_probe(&read_only)),
        crate::safety::UNKNOWN_CONNECTION.as_str()
    );
    // After a restart the marks are set again from the store.
    let rig = rig.restarted(&WITH_VAULT);
    rig.list();
    assert_eq!(
        code(rig.write_probe(&writable)),
        crate::safety::READ_ONLY.as_str()
    );
}

/// A write that is the first command of a run, as every command of the CLI is, is judged with
/// the saved connections' marks: the gate reads them from the store before it judges, so a
/// read-only connection refuses as read-only, a writable one lets the body run, and an ID that
/// is not saved is unknown (SEC-050, ARC-033).
#[test]
fn the_first_command_of_a_run_is_judged_with_the_saved_connections() {
    covers!("SEC-050", "ARC-033");
    let rig = rig();
    let read_only = id_of(&rig.add_key(&json!({ "read_only": true })));
    let writable = id_of(&rig.add_key(&json!({ "project_id": "demo-other" })));
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(
        code(rig.write_probe(&read_only)),
        crate::safety::READ_ONLY.as_str(),
        "read from the store, not refused as unknown"
    );
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(rig.write_probe(&writable).unwrap(), json!({"runs": 1}));
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(
        code(rig.write_probe("33333333-0000-4000-8000-000000000009")),
        crate::safety::UNKNOWN_CONNECTION.as_str()
    );
    // Once the saved connections are forgotten (all data erased), the next write reads again
    // and finds none.
    rig.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert_eq!(
        code(rig.write_probe(&writable)),
        crate::safety::UNKNOWN_CONNECTION.as_str()
    );
    assert_eq!(
        rig.write_probe(&writable).unwrap_err().category(),
        Category::NotFound
    );
}

/// The connection test asks a token for the scope set of each probe's row, with the
/// connection's access. The probes' rows give the same scopes to both kinds of connection (only
/// Cloud Storage objects differ: see the join adapter's test below), so this pins the sets
/// asked, and that a read-only connection is shown as read-only by scope and engine (CON-013,
/// SEC-008).
#[test]
fn the_test_asks_the_scope_set_of_each_probe() {
    covers!("CON-013", "SEC-008");
    let rig = rig();
    let added = rig.add_key(&json!({ "read_only": true }));
    assert_eq!(added["connection"]["read_only_by"], "scope_and_engine");
    assert_eq!(asked_sets(&rig.google), expected_sets(Access::ReadOnly));
    let rig = rig_with(&new_source(), &rig.google.clone(), &WITH_VAULT);
    rig.google.set(|state| state.received.clear());
    rig.add_key(&json!({}));
    assert_eq!(asked_sets(&rig.google), expected_sets(Access::ReadWrite));
    // The table gives the Firebase Management API a read-only scope: a read-only connection's
    // listing token cannot write there.
    let read_only = scopes_for(ScopeNeed::FirebaseProjects, Access::ReadOnly).scopes();
    assert!(read_only.contains(&firecraft_auth::scopes::FIREBASE_READONLY));
    assert!(!read_only.contains(&firecraft_auth::scopes::FIREBASE));
}

/// The scope sets of the token requests Google received.
fn asked_sets(google: &Google) -> BTreeSet<BTreeSet<String>> {
    google
        .token_requests()
        .iter()
        .map(asserted_scopes)
        .collect()
}

/// The scope sets the connection test needs with `access`.
fn expected_sets(access: Access) -> BTreeSet<BTreeSet<String>> {
    [
        ScopeNeed::FirebaseProjects,
        ScopeNeed::Firestore,
        ScopeNeed::Authentication,
        ScopeNeed::StorageBuckets,
        ScopeNeed::RealtimeDatabaseInstances,
    ]
    .into_iter()
    .map(|need| {
        scopes_for(need, access)
            .scopes()
            .iter()
            .map(|scope| (*scope).to_owned())
            .collect()
    })
    .collect()
}

// ----- a restart ---------------------------------------------------------------------------------

/// After a restart on the same store the connection is listed with its settings, and its next
/// request obtains a token again (CON-011, LOC-046).
#[test]
fn a_saved_connection_is_found_again_and_obtains_a_new_token() {
    covers!("CON-011", "LOC-001");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({ "name": "Demo" })));
    let issued = rig.google.state.lock().unwrap().issued;
    let rig = rig.restarted(&WITH_VAULT);
    let listed = rig.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], id);
    assert_eq!(listed[0]["name"], "Demo");
    assert_eq!(listed[0]["state"], json!({"state": "ready"}));
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(tested["test"]["services"][0]["outcome"], "reachable");
    assert!(
        rig.google.state.lock().unwrap().issued > issued,
        "a new token"
    );
    let last = rig.google.received().last().cloned().unwrap();
    assert!(
        last.authorization
            .unwrap()
            .starts_with("Bearer synthetic-issued-")
    );
}

/// A pasted token is held in memory only: after a restart the connection asks for it, refuses
/// to reach its project until it is given, and is ready again once it is (CON-026, CON-027,
/// CON-028, CON-029).
#[test]
fn a_pasted_token_connection_asks_for_its_token_after_a_restart() {
    covers!("CON-026", "CON-027", "CON-028", "CON-029");
    let rig = rig();
    let added = rig.add_token(&json!({ "label": "me at example.com", "read_only": true }));
    let id = id_of(&added);
    assert_eq!(added["connection"]["method"], "pasted_token");
    assert!(added["connection"]["principal"].is_null(), "unknown");
    assert_eq!(added["connection"]["principal_label"], "me at example.com");
    assert_eq!(added["connection"]["read_only_by"], "engine_alone");
    assert_eq!(
        added["notices"],
        json!(["token_in_memory_only", "read_only_by_engine_alone"])
    );
    assert!(rig.google.token_requests().is_empty(), "no token endpoint");
    assert!(
        rig.google
            .received()
            .iter()
            .all(|r| r.authorization == Some(format!("Bearer {PASTED}")))
    );
    // Nothing of the token is written: no credential record, and not in the plaintext of any
    // record, read back through the store with its own keys (CON-027).
    assert_eq!(rig.stored("credentials"), 0);
    assert!(
        !plaintexts(&rig.source)
            .iter()
            .any(|plain| plain.contains(PASTED))
    );
    // The stored bytes, sealed records included, hold no clear copy of it either. A sealed
    // record's bytes would not show the token even if it held one; the search above covers that.
    let stored: Vec<u8> = rig
        .source
        .kv
        .entries(RECORDS)
        .into_iter()
        .flat_map(|(_, value)| value)
        .collect();
    assert!(!stored.windows(PASTED.len()).any(|w| w == PASTED.as_bytes()));
    assert!(!rig.logged().contains(PASTED));

    let rig = rig.restarted(&WITH_VAULT);
    let listed = rig.list();
    assert_eq!(
        listed[0]["state"],
        json!({"state": "credential_needed", "reason": "paste_token"})
    );
    assert_eq!(
        code(rig.run("connections.test", &json!({ "connection": id }))),
        "connections.not_ready"
    );
    // The next token: no confirmation, since the principal stays unknown, and nothing stored.
    let before = rig.stored("connections");
    let set = rig
        .run(
            "connections.set_credential",
            &json!({ "connection": id, "token": "synthetic-next-token" }),
        )
        .unwrap();
    assert_eq!(set["connection"]["state"], json!({"state": "ready"}));
    assert_eq!(rig.stored("connections"), before);
    rig.run("connections.test", &json!({ "connection": id }))
        .unwrap();
    let last = rig.google.received().last().cloned().unwrap();
    let next = "synthetic-next-token";
    assert_eq!(last.authorization, Some(format!("Bearer {next}")));
}

/// In session mode the key is kept in memory for the run alone: the notice says so, and after a
/// restart the connection asks for its credential (SEC-076).
#[test]
fn in_session_mode_the_credential_ends_with_the_run() {
    covers!("SEC-076");
    let session = Made {
        home: CredentialHome::Session,
        network: true,
        network_failed: false,
    };
    let rig = rig_with(&new_source(), &Google::knowing(&["demo-project"]), &session);
    let added = rig.add_key(&json!({}));
    assert_eq!(
        added["notices"],
        json!(["key_is_long_lived", "kept_for_session_only"])
    );
    assert_eq!(rig.stored("credentials"), 0);
    let rig = rig.restarted(&session);
    assert_eq!(
        rig.list()[0]["state"],
        json!({"state": "credential_needed", "reason": "session_ended"})
    );
}

/// On the web the signer holds a key apart from the credential, which is only a handle: once it
/// no longer holds the key, the connection asks for its credential again, as after a reload,
/// and not as a failure; supplying the key makes it ready again, and removing the connection
/// lets the signer go of the key (SEC-076, CON-127, CON-054).
#[test]
fn a_key_the_signer_no_longer_holds_asks_for_the_credential_again() {
    covers!("SEC-076", "CON-127", "CON-054");
    let session = Made {
        home: CredentialHome::Session,
        network: true,
        network_failed: false,
    };
    let rig = rig_with(&new_source(), &Google::knowing(&["demo-project"]), &session);
    let id = id_of(&rig.add_key(&json!({ "name": "Main" })));
    assert_eq!(rig.list()[0]["state"], json!({"state": "ready"}));

    // The token the addition obtained has expired, so the test signs an assertion first.
    rig.signer.forget_all();
    rig.clock.advance(std::time::Duration::from_secs(2 * 3600));
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(tested["test"]["services"][0]["outcome"], "failed");
    assert_eq!(
        rig.list()[0]["state"],
        json!({"state": "credential_needed", "reason": "session_ended"})
    );

    // Another key of the same account: the fake's sealed form is a checksum of the key, so the
    // same key would share it with the one the replacement lets go of.
    rig.run(
        "connections.set_credential",
        &json!({ "connection": id, "key": key_file(ACCOUNT, 23) }),
    )
    .unwrap();
    rig.run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(rig.list()[0]["state"], json!({"state": "ready"}));
    let releases = rig.signer.releases();

    rig.confirmed("connections.remove", &json!({ "connection": id }), "Main")
        .unwrap();
    assert_eq!(rig.signer.releases(), releases + 1, "the key is let go of");
}

/// **Erase all data** ends the session's credentials with the store: the signer lets go of
/// every key it held for them, and their tokens go, so that nothing of them is left in the page
/// (SEC-092, SEC-076).
#[test]
fn erasing_all_data_lets_the_signer_go_of_the_sessions_keys() {
    covers!("SEC-092", "SEC-076");
    let session = Made {
        home: CredentialHome::Session,
        network: true,
        network_failed: false,
    };
    let rig = rig_with(&new_source(), &Google::knowing(&["demo-project"]), &session);
    rig.add_key(&json!({ "name": "Main" }));
    rig.add_key(&json!({ "name": "Other", "key": key_file(OTHER_ACCOUNT, 31) }));
    assert_eq!(rig.signer.releases(), 0);
    rig.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert_eq!(rig.signer.releases(), 2);
    assert!(rig.list().is_empty());
}

// ----- the connection test ---------------------------------------------------------------------

/// A key the token endpoint refuses puts the connection into "needs attention", named by the
/// error; the test asks again at once, and a refused probe names its remedy (CON-002, CON-051,
/// CON-053, CON-103).
#[test]
fn the_test_reports_refusals_and_a_credential_that_stopped_working() {
    covers!("CON-002", "CON-051", "CON-053", "CON-103");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    rig.google.set(|state| state.deny_probes = true);
    let denied = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    for service in denied["test"]["services"].as_array().unwrap() {
        assert_eq!(service["outcome"], "refused", "{service}");
        assert!(service["remedy"]["kind"].is_string());
    }
    let rig = rig.restarted(&WITH_VAULT);
    rig.google.set(|state| {
        state.deny_probes = false;
        state.refuse_tokens = true;
    });
    let failed = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(failed["test"]["services"][0]["outcome"], "failed");
    let state = &rig.list()[0]["state"];
    assert_eq!(state["state"], "needs_attention", "{state}");
    assert_eq!(state["category"], "auth");
    // The user's retry asks again at once.
    rig.google.set(|state| state.refuse_tokens = false);
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(tested["test"]["services"][0]["outcome"], "reachable");
    assert_eq!(rig.list()[0]["state"], json!({"state": "ready"}));
    assert!(rig.engine.take_changes().connections.changed.contains(&id));
}

/// A refusal the device's clock may have caused carries the device's time, in the connection's
/// state and in each service's result, so that the interface and the CLI can show it (CON-015).
/// The answer had no `Date`, so Google's time is not known.
#[test]
fn a_refusal_without_googles_time_carries_the_devices_time() {
    covers!("CON-015");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let rig = rig.restarted(&WITH_VAULT);
    rig.google.set(|state| state.refuse_tokens = true);
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    // The rig's clock: 2025-12-19 at midnight UTC.
    let device = "2025-12-19T00:00:00.000Z";
    for service in tested["test"]["services"].as_array().unwrap() {
        assert_eq!(service["code"], "auth.token.clock_or_key", "{service}");
        assert_eq!(service["device_time"], device, "{service}");
        assert_eq!(service["google_time"], Value::Null, "{service}");
    }
    let state = &rig.list()[0]["state"];
    assert_eq!(state["state"], "needs_attention", "{state}");
    assert_eq!(state["code"], "auth.token.clock_or_key", "{state}");
    assert_eq!(state["device_time"], device, "{state}");
    assert_eq!(state["google_time"], Value::Null, "{state}");
}

/// A clock three hours from Google's: each service's result carries both times, and the
/// connection does not need attention, so its state carries neither (CON-015).
#[test]
fn a_clock_far_from_googles_carries_both_times() {
    covers!("CON-015");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let rig = rig.restarted(&WITH_VAULT);
    rig.google.set(|state| {
        state.refuse_tokens = true;
        state.date = Some("Fri, 19 Dec 2025 03:00:00 GMT");
    });
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    for service in tested["test"]["services"].as_array().unwrap() {
        assert_eq!(service["code"], "auth.token.clock_wrong", "{service}");
        assert_eq!(service["device_time"], "2025-12-19T00:00:00.000Z");
        assert_eq!(service["google_time"], "2025-12-19T03:00:00.000Z");
    }
    let state = &rig.list()[0]["state"];
    assert_eq!(state, &json!({"state": "ready"}));
    // Another failure carries neither time.
    rig.google.set(|state| {
        state.refuse_tokens = false;
        state.fail_tokens = true;
    });
    let failed = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    for service in failed["test"]["services"].as_array().unwrap() {
        assert_eq!(service["device_time"], Value::Null, "{service}");
        assert_eq!(service["google_time"], Value::Null, "{service}");
    }
}

/// After a renewal that failed for a reason other than the credential, only the user ends the
/// pause, by the connection test run from the interface or the CLI. A script or an automation
/// client still tests, with what the cache holds, and starts no renewal inside the pause
/// (CON-051).
#[test]
fn only_the_users_test_ends_the_pause_after_a_failed_renewal() {
    covers!("CON-051");
    for (caller, renews) in [
        (Caller::Script, false),
        (Caller::Automation, false),
        (Caller::Interface, true),
        (Caller::Cli, true),
    ] {
        let rig = rig();
        let id = id_of(&rig.add_key(&json!({})));
        // A new run: no token is cached.
        let rig = rig.restarted(&WITH_VAULT);
        rig.google.set(|state| state.fail_tokens = true);
        let failed = rig
            .run_as(
                caller,
                "connections.test",
                &json!({ "connection": id }),
                None,
            )
            .unwrap();
        assert_eq!(
            failed["test"]["services"][0]["outcome"], "failed",
            "{caller:?}"
        );
        // Within the ten seconds, with the token endpoint working again.
        rig.google.set(|state| state.fail_tokens = false);
        let asked = rig.google.token_requests().len();
        let again = rig
            .run_as(
                caller,
                "connections.test",
                &json!({ "connection": id }),
                None,
            )
            .unwrap();
        let outcome = &again["test"]["services"][0]["outcome"];
        if renews {
            assert_eq!(outcome, "reachable", "{caller:?}");
            assert!(rig.google.token_requests().len() > asked, "{caller:?}");
        } else {
            assert_eq!(outcome, "failed", "{caller:?}: the pause holds");
            assert_eq!(rig.google.token_requests().len(), asked, "{caller:?}");
        }
    }
}

// ----- settings, duplicates and order ----------------------------------------------------------

/// `update` changes only what it is given, returns the settings before, and refuses a value out
/// of range; the project is fixed (CON-061, CON-112, SEC-054).
#[test]
fn update_changes_the_settings_given_and_refuses_values_out_of_range() {
    covers!("SEC-054", "CON-023");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let _ = rig.engine.take_changes();
    let updated = rig
        .confirmed(
            "connections.update",
            &json!({
                "connection": id,
                "name": "Renamed",
                "colour": 3,
                "notes": "a note",
                "environment": "production",
                "quota_project": {"kind": "project", "project_id": "demo-other"},
                "request_concurrency": 4,
            }),
            "demo-project",
        )
        .unwrap();
    assert_eq!(updated["connection"]["name"], "Renamed");
    assert_eq!(updated["connection"]["colour"], 3);
    assert_eq!(updated["connection"]["environment"], "production");
    assert_eq!(
        updated["connection"]["quota_project"],
        json!({"kind": "project", "project_id": "demo-other"})
    );
    assert_eq!(updated["previous"]["name"], "demo-project");
    assert!(rig.engine.take_changes().connections.changed.contains(&id));
    for wrong in [
        json!({ "connection": id, "colour": 9 }),
        json!({ "connection": id, "request_concurrency": 0 }),
        json!({ "connection": id, "name": " " }),
        json!({ "connection": id, "environment": "local" }),
    ] {
        assert_eq!(
            rig.run("connections.update", &wrong)
                .unwrap_err()
                .category(),
            Category::InvalidInput,
            "{wrong}"
        );
    }
    let unknown_field = rig.run(
        "connections.update",
        &json!({ "connection": id, "project_id": "demo-other" }),
    );
    assert_eq!(
        unknown_field.unwrap_err().category(),
        Category::InvalidInput
    );
    assert_eq!(
        code(rig.run(
            "connections.update",
            &json!({ "connection": "33333333-0000-4000-8000-000000000009", "name": "x" })
        )),
        "connections.unknown"
    );
    assert_eq!(
        code(rig.run(
            "connections.update",
            &json!({ "connection": "not-an-id", "name": "x" })
        )),
        "connections.id_invalid"
    );
    let rig = rig.restarted(&WITH_VAULT);
    let listed = &rig.list()[0];
    assert_eq!(listed["name"], "Renamed");
    assert_eq!(listed["notes"], "a note");
    assert_eq!(listed["request_concurrency"], 4);
}

/// The view of a key connection gives the last four characters of the key's ID, which tell two
/// keys of one service account apart in the switcher, and never more of it; after a restart,
/// read from the vault, it is the same. Nothing of it is written by `Debug` (CON-108).
#[test]
fn the_view_of_a_key_gives_the_end_of_its_id_and_no_more() {
    covers!("CON-108");
    let rig = rig();
    let added = rig.add_key(&json!({}));
    assert_eq!(added["connection"]["key_ending"], "cdef");
    let shown = added.to_string();
    assert!(!shown.contains("0123456789abcdef"), "{shown}");
    let token = rig.add_token(&json!({}));
    assert_eq!(token["connection"]["key_ending"], Value::Null);
    let rig = rig.restarted(&WITH_VAULT);
    let key = rig
        .list()
        .into_iter()
        .find(|view| view["method"] == "service_account_key")
        .unwrap();
    assert_eq!(key["key_ending"], "cdef");

    let ending = super::KeyEnding::of("0123456789abcdef").unwrap();
    assert_eq!(ending.shown(), "cdef");
    assert!(!format!("{ending:?}").contains("cdef"));
    assert!(super::KeyEnding::of("abc").is_none());
    assert_eq!(super::KeyEnding::of("é1234").unwrap().shown(), "1234");
}

/// A duplicate shares the credential, which is kept once; removing one of the two keeps the
/// key, removing the last destroys it (CON-054, CON-108).
#[test]
fn a_duplicate_shares_the_key_which_goes_with_the_last_connection() {
    covers!("CON-054", "SEC-124");
    let rig = rig();
    let original = rig.add_key(&json!({}));
    let id = id_of(&original);
    let copy = rig
        .run(
            "connections.duplicate",
            &json!({ "connection": id, "name": "Copy", "read_only": true }),
        )
        .unwrap();
    let copy_id = copy["id"].as_str().unwrap().to_owned();
    assert_eq!(copy["credential"], original["connection"]["credential"]);
    assert_eq!(copy["read_only"], true);
    assert_eq!(copy["state"], json!({"state": "ready"}));
    assert_eq!(rig.stored("credentials"), 1);
    assert_eq!(
        code(rig.write_probe(&copy_id)),
        crate::safety::READ_ONLY.as_str()
    );

    // The confirmation is the connection's name, and its facts say what is lost.
    let refused = rig
        .run("connections.remove", &json!({ "connection": id }))
        .unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(
        refused.fact("confirm_with").unwrap().to_string(),
        "[connection_name]"
    );
    assert_eq!(refused.fact("credential_destroyed"), Some(false.into()));
    assert!(
        !format!("{refused:?}").contains("demo-project"),
        "no name in the error"
    );
    let wrong = rig.confirmed("connections.remove", &json!({ "connection": id }), "Copy");
    assert_eq!(code(wrong), CONFIRMATION_REQUIRED.as_str());
    let removed = rig
        .confirmed(
            "connections.remove",
            &json!({ "connection": id }),
            "demo-project",
        )
        .unwrap();
    assert_eq!(removed["credential_destroyed"], false);
    assert_eq!(rig.stored("credentials"), 1);
    assert!(rig.engine.take_changes().connections.went.contains(&id));
    let removed = rig
        .confirmed(
            "connections.remove",
            &json!({ "connection": copy_id }),
            "Copy",
        )
        .unwrap();
    assert_eq!(removed["credential_destroyed"], true);
    assert_eq!(rig.stored("credentials"), 0);
    assert_eq!(rig.stored("connections"), 0);
    let rig = rig.restarted(&WITH_VAULT);
    assert!(rig.list().is_empty());
}

/// `arrange` names every connection once, with its group; the list follows the order given
/// (CON-061).
#[test]
fn arrange_sets_the_order_and_groups_and_must_name_every_connection() {
    covers!("ARC-030", "CON-061");
    let rig = rig();
    let first = id_of(&rig.add_key(&json!({ "name": "A" })));
    let second = id_of(&rig.add_token(&json!({ "name": "B" })));
    let names = |rig: &Rig| -> Vec<String> {
        rig.list()
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names(&rig), ["A", "B"]);
    let arranged = rig
        .run(
            "connections.arrange",
            &json!({ "order": [
                { "connection": second, "group": "Clients" },
                { "connection": first },
            ]}),
        )
        .unwrap();
    assert_eq!(arranged["previous"][0]["connection"], first);
    assert_eq!(names(&rig), ["B", "A"]);
    assert_eq!(rig.list()[0]["group"], "Clients");
    for incomplete in [
        json!({ "order": [{ "connection": first }] }),
        json!({ "order": [{ "connection": first }, { "connection": first }] }),
        json!({ "order": [
            { "connection": first }, { "connection": second },
            { "connection": "33333333-0000-4000-8000-000000000009" },
        ]}),
    ] {
        assert_eq!(
            code(rig.run("connections.arrange", &incomplete)),
            "connections.arrangement_incomplete",
            "{incomplete}"
        );
    }
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(names(&rig), ["B", "A"]);
}

// ----- replacing and removing credentials ------------------------------------------------------

/// Replacing a key asks for the connection's name when the principals differ, and not when the
/// same account's new key is given; the old key is destroyed and the next request uses the new
/// one (CON-101, CON-054).
#[test]
fn replacing_a_key_confirms_a_new_principal_and_destroys_the_old_key() {
    covers!("CON-101", "CON-054");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({ "name": "Main" })));
    let same = rig
        .run(
            "connections.set_credential",
            &json!({ "connection": id, "key": key_file(ACCOUNT, 23) }),
        )
        .unwrap();
    assert_eq!(same["connection"]["principal"]["shown"], ACCOUNT);
    assert_eq!(rig.stored("credentials"), 1, "the old key is gone");
    let asked = rig
        .run(
            "connections.set_credential",
            &json!({ "connection": id, "key": key_file(OTHER_ACCOUNT, 31) }),
        )
        .unwrap_err();
    assert_eq!(asked.code(), CONFIRMATION_REQUIRED);
    assert_eq!(
        asked.fact("principals").and_then(|v| v.as_text()),
        Some("both_known_differ")
    );
    assert!(
        !format!("{asked:?}").contains("fc-other"),
        "no principal in the error"
    );
    let replaced = rig
        .confirmed(
            "connections.set_credential",
            &json!({ "connection": id, "key": key_file(OTHER_ACCOUNT, 31) }),
            "Main",
        )
        .unwrap();
    assert_eq!(replaced["connection"]["principal"]["shown"], OTHER_ACCOUNT);
    assert_eq!(rig.stored("credentials"), 1);
    // A token of a pasted-token connection replaced by a key: the old principal is unknown.
    let pasted = id_of(&rig.add_token(&json!({ "name": "Pasted" })));
    let asked = rig
        .run(
            "connections.set_credential",
            &json!({ "connection": pasted, "key": key_file(ACCOUNT, 11) }),
        )
        .unwrap_err();
    assert_eq!(
        asked.fact("principals").and_then(|v| v.as_text()),
        Some("old_unknown")
    );
    let both = rig.run(
        "connections.set_credential",
        &json!({ "connection": id, "key": key_file(ACCOUNT, 11), "token": PASTED }),
    );
    assert_eq!(both.unwrap_err().category(), Category::InvalidInput);
    let bad_token = rig.run(
        "connections.set_credential",
        &json!({ "connection": pasted, "token": "   " }),
    );
    assert_eq!(bad_token.unwrap_err().category(), Category::InvalidInput);
}

/// Removing a key removes every connection that uses it, in one step, after the name of the one
/// named is typed; a pasted token is discarded with its connection; a Google sign-in is signed
/// out: revoked first, then deleted with its connections (CON-054, CON-106, SEC-124).
#[test]
fn removing_a_credential_removes_its_connections_and_signs_a_google_account_out() {
    covers!("CON-054", "CON-106", "SEC-124");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({ "name": "Main" })));
    rig.run(
        "connections.add_project",
        &json!({ "from": id, "project_id": "demo-other", "environment": "staging" }),
    )
    .unwrap();
    assert_eq!(rig.list().len(), 2);
    assert_eq!(rig.stored("credentials"), 1);
    let refused = rig
        .run(
            "connections.remove_credential",
            &json!({ "connection": id }),
        )
        .unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(refused.fact("connections"), Some(2_u64.into()));
    let removed = rig
        .confirmed(
            "connections.remove_credential",
            &json!({ "connection": id }),
            "Main",
        )
        .unwrap();
    assert_eq!(removed["removed"].as_array().unwrap().len(), 2);
    assert_eq!(rig.stored("credentials"), 0);
    assert!(rig.list().is_empty());
    assert_eq!(
        code(rig.write_probe(&id)),
        crate::safety::UNKNOWN_CONNECTION.as_str()
    );

    let pasted = id_of(&rig.add_token(&json!({ "name": "Pasted" })));
    rig.confirmed(
        "connections.remove_credential",
        &json!({ "connection": pasted }),
        "Pasted",
    )
    .unwrap();
    assert!(rig.list().is_empty());

    // A Google sign-in saved by an earlier run has its source again.
    let signed_in = seed_google_sign_in(&rig.source);
    let rig = rig.restarted(&WITH_VAULT);
    let listed = rig.list();
    assert_eq!(listed[0]["state"], json!({"state": "ready"}));
    // Removing the connection alone keeps the sign-in (CON-054, CON-132).
    let refused = rig
        .run("connections.remove", &json!({ "connection": signed_in }))
        .unwrap_err();
    assert_eq!(refused.fact("google_sign_in_stays"), Some(true.into()));
    // Removing its credential is signing out (CON-106).
    let refused = rig
        .run(
            "connections.remove_credential",
            &json!({ "connection": signed_in }),
        )
        .unwrap_err();
    assert_eq!(refused.fact("revokes"), Some(true.into()));
    let signed_out = rig
        .confirmed(
            "connections.remove_credential",
            &json!({ "connection": signed_in }),
            "Signed in",
        )
        .unwrap();
    assert_eq!(signed_out["revocation"], "confirmed");
    assert_eq!(signed_out["removed"], json!([signed_in]));
    assert_eq!(rig.stored("credentials"), 0);
    assert!(rig.list().is_empty());
}

/// A pasted token given to other connections, by adding another project with it and by
/// duplicating, is one credential: removing it from any of them names every connection that
/// holds it, removes them all, and leaves no copy of the token in the driver (CON-109, CON-054).
#[test]
fn removing_a_pasted_token_removes_every_connection_that_holds_it() {
    covers!("CON-109", "CON-054");
    for named in 0..3 {
        let rig = rig();
        let first = id_of(&rig.add_token(&json!({ "name": "First" })));
        let second = id_of(
            &rig.run(
                "connections.add_project",
                &json!({ "from": first, "project_id": "demo-other", "name": "Second",
                         "environment": "staging" }),
            )
            .unwrap(),
        );
        let third = rig
            .run(
                "connections.duplicate",
                &json!({ "connection": second, "name": "Third" }),
            )
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        // Another token, pasted on its own, is another credential and stays.
        let other = id_of(&rig.add_token(&json!({ "name": "Other" })));
        let holders = [&first, &second, &third];
        let listed = rig.list();
        let token_of = |id: &str| {
            listed
                .iter()
                .find(|view| view["id"] == id)
                .map(|view| view["credential"].clone())
                .unwrap()
        };
        assert!(token_of(&first).is_string());
        for holder in holders {
            assert_eq!(
                token_of(holder),
                token_of(&first),
                "grouped as one credential"
            );
        }
        assert_ne!(token_of(&other), token_of(&first));

        let (id, name) = [(&first, "First"), (&second, "Second"), (&third, "Third")][named];
        let refused = rig
            .run(
                "connections.remove_credential",
                &json!({ "connection": id }),
            )
            .unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
        assert_eq!(refused.fact("connections"), Some(3_u64.into()), "{name}");
        assert_eq!(refused.fact("credential_destroyed"), Some(true.into()));
        let removed = rig
            .confirmed(
                "connections.remove_credential",
                &json!({ "connection": id }),
                name,
            )
            .unwrap();
        let mut gone: Vec<&str> = removed["removed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap())
            .collect();
        gone.sort_unstable();
        let mut expected: Vec<&str> = holders.iter().map(|id| id.as_str()).collect();
        expected.sort_unstable();
        assert_eq!(gone, expected, "{name}");
        let left: Vec<Value> = rig.list();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0]["id"], other.as_str());
        let net = rig.engine.local().net();
        for holder in holders {
            let held = RecordId::parse(holder).unwrap();
            assert!(
                block_on(crate::commands::connections::add::pasted_token(net, &held))
                    .unwrap()
                    .is_none(),
                "no driver entry holds the token: {name}"
            );
        }
        let kept = RecordId::parse(&other).unwrap();
        assert!(
            block_on(crate::commands::connections::add::pasted_token(net, &kept))
                .unwrap()
                .is_some()
        );
    }
}

/// Writes a Google sign-in connection as an earlier run would have, and returns its ID.
fn seed_google_sign_in(source: &Source) -> String {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(5)),
        clock: Arc::new(FakeClock::default()),
    };
    let id = RecordId::parse("33333333-0000-4000-8000-0000000000aa").unwrap();
    let credential = RecordId::parse("11111111-0000-4000-8000-0000000000aa").unwrap();
    block_on(async {
        let mut store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        let keeper = firecraft_store::keeping::Keeper::new(&store, CredentialHome::Vault).unwrap();
        let record = ConnectionRecord::new(
            id.clone(),
            String::from("Signed in"),
            String::from("demo-project"),
            Kind::GoogleSignIn,
            Environment::Development,
            Some(String::from("someone@example.com")),
            Some(credential.clone()),
        );
        let sign_in = CredentialRecord::GoogleSignIn(GoogleSignInRecord {
            id: credential.clone(),
            client: RecordId::parse("22222222-0000-4000-8000-000000000001").unwrap(),
            client_id: String::new(),
            sub: String::from("1"),
            email: String::from("someone@example.com"),
            scopes: Vec::new(),
            refresh_token: Secret::new(SecretBytes::new(b"synthetic".to_vec())),
        });
        keeper
            .save(&mut store, &id, record, Some((credential, sign_in)))
            .await
            .unwrap();
    })
    .unwrap();
    id.as_str().to_owned()
}

// ----- another project, and the project listing ------------------------------------------------

/// Another project reached with a saved connection's key shares the key; a pasted token is
/// given to the new connection too (CON-014, CON-024).
#[test]
fn another_project_shares_the_credential_of_the_connection_it_comes_from() {
    covers!("CON-014", "CON-024");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let other = rig
        .run(
            "connections.add_project",
            &json!({ "from": id, "project_id": "demo-other", "environment": "staging" }),
        )
        .unwrap();
    assert_eq!(other["connection"]["project_id"], "demo-other");
    assert_eq!(other["connection"]["principal"]["shown"], ACCOUNT);
    assert_eq!(rig.stored("credentials"), 1);
    let pasted = id_of(&rig.add_token(&json!({})));
    let shared = rig
        .run(
            "connections.add_project",
            &json!({ "from": pasted, "project_id": "demo-other", "environment": "staging" }),
        )
        .unwrap();
    assert_eq!(shared["connection"]["state"], json!({"state": "ready"}));
    assert_eq!(
        code(rig.run(
            "connections.add_project",
            &json!({ "from": "33333333-0000-4000-8000-000000000009", "project_id": "demo-other" })
        )),
        "connections.unknown"
    );
}

/// The listing names each project the credential reaches, says which have a connection, and
/// marks a connection whose project it no longer names, without removing it (CON-024, CON-110).
#[test]
fn the_project_listing_marks_a_connection_whose_project_is_gone() {
    covers!("CON-024", "CON-110");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let listed = rig
        .run("projects.list", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(listed["complete"], true);
    let projects = listed["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 2);
    let added: Vec<bool> = projects
        .iter()
        .map(|p| p["added"].as_bool().unwrap())
        .collect();
    assert_eq!(added, [false, true], "demo-other, then demo-project");
    assert!(listed["gone"].as_array().unwrap().is_empty());
    rig.google.set(|state| {
        state.known.remove("demo-project");
    });
    let listed = rig
        .run("projects.list", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(listed["gone"], json!([id]));
    assert_eq!(rig.list()[0]["project_gone"], true);
    assert_eq!(rig.list().len(), 1, "marked, not removed");
}

/// A connection says when it was added and when its credential was last used, both kept with
/// it: adding and testing write the last use at once, a listing within the hour after holds it in
/// memory only; a duplicate is added when it is made and not used yet (SEC-009).
#[test]
fn a_connection_says_when_it_was_added_and_last_used() {
    covers!("SEC-009");
    let rig = rig();
    let start = "2025-12-19T00:00:00.000Z";
    let id = id_of(&rig.add_key(&json!({})));
    let listed = rig.list();
    assert_eq!(listed[0]["added"], start);
    // Adding tests the connection, which uses its credential.
    assert_eq!(listed[0]["last_used"], start);
    rig.clock.advance(std::time::Duration::from_secs(90));
    rig.run("connections.test", &json!({ "connection": id }))
        .unwrap();
    let listed = rig.list();
    assert_eq!(listed[0]["added"], start, "added does not move");
    assert_eq!(listed[0]["last_used"], "2025-12-19T00:01:30.000Z");
    rig.clock.advance(std::time::Duration::from_secs(60));
    rig.run("projects.list", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(rig.list()[0]["last_used"], "2025-12-19T00:02:30.000Z");
    let copy = rig
        .run(
            "connections.duplicate",
            &json!({ "connection": id, "name": "Copy" }),
        )
        .unwrap();
    let copy = copy["id"].as_str().unwrap().to_owned();
    let listed = rig.list();
    let copied = listed
        .iter()
        .find(|view| view["id"] == copy.as_str())
        .unwrap();
    assert_eq!(copied["added"], "2025-12-19T00:02:30.000Z");
    assert_eq!(copied["last_used"], Value::Null, "not used yet");
    // The test's use was written at once; the listing a minute later was not, by the hour's rule.
    let rig = rig.restarted(&WITH_VAULT);
    let listed = rig.list();
    let first = listed
        .iter()
        .find(|view| view["id"] == id.as_str())
        .unwrap();
    assert_eq!(first["added"], start);
    assert_eq!(first["last_used"], "2025-12-19T00:01:30.000Z");
    let copied = listed
        .iter()
        .find(|view| view["id"] == copy.as_str())
        .unwrap();
    assert_eq!(copied["last_used"], Value::Null);
}

/// While a connection is used, its last use is written at most once an hour, on a task of its
/// own: a request never waits for the store, and the store is not written on every request
/// (SEC-009).
#[test]
fn the_last_use_is_written_at_most_once_an_hour_while_the_connection_is_used() {
    covers!("SEC-009");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let committed = |rig: &Rig| rig.source.kv.committed();
    let before = committed(&rig);
    for _ in 0..3 {
        rig.clock.advance(std::time::Duration::from_secs(10 * 60));
        rig.run("projects.list", &json!({ "connection": id }))
            .unwrap();
    }
    assert_eq!(committed(&rig), before, "nothing written within the hour");
    assert_eq!(rig.list()[0]["last_used"], "2025-12-19T00:30:00.000Z");
    rig.clock.advance(std::time::Duration::from_secs(30 * 60));
    rig.run("projects.list", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(
        committed(&rig),
        before + 1,
        "one write, an hour after the last"
    );
    rig.clock.advance(std::time::Duration::from_secs(60));
    rig.run("projects.list", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(committed(&rig), before + 1, "and none in the next hour");
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(rig.list()[0]["last_used"], "2025-12-19T01:00:00.000Z");
    // The hour counts from the time the record keeps, across the restart.
    rig.clock.advance(std::time::Duration::from_secs(2 * 3600));
    rig.run("projects.list", &json!({ "connection": id }))
        .unwrap();
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(rig.list()[0]["last_used"], "2025-12-19T02:00:00.000Z");
}

/// A write of the last use that fails fails nothing: the listing and the test that used the
/// connection succeed, the time is held in memory, and the failure is logged (SEC-009).
#[test]
fn a_last_use_that_cannot_be_written_fails_no_request() {
    covers!("SEC-009");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    rig.clock.advance(std::time::Duration::from_secs(2 * 3600));
    let refused = || {
        Error::new(
            Category::Internal,
            firecraft_model::error_code!("fake.kv.refused"),
        )
    };
    rig.source
        .kv
        .faults()
        .fail_next(firecraft_ports::fakes::FakeKvStore::WRITE, refused());
    let listed = rig.run("projects.list", &json!({ "connection": id }));
    assert!(listed.is_ok(), "{listed:?}");
    assert_eq!(rig.list()[0]["last_used"], "2025-12-19T02:00:00.000Z");
    assert!(
        rig.logged().contains("last use not saved"),
        "{}",
        rig.logged()
    );

    rig.clock.advance(std::time::Duration::from_secs(60));
    rig.source
        .kv
        .faults()
        .fail_next(firecraft_ports::fakes::FakeKvStore::WRITE, refused());
    let tested = rig.run("connections.test", &json!({ "connection": id }));
    assert!(tested.is_ok(), "{tested:?}");
    assert_eq!(rig.list()[0]["last_used"], "2025-12-19T02:01:00.000Z");
}

// ----- who may call ----------------------------------------------------------------------------

/// Every command that changes connections or credentials is the interface's and the CLI's
/// alone; listing, testing and the project listing are open to every caller (ARC-039).
#[test]
fn changing_connections_is_interactive_only() {
    covers!("ARC-039");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let changing = [
        "connections.add_service_account",
        "connections.add_access_token",
        "connections.add_project",
        "connections.set_credential",
        "connections.save_credential",
        "connections.update",
        "connections.duplicate",
        "connections.arrange",
        "connections.remove",
        "connections.remove_credential",
        "connections.google_client.set",
        "connections.google_client.remove",
        "connections.add_google",
        "connections.grant_scopes",
        "connections.answer_sign_in",
        "connections.add_gcloud",
        "connections.confirm_gcloud_location",
        "connections.answer_gcloud",
        "connections.confirm_principal",
        "connections.switch_principal",
        "connections.add_emulator",
        "connections.resources.add",
        "connections.resources.remove",
        "connections.read_only_marks.set",
    ];
    for spec in rig.engine.registry().specs() {
        let meta = spec.meta();
        if meta.id.as_str().starts_with("connections.") {
            assert_eq!(
                meta.interactive_only,
                changing.contains(&meta.id.as_str()),
                "{}",
                meta.id
            );
        }
    }
    let refused = rig.run_as(
        Caller::Script,
        "connections.remove",
        &json!({ "connection": id }),
        Some("demo-project"),
    );
    assert_eq!(code(refused), crate::safety::INTERACTIVE_ONLY.as_str());
    for caller in [Caller::Script, Caller::Automation] {
        assert!(
            rig.run_as(caller, "connections.list", &json!({}), None)
                .is_ok()
        );
        assert!(
            rig.run_as(
                caller,
                "connections.test",
                &json!({ "connection": id }),
                None
            )
            .is_ok()
        );
    }
}

/// `store.open` opens the store and reports its state; the connections are read with it.
#[test]
fn opening_the_store_reads_the_connections() {
    covers!("LOC-017");
    let rig = rig();
    let opened = rig.run("store.open", &json!({})).unwrap();
    assert_eq!(opened["state"], "ready");
    assert_eq!(opened["created"], true);
    rig.add_key(&json!({}));
    let rig = rig.restarted(&WITH_VAULT);
    let opened = rig.run("store.open", &json!({})).unwrap();
    assert_eq!(opened["created"], false);
    assert!(rig.engine.take_changes().connections.reloaded);
    let summary = rig.run("data.summary", &json!({})).unwrap();
    assert_eq!(summary["families"][1]["records"], 1);
    assert_eq!(summary["families"][1]["unreadable"], 0);
}

// ----- the join adapter ------------------------------------------------------------------------

/// Polls `future`, running the spawner's tasks between polls, as the engine's runtime would.
fn drive<F: std::future::Future>(spawner: &FakeSpawner, future: F) -> F::Output {
    let mut future = Box::pin(future);
    for _ in 0..100 {
        if let Some(output) = block_on(future.as_mut()) {
            return output;
        }
        spawner.run_until_stalled();
    }
    panic!("the future never ended");
}

/// The join adapter asks the driver for the scopes of the request's row with the connection's
/// access: a read-only connection's Cloud Storage object request gets a read-only token, a
/// writable one's a token that writes; a host without a row is refused before anything is sent
/// (CON-013, SEC-008).
#[test]
fn the_join_adapter_asks_for_the_scopes_of_the_row_with_the_connections_access() {
    covers!("CON-013", "SEC-008");
    use super::join::{Joined, Quota, UNKNOWN_SERVICE};
    use firecraft_ports::{DestinationClass, Method as Verb, Url};
    use firecraft_store::records::ServiceAccountKeyRecord;

    for (access, expected) in [
        (
            Access::ReadOnly,
            firecraft_auth::scopes::DEVSTORAGE_READ_ONLY,
        ),
        (
            Access::ReadWrite,
            firecraft_auth::scopes::DEVSTORAGE_READ_WRITE,
        ),
    ] {
        let google = Google::knowing(&["demo-project"]);
        let spawner = FakeSpawner::new();
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
        let signer = FakeSigner::new();
        let net = super::Net::new(
            Arc::new(clock),
            Arc::new(spawner.clone()),
            Some(NetworkPorts {
                http: Arc::new(google.clone()),
                signer: Arc::new(signer.clone()),
                policy: EgressPolicy::fixed(),
                google: None,
                gcloud: None,
                emulators: crate::connections::emulators::EmulatorReach::without_locators(
                    firecraft_ports::PlatformKind::Desktop,
                ),
            }),
        );
        let key = drive(
            &spawner,
            firecraft_auth::import_key_file(
                SecretBytes::new(key_file(ACCOUNT, 11).into_bytes()),
                &signer,
            ),
        )
        .unwrap();
        let random = FakeRandom::with_seed(9);
        let id = RecordId::new(&random).unwrap();
        let credential_id = RecordId::new(&random).unwrap();
        let mut record = ConnectionRecord::new(
            id.clone(),
            String::from("demo"),
            String::from("demo-project"),
            Kind::ServiceAccountKey,
            Environment::Development,
            Some(String::from(ACCOUNT)),
            Some(credential_id),
        );
        record.read_only = access == Access::ReadOnly;
        // The bucket its objects are read from is in its resource set: a credentialed request to
        // a bucket outside it is refused at the port (SEC-027).
        record
            .resource_set
            .push(firecraft_store::records::ResourceSetEntry {
                kind: firecraft_store::records::ResourceSetKind::Bucket,
                name: String::from("demo-bucket"),
                mark: firecraft_store::records::ResourceMark::Discovered,
            });
        let credential = CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord::of(&key));
        net.attach(&record, Some(&credential));
        let joined = Joined {
            driver: (*net.driver).clone(),
            http: Arc::new(google.clone()),
            connection: id,
            access: super::access(&record),
            quota: Quota::of(&record),
            gate: super::limit::Gate::new(record.request_concurrency),
            uses: None,
            scope: super::resources::scope_of(&record),
        };
        let request = |url: &str| {
            HttpRequest::new(
                DestinationClass::RealProject,
                Verb::Get,
                Url::parse(url).unwrap(),
            )
            .unwrap()
        };
        let objects = request("https://storage.googleapis.com/storage/v1/b/demo-bucket/o");
        drive(&spawner, joined.send(objects)).unwrap();
        let asked = asked_sets(&google);
        assert_eq!(
            asked,
            BTreeSet::from([BTreeSet::from([String::from(expected)])]),
            "{access:?}"
        );
        let before = google.received().len();
        let unknown = request("https://www.googleapis.com/discovery/v1/apis");
        let refused = drive(&spawner, joined.send(unknown)).err().unwrap();
        assert_eq!(refused.code(), UNKNOWN_SERVICE);
        assert_eq!(google.received().len(), before, "nothing sent");
    }
}

// ----- the last test of each connection --------------------------------------------------------

/// The time the rig's clock reads, as the last test gives it.
const RIG_TIME: &str = "2025-12-19T00:00:00.000Z";

/// The test at the end of an add and `connections.test` are each kept as the connection's last
/// test, with the engine's time, and every listing gives it; a connection added without a test
/// has none (CON-002, UX-361).
#[test]
fn the_last_test_is_kept_from_the_add_and_from_each_test() {
    covers!("CON-002");
    let rig = rig();
    let added = rig.add_key(&json!({ "name": "Tested" }));
    let id = id_of(&added);
    let last = &added["connection"]["last_test"];
    assert_eq!(last["at"], RIG_TIME);
    assert_eq!(last["test"], added["test"], "the add's own test");
    assert_eq!(rig.list()[0]["last_test"], *last);

    // A test replaces the last one: here every service is now refused.
    rig.google.set(|state| state.deny_probes = true);
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    let last = &tested["connection"]["last_test"];
    assert_eq!(last["at"], RIG_TIME);
    assert_eq!(last["test"], tested["test"]);
    assert_eq!(last["test"]["services"][0]["outcome"], "refused");
    let listed = rig.list();
    let kept = listed
        .iter()
        .find(|view| view["id"] == id.as_str())
        .unwrap();
    assert_eq!(kept["last_test"], *last);
}

/// A new credential forgets the last test, since it was not of that credential; the next token
/// of a pasted-token connection is no replacement and keeps it (CON-101, UX-361).
#[test]
fn a_replaced_credential_forgets_the_last_test_and_the_next_token_keeps_it() {
    covers!("CON-101");
    let rig = rig();
    let key = id_of(&rig.add_key(&json!({ "name": "Main" })));
    let replaced = rig
        .run(
            "connections.set_credential",
            &json!({ "connection": key, "key": key_file(ACCOUNT, 23) }),
        )
        .unwrap();
    assert_eq!(replaced["connection"]["last_test"], Value::Null);
    assert_eq!(rig.list()[0]["last_test"], Value::Null);

    let pasted = id_of(&rig.add_token(&json!({ "name": "Pasted" })));
    let next = rig
        .run(
            "connections.set_credential",
            &json!({ "connection": pasted, "token": "synthetic-next-token" }),
        )
        .unwrap();
    assert_eq!(next["connection"]["last_test"]["at"], RIG_TIME);
    // A key in place of the pasted token is a replacement.
    let keyed = rig
        .confirmed(
            "connections.set_credential",
            &json!({ "connection": pasted, "key": key_file(ACCOUNT, 11) }),
            "Pasted",
        )
        .unwrap();
    assert_eq!(keyed["connection"]["last_test"], Value::Null);
}

/// The last test lives in memory alone: it goes with its connection, and a restart begins with
/// none (CON-054, UX-361).
#[test]
fn the_last_test_goes_with_its_connection_and_with_the_run() {
    covers!("CON-054");
    let rig = rig();
    let first = id_of(&rig.add_key(&json!({ "name": "First" })));
    let second = id_of(&rig.add_key(&json!({ "name": "Second" })));
    rig.confirmed(
        "connections.remove",
        &json!({ "connection": first }),
        "First",
    )
    .unwrap();
    let listed = rig.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], second.as_str());
    assert_eq!(listed[0]["last_test"]["at"], RIG_TIME);

    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(rig.list()[0]["last_test"], Value::Null);
    // Nothing of a test is stored: the record is the same before and after one.
    let before = rig.stored("connections");
    rig.run("connections.test", &json!({ "connection": second }))
        .unwrap();
    assert_eq!(rig.stored("connections"), before);
    assert_eq!(rig.list()[0]["last_test"]["at"], RIG_TIME);
}

/// Erasing all data forgets every connection held in memory: the book, the safety policy's
/// marks and the token driver's entries, a pasted token's included (SEC-092, CON-054).
#[test]
fn erasing_all_data_forgets_every_connection_and_its_token() {
    covers!("SEC-092", "CON-054");
    let rig = rig();
    let key = id_of(&rig.add_key(&json!({ "name": "Key" })));
    let pasted = id_of(&rig.add_token(&json!({ "name": "Pasted" })));
    let net = rig.engine.local().net();
    for id in [&key, &pasted] {
        assert!(net.marks.get(id).is_some());
    }
    rig.confirmed("data.erase_all", &json!({}), "erase")
        .unwrap();
    assert!(rig.list().is_empty());
    for id in [&key, &pasted] {
        assert!(net.marks.get(id).is_none(), "no mark is left");
        let held = block_on(net.driver.with_token(
            &RecordId::parse(id).unwrap(),
            firecraft_auth::scopes::ScopeSet::NONE,
            |_, _, _| (),
        ))
        .unwrap();
        assert_eq!(
            held.unwrap_err().code(),
            firecraft_auth::driver::UNKNOWN_CONNECTION,
            "no driver entry is left"
        );
    }
}

mod carry;
mod confirming;
mod followups;

mod transfers;

mod resources;

mod local_data;
mod removal;
mod saved_work;
mod texts;
mod vault;

/// While the source before still answers requests, they count for the credential it is of: its number
/// ends only after the source is gone (SEC-009, CON-101).
#[test]
fn the_uses_of_a_credential_end_after_its_source() {
    covers!("SEC-009", "CON-101");
    use firecraft_auth::ScopeSet;
    use firecraft_auth::cache::{Renewal, RenewalFailure};
    use firecraft_auth::source::{Obtained, TokenSource};
    use firecraft_auth::token_info::CredentialKind;

    /// A source that says, when it goes, whether its credential was still the one in use.
    struct Before {
        uses: Arc<super::uses::Uses>,
        id: RecordId,
        credential: super::uses::Credential,
        in_use: Arc<Mutex<Option<bool>>>,
    }
    impl Drop for Before {
        fn drop(&mut self) {
            let in_use = self.uses.is(&self.id, self.credential);
            *self.in_use.lock().unwrap() = Some(in_use);
        }
    }
    impl TokenSource for Before {
        fn renewal(&self) -> Renewal {
            Renewal::Never
        }
        fn kind(&self) -> CredentialKind {
            CredentialKind::PastedToken
        }
        fn obtain(&self, _: ScopeSet) -> BoxFuture<'_, Result<Obtained, RenewalFailure>> {
            Box::pin(std::future::pending())
        }
    }

    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let net = super::Net::new(Arc::new(clock), Arc::new(FakeSpawner::new()), None);
    let id = RecordId::new(&FakeRandom::with_seed(9)).unwrap();
    let mut record = ConnectionRecord::new(
        id.clone(),
        String::from("demo"),
        String::from("demo-project"),
        Kind::PastedToken,
        Environment::Development,
        None,
        None,
    );
    // With a next source, and without one.
    for next in [Kind::PastedToken, Kind::GoogleSignIn] {
        record.method = next;
        let credential = net.uses.now(&id);
        let in_use = Arc::new(Mutex::new(None));
        let before = Before {
            uses: Arc::clone(&net.uses),
            id: id.clone(),
            credential,
            in_use: Arc::clone(&in_use),
        };
        net.driver.add(id.clone(), Arc::new(before));
        net.replace(&record, None);
        assert_eq!(*in_use.lock().unwrap(), Some(true), "{next:?}");
        assert!(!net.uses.is(&id, credential));
    }
}
