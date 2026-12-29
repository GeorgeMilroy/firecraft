//! The `gcloud` commands on the fakes of the ports: `gcloud` is played by `FakeProcess` over a
//! made-up Linux file system, Google by [`Google`], an HTTP client that answers token
//! information, the project listing and the probes of the connection test. Every token and
//! address here is made up when the test runs.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the counts here are small and fixed by the test"
)]

use std::future::poll_fn;
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::time::Duration;

use firecraft_auth::gcloud::{PRINT_TOKEN_ARGS, VERSION_ARGS};
use firecraft_model::{Category, Error, UtcTime};
use firecraft_ports::fakes::{
    FakeClock, FakeLogSink, FakeProcess, FakeRandom, FakeSigner, FakeSpawner, block_on,
};
use firecraft_ports::system::process::{
    EntryFacts, Fingerprint, LocationFacts, NamedFile, Owner, SearchInputs, SignInFiles, codes,
};
use firecraft_ports::{
    BodyStream, BoxFuture, EgressPolicy, HostSystem, HttpClient, HttpRequest, HttpResponse, Logger,
    ProgramLocation,
};
use firecraft_store::keeping::CredentialHome;
use firecraft_store::layout::RECORDS;
use firecraft_store::{Fencing, M1_FAMILIES};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::GcloudPorts;
use crate::commands;
use crate::connections::NetworkPorts;
use crate::connections::view::Tag;
use crate::store_tests::{AsJson, Source, new_source, plaintexts};
use crate::{CONFIRMATION_REQUIRED, Caller, Engine, Given, Options, Ports, StorePorts};

mod giving;

const FOLDER: &str = "/home/someone/google-cloud-sdk/bin";
const GCLOUD: &str = "/home/someone/google-cloud-sdk/bin/gcloud";
const VERSION: &[u8] = br#"{"Google Cloud SDK": "500.0.0"}"#;
const USER: &str = "someone@example.com";
const OTHER_USER: &str = "another@example.com";
const ROBOT: &str = "robot@demo-project.iam.gserviceaccount.com";
const SECRET_ERROR: &str = "synthetic-stderr-that-must-not-show";

// ----- Google, played by a fake ----------------------------------------------------------------

/// What token information answers.
#[derive(Clone, Debug)]
enum Info {
    /// A token of this address, with the seconds left.
    Of(&'static str),
    /// No address.
    NoAddress,
    /// A refusal.
    Fails,
}

/// A request as Google received it.
#[derive(Clone, Debug)]
struct Received {
    method: String,
    host: String,
    path: String,
    query: Option<String>,
    authorization: Option<String>,
    user_project: Option<String>,
    body: Vec<u8>,
}

struct GoogleState {
    info: Info,
    received: Vec<Received>,
    /// Whether an answer waits until this is taken back, and who waits for it.
    holds: bool,
    waiting: Vec<Waker>,
}

#[derive(Clone)]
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

impl Google {
    fn new(info: Info) -> Self {
        Self {
            state: Arc::new(Mutex::new(GoogleState {
                info,
                received: Vec::new(),
                holds: false,
                waiting: Vec::new(),
            })),
        }
    }

    fn answer_info(&self, info: Info) {
        self.state.lock().unwrap().info = info;
    }

    fn holds(&self, holds: bool) {
        let waiting = {
            let mut state = self.state.lock().unwrap();
            state.holds = holds;
            std::mem::take(&mut state.waiting)
        };
        for waker in waiting {
            waker.wake();
        }
    }

    fn received(&self) -> Vec<Received> {
        self.state.lock().unwrap().received.clone()
    }

    fn token_info_calls(&self) -> Vec<Received> {
        self.received()
            .into_iter()
            .filter(|r| r.path == "/tokeninfo")
            .collect()
    }

    fn answer(&self, request: &HttpRequest) -> HttpResponse {
        let mut state = self.state.lock().unwrap();
        let url = request.url();
        let header = |name: &str| {
            request
                .headers()
                .iter()
                .find(|header| header.name() == name)
                .map(|header| String::from_utf8_lossy(header.value()).into_owned())
        };
        let host = url.host_str().unwrap_or_default().to_owned();
        let path = url.path().to_owned();
        state.received.push(Received {
            method: request.method().as_str().to_owned(),
            host: host.clone(),
            path: path.clone(),
            query: url.query().map(str::to_owned),
            authorization: header("authorization"),
            user_project: header("x-goog-user-project"),
            body: request.body().to_vec(),
        });
        if host == "oauth2.googleapis.com" && path == "/tokeninfo" {
            return match &state.info {
                Info::Of(email) => {
                    response(200, &format!(r#"{{"expires_in":3599,"email":"{email}"}}"#))
                }
                Info::NoAddress => response(200, r#"{"expires_in":3599}"#),
                Info::Fails => response(400, r#"{"error":"invalid_token"}"#),
            };
        }
        if host == "firebase.googleapis.com" && path == "/v1beta1/projects" {
            return response(
                200,
                r#"{"results":[{"projectId":"demo-project","displayName":"Demo","state":"ACTIVE"}]}"#,
            );
        }
        if path.contains("/projects/demo-project") || path.contains("/projects/123456789012") {
            if host == "firebase.googleapis.com" {
                return response(
                    200,
                    r#"{"projectId":"demo-project","projectNumber":"123456789012"}"#,
                );
            }
            return response(200, "{}");
        }
        response(404, r#"{"error":{"code":404,"status":"NOT_FOUND"}}"#)
    }
}

impl HttpClient for Google {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let answered = firecraft_ports::http::admit(&EgressPolicy::fixed(), &request)
            .map(|_| self.answer(&request));
        let mut answered = Some(answered);
        Box::pin(poll_fn(move |context| {
            let mut state = self.state.lock().unwrap();
            if state.holds {
                state.waiting.push(context.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(answered.take().expect("polled once after it is ready"))
        }))
    }
}

// ----- gcloud, played by FakeProcess -----------------------------------------------------------

fn fingerprint(size: u64) -> Fingerprint {
    Fingerprint {
        owner: Some(1000),
        mode: 0o755,
        size,
        modified: Some(1_766_102_400_000_000_123),
    }
}

/// The facts of the user's own `gcloud`, of `size` bytes.
fn facts(size: u64) -> LocationFacts {
    let entry = |owner| EntryFacts {
        owner,
        writable_by_everyone: false,
        writable_by_group: false,
    };
    LocationFacts {
        real_path: ProgramLocation::new(HostSystem::Linux, GCLOUD).unwrap(),
        ownership: Some((
            entry(Owner::User),
            vec![
                entry(Owner::User),
                entry(Owner::User),
                entry(Owner::User),
                entry(Owner::Root),
                entry(Owner::Root),
            ],
        )),
        fingerprint: fingerprint(size),
    }
}

/// A Linux machine whose `PATH` holds the user's `gcloud`.
fn machine() -> FakeProcess {
    let process = FakeProcess::new();
    process.set_inputs(SearchInputs {
        system: HostSystem::Linux,
        path: Some(FOLDER.to_owned()),
        home: None,
    });
    process.put_file(GCLOUD, facts(4096));
    process
}

fn prints(process: &FakeProcess, token: &str) {
    process.script(
        PRINT_TOKEN_ARGS,
        Some(0),
        format!("{token}\n").as_bytes(),
        b"",
    );
}

// ----- the rig ---------------------------------------------------------------------------------

struct Rig {
    spawner: FakeSpawner,
    clock: FakeClock,
    source: Source,
    process: FakeProcess,
    google: Google,
    engine: Engine,
    logs: FakeLogSink,
}

fn rig_on(source: &Source, process: &FakeProcess, google: &Google, with_process: bool) -> Rig {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let logs = FakeLogSink::new();
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(logs.clone()), Arc::new(clock.clone())),
    };
    let store = StorePorts {
        source: Arc::new(source.clone()),
        random: Arc::new(FakeRandom::with_seed(9)),
        clock: Arc::new(FakeClock::default()),
        fencing: Fencing::Exclusive,
        credentials: CredentialHome::Vault,
    };
    let network = NetworkPorts {
        http: Arc::new(google.clone()),
        signer: Arc::new(FakeSigner::new()),
        policy: EgressPolicy::fixed(),
        google: None,
        gcloud: with_process.then(|| GcloudPorts {
            process: Arc::new(process.clone()),
            system: HostSystem::Linux,
        }),
        emulators: crate::connections::emulators::EmulatorReach::without_locators(
            firecraft_ports::PlatformKind::Desktop,
        ),
    };
    Rig {
        engine: Engine::with_network(
            commands::registry(crate::store_tests::about()).unwrap(),
            ports,
            Some(store),
            Some(network),
            None,
        ),
        spawner,
        clock,
        source: source.clone(),
        process: process.clone(),
        google: google.clone(),
        logs,
    }
}

fn rig() -> Rig {
    rig_on(
        &new_source(),
        &machine(),
        &Google::new(Info::Of(USER)),
        true,
    )
}

impl Rig {
    fn restarted(self) -> Self {
        let (source, process, google) = (
            self.source.clone(),
            self.process.clone(),
            self.google.clone(),
        );
        drop(self);
        rig_on(&source, &process, &google, true)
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
        let mut invocation = self.engine.by(caller).invoke_with(id, params, options);
        self.spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    }

    fn run(&self, id: &str, params: &Value) -> Result<Value, Error> {
        self.run_as(Caller::Interface, id, params, None)
    }

    fn confirmed(&self, id: &str, params: &Value, confirm: &str) -> Result<Value, Error> {
        self.run_as(Caller::Interface, id, params, Some(confirm))
    }

    /// Adds a `gcloud` connection to `demo-project`, tagged Development, through every step;
    /// gives the final output.
    fn add(&self, token: &str) -> Value {
        let decision =
            self.run("connections.add_gcloud", &json!({})).unwrap()["decision"]["id"].clone();
        self.process.script(VERSION_ARGS, Some(0), VERSION, b"");
        prints(&self.process, token);
        let shown = self
            .confirmed(
                "connections.confirm_gcloud_location",
                &json!({ "decision": decision }),
                GCLOUD,
            )
            .unwrap();
        assert_eq!(shown["outcome"], "account_shown", "{shown}");
        // The connection test runs `gcloud` again for the connection's own first token.
        prints(&self.process, &format!("{token}-test"));
        self.run(
            "connections.answer_gcloud",
            &json!({
                "decision": decision,
                "answer": "keep",
                "project_id": "demo-project",
                "environment": "development",
            }),
        )
        .unwrap()
    }

    fn list(&self) -> Vec<Value> {
        self.run("connections.list", &json!({})).unwrap()["connections"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn stored(&self, family: &str) -> usize {
        let prefix = format!("{family}/");
        self.source
            .kv
            .entries(RECORDS)
            .iter()
            .filter(|(key, _)| key.starts_with(prefix.as_bytes()))
            .count()
    }

    fn runs(&self) -> Vec<&'static [&'static str]> {
        self.process
            .runs()
            .into_iter()
            .map(|run| run.args)
            .collect()
    }

    /// Whether `text` is in what the store holds, read in the clear: every record of every
    /// family is opened with the store's own keys and searched as the JSON it was sealed from.
    /// The sealed bytes themselves would not show a token even if one were stored (SEC-010).
    fn store_holds(&self, text: &str) -> bool {
        plaintexts(&self.source)
            .iter()
            .any(|plain| plain.contains(text))
    }
}

/// Writes `text` into a connection record of the store in `source`, sealed as every record is:
/// what a build that stored a token would leave, to show that the search finds it.
fn plant(source: &Source, text: &str) {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(12)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(async {
        let mut store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        store
            .put::<AsJson<1>>(
                firecraft_store::RecordKey::Natural(b"planted".to_vec()),
                json!({ "notes": text }),
            )
            .await
            .unwrap();
    })
    .expect("the store's fakes answer at once");
}

/// The `authorization` value of `token`, put together so that no source line holds one.
fn bearer(token: &str) -> String {
    ["Bearer", token].join(" ")
}

fn code(result: Result<Value, Error>) -> &'static str {
    result.unwrap_err().code().as_str()
}

fn fact(error: &Error, name: &str) -> Option<&'static str> {
    error.fact(name).and_then(|value| value.as_text())
}

/// The list `name` of a refusal for want of a confirmation (SEC-059).
fn asked(error: &Error, name: &str) -> String {
    error.fact(name).unwrap().to_string()
}

fn connection_of(added: &Value) -> Value {
    added["added"]["connection"].clone()
}

// ----- 1. looking is not running ---------------------------------------------------------------

/// Detection asks the port only whether a path is a file and where the sign-in files are: it
/// starts nothing, inspects nothing and sends nothing (CON-126, CON-020, CON-125).
#[test]
fn detecting_starts_nothing_and_looks_at_paths_only() {
    covers!("CON-126", "CON-020", "CON-125");
    let rig = rig();
    rig.process.set_sign_in_files(SignInFiles {
        application_default_credentials: true,
        credentials_file: Some(NamedFile {
            path: "/home/someone/keys/demo.json".to_owned(),
            exists: false,
        }),
    });
    let found = rig.run("connections.detect_gcloud", &json!({})).unwrap();
    assert_eq!(found["found"]["shown"], GCLOUD);
    assert_eq!(found["application_default_credentials"], true);
    assert_eq!(found["credentials_file"]["exists"], false);
    assert_eq!(found["confirmed"], json!([]));
    assert!(rig.process.runs().is_empty(), "nothing started");
    // One question, whether the one candidate is a file: no examination of it.
    assert_eq!(rig.process.looked_at(), [GCLOUD]);
    assert_eq!(rig.process.sign_in_files_asked(), 1);
    assert!(rig.google.received().is_empty(), "no host contacted");
}

/// A program without the `Process` port (the web app) refuses every `gcloud` command with the
/// sentence of the capability (CON-001, spec 002 section 8).
#[test]
fn without_the_process_port_every_gcloud_command_needs_the_desktop_app() {
    covers!("CON-020", "CON-125");
    let rig = rig_on(
        &new_source(),
        &machine(),
        &Google::new(Info::Of(USER)),
        false,
    );
    for (id, params) in [
        ("connections.detect_gcloud", json!({})),
        ("connections.add_gcloud", json!({})),
        ("connections.confirm_gcloud_location", json!({})),
    ] {
        let error = rig.confirmed(id, &params, GCLOUD).unwrap_err();
        assert_eq!(error.code(), super::NEEDS_DESKTOP, "{id}");
        assert_eq!(error.category(), Category::Unsupported);
    }
    assert!(rig.process.runs().is_empty());
}

// ----- 2. the order of adding ------------------------------------------------------------------

/// Each step needs the one before it: examined, confirmed by its full path, checked to be the
/// Google Cloud CLI, a token printed, its account asked for once, shown, and only then kept
/// with a tag, tested and saved (CON-020, CON-021, CON-002, CON-003, SEC-118, SEC-124, SEC-126,
/// SEC-024).
#[test]
fn adding_follows_its_fixed_order() {
    covers!(
        "CON-020", "CON-021", "CON-002", "SEC-118", "SEC-124", "SEC-126", "SEC-024", "SEC-011",
        "CON-003"
    );
    let rig = rig();
    let added = rig.run("connections.add_gcloud", &json!({})).unwrap();
    let decision = added["decision"].clone();
    assert_eq!(decision["asks"], "confirm_location");
    assert_eq!(decision["expires_in_minutes"], 10);
    assert_eq!(decision["location"]["shown"], GCLOUD);
    assert!(decision["real_path"].is_null());
    assert!(rig.process.runs().is_empty(), "examined, not started");

    // Without the full path, or with another text, nothing runs.
    let params = json!({ "decision": decision["id"] });
    let refused = rig
        .run("connections.confirm_gcloud_location", &params)
        .unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(asked(&refused, "confirm_with"), "[gcloud_location]");
    assert_eq!(
        code(rig.confirmed("connections.confirm_gcloud_location", &params, "gcloud")),
        CONFIRMATION_REQUIRED.as_str()
    );
    assert!(rig.process.runs().is_empty());

    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    prints(&rig.process, "synthetic-adding-token");
    let shown = rig
        .confirmed("connections.confirm_gcloud_location", &params, GCLOUD)
        .unwrap();
    assert_eq!(shown["outcome"], "account_shown");
    assert_eq!(shown["decision"]["asks"], "keep_account");
    assert_eq!(shown["decision"]["expires_in_minutes"], 10);
    assert_eq!(shown["decision"]["account"]["address"]["shown"], USER);
    assert_eq!(shown["decision"]["account"]["service_account"], false);
    assert_eq!(
        rig.runs(),
        [VERSION_ARGS, PRINT_TOKEN_ARGS],
        "version first"
    );
    // One POST to token information, the token in the header only (SEC-024, CON-021).
    let calls = rig.google.token_info_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].host, "oauth2.googleapis.com");
    assert_eq!(
        calls[0].authorization.as_deref(),
        Some(bearer("synthetic-adding-token").as_str())
    );
    assert!(calls[0].query.is_none() && calls[0].body.is_empty());
    assert_eq!(rig.google.received().len(), 1, "nothing else was sent");
    assert_eq!(rig.stored("connections"), 0, "nothing saved before keeping");
    assert_eq!(rig.stored("credentials"), 0);

    // Kept without a tag: tested, not saved, and the decision still waits (CON-003).
    prints(&rig.process, "synthetic-test-token-1");
    let keep =
        json!({ "decision": decision["id"], "answer": "keep", "project_id": "demo-project" });
    let untagged = rig.run("connections.answer_gcloud", &keep).unwrap();
    assert_eq!(untagged["added"]["not_saved"], "environment_needed");
    assert_eq!(rig.stored("connections"), 0);

    let mut tagged = keep.clone();
    tagged["environment"] = json!("production");
    prints(&rig.process, "synthetic-test-token-2");
    let saved = rig.run("connections.answer_gcloud", &tagged).unwrap();
    let connection = connection_of(&saved);
    assert_eq!(connection["method"], "gcloud");
    assert_eq!(connection["principal"]["shown"], USER);
    assert_eq!(connection["state"]["state"], "ready");
    assert_eq!(connection["gcloud"]["location"]["shown"], GCLOUD);
    assert_eq!(saved["added"]["notices"], json!(["token_in_memory_only"]));
    let services: Vec<&str> = saved["added"]["test"]["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["outcome"].as_str().unwrap())
        .collect();
    assert!(
        services.iter().all(|outcome| *outcome != "failed"),
        "{saved}"
    );
    assert_eq!(rig.stored("connections"), 1);
    assert_eq!(rig.stored("credentials"), 1, "the confirmed location");
    // The decision is gone once the connection is saved.
    assert_eq!(
        code(rig.run("connections.answer_gcloud", &tagged)),
        super::NO_DECISION.as_str()
    );
}

/// An answer out of its step is refused and the decision keeps waiting; one that waited past
/// its time is dropped (CON-020).
#[test]
fn an_answer_out_of_its_step_is_refused() {
    covers!("CON-020", "SEC-126");
    let rig = rig();
    let decision = rig.run("connections.add_gcloud", &json!({})).unwrap()["decision"]["id"].clone();
    let keep = json!({ "decision": decision, "answer": "keep", "project_id": "demo-project" });
    assert_eq!(
        code(rig.run("connections.answer_gcloud", &keep)),
        super::ANSWER_INVALID.as_str()
    );
    rig.clock
        .advance(super::DECISION_LIFETIME + Duration::from_secs(1));
    assert_eq!(
        code(rig.confirmed(
            "connections.confirm_gcloud_location",
            &json!({ "decision": decision }),
            GCLOUD
        )),
        super::DECISION_EXPIRED.as_str()
    );
    assert!(rig.process.runs().is_empty());
}

/// The question about the account has ten minutes of its own, however long the one about the
/// location took; then nothing waits, and a late answer is told so (CON-020).
#[test]
fn the_account_has_its_own_time_after_the_location() {
    covers!("CON-020");
    let rig = rig();
    let pass = |time| {
        rig.clock.advance(time);
        rig.spawner.run_until_stalled();
    };
    let shown = rig.run("connections.add_gcloud", &json!({})).unwrap();
    let decision = shown["decision"]["id"].clone();
    pass(super::DECISION_LIFETIME / 2);
    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    prints(&rig.process, "synthetic-adding-token");
    rig.confirmed(
        "connections.confirm_gcloud_location",
        &json!({ "decision": decision }),
        GCLOUD,
    )
    .unwrap();
    pass(super::DECISION_LIFETIME / 2);
    let out_of_step = json!({ "decision": decision });
    assert_eq!(
        code(rig.confirmed("connections.confirm_gcloud_location", &out_of_step, GCLOUD)),
        super::ANSWER_INVALID.as_str(),
        "the time of the location ended the account"
    );
    pass(super::DECISION_LIFETIME / 2);
    assert!(rig.engine.local().net().gcloud.take_any().is_none());
    let keep = json!({ "decision": decision, "answer": "keep", "project_id": "demo-project" });
    assert_eq!(
        code(rig.run("connections.answer_gcloud", &keep)),
        super::DECISION_EXPIRED.as_str()
    );
}

/// A location typed by hand is judged by the rules before anything is asked about it (SEC-117,
/// SEC-126, CON-125).
#[test]
fn a_typed_location_the_rules_refuse_is_never_looked_at() {
    covers!("SEC-126", "CON-125");
    let rig = rig();
    for typed in [
        "relative/gcloud",
        "//server/share/gcloud",
        "/opt/sdk/bin/gcloud.exe",
    ] {
        let error = rig
            .run("connections.add_gcloud", &json!({ "location": typed }))
            .unwrap_err();
        assert_eq!(error.category(), Category::InvalidInput, "{typed}");
    }
    assert!(rig.process.looked_at().is_empty());
}

/// Cancelling a step saves nothing and leaves no decision: here the run of `print-access-token`
/// was cancelled (ARC-037, SEC-119).
#[test]
fn a_cancelled_run_saves_nothing() {
    covers!("ARC-037", "SEC-119", "CON-020");
    let rig = rig();
    let decision = rig.run("connections.add_gcloud", &json!({})).unwrap()["decision"]["id"].clone();
    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    rig.process.script_error(
        PRINT_TOKEN_ARGS,
        Error::new(Category::Cancelled, codes::CANCELLED),
    );
    let error = rig
        .confirmed(
            "connections.confirm_gcloud_location",
            &json!({ "decision": decision }),
            GCLOUD,
        )
        .unwrap_err();
    assert_eq!(error.category(), Category::Cancelled);
    assert!(rig.google.received().is_empty(), "no token, no call");
    assert_eq!(rig.stored("credentials"), 0);
    assert_eq!(
        code(rig.run(
            "connections.answer_gcloud",
            &json!({ "decision": decision, "answer": "decline" })
        )),
        super::NO_DECISION.as_str()
    );
}

/// In the CLI one run does it all: `--confirm` carries the location's full path and `keep` the
/// account the user expects; another account than the one shown saves nothing (SEC-124,
/// CON-020).
#[test]
fn one_run_with_the_location_and_the_account_adds_the_connection() {
    covers!("SEC-124", "CON-020", "CON-021");
    let rig = rig();
    let params = |address: &str| {
        json!({ "keep": {
            "account": { "address": address },
            "project_id": "demo-project",
            "environment": "staging",
        }})
    };
    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    prints(&rig.process, "synthetic-cli-token-1");
    let other = rig
        .confirmed(
            "connections.confirm_gcloud_location",
            &params(OTHER_USER),
            GCLOUD,
        )
        .unwrap();
    assert_eq!(other["outcome"], "account_shown");
    assert_eq!(rig.stored("connections"), 0);

    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    prints(&rig.process, "synthetic-cli-token-2");
    prints(&rig.process, "synthetic-cli-token-3");
    let added = rig
        .confirmed("connections.confirm_gcloud_location", &params(USER), GCLOUD)
        .unwrap();
    assert_eq!(added["outcome"], "added", "{added}");
    assert_eq!(connection_of(&added)["environment"], "staging");
    assert_eq!(rig.stored("connections"), 1);
}

// ----- 3. the confirmed location stays on this device ------------------------------------------

/// The confirmed location is remembered: after a restart the connection runs it without a new
/// confirmation. It is never in a settings file, and an import never sets it (CON-125, SEC-011,
/// LOC-045).
#[test]
fn the_confirmed_location_is_remembered_and_never_exported_or_imported() {
    covers!("CON-125", "SEC-011");
    let rig = rig();
    let id = connection_of(&rig.add("synthetic-token"))["id"].clone();
    let exported = rig.run("settings.export", &json!({})).unwrap();
    let contents = exported["contents"].as_str().unwrap().to_owned();
    assert!(
        !contents.contains("google-cloud-sdk"),
        "no location in the file"
    );
    let detected = rig.run("connections.detect_gcloud", &json!({})).unwrap();
    assert_eq!(detected["confirmed"][0]["shown"], GCLOUD);

    // A file whose connection names a location is refused, and changes nothing of the store: a
    // connection in the file has no member for one.
    let before = rig.stored("credentials");
    let file = json!({
        "firecraft": "settings",
        "formatVersion": 1,
        "settings": {},
        "connections": [{ "gcloudLocation": "/tmp/elsewhere/gcloud" }],
    })
    .to_string();
    let refused = rig
        .run(
            "settings.import",
            &json!({ "contents": file, "sections": ["settings", "connections"], "apply": true }),
        )
        .unwrap_err();
    assert_eq!(refused.code(), crate::settings::FILE_INVALID_SECTION);
    assert_eq!(rig.stored("credentials"), before);
    assert!(!rig.store_holds("/tmp/elsewhere"));

    let rig = rig.restarted();
    let runs_before = rig.process.runs().len();
    prints(&rig.process, "synthetic-after-restart");
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
    let runs: Vec<_> = rig.process.runs()[runs_before..]
        .iter()
        .map(|r| r.args)
        .collect();
    assert_eq!(
        runs,
        [PRINT_TOKEN_ARGS],
        "no confirmation, no version check"
    );
}

/// Clearing the credentials, or erasing everything, forgets the location with them: the
/// connection then needs its credential (LOC-042, SEC-092, LOC-041).
#[test]
fn the_location_is_cleared_with_the_credentials() {
    covers!("CON-125", "LOC-042");
    let rig = rig();
    rig.add("synthetic-token");
    rig.confirmed(
        "data.clear",
        &json!({ "family": "credentials" }),
        "credentials",
    )
    .unwrap();
    assert_eq!(rig.stored("credentials"), 0);
    assert_eq!(rig.list()[0]["state"]["state"], "credential_needed");
}

/// A program changed since it was confirmed is not run: the connection needs attention with
/// `auth.gcloud.location_changed` until the user confirms the location again, which every
/// connection that shares it then runs (SEC-126, CON-125, CON-053).
#[test]
fn a_changed_program_is_not_run_until_it_is_confirmed_again() {
    covers!("SEC-126", "CON-125", "CON-053");
    let rig = rig();
    let id = connection_of(&rig.add("synthetic-token"))["id"].clone();
    rig.clock.advance(Duration::from_secs(2 * 3600));
    rig.process.put_file(GCLOUD, facts(5000));
    let runs_before = rig.process.runs().len();
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(
        tested["connection"]["state"]["code"], "auth.gcloud.location_changed",
        "{tested}"
    );
    assert_eq!(rig.process.runs().len(), runs_before, "not started");

    let again = rig
        .run("connections.add_gcloud", &json!({ "connection": id }))
        .unwrap()["decision"]
        .clone();
    assert_eq!(again["again"], true);
    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    let confirmed = rig
        .confirmed(
            "connections.confirm_gcloud_location",
            &json!({ "decision": again["id"] }),
            GCLOUD,
        )
        .unwrap();
    assert_eq!(confirmed["outcome"], "location_confirmed");
    assert_eq!(confirmed["connections"], json!([id]));
    prints(&rig.process, "synthetic-after-confirming");
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
}

// ----- 4. no credential of gcloud is copied ----------------------------------------------------

/// The token lives in the driver's cache only, and what `gcloud` wrote is never shown, logged
/// or stored; a failure names the command for the user to run (SEC-010, SEC-121, CON-022).
#[test]
fn nothing_gcloud_wrote_is_kept_and_a_failure_names_the_command() {
    covers!("SEC-010", "SEC-121", "CON-022", "SEC-005");
    let rig = rig();
    let added = rig.add("synthetic-secret-token");
    assert!(!added.to_string().contains("synthetic-secret-token"));
    assert!(!rig.store_holds("synthetic-secret-token"));
    assert!(!format!("{:?}", rig.logs.records()).contains("synthetic-secret-token"));

    let decision = rig.run("connections.add_gcloud", &json!({})).unwrap()["decision"]["id"].clone();
    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    rig.process
        .script(PRINT_TOKEN_ARGS, Some(1), b"", SECRET_ERROR.as_bytes());
    let error = rig
        .confirmed(
            "connections.confirm_gcloud_location",
            &json!({ "decision": decision }),
            GCLOUD,
        )
        .unwrap_err();
    assert_eq!(error.code().as_str(), "auth.gcloud.not_signed_in");
    assert_eq!(
        fact(&error, "command"),
        Some("gcloud auth application-default login")
    );
    for text in [format!("{error:?}"), format!("{:?}", rig.logs.records())] {
        assert!(!text.contains(SECRET_ERROR));
    }
    assert!(!rig.store_holds(SECRET_ERROR));
    // The search can fail: a token written into a sealed record is found there.
    plant(&rig.source, "synthetic-secret-token");
    assert!(rig.store_holds("synthetic-secret-token"));
}

/// When `gcloud` is not found, the command to run is named, and nothing is started (CON-022,
/// CON-125).
#[test]
fn no_gcloud_found_names_the_command_to_run() {
    covers!("CON-022", "CON-125");
    let rig = rig();
    rig.process.remove_file(GCLOUD);
    let error = rig.run("connections.add_gcloud", &json!({})).unwrap_err();
    assert_eq!(error.code().as_str(), "auth.gcloud.not_found");
    assert_eq!(
        fact(&error, "command"),
        Some("gcloud auth application-default login")
    );
    assert!(rig.process.runs().is_empty());
}

// ----- 5. who the token belongs to -------------------------------------------------------------

/// A token of the connection's principal is used; one of another account is not, and both are
/// named; one whose account cannot be confirmed is not used either (CON-021, CON-101, CON-053).
#[test]
fn a_token_is_used_only_when_its_account_is_the_principal() {
    covers!("CON-021", "CON-101", "CON-053");
    let rig = rig();
    let id = connection_of(&rig.add("synthetic-token"))["id"].clone();

    rig.clock.advance(Duration::from_secs(2 * 3600));
    rig.google.answer_info(Info::Of(OTHER_USER));
    prints(&rig.process, "synthetic-other-token");
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    let connection = &tested["connection"];
    assert_eq!(connection["state"]["code"], "auth.gcloud.account_mismatch");
    assert_eq!(connection["gcloud"]["mismatch"]["principal"]["shown"], USER);
    assert_eq!(
        connection["gcloud"]["mismatch"]["account"]["shown"],
        OTHER_USER
    );
    let firebase_with = |token: &str| {
        rig.google.received().iter().any(|r| {
            r.host != "oauth2.googleapis.com"
                && r.authorization.as_deref() == Some(&format!("Bearer {token}"))
        })
    };
    assert!(!firebase_with("synthetic-other-token"), "not used");

    for info in [Info::NoAddress, Info::Fails] {
        rig.clock.advance(Duration::from_secs(120));
        rig.google.answer_info(info);
        prints(&rig.process, "synthetic-unconfirmed-token");
        let tested = rig
            .run("connections.test", &json!({ "connection": id }))
            .unwrap();
        assert_eq!(
            tested["connection"]["state"]["code"], "auth.gcloud.account_not_confirmed",
            "{tested}"
        );
    }
    assert!(!firebase_with("synthetic-unconfirmed-token"));
}

/// While the account is unknown the token is used, and the first address a later answer names
/// becomes the principal only once the user confirms it (CON-021).
#[test]
fn an_unknown_account_is_used_and_its_address_is_confirmed_by_the_user() {
    covers!("CON-021", "CON-101");
    let rig = rig_on(
        &new_source(),
        &machine(),
        &Google::new(Info::NoAddress),
        true,
    );
    let added = rig.add("synthetic-unknown-token");
    let connection = connection_of(&added);
    let id = connection["id"].clone();
    assert!(connection["principal"].is_null());
    assert_eq!(connection["state"]["state"], "ready");

    rig.clock.advance(Duration::from_secs(2 * 3600));
    rig.google.answer_info(Info::Of(USER));
    prints(&rig.process, "synthetic-known-token");
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(tested["connection"]["state"]["state"], "ready");
    assert_eq!(
        tested["connection"]["gcloud"]["offered_principal"]["shown"],
        USER
    );
    assert!(
        tested["connection"]["principal"].is_null(),
        "not before the user confirms"
    );

    assert_eq!(
        code(rig.run(
            "connections.confirm_principal",
            &json!({ "connection": id, "address": OTHER_USER })
        )),
        super::NO_PRINCIPAL_OFFERED.as_str()
    );
    let confirmed = rig
        .run(
            "connections.confirm_principal",
            &json!({ "connection": id, "address": USER }),
        )
        .unwrap();
    assert_eq!(confirmed["connection"]["principal"]["shown"], USER);
    let rig = rig.restarted();
    assert_eq!(rig.list()[0]["principal"]["shown"], USER, "saved");
}

/// When the token names another account than the principal, the user can switch the connection to
/// it (CON-021, CON-101): the first call names both accounts and saves nothing; only a call that
/// names both switches it, and the connection then uses the new account's tokens.
#[test]
fn a_known_principal_is_switched_only_once_both_accounts_are_named() {
    covers!("CON-021", "CON-101");
    let rig = rig();
    let id = connection_of(&rig.add("synthetic-token"))["id"].clone();
    // While the token names the principal there is nothing to switch.
    assert_eq!(
        code(rig.run("connections.switch_principal", &json!({ "connection": id }))),
        super::NO_SWITCH_OFFERED.as_str()
    );

    rig.clock.advance(Duration::from_secs(2 * 3600));
    rig.google.answer_info(Info::Of(OTHER_USER));
    prints(&rig.process, "synthetic-other-token");
    rig.run("connections.test", &json!({ "connection": id }))
        .unwrap();
    let both = rig
        .run("connections.switch_principal", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(both["outcome"], "confirm_needed", "{both}");
    assert_eq!(both["principal"]["shown"], USER, "{both}");
    assert_eq!(both["account"]["shown"], OTHER_USER, "{both}");
    assert_eq!(rig.list()[0]["principal"]["shown"], USER, "nothing saved");

    // Naming one account, or another one, switches nothing.
    for params in [
        json!({ "connection": id, "address": OTHER_USER }),
        json!({ "connection": id, "replaces": USER }),
        json!({ "connection": id, "address": OTHER_USER, "replaces": OTHER_USER }),
        json!({ "connection": id, "address": USER, "replaces": USER }),
    ] {
        assert_eq!(
            code(rig.run("connections.switch_principal", &params)),
            super::NO_SWITCH_OFFERED.as_str(),
            "{params}"
        );
    }
    assert_eq!(rig.list()[0]["principal"]["shown"], USER, "nothing saved");

    // Nor does an answer to a question that showed the connection with another tag (SEC-051).
    let params = json!({ "connection": id, "address": OTHER_USER, "replaces": USER });
    let given = Given::default().tagged(Tag::Production);
    let mut refused = rig.engine.by(Caller::Interface).invoke_confirming(
        "connections.switch_principal",
        &params,
        given,
    );
    rig.spawner.run_until_stalled();
    let error = block_on(refused.outcome()).unwrap().unwrap_err();
    drop(refused);
    assert_eq!(error.code(), CONFIRMATION_REQUIRED);
    assert_eq!(error.fact("outdated"), Some(true.into()));
    assert_eq!(rig.list()[0]["principal"]["shown"], USER, "nothing saved");

    let switched = rig
        .run(
            "connections.switch_principal",
            &json!({ "connection": id, "address": OTHER_USER, "replaces": USER }),
        )
        .unwrap();
    assert_eq!(switched["outcome"], "switched", "{switched}");
    assert_eq!(switched["replaced"]["shown"], USER);
    assert_eq!(switched["connection"]["principal"]["shown"], OTHER_USER);
    assert!(
        switched["connection"]["gcloud"]["mismatch"].is_null(),
        "{switched}"
    );

    // The new source expects the new account, and its tokens are used.
    prints(&rig.process, "synthetic-switched-token");
    let tested = rig
        .run("connections.test", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
    assert!(rig.google.received().iter().any(|r| {
        r.host != "oauth2.googleapis.com"
            && r.authorization.as_deref() == Some(bearer("synthetic-switched-token").as_str())
    }));
    let rig = rig.restarted();
    assert_eq!(rig.list()[0]["principal"]["shown"], OTHER_USER, "saved");
}

/// A run that has not learned the token's account yet, as a new CLI run, runs the confirmed
/// location once to learn it before it answers; a connection of another kind, or whose principal
/// is unknown, is refused (CON-021).
#[test]
fn a_new_run_learns_the_tokens_account_before_it_offers_a_switch() {
    covers!("CON-021");
    let rig = rig();
    let id = connection_of(&rig.add("synthetic-token"))["id"].clone();
    rig.google.answer_info(Info::Of(OTHER_USER));
    let rig = rig.restarted();
    rig.clock.advance(Duration::from_secs(2 * 3600));
    prints(&rig.process, "synthetic-other-token");
    let runs = rig.runs().len();
    let both = rig
        .run("connections.switch_principal", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(both["outcome"], "confirm_needed", "{both}");
    assert_eq!(both["account"]["shown"], OTHER_USER, "{both}");
    assert_eq!(
        rig.runs().len(),
        runs + 1,
        "one run of the confirmed location"
    );

    let unknown = rig_on(
        &new_source(),
        &machine(),
        &Google::new(Info::NoAddress),
        true,
    );
    let id = connection_of(&unknown.add("synthetic-unknown-token"))["id"].clone();
    assert_eq!(
        code(unknown.run("connections.switch_principal", &json!({ "connection": id }))),
        super::NO_SWITCH_OFFERED.as_str()
    );
}

/// A connection that got another tag while its account was being learned is not switched by an
/// answer to a question that showed the tag before.
#[test]
fn an_account_is_not_switched_when_the_tag_changes_while_it_is_learned() {
    covers!("CON-021");
    let rig = rig();
    let id = connection_of(&rig.add("synthetic-token"))["id"].clone();
    rig.google.answer_info(Info::Of(OTHER_USER));
    let rig = rig.restarted();
    rig.clock.advance(Duration::from_secs(2 * 3600));
    prints(&rig.process, "synthetic-other-token");
    rig.google.holds(true);
    let params = json!({ "connection": id, "address": OTHER_USER, "replaces": USER });
    let mut switching = rig.engine.by(Caller::Interface).invoke_confirming(
        "connections.switch_principal",
        &params,
        Given::default().tagged(Tag::Development),
    );
    rig.spawner.run_until_stalled();
    assert!(!switching.is_ended(), "it waits for the account");
    let params = json!({ "connection": id, "environment": "production" });
    let name = rig.list()[0]["name"].clone();
    rig.confirmed("connections.update", &params, name.as_str().unwrap())
        .unwrap();
    rig.google.holds(false);
    rig.spawner.run_until_stalled();
    let error = block_on(switching.outcome()).unwrap().unwrap_err();
    assert_eq!(error.code(), CONFIRMATION_REQUIRED);
    assert_eq!(error.fact("outdated"), Some(true.into()));
    assert_eq!(rig.list()[0]["principal"]["shown"], USER, "nothing saved");
}

// ----- 6. the user-project header --------------------------------------------------------------

/// A user's token carries `x-goog-user-project`, a service account's does not, and the listing
/// made before a project is chosen carries none (CON-023, CON-024).
#[test]
fn the_user_project_header_follows_the_account() {
    covers!("CON-023", "CON-024");
    for (info, sends) in [(Info::Of(USER), true), (Info::Of(ROBOT), false)] {
        let rig = rig_on(&new_source(), &machine(), &Google::new(info), true);
        let decision =
            rig.run("connections.add_gcloud", &json!({})).unwrap()["decision"]["id"].clone();
        rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
        prints(&rig.process, "synthetic-header-token");
        rig.confirmed(
            "connections.confirm_gcloud_location",
            &json!({ "decision": decision }),
            GCLOUD,
        )
        .unwrap();
        prints(&rig.process, "synthetic-listing-token");
        let listed = rig
            .run("projects.list", &json!({ "decision": decision }))
            .unwrap();
        assert_eq!(listed["projects"][0]["project_id"]["shown"], "demo-project");
        assert_eq!(listed["projects"][0]["added"], false);
        let listing: Vec<Received> = rig
            .google
            .received()
            .into_iter()
            .filter(|r| r.path == "/v1beta1/projects")
            .collect();
        assert_eq!(listing.len(), 1);
        assert!(
            listing[0].user_project.is_none(),
            "no header on the listing"
        );

        prints(&rig.process, "synthetic-test-token");
        rig.run(
            "connections.answer_gcloud",
            &json!({
                "decision": decision, "answer": "keep",
                "project_id": "demo-project", "environment": "development",
            }),
        )
        .unwrap();
        let probes: Vec<Received> = rig
            .google
            .received()
            .into_iter()
            .filter(|r| r.host != "oauth2.googleapis.com" && r.path != "/v1beta1/projects")
            .collect();
        assert!(!probes.is_empty());
        for probe in probes {
            assert_eq!(
                probe.user_project.as_deref(),
                sends.then_some("demo-project"),
                "{probe:?}"
            );
        }
    }
}

// ----- 7. renewal is a run of the program ------------------------------------------------------

/// A token is renewed by running `print-access-token` again from the remembered location, once
/// for every request that needs it at the same time (CON-050, CON-051, CON-021).
#[test]
fn a_renewal_runs_the_remembered_location_again() {
    covers!("CON-050", "CON-051", "CON-021");
    let rig = rig();
    let id = connection_of(&rig.add("synthetic-token"))["id"].clone();
    let prints_before = rig
        .runs()
        .iter()
        .filter(|args| **args == PRINT_TOKEN_ARGS)
        .count();
    // Within the token's life: no run.
    rig.run("connections.test", &json!({ "connection": id }))
        .unwrap();
    let after_first = rig
        .runs()
        .iter()
        .filter(|a| **a == PRINT_TOKEN_ARGS)
        .count();
    assert_eq!(after_first, prints_before);
    // Past it: one run for the whole test, whose probes need it at once.
    rig.clock.advance(Duration::from_secs(2 * 3600));
    prints(&rig.process, "synthetic-renewed-token");
    rig.run("connections.test", &json!({ "connection": id }))
        .unwrap();
    let after_second = rig
        .runs()
        .iter()
        .filter(|a| **a == PRINT_TOKEN_ARGS)
        .count();
    assert_eq!(after_second, prints_before + 1);
    assert!(
        rig.google
            .received()
            .iter()
            .any(|r| r.authorization.as_deref()
                == Some(bearer("synthetic-renewed-token").as_str())
                && r.host != "oauth2.googleapis.com")
    );
}

// ----- 9. who may call -------------------------------------------------------------------------

/// Adding runs a program after a confirmation a script could type: every `gcloud` command but
/// the detection is the interface's and the CLI's alone (ARC-039).
#[test]
fn the_gcloud_commands_that_run_or_change_are_interactive_only() {
    covers!("ARC-039");
    let rig = rig();
    for id in [
        "connections.add_gcloud",
        "connections.confirm_gcloud_location",
        "connections.answer_gcloud",
        "connections.confirm_principal",
        "connections.switch_principal",
    ] {
        let spec = rig.engine.registry().spec(id).unwrap();
        assert!(spec.meta().interactive_only, "{id}");
    }
    let detect = rig
        .engine
        .registry()
        .spec("connections.detect_gcloud")
        .unwrap();
    assert!(!detect.meta().interactive_only);
    let refused = rig.run_as(
        Caller::Script,
        "connections.confirm_gcloud_location",
        &json!({}),
        Some(GCLOUD),
    );
    assert_eq!(code(refused), crate::safety::INTERACTIVE_ONLY.as_str());
    assert!(rig.process.runs().is_empty());
}

/// The location record round-trips through the device's store with every fact of the
/// fingerprint, the modification time included (SEC-126).
#[test]
fn a_location_record_keeps_every_fact_of_its_fingerprint() {
    covers!("SEC-126", "CON-125");
    let confirmed = firecraft_auth::gcloud::run::ConfirmedLocation {
        location: ProgramLocation::new(HostSystem::Linux, GCLOUD).unwrap(),
        real_path: ProgramLocation::new(HostSystem::Linux, GCLOUD).unwrap(),
        fingerprint: Fingerprint {
            owner: Some(501),
            mode: 0o100_755,
            size: 1234,
            modified: Some(i128::MIN + 7),
        },
    };
    let id = firecraft_store::records::RecordId::new(&FakeRandom::with_seed(3)).unwrap();
    let record = super::record_of(id, &confirmed);
    let text = serde_json::to_string(&record).unwrap();
    let read: firecraft_store::records::GcloudLocationRecord = serde_json::from_str(&text).unwrap();
    assert_eq!(
        super::confirmed_of(HostSystem::Linux, &read),
        Some(confirmed)
    );
    // A path another system's rules refuse is not run.
    assert_eq!(super::confirmed_of(HostSystem::Windows, &read), None);
}

// ----- the text that confirms a location -------------------------------------------------------

/// The location is confirmed by the text every decision shows, cleaned and whole (its
/// `details`), compared exactly, as signing out by address is (SEC-124, SEC-126, SEC-128). A
/// location longer than what a list shows is confirmed by its whole text, not by the cut one, and
/// a look-alike confirms nothing. A location that cleaning would change never reaches a decision:
/// the rules refuse it before anything looks at it, so no cleaned look-alike can confirm it.
#[test]
fn a_location_is_confirmed_by_the_whole_cleaned_text_the_decision_shows() {
    covers!("SEC-124", "SEC-126", "SEC-128");
    let rig = rig();
    let folder = format!("/home/someone/{}/bin", "sdk-".repeat(60));
    let long = format!("{folder}/gcloud");
    let mut long_facts = facts(4096);
    long_facts.real_path = ProgramLocation::new(HostSystem::Linux, &long).unwrap();
    rig.process.put_file(&long, long_facts);
    let added = rig
        .run("connections.add_gcloud", &json!({ "location": long }))
        .unwrap();
    let decision = &added["decision"];
    let details = decision["location"]["details"].as_str().unwrap().to_owned();
    let shown = decision["location"]["shown"].as_str().unwrap().to_owned();
    assert_eq!(decision["location"]["cut"], true);
    assert_eq!(details, long);
    assert_ne!(shown, long);
    let params = json!({ "decision": decision["id"] });
    for look_alike in [
        shown.clone(),
        format!("{long} "),
        long.replace("/bin/", "\u{2215}bin\u{2215}"),
        long.to_uppercase(),
    ] {
        let refused = rig
            .confirmed("connections.confirm_gcloud_location", &params, &look_alike)
            .unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED, "{look_alike:?}");
        assert_eq!(asked(&refused, "confirm_with"), "[gcloud_location]");
    }
    assert!(rig.process.runs().is_empty(), "nothing ran on a look-alike");

    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    prints(&rig.process, "synthetic-long-path-token");
    let confirmed = rig
        .confirmed("connections.confirm_gcloud_location", &params, &details)
        .unwrap();
    assert_eq!(confirmed["outcome"], "account_shown");

    // A location with a character cleaning would replace: refused by the rules, before it is
    // looked at, whichever text is given to confirm it.
    let disguised = "/home/someone/google-cloud-sdk\u{200b}/bin/gcloud";
    let looked_at = rig.process.looked_at().len();
    let runs = rig.process.runs().len();
    let refused = rig
        .run("connections.add_gcloud", &json!({ "location": disguised }))
        .unwrap_err();
    assert_eq!(refused.category(), Category::InvalidInput);
    assert_ne!(refused.code(), CONFIRMATION_REQUIRED);
    let cleaned = firecraft_model::OutsideText::clean(disguised);
    for given in [disguised, cleaned.details()] {
        let refused = rig
            .confirmed(
                "connections.confirm_gcloud_location",
                &json!({ "location": disguised }),
                given,
            )
            .unwrap_err();
        assert_eq!(refused.category(), Category::InvalidInput);
        assert_ne!(refused.code(), CONFIRMATION_REQUIRED, "{given:?}");
    }
    assert_eq!(rig.process.looked_at().len(), looked_at);
    assert_eq!(rig.process.runs().len(), runs);
}

// ----- the decision's first token --------------------------------------------------------------

/// Listing the projects of a decision whose account is shown uses the token the confirmation
/// printed: `gcloud` runs once for the confirmation and not again for the listing, nor for a
/// second listing while that token is good (CON-024, CON-050, SEC-010).
#[test]
fn listing_a_decisions_projects_uses_the_token_the_confirmation_printed() {
    covers!("CON-024", "CON-050", "SEC-010");
    let rig = rig();
    let decision = rig.run("connections.add_gcloud", &json!({})).unwrap()["decision"]["id"].clone();
    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    prints(&rig.process, "synthetic-first-token");
    let shown = rig
        .confirmed(
            "connections.confirm_gcloud_location",
            &json!({ "decision": decision }),
            GCLOUD,
        )
        .unwrap();
    assert_eq!(shown["outcome"], "account_shown");
    let printed = |rig: &Rig| {
        rig.runs()
            .iter()
            .filter(|args| **args == PRINT_TOKEN_ARGS)
            .count()
    };
    assert_eq!(printed(&rig), 1);
    // Were the program to run again, it would print another token.
    prints(&rig.process, "synthetic-second-token");
    for _ in 0..2 {
        let listed = rig
            .run("projects.list", &json!({ "decision": decision }))
            .unwrap();
        assert_eq!(listed["projects"][0]["project_id"]["shown"], "demo-project");
    }
    assert_eq!(printed(&rig), 1, "the listing did not start gcloud again");
    let listings: Vec<Received> = rig
        .google
        .received()
        .into_iter()
        .filter(|received| received.path == "/v1beta1/projects")
        .collect();
    assert_eq!(listings.len(), 2);
    for listing in &listings {
        assert_eq!(
            listing.authorization.as_deref(),
            Some(bearer("synthetic-first-token").as_str())
        );
        // A listing before any project is chosen names none (CON-024).
        assert!(listing.user_project.is_none());
    }
    // Declining ends the decision, and its token with it.
    rig.run(
        "connections.answer_gcloud",
        &json!({ "decision": decision, "answer": "decline" }),
    )
    .unwrap();
    assert!(
        rig.run("projects.list", &json!({ "decision": decision }))
            .is_err()
    );
}

/// The first token is used once and only while it is good; after its deadline the decision's
/// source runs `gcloud` as a connection's does (CON-050).
#[test]
fn a_decisions_first_token_is_not_used_after_its_deadline() {
    covers!("CON-050", "CON-024");
    use firecraft_auth::ScopeSet;
    use firecraft_auth::cache::Renewed;
    use firecraft_auth::source::{GcloudSource, Obtained, TokenSource};
    use firecraft_auth::token::AccessToken;
    use firecraft_auth::token_info::{Account, Principal};
    use firecraft_model::SecretBytes;
    let process = machine();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let google = Google::new(Info::Of(USER));
    let record = firecraft_store::records::GcloudLocationRecord {
        id: firecraft_store::records::RecordId::parse("33333333-0000-4000-8000-000000000001")
            .unwrap(),
        location: GCLOUD.to_owned(),
        real_path: GCLOUD.to_owned(),
        owner: Some(1000),
        mode: 0o755,
        size: 4096,
        modified: Some(String::from("1766102400000000123")),
    };
    let confirmed = super::confirmed_of(HostSystem::Linux, &record).unwrap();
    let token =
        |text: &str| AccessToken::from_secret(SecretBytes::new(text.as_bytes().to_vec())).unwrap();
    let primed = |deadline_in: Duration| super::Primed {
        first: Mutex::new(Some(Renewed {
            token: token("synthetic-first-token"),
            deadline: firecraft_ports::Clock::monotonic(&clock).saturating_add(deadline_in),
        })),
        account: Account::Known(USER.to_owned()),
        clock: Arc::new(clock.clone()),
        source: GcloudSource::new(
            Arc::new(process.clone()),
            Arc::new(clock.clone()),
            Arc::new(google.clone()),
            confirmed.clone(),
            Principal::Known(USER.to_owned()),
        ),
    };
    let obtained =
        |source: &super::Primed| match block_on(source.obtain(ScopeSet::NONE)).expect("no wait") {
            Ok(Obtained::Token(renewed)) => Some(renewed.token.expose().to_vec()),
            Ok(Obtained::KeepFirst(_)) | Err(_) => None,
        };
    // Good: used, once, with nothing run; the next token comes from `gcloud`.
    let good = primed(Duration::from_secs(60));
    assert_eq!(good.account(), Account::Known(USER.to_owned()));
    assert_eq!(
        obtained(&good).as_deref(),
        Some(&b"synthetic-first-token"[..])
    );
    assert!(process.runs().is_empty());
    prints(&process, "synthetic-later-token");
    assert_eq!(
        obtained(&good).as_deref(),
        Some(&b"synthetic-later-token"[..])
    );
    assert_eq!(process.runs().len(), 1);
    // Past its deadline: dropped, and `gcloud` runs.
    let late = primed(Duration::from_secs(60));
    clock.advance(Duration::from_secs(61));
    prints(&process, "synthetic-renewed-token");
    assert_eq!(
        obtained(&late).as_deref(),
        Some(&b"synthetic-renewed-token"[..])
    );
    assert_eq!(process.runs().len(), 2);
}
