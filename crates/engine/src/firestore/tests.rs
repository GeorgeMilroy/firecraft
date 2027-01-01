//! The Firestore read commands and the meter through the engine, on the fakes of the ports.
//!
//! Google's Firestore API and the Firestore emulator are played by [`Firestore`], an HTTP client
//! that answers by method, host, port and path, admits every request under the engine's egress
//! policy, and records what it was sent. The database listing and the refusals are the recorded
//! answers of the stand-in (QA-057, `firecraft_testkit::standins::firestore::recorded`); the
//! answers of the data requests are written here in the documented form (KC-465, KC-466,
//! KC-494). A real project's connection is a pasted-token connection, whose token the engine
//! holds in memory; an emulator connection is added as the user adds one.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use firecraft_model::firestore::Edition;
use firecraft_model::{Category, Error, UtcTime, error_code};
use firecraft_ports::fakes::{
    FakeClock, FakeLogSink, FakeRandom, FakeSigner, FakeSpawner, block_on,
};
use firecraft_ports::{
    BodyStream, BoxFuture, ConditionalHosts, EgressPolicy, Header, HttpClient, HttpRequest,
    HttpResponse, Logger, PlatformKind,
};
use firecraft_store::Fencing;
use firecraft_store::keeping::CredentialHome;
use firecraft_store::records::{
    ConnectionRecord, Environment, Method, RecordId, Resource, ResourceKind,
};

use firecraft_testkit::covers;
use firecraft_testkit::documents::Documents;
use firecraft_testkit::standins::firestore::{FirestoreAnswer, FirestoreRequest, recorded};
use serde_json::{Value, json};

use super::{ListingsOf, Session};
use crate::commands;
use crate::connections::NetworkPorts;
use crate::connections::emulators::EmulatorReach;
use crate::store_tests::{Source, about, new_source};
use crate::{Caller, Engine, Invoker, Ports, StoreNeed, StorePorts, StoreSource};

const GOOGLE: &str = "firestore.googleapis.com:443";
const EMULATOR: &str = "127.0.0.1:8080";
const ROOT: &str = "/v1/projects/demo-project/databases/(default)/documents";

// ----- Firestore, played by a fake -------------------------------------------------------------

/// A request as Firestore received it.
#[derive(Clone, Debug)]
struct Sent {
    /// `METHOD host:port path`.
    place: String,
    query: Option<String>,
    body: String,
    authorization: Option<String>,
}

#[derive(Clone)]
enum Reply {
    Answer(u16, String),
    /// A 303 to this path at the same origin.
    Redirect(String),
    /// A success whose body begins with this text and then never goes on.
    Stalled(String),
    /// The request never ends.
    Hang,
    /// The connection cannot be made.
    Refused,
}

#[derive(Default)]
struct State {
    replies: BTreeMap<String, Reply>,
    sent: Vec<Sent>,
    /// The documents that answer where no reply is set, for the tests of changes.
    documents: Option<Documents>,
    /// What becomes of the commits to come; each after them is answered.
    commits: VecDeque<Fate>,
}

/// What becomes of a commit.
enum Fate {
    /// Something else happens first, then it is answered.
    After(Box<dyn FnOnce(&mut Documents) + Send>),
    /// It is applied, and its answer is lost.
    Lost,
    /// It never arrives, and the sender cannot tell.
    Dropped,
    /// It is not applied, and the answer has this status, from which that cannot be told.
    Fails(u16),
    /// It is applied, and no answer ever comes.
    Silent,
    /// It is answered with a redirect to a document, and it is `applied` or not.
    Redirected { applied: bool },
}

impl State {
    /// The answer of the documents, or `None` when none comes.
    fn documents_answer(&mut self, request: &HttpRequest) -> Option<Reply> {
        let (url, body) = (request.url(), request.body());
        let documents = self.documents.as_mut()?;
        if !Documents::is_commit(url.path()) {
            let (status, body) = documents.answer(url.path(), url.query(), body);
            return Some(Reply::Answer(status, body));
        }
        let answered = |documents: &mut Documents| {
            let (status, body) = documents.commit(url.path(), body);
            Some(Reply::Answer(status, body))
        };
        match self.commits.pop_front() {
            None => answered(documents),
            Some(Fate::After(happens)) => {
                happens(documents);
                answered(documents)
            }
            Some(Fate::Lost) => {
                answered(documents);
                None
            }
            Some(Fate::Dropped) => None,
            Some(Fate::Fails(status)) => Some(Reply::Answer(status, String::from("{}"))),
            Some(Fate::Silent) => {
                answered(documents);
                Some(Reply::Hang)
            }
            Some(Fate::Redirected { applied }) => {
                if applied {
                    answered(documents);
                }
                Some(Reply::Redirect(format!("{ROOT}/users/alice")))
            }
        }
    }
}

#[derive(Clone)]
struct Firestore {
    state: Arc<Mutex<State>>,
    policy: EgressPolicy,
}

struct Body {
    chunk: Option<Vec<u8>>,
    /// Whether nothing more arrives after the chunk, not even the end.
    stalls: bool,
}

impl BodyStream for Body {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.chunk.take().filter(|chunk| !chunk.is_empty());
        if chunk.is_none() && self.stalls {
            return Box::pin(std::future::pending());
        }
        Box::pin(async move { Ok(chunk) })
    }
}

impl Firestore {
    fn answer(&self, place: &str, status: u16, body: &str) -> &Self {
        self.state
            .lock()
            .unwrap()
            .replies
            .insert(place.to_owned(), Reply::Answer(status, body.to_owned()));
        self
    }

    fn recorded(&self, place: &str, answer: &firecraft_testkit::standins::server::Answer) {
        self.answer(
            place,
            answer.status,
            std::str::from_utf8(&answer.body).unwrap(),
        );
    }

    fn stall(&self, place: &str, begun: &str) {
        self.state
            .lock()
            .unwrap()
            .replies
            .insert(place.to_owned(), Reply::Stalled(begun.to_owned()));
    }

    fn hang(&self, place: &str) {
        self.state
            .lock()
            .unwrap()
            .replies
            .insert(place.to_owned(), Reply::Hang);
    }

    fn sent(&self) -> Vec<Sent> {
        self.state.lock().unwrap().sent.clone()
    }

    /// The requests sent to Firestore's data API or listing, the emulator's own check aside.
    fn data_sent(&self) -> Vec<Sent> {
        self.sent()
            .into_iter()
            .filter(|sent| sent.place.contains("/v1/"))
            .collect()
    }

    fn forget_sent(&self) {
        self.state.lock().unwrap().sent.clear();
    }
}

impl HttpClient for Firestore {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        if let Err(error) = firecraft_ports::http::admit(&self.policy, &request) {
            return Box::pin(async move { Err(error) });
        }
        let url = request.url();
        let place = format!(
            "{} {}:{} {}",
            request.method().as_str(),
            url.host_str().unwrap_or_default(),
            url.port_or_known_default().unwrap_or_default(),
            url.path()
        );
        let mut state = self.state.lock().unwrap();
        state.sent.push(Sent {
            place: place.clone(),
            query: url.query().map(str::to_owned),
            body: String::from_utf8_lossy(request.body()).into_owned(),
            authorization: request
                .headers()
                .iter()
                .find(|header| header.name() == "authorization")
                .map(|header| String::from_utf8_lossy(header.value()).into_owned()),
        });
        let reply = state.replies.get(&place).cloned();
        let reply = reply.or_else(|| state.documents_answer(&request));
        match reply {
            Some(Reply::Answer(status, body)) => Box::pin(async move {
                Ok(HttpResponse {
                    status,
                    headers: Vec::new(),
                    body: Box::new(Body {
                        chunk: Some(body.into_bytes()),
                        stalls: false,
                    }),
                })
            }),
            Some(Reply::Redirect(to)) => Box::pin(async move {
                Ok(HttpResponse {
                    status: 303,
                    headers: vec![Header::new("location", to.into_bytes())?],
                    body: Box::new(Body {
                        chunk: None,
                        stalls: false,
                    }),
                })
            }),
            Some(Reply::Stalled(begun)) => Box::pin(async move {
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: Box::new(Body {
                        chunk: Some(begun.into_bytes()),
                        stalls: true,
                    }),
                })
            }),
            Some(Reply::Hang) => Box::pin(std::future::pending()),
            None | Some(Reply::Refused) => Box::pin(async {
                Err(Error::new(
                    Category::Network,
                    error_code!("network.connect"),
                ))
            }),
        }
    }
}

// ----- the rig ---------------------------------------------------------------------------------

struct Rig {
    spawner: FakeSpawner,
    firestore: Firestore,
    engine: Engine,
    logs: FakeLogSink,
    /// The device clock the commands read (FS-011).
    clock: FakeClock,
}

fn rig_with(source: &Source) -> Rig {
    rig_through(Arc::new(source.clone()), Fencing::Exclusive)
}

/// An engine that reaches its store through `adapters`.
fn rig_through(adapters: Arc<dyn StoreSource>, fencing: Fencing) -> Rig {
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
        random: Arc::new(FakeRandom::with_seed(3)),
        clock: Arc::new(FakeClock::default()),
        fencing,
        credentials: CredentialHome::Vault,
    };
    let policy = EgressPolicy::with_conditional(ConditionalHosts::fillable());
    let firestore = Firestore {
        state: Arc::new(Mutex::new(State::default())),
        policy: policy.clone(),
    };
    // The emulator answers its identifying request, as the connection's test asks it (KC-177).
    firestore.answer(&format!("GET {EMULATOR} /"), 200, "Ok");
    let network = NetworkPorts {
        http: Arc::new(firestore.clone()),
        signer: Arc::new(FakeSigner::new()),
        policy,
        google: None,
        gcloud: None,
        emulators: EmulatorReach::without_locators(PlatformKind::Desktop),
    };
    Rig {
        engine: Engine::with_network(
            commands::registry(about()).unwrap(),
            ports,
            Some(store),
            Some(network),
            None,
        ),
        spawner,
        firestore,
        logs,
        clock,
    }
}

fn rig() -> Rig {
    rig_with(&new_source())
}

impl Rig {
    fn invoker(&self) -> Invoker {
        self.engine.by(Caller::Interface)
    }

    /// Who changes documents: the command line, which does not say where a change was prepared for,
    /// as the interface has to.
    fn writer(&self) -> Invoker {
        self.engine.by(Caller::Cli)
    }

    fn run_with(&self, invoker: &Invoker, id: &str, params: &Value) -> Result<Value, Error> {
        let mut invocation = invoker.invoke(id, params);
        self.spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    }

    fn run(&self, id: &str, params: &Value) -> Result<Value, Error> {
        self.run_with(&self.invoker(), id, params)
    }

    fn ok(&self, id: &str, params: &Value) -> Value {
        self.run(id, params)
            .unwrap_or_else(|error| panic!("{id}: {error:?}"))
    }

    /// A real project's connection to `demo-project`, with a pasted token.
    fn real(&self) -> String {
        let added = self.ok(
            "connections.add_access_token",
            &json!({
                "token": "synthetic-pasted-token",
                "project_id": "demo-project",
                "environment": "development",
            }),
        );
        // Adding the connection tests its token and lists what it reaches; those requests are
        // not what the tests here look at.
        self.firestore.forget_sent();
        added["connection"]["id"].as_str().unwrap().to_owned()
    }

    /// An emulator connection to `demo-project`, its Firestore emulator at [`EMULATOR`].
    fn emulator(&self) -> String {
        let added = self.ok(
            "connections.add_emulator",
            &json!({"project_id": "demo-project", "firestore": EMULATOR}),
        );
        self.firestore.forget_sent();
        added["connection"]["id"].as_str().unwrap().to_owned()
    }

    /// Adds `database` to `connection` by hand, as the connection's record will hold it (CON-104).
    fn add_by_hand(&self, connection: &str, database: &str) {
        let local = self.engine.local();
        block_on(async {
            let mut slot = local.hold(StoreNeed::Open).await.unwrap();
            local.read_connections(&mut slot).await.unwrap();
            let (_, _, book) = slot.connections().unwrap();
            let held = book
                .entries
                .get_mut(&RecordId::parse(connection).unwrap())
                .unwrap();
            held.record.added_resources.push(Resource {
                kind: ResourceKind::FirestoreDatabase,
                name: database.to_owned(),
            });
        });
    }

    fn meter(&self) -> Value {
        self.ok("usage.session.get", &json!({}))
    }

    fn logged(&self) -> String {
        format!("{:?}", self.logs.records())
    }
}

fn place(method: &str, host: &str, path: &str) -> String {
    format!("{method} {host} {path}")
}

fn code(result: Result<Value, Error>) -> &'static str {
    result.unwrap_err().code().as_str()
}

/// The ids of a listing's databases with their marks.
fn databases(output: &Value) -> Vec<(String, bool, bool, bool, bool)> {
    output["databases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|database| {
            (
                database["id"].as_str().unwrap().to_owned(),
                database["listed"].as_bool().unwrap(),
                database["added_by_hand"].as_bool().unwrap(),
                database["gone"].as_bool().unwrap(),
                database["opens"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn row(
    id: &str,
    listed: bool,
    by_hand: bool,
    gone: bool,
    opens: bool,
) -> (String, bool, bool, bool, bool) {
    (id.to_owned(), listed, by_hand, gone, opens)
}

const LISTING: &str = "/v1/projects/demo-project/databases";

// ----- firestore.databases.list ----------------------------------------------------------------

#[test]
fn the_database_listing_shows_every_attribute_and_whether_each_database_opens() {
    covers!(C: "FS-001", "QA-057", "CON-040");
    let rig = rig();
    let id = rig.real();
    rig.add_by_hand(&id, "typed-db");
    rig.add_by_hand(&id, "legacy");
    rig.firestore
        .recorded(&place("GET", GOOGLE, LISTING), &recorded::databases());
    let listed = rig.ok("firestore.databases.list", &json!({"connection": id}));
    assert_eq!(listed["listing"], "listed");
    assert_eq!(listed["emulator"], false);
    assert_eq!(listed["none_listed"], false);
    assert_eq!(listed["refused"], Value::Null);
    assert_eq!(
        databases(&listed),
        [
            row("(default)", true, false, false, true),
            row("legacy", true, true, false, false),
            row("enterprise-db", true, false, false, false),
            row("typed-db", false, true, false, true),
        ]
    );
    let default = &listed["databases"][0];
    assert_eq!(default["edition"]["state"], "known");
    assert_eq!(default["edition"]["value"]["shown"], "STANDARD");
    assert_eq!(default["mode"]["value"]["shown"], "FIRESTORE_NATIVE");
    assert_eq!(
        default["firestore_access"]["value"]["shown"],
        "DATA_ACCESS_MODE_ENABLED"
    );
    assert_eq!(default["location"]["shown"], "nam5");
    assert_eq!(
        default["point_in_time_recovery"]["value"]["shown"],
        "POINT_IN_TIME_RECOVERY_ENABLED"
    );
    // Datastore mode is listed and never opens (FS-003); its absent access mode is shown as not
    // known, followed by what it is read as.
    let legacy = &listed["databases"][1];
    assert_eq!(
        legacy["unsupported"]["code"],
        "firestore.database_unsupported"
    );
    assert_eq!(legacy["unsupported"]["property"], "type");
    assert_eq!(legacy["unsupported"]["value"], "DATASTORE_MODE");
    assert_eq!(legacy["firestore_access"]["state"], "absent");
    assert_eq!(
        legacy["firestore_access"]["read_as"],
        "DATA_ACCESS_MODE_ENABLED"
    );
    assert_eq!(legacy["point_in_time_recovery"]["state"], "absent");
    // An Enterprise database with Firestore data access off (KC-470).
    let enterprise = &listed["databases"][2];
    assert_eq!(
        enterprise["unsupported"]["property"],
        "firestoreDataAccessMode"
    );
    assert_eq!(
        enterprise["unsupported"]["value"],
        "DATA_ACCESS_MODE_DISABLED"
    );
    assert_eq!(enterprise["unsupported"]["enterprise"], true);
    // A database added by hand: every attribute not known, and it opens (FS-004).
    let typed = &listed["databases"][3];
    for attribute in [
        "edition",
        "mode",
        "firestore_access",
        "point_in_time_recovery",
    ] {
        assert_eq!(typed[attribute]["state"], "not_known", "{attribute}");
    }
    assert_eq!(
        listed["console_address"],
        "https://console.firebase.google.com/project/demo-project/firestore"
    );

    // One request, the listing, with the connection's token; read when asked, and nothing else.
    let sent = rig.firestore.data_sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].place, place("GET", GOOGLE, LISTING));
    assert_eq!(
        sent[0].authorization.as_deref(),
        Some("Bearer synthetic-pasted-token")
    );
    // The listing reads no document: the meter counts nothing.
    assert_eq!(rig.meter()["connections"], json!([]));
}

#[test]
fn a_database_the_listing_refuses_to_open_is_refused_before_anything_is_sent() {
    covers!("FS-003");
    let rig = rig();
    let id = rig.real();
    rig.firestore
        .recorded(&place("GET", GOOGLE, LISTING), &recorded::databases());
    rig.ok("firestore.databases.list", &json!({"connection": id}));
    rig.firestore.forget_sent();
    for database in ["legacy", "enterprise-db"] {
        let refused = rig
            .run(
                "firestore.collections.list",
                &json!({"connection": id, "database": database}),
            )
            .unwrap_err();
        assert_eq!(refused.category(), Category::Unsupported);
        assert_eq!(refused.code().as_str(), "firestore.database_unsupported");
    }
    assert!(rig.firestore.data_sent().is_empty());
}

#[test]
fn a_database_no_longer_listed_is_marked_gone() {
    covers!(C: "CON-111", "FS-001");
    let rig = rig();
    let id = rig.real();
    let at = place("GET", GOOGLE, LISTING);
    rig.firestore.recorded(&at, &recorded::databases());
    rig.ok("firestore.databases.list", &json!({"connection": id}));
    rig.firestore.answer(
        &at,
        200,
        r#"{"databases":[{"name":"projects/demo-project/databases/(default)","type":"FIRESTORE_NATIVE","databaseEdition":"STANDARD","firestoreDataAccessMode":"DATA_ACCESS_MODE_ENABLED"},{"name":"projects/demo-project/databases/created-meanwhile","type":"FIRESTORE_NATIVE","databaseEdition":"STANDARD"}]}"#,
    );
    let again = rig.ok("firestore.databases.list", &json!({"connection": id}));
    assert_eq!(
        databases(&again),
        [
            row("(default)", true, false, false, true),
            row("created-meanwhile", true, false, false, true),
            row("enterprise-db", false, false, true, false),
            row("legacy", false, false, true, false),
        ]
    );
    // A database gone is no longer refused for what it was: its tabs show the service's answer.
    rig.firestore.answer(
        &place(
            "POST",
            GOOGLE,
            "/v1/projects/demo-project/databases/legacy/documents:listCollectionIds",
        ),
        200,
        "{}",
    );
    rig.ok(
        "firestore.collections.list",
        &json!({"connection": id, "database": "legacy"}),
    );
}

#[test]
fn a_refused_listing_is_reported_with_what_it_names_and_changes_nothing_else() {
    covers!(C: "FS-004", "CON-041");
    let rig = rig();
    let id = rig.real();
    rig.add_by_hand(&id, "typed-db");
    // One attempt only, so that the quota refusal is not retried after a wait.
    rig.ok(
        "settings.set",
        &json!({"key": "network.retry_attempts", "value": 1}),
    );
    let at = place("GET", GOOGLE, LISTING);
    rig.firestore.recorded(&at, &recorded::databases());
    rig.ok("firestore.databases.list", &json!({"connection": id}));
    for (answer, category, code) in [
        (
            FirestoreAnswer::PermissionDenied,
            "Permission",
            "google.permission_denied",
        ),
        (
            FirestoreAnswer::ServiceDisabled,
            "Permission",
            "google.service_disabled",
        ),
        (FirestoreAnswer::Quota, "Quota", "google.quota"),
    ] {
        rig.firestore
            .recorded(&at, &recorded::answer(FirestoreRequest::Databases, answer));
        let listed = rig.ok("firestore.databases.list", &json!({"connection": id}));
        assert_eq!(listed["listing"], "refused", "{answer:?}");
        let refused = &listed["refused"];
        assert_eq!(
            refused["category"].as_str().unwrap().to_lowercase(),
            category.to_lowercase(),
            "{answer:?}"
        );
        assert_eq!(refused["code"], code, "{answer:?}");
        assert_eq!(
            refused["request"], "firestore.projects.databases.list",
            "{answer:?}"
        );
        match answer {
            FirestoreAnswer::PermissionDenied => {
                assert_eq!(refused["permission"]["shown"], "datastore.databases.list");
            }
            FirestoreAnswer::ServiceDisabled => {
                assert_eq!(refused["api"]["shown"], "firestore.googleapis.com");
            }
            _ => assert_eq!(refused["permission"], Value::Null),
        }
        // `(default)` offered first, then the databases added by hand; the user may type one.
        assert_eq!(
            databases(&listed),
            [
                row("(default)", false, false, false, true),
                row("typed-db", false, true, false, true),
            ]
        );
    }
    // The last listing is kept as it was: nothing was marked gone, nothing refused anew.
    rig.firestore.recorded(&at, &recorded::databases());
    let again = rig.ok("firestore.databases.list", &json!({"connection": id}));
    assert!(databases(&again).iter().all(|(_, _, _, gone, _)| !gone));
    assert_eq!(rig.meter()["connections"], json!([]));
}

#[test]
fn an_empty_listing_is_a_project_without_a_database() {
    covers!(C: "CON-115");
    let rig = rig();
    let id = rig.real();
    rig.firestore
        .answer(&place("GET", GOOGLE, LISTING), 200, "{}");
    let listed = rig.ok("firestore.databases.list", &json!({"connection": id}));
    assert_eq!(listed["listing"], "listed");
    assert_eq!(listed["databases"], json!([]));
    assert_eq!(listed["none_listed"], true);
    assert_eq!(
        listed["console_address"],
        "https://console.firebase.google.com/project/demo-project/firestore"
    );
}

#[test]
fn an_emulator_connection_lists_nothing_and_offers_the_default_and_its_own_databases() {
    covers!(C: "FS-173", "CON-040", "FS-001");
    let rig = rig();
    let id = rig.emulator();
    rig.add_by_hand(&id, "typed-db");
    let listed = rig.ok("firestore.databases.list", &json!({"connection": id}));
    assert_eq!(listed["listing"], "not_served_by_emulator");
    assert_eq!(listed["emulator"], true);
    assert_eq!(listed["console_address"], Value::Null);
    assert_eq!(
        databases(&listed),
        [
            row("(default)", false, false, false, true),
            row("typed-db", false, true, false, true),
        ]
    );
    assert!(
        rig.firestore.sent().is_empty(),
        "{:?}",
        rig.firestore.sent()
    );
}

// ----- firestore.collections.list --------------------------------------------------------------

#[test]
fn collections_are_listed_a_page_of_a_hundred_at_a_time_at_the_root_and_under_a_document() {
    covers!(C: "FS-005", "FS-140");
    let rig = rig();
    let id = rig.real();
    let root = place("POST", GOOGLE, &format!("{ROOT}:listCollectionIds"));
    rig.firestore.answer(
        &root,
        200,
        r#"{"collectionIds":["users","orders"],"nextPageToken":"next-1"}"#,
    );
    let first = rig.ok("firestore.collections.list", &json!({"connection": id}));
    assert_eq!(first["collections"], json!(["users", "orders"]));
    assert_eq!(first["more_exist"], true);
    assert_eq!(first["next_page_token"], "next-1");
    rig.firestore
        .answer(&root, 200, r#"{"collectionIds":["zebras"]}"#);
    let second = rig.ok(
        "firestore.collections.list",
        &json!({"connection": id, "database": "(default)", "page_token": "next-1"}),
    );
    assert_eq!(second["collections"], json!(["zebras"]));
    assert_eq!(second["more_exist"], false);
    assert_eq!(second["next_page_token"], Value::Null);

    let under = place(
        "POST",
        GOOGLE,
        &format!("{ROOT}/users/al%20ice:listCollectionIds"),
    );
    rig.firestore.answer(&under, 200, "{}");
    let none = rig.ok(
        "firestore.collections.list",
        &json!({"connection": id, "parent": "users/al ice"}),
    );
    assert_eq!(none["collections"], json!([]));
    assert_eq!(none["more_exist"], false);

    let sent = rig.firestore.data_sent();
    let bodies: Vec<(&str, &str)> = sent
        .iter()
        .map(|sent| (sent.place.as_str(), sent.body.as_str()))
        .collect();
    assert_eq!(
        bodies,
        [
            (root.as_str(), r#"{"pageSize":100}"#),
            (root.as_str(), r#"{"pageSize":100,"pageToken":"next-1"}"#),
            (under.as_str(), r#"{"pageSize":100}"#),
        ]
    );
    // One read per request, whatever it returned (KC-502), by path.
    let meter = rig.meter();
    let database = &meter["connections"][0]["resources"][0];
    assert_eq!(database["database"], "(default)");
    assert_eq!(database["figures"]["exact"]["reads"], 3);
    assert_eq!(
        database["paths"],
        json!([
            {"path": "", "other_paths": false, "collection_group": false, "figures": figures(2, 0)},
            {"path": "users/al ice", "other_paths": false, "collection_group": false, "figures": figures(1, 0)},
        ])
    );
}

fn figures(reads: u64, estimated: u64) -> Value {
    let tally =
        |reads: u64| json!({"reads": reads, "writes": 0, "deletes": 0, "failed": 0, "unknown": 0});
    json!({"exact": tally(reads), "estimated": tally(estimated), "at_least": false})
}

#[test]
fn a_path_or_a_database_id_that_breaks_a_rule_is_refused_before_anything_is_sent() {
    covers!(C: "FS-007", "FS-004");
    let rig = rig();
    let id = rig.real();
    for (command, params, code, rule) in [
        (
            "firestore.collections.list",
            json!({"connection": id, "parent": "users"}),
            "navigation.path_invalid",
            "path_not_document",
        ),
        (
            "firestore.documents.get",
            json!({"connection": id, "path": "users//alice"}),
            "navigation.path_invalid",
            "id_empty",
        ),
        (
            "firestore.documents.list",
            json!({"connection": id, "collection": "users/alice"}),
            "navigation.path_invalid",
            "path_not_collection",
        ),
        (
            "firestore.documents.list",
            json!({"connection": id, "collection": "users/alice/"}),
            "navigation.path_invalid",
            "id_empty",
        ),
        (
            "firestore.documents.get",
            json!({"connection": id, "database": "Not An Id", "path": "users/alice"}),
            "firestore.database_id_invalid",
            "",
        ),
    ] {
        let refused = rig.run(command, &params).unwrap_err();
        assert_eq!(refused.category(), Category::InvalidInput, "{params}");
        assert_eq!(refused.code().as_str(), code, "{params}");
        if !rule.is_empty() {
            assert_eq!(
                refused.fact("rule").map(|rule| rule.to_string()),
                Some(rule.to_owned()),
                "{params}"
            );
        }
    }
    assert!(rig.firestore.data_sent().is_empty());
}

// ----- firestore.documents.list ----------------------------------------------------------------

const PAGE: &str = r#"{"documents":[{"name":"projects/demo-project/databases/(default)/documents/users/alice","fields":{"age":{"integerValue":"42"},"ratio":{"doubleValue":0.1},"whole":{"doubleValue":3},"big":{"integerValue":"9007199254740993"}},"createTime":"2026-12-19T10:15:30.123456Z","updateTime":"2026-12-20T10:15:30.123456Z"},{"name":"projects/demo-project/databases/(default)/documents/users/bob","fields":{},"createTime":"2026-12-19T10:15:30Z","updateTime":"2026-12-19T10:15:30Z"}],"nextPageToken":"page-2"}"#;

#[test]
fn a_collection_is_listed_one_page_at_a_time_in_typed_json_without_a_read_time() {
    covers!(C: "FS-009", "FS-011", "FS-140");
    let rig = rig();
    let id = rig.real();
    let at = place("GET", GOOGLE, &format!("{ROOT}/users"));
    rig.firestore.answer(&at, 200, PAGE);
    let page = rig.ok(
        "firestore.documents.list",
        &json!({"connection": id, "collection": "users"}),
    );
    assert_eq!(page["page_size"], 50);
    assert_eq!(page["more_exist"], true);
    assert_eq!(page["next_page_token"], "page-2");
    assert_eq!(
        page["entries"],
        json!([
            {"found": {
                "path": "users/alice",
                "createTime": "2026-12-19T10:15:30.123456Z",
                "updateTime": "2026-12-20T10:15:30.123456Z",
                "data": {"age": 42, "ratio": 0.1, "whole": {"$double": 3}, "big": {"$int": "9007199254740993"}},
            }},
            {"found": {
                "path": "users/bob",
                "createTime": "2026-12-19T10:15:30.000000Z",
                "updateTime": "2026-12-19T10:15:30.000000Z",
                "data": {},
            }},
        ])
    );
    // The last page: no token, no more.
    rig.firestore.answer(&at, 200, r#"{"documents":[]}"#);
    rig.ok(
        "settings.set",
        &json!({"key": "behavior.firestore_page_size", "value": 20}),
    );
    let last = rig.ok(
        "firestore.documents.list",
        &json!({"connection": id, "collection": "users", "page_token": "page-2"}),
    );
    assert_eq!(last["entries"], json!([]));
    assert_eq!(last["more_exist"], false);
    assert_eq!(last["page_size"], 20);
    let own = rig.ok(
        "firestore.documents.list",
        &json!({"connection": id, "collection": "users", "page_size": 1000}),
    );
    assert_eq!(own["page_size"], 1000);

    // Its own page size always, the token as received, no `showMissing`, no `readTime`.
    let queries: Vec<Option<String>> = rig
        .firestore
        .data_sent()
        .into_iter()
        .map(|sent| sent.query)
        .collect();
    assert_eq!(
        queries,
        [
            Some("pageSize=50".to_owned()),
            Some("pageSize=20&pageToken=page-2".to_owned()),
            Some("pageSize=1000".to_owned()),
        ]
    );
    let meter = rig.meter();
    assert_eq!(
        meter["connections"][0]["resources"][0]["paths"],
        json!([{"path": "users", "other_paths": false, "collection_group": false, "figures": figures(2, 0)}])
    );
}

#[test]
fn a_page_size_outside_ten_to_a_thousand_is_refused_before_anything_is_sent() {
    covers!(C: "FS-009");
    let rig = rig();
    let id = rig.real();
    for size in [0, 9, 1001] {
        let refused = rig
            .run(
                "firestore.documents.list",
                &json!({"connection": id, "collection": "users", "page_size": size}),
            )
            .unwrap_err();
        assert_eq!(refused.code().as_str(), "settings.invalid_value", "{size}");
        assert_eq!(
            refused.fact("setting").map(|setting| setting.to_string()),
            Some("behavior.firestore_page_size".to_owned())
        );
        let set = rig.run(
            "settings.set",
            &json!({"key": "behavior.firestore_page_size", "value": size}),
        );
        assert_eq!(code(set), "settings.invalid_value", "{size}");
    }
    assert!(rig.firestore.data_sent().is_empty());
}

#[test]
fn paths_without_documents_are_listed_on_request_and_counted_as_estimates() {
    covers!(C: "FS-008", "FS-140");
    let rig = rig();
    let id = rig.real();
    rig.firestore.answer(
        &place("GET", GOOGLE, &format!("{ROOT}/users")),
        200,
        r#"{"documents":[{"name":"projects/demo-project/databases/(default)/documents/users/alice","fields":{},"createTime":"2026-12-19T10:15:30Z","updateTime":"2026-12-19T10:15:30Z"},{"name":"projects/demo-project/databases/(default)/documents/users/ghost"}]}"#,
    );
    let page = rig.ok(
        "firestore.documents.list",
        &json!({"connection": id, "collection": "users", "show_missing": true}),
    );
    assert_eq!(page["entries"][1], json!({"missing": "users/ghost"}));
    assert_eq!(page["entries"][0]["found"]["path"], "users/alice");
    assert_eq!(page["more_exist"], false);
    assert_eq!(
        rig.firestore.data_sent()[0].query.as_deref(),
        Some("pageSize=50&showMissing=true")
    );
    let meter = rig.meter();
    assert_eq!(
        meter["connections"][0]["figures"],
        figures(1, 1),
        "a path without a document is counted as ~1 (FS-142)"
    );
}

// ----- firestore.documents.get -----------------------------------------------------------------

#[test]
fn a_document_is_read_by_batch_get_and_a_missing_one_is_answered_as_missing() {
    covers!(C: "FS-007", "FS-140");
    let rig = rig();
    let id = rig.real();
    let at = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
    rig.firestore.answer(
        &at,
        200,
        r#"[{"found":{"name":"projects/demo-project/databases/(default)/documents/users/alice","fields":{"name":{"stringValue":"Alice"}},"createTime":"2026-12-19T10:15:30Z","updateTime":"2026-12-19T10:15:30Z"},"readTime":"2026-12-21T00:00:00Z"}]"#,
    );
    let found = rig.ok(
        "firestore.documents.get",
        &json!({"connection": id, "path": "users/alice"}),
    );
    assert_eq!(found["missing"], false);
    assert_eq!(found["path"], "users/alice");
    assert_eq!(found["document"]["data"], json!({"name": "Alice"}));
    assert_eq!(found["gone_at"], Value::Null);

    rig.firestore.answer(
        &at,
        200,
        r#"[{"missing":"projects/demo-project/databases/(default)/documents/users/nobody","readTime":"2026-12-21T00:00:00Z"}]"#,
    );
    let missing = rig.ok(
        "firestore.documents.get",
        &json!({"connection": id, "path": "users/nobody"}),
    );
    assert_eq!(missing["missing"], true);
    assert_eq!(missing["document"], Value::Null);
    let at = missing["gone_at"].as_str().unwrap();
    assert!(at.starts_with("2026-12-21T00:00:00"));

    // The name goes in the body, never in the address (FS-306).
    let sent = rig.firestore.data_sent();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[1].body,
        r#"{"documents":["projects/demo-project/databases/(default)/documents/users/nobody"]}"#
    );
    let paths = &rig.meter()["connections"][0]["resources"][0]["paths"];
    assert_eq!(
        *paths,
        json!([
            {"path": "users/alice", "other_paths": false, "collection_group": false, "figures": figures(1, 0)},
            {"path": "users/nobody", "other_paths": false, "collection_group": false, "figures": figures(0, 1)},
        ])
    );
}

#[test]
fn a_document_read_cut_short_is_counted_for_what_arrived() {
    covers!(C: "FS-140");
    let rig = rig();
    let id = rig.real();
    let at = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
    rig.firestore.answer(
        &at,
        200,
        r#"[{"found":{"name":"projects/demo-project/databases/(default)/documents/users/alice"}},{"error":{"code":403,"status":"PERMISSION_DENIED"}}]"#,
    );
    let params = json!({"connection": id, "path": "users/alice"});
    let refused = rig.run("firestore.documents.get", &params).unwrap_err();
    assert_eq!(refused.category(), Category::Permission);
    assert_eq!(rig.meter()["connections"][0]["figures"], figures(1, 0));
}

#[test]
fn a_document_a_listing_named_is_read_whatever_its_id_and_the_length_of_its_name() {
    covers!(C: "FS-007");
    let rig = rig();
    let id = rig.real();
    let at = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
    // An ID Firestore reserves, which older data still holds, and a name above 6 KiB: a command
    // that reads judges neither, since a listing may have named both.
    let long = vec![format!("c/{}", "d".repeat(1000)); 7].join("/");
    for path in ["users/__id7__", long.as_str()] {
        let name = format!("projects/demo-project/databases/(default)/documents/{path}");
        rig.firestore.answer(
            &at,
            200,
            &format!(r#"[{{"missing":"{name}","readTime":"2026-12-21T00:00:00Z"}}]"#),
        );
        let got = rig.ok(
            "firestore.documents.get",
            &json!({"connection": id, "path": path}),
        );
        assert_eq!(got["missing"], true);
    }
    assert_eq!(rig.firestore.data_sent().len(), 2);
}

#[test]
fn a_not_found_answer_is_the_database_s_absence() {
    covers!(C: "FS-004");
    let rig = rig();
    let id = rig.real();
    rig.firestore.recorded(
        &place(
            "POST",
            GOOGLE,
            "/v1/projects/demo-project/databases/typo-db/documents:batchGet",
        ),
        &recorded::not_found(),
    );
    let refused = rig
        .run(
            "firestore.documents.get",
            &json!({"connection": id, "database": "typo-db", "path": "users/alice"}),
        )
        .unwrap_err();
    assert_eq!(refused.category(), Category::NotFound);
    assert_eq!(refused.code().as_str(), "firestore.database_not_found");
    assert_eq!(rig.meter()["connections"], json!([]));
}

#[test]
fn a_refused_data_request_is_the_command_s_error() {
    covers!(C: "FS-005", "CON-041");
    let rig = rig();
    let id = rig.real();
    rig.firestore.recorded(
        &place("POST", GOOGLE, &format!("{ROOT}:listCollectionIds")),
        &recorded::answer(
            FirestoreRequest::CollectionIds,
            FirestoreAnswer::PermissionDenied,
        ),
    );
    let refused = rig
        .run("firestore.collections.list", &json!({"connection": id}))
        .unwrap_err();
    assert_eq!(refused.category(), Category::Permission);
    // A refusal reads nothing: the meter counts nothing.
    assert_eq!(rig.meter()["connections"], json!([]));
}

// ----- the emulator ----------------------------------------------------------------------------

#[test]
fn an_emulator_connection_reads_its_own_emulator_with_the_admin_token_counted_apart() {
    covers!(C: "CON-032", "FS-005", "FS-140");
    let rig = rig();
    let id = rig.emulator();
    let at = place("POST", EMULATOR, &format!("{ROOT}:listCollectionIds"));
    rig.firestore
        .answer(&at, 200, r#"{"collectionIds":["users"]}"#);
    let listed = rig.ok("firestore.collections.list", &json!({"connection": id}));
    assert_eq!(listed["collections"], json!(["users"]));
    let sent = rig.firestore.data_sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].place, at);
    assert_eq!(sent[0].authorization.as_deref(), Some("Bearer owner"));
    let meter = rig.meter();
    assert_eq!(meter["connections"][0]["emulator"], true);
    assert_eq!(meter["connections"][0]["figures"], figures(1, 0));
}

// ----- cancellation ----------------------------------------------------------------------------

#[test]
fn a_cancelled_read_stops_and_counts_nothing() {
    covers!("ARC-037");
    let rig = rig();
    let id = rig.real();
    rig.firestore
        .hang(&place("POST", GOOGLE, &format!("{ROOT}:batchGet")));
    let mut invocation = rig.invoker().invoke(
        "firestore.documents.get",
        &json!({"connection": id, "path": "users/alice"}),
    );
    rig.spawner.run_until_stalled();
    assert_eq!(rig.firestore.data_sent().len(), 1);
    invocation.cancel();
    rig.spawner.run_until_stalled();
    let ended = block_on(invocation.outcome())
        .expect("the invocation ends")
        .unwrap_err();
    assert_eq!(ended.category(), Category::Cancelled);
    assert_eq!(rig.firestore.data_sent().len(), 1, "nothing more is sent");
    assert_eq!(rig.meter()["connections"], json!([]));
}

/// A request that Google's quota refuses waits, and says why, how long and which attempt follows.
#[test]
fn a_wait_before_a_retry_names_its_cause_the_attempt_and_the_time_left() {
    covers!("ARC-052", "ARC-036");
    let rig = rig();
    let id = rig.real();
    let at = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
    rig.firestore.recorded(
        &at,
        &recorded::answer(FirestoreRequest::BatchGet, FirestoreAnswer::Quota),
    );
    let mut invocation = rig.invoker().invoke(
        "firestore.documents.get",
        &json!({"connection": id, "path": "users/alice"}),
    );
    rig.spawner.run_until_stalled();
    let mut waits = Vec::new();
    while let Some(event) = invocation.try_next() {
        if let crate::Event::Progress(progress) = event {
            waits.extend(progress.waiting);
        }
    }
    let [wait] = waits[..] else {
        panic!("one wait: {waits:?}");
    };
    assert_eq!(wait.cause, Category::Quota);
    assert_eq!((wait.attempt, wait.attempts), (2, 5));
    // The first delay is at most half a second.
    assert!(wait.left <= Duration::from_millis(500), "{wait:?}");
    assert_eq!(rig.clock.nearest_sleeper(), Some(wait.left));
    invocation.cancel();
}

// ----- the meter through its commands -----------------------------------------------------------

#[test]
fn the_meter_counts_each_tab_and_resets_a_connection_with_its_tabs() {
    covers!("PRD-016");
    let rig = rig();
    let real = rig.real();
    let emulator = rig.emulator();
    rig.firestore.answer(
        &place("POST", GOOGLE, &format!("{ROOT}:listCollectionIds")),
        200,
        "{}",
    );
    rig.firestore.answer(
        &place("POST", EMULATOR, &format!("{ROOT}:listCollectionIds")),
        200,
        "{}",
    );
    let tab = rig.invoker().in_tab("tab-1");
    rig.run_with(
        &tab,
        "firestore.collections.list",
        &json!({"connection": real}),
    )
    .unwrap();
    rig.run_with(
        &tab,
        "firestore.collections.list",
        &json!({"connection": emulator}),
    )
    .unwrap();
    rig.ok("firestore.collections.list", &json!({"connection": real}));

    let meter = rig.meter();
    assert_eq!(meter["connections"].as_array().unwrap().len(), 2);
    let tabs: Vec<(String, String, u64)> = meter["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tab| {
            (
                tab["tab"].as_str().unwrap().to_owned(),
                tab["connection"].as_str().unwrap().to_owned(),
                tab["figures"]["exact"]["reads"].as_u64().unwrap(),
            )
        })
        .collect();
    let mut expected = vec![
        ("tab-1".to_owned(), real.clone(), 1),
        ("tab-1".to_owned(), emulator.clone(), 1),
    ];
    expected.sort();
    let mut tabs_sorted = tabs;
    tabs_sorted.sort();
    assert_eq!(tabs_sorted, expected);

    let after = rig.ok("usage.session.reset", &json!({"connection": real}));
    assert_eq!(after["connections"].as_array().unwrap().len(), 1);
    assert_eq!(after["connections"][0]["connection"], emulator.as_str());
    assert_eq!(after["tabs"].as_array().unwrap().len(), 1);
    let none = rig.ok("usage.session.reset", &json!({}));
    assert_eq!(none, json!({"connections": [], "tabs": []}));
    // What the usage history takes is kept through a reset.
    assert_eq!(rig.engine.take_usage().len(), 2);
    assert!(rig.engine.take_usage().is_empty());
}

#[test]
fn no_document_path_or_value_reaches_the_log() {
    covers!("SEC-091");
    let rig = rig();
    let id = rig.real();
    rig.firestore
        .answer(&place("GET", GOOGLE, &format!("{ROOT}/users")), 200, PAGE);
    rig.ok(
        "firestore.documents.list",
        &json!({"connection": id, "collection": "users"}),
    );
    rig.run(
        "firestore.documents.get",
        &json!({"connection": id, "path": "users//secret"}),
    )
    .unwrap_err();
    let logged = rig.logged();
    for remote in [
        "alice",
        "bob",
        "9007199254740993",
        "users",
        "secret",
        "page-2",
    ] {
        assert!(!logged.contains(remote), "{remote} in {logged}");
    }
}

// ----- the commands as spec 007 lists them -----------------------------------------------------

#[test]
fn the_firestore_reads_and_the_meter_s_commands_are_declared_as_their_rows_say() {
    covers!("FS-160", "PRD-016");
    use firecraft_model::{Confirm, Effect, RunsAs, Undo};
    let rig = rig();
    let registry = rig.engine.registry();
    for (id, effect) in [
        ("firestore.databases.list", Effect::Read),
        ("firestore.collections.list", Effect::Read),
        ("firestore.documents.list", Effect::Read),
        ("firestore.documents.get", Effect::Read),
        ("usage.session.get", Effect::Local),
        ("usage.session.reset", Effect::Local),
    ] {
        let meta = registry.spec(id).unwrap().meta();
        assert_eq!(meta.effect, effect, "{id}");
        assert_eq!(meta.runs_as, RunsAs::Call, "{id}");
        assert_eq!(meta.undo, Undo::None, "{id}");
        assert_eq!(meta.confirm, Confirm::None, "{id}");
        assert!(!meta.interactive_only, "{id}");
        assert!(!meta.external, "{id}");
    }
}

#[test]
fn a_page_size_is_the_call_s_or_the_setting_s_and_between_ten_and_a_thousand() {
    covers!("FS-009");
    use super::page_size;
    assert_eq!(page_size(None, 50).unwrap().get(), 50);
    assert_eq!(page_size(Some(10), 50).unwrap().get(), 10);
    assert_eq!(page_size(Some(1000), 50).unwrap().get(), 1000);
    for refused in [Some(0), Some(9), Some(1001), Some(u32::MAX)] {
        assert_eq!(
            page_size(refused, 50).unwrap_err().code().as_str(),
            "settings.invalid_value"
        );
    }
    assert!(page_size(None, 9).is_err());
}

const ONLY_DEFAULT: &str = r#"{"databases":[{"name":"projects/demo-project/databases/(default)","type":"FIRESTORE_NATIVE","databaseEdition":"STANDARD","firestoreDataAccessMode":"DATA_ACCESS_MODE_ENABLED"}]}"#;

/// A database added by hand that a later listing no longer names is one row, marked both added
/// and gone (CON-104, CON-111).
#[test]
fn a_database_added_by_hand_that_has_gone_is_listed_once() {
    covers!(C: "CON-111", "FS-001");
    let rig = rig();
    let id = rig.real();
    rig.add_by_hand(&id, "legacy");
    rig.add_by_hand(&id, "never-listed");
    let at = place("GET", GOOGLE, LISTING);
    rig.firestore.recorded(&at, &recorded::databases());
    rig.ok("firestore.databases.list", &json!({"connection": id}));
    rig.firestore.answer(&at, 200, ONLY_DEFAULT);
    let again = rig.ok("firestore.databases.list", &json!({"connection": id}));
    let rows = |database: &str| -> Vec<Value> {
        again["databases"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["id"] == database)
            .cloned()
            .collect()
    };
    let legacy = rows("legacy");
    assert_eq!(legacy.len(), 1, "{again}");
    assert_eq!(legacy[0]["gone"], true);
    assert_eq!(legacy[0]["added_by_hand"], true);
    let never = rows("never-listed");
    assert_eq!(never.len(), 1);
    assert_eq!(never[0]["gone"], false);
}

/// What one project's listing told, and the names seen in it, are not applied to another project
/// once an import replaces the connection, which keeps its ID (LOC-041, FS-003, CON-111).
#[test]
fn a_replaced_connection_keeps_nothing_of_the_listing_of_its_old_project() {
    covers!("LOC-041", "FS-003");
    let rig = rig();
    let real = rig.real();
    let at = place("GET", GOOGLE, LISTING);
    rig.firestore.recorded(&at, &recorded::databases());
    rig.ok("firestore.databases.list", &json!({"connection": real}));
    let names = || rig.ok("known_names.list", &json!({"connection": real}))["names"].clone();
    assert_ne!(names(), json!([]));
    let emulator = rig.emulator();
    let exported = rig.ok("settings.export", &json!({}));
    let mut file: Value = serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap();
    let connections = file["connections"].as_array_mut().unwrap();
    connections.retain(|connection| connection["id"] == emulator.as_str());
    connections[0]["id"] = json!(real);
    connections[0]["projectId"] = json!("demo-other");
    let confirmed = [
        "hosts",
        "environment",
        "read_only",
        "credential",
        "resource_set",
        "read_only_marks",
    ]
    .map(|what| format!("connection:{real}:{what}"));
    rig.ok(
        "settings.import",
        &json!({
            "contents": file.to_string(),
            "sections": ["connections"],
            "connections": [{"id": real, "choice": "replace"}],
            "apply": true,
            "confirmed": confirmed,
        }),
    );
    assert_eq!(names(), json!([]));
    // `legacy` must not open in the old project; the new one's was never judged.
    rig.firestore.answer(
        &place(
            "POST",
            EMULATOR,
            "/v1/projects/demo-other/databases/legacy/documents:listCollectionIds",
        ),
        200,
        "{}",
    );
    rig.ok(
        "firestore.collections.list",
        &json!({"connection": real, "database": "legacy"}),
    );
}

/// A listing's answer that arrives after its connection was replaced is kept for the project it
/// was asked of only (LOC-041, CON-111).
#[test]
fn a_late_listing_is_not_taken_for_the_project_that_replaced_its_own() {
    covers!("LOC-041");
    let session = Session::default();
    let old = ConnectionRecord::new(
        RecordId::parse("11111111-1111-4111-8111-111111111111").unwrap(),
        String::from("Demo"),
        String::from("demo-project"),
        Method::PastedToken,
        Environment::Development,
        None,
        None,
    );
    let new = ConnectionRecord {
        project_id: String::from("demo-other"),
        ..old.clone()
    };
    let one = |database: &str| BTreeMap::from([(database.to_owned(), None)]);
    let editions = BTreeMap::from([(String::from("(default)"), Edition::Enterprise)]);
    assert!(
        session
            .listed(ListingsOf::of(&new), one("(default)"), BTreeMap::new())
            .is_empty()
    );
    session.listed(ListingsOf::of(&old), one("orders"), editions);
    assert_eq!(
        session.edition(&ListingsOf::of(&new), "(default)"),
        Edition::Standard
    );
    let gone = session.listed(ListingsOf::of(&new), one("(default)"), BTreeMap::new());
    assert!(gone.is_empty(), "the old project's database is not gone");
    session.forget(&old.id);
    assert_eq!(
        session.edition(&ListingsOf::of(&old), "(default)"),
        Edition::Standard
    );
}

/// The documents of a page that is refused were read: each counts, the one that cannot be read
/// included, and a path without a document as an estimate (FS-140, FS-142).
#[test]
fn the_documents_of_a_page_that_is_refused_are_counted() {
    covers!("FS-140", "FS-142");
    let document = |n: u32, fields: Value| {
        json!({
            "name": format!("projects/demo-project/databases/(default)/documents/users/u{n}"),
            "fields": fields,
            "createTime": "2025-01-01T00:00:00Z",
            "updateTime": "2025-01-01T00:00:00Z",
        })
    };
    let missing = json!({"name": "projects/demo-project/databases/(default)/documents/users/m"});
    let page = json!({"documents": [
        document(1, json!({})),
        document(2, json!({"a": {"newKindValue": 1}})),
        document(3, json!({})),
        missing,
        // It names another collection, for which the page is refused whole.
        {"name": "projects/demo-project/databases/(default)/documents/other/x", "fields": {}},
    ]});
    for (show_missing, exact, estimated) in [(true, 4, 1), (false, 5, 0)] {
        let rig = rig();
        let id = rig.real();
        rig.firestore.answer(
            &place("GET", GOOGLE, &format!("{ROOT}/users")),
            200,
            &page.to_string(),
        );
        let failed = rig.run(
            "firestore.documents.list",
            &json!({"connection": id, "collection": "users", "show_missing": show_missing}),
        );
        assert!(failed.is_err(), "{failed:?}");
        let figures = rig.meter()["connections"][0]["figures"].clone();
        assert_eq!(figures["exact"]["reads"], exact, "{figures}");
        assert_eq!(figures["estimated"]["reads"], estimated, "{figures}");
    }
}

#[test]
fn a_document_that_cannot_be_read_hides_none_of_a_listing() {
    covers!("SEC-061", "FS-009");
    let document = |id: &str, fields: Value| {
        json!({
            "name": format!("projects/demo-project/databases/(default)/documents/users/{id}"),
            "fields": fields,
        })
    };
    let page = json!({"documents": [
        document("a", json!({})),
        document("b", json!({"x": {"newKindValue": 1}})),
        document("c", json!({})),
    ]});
    let rig = rig();
    let id = rig.real();
    rig.firestore.answer(
        &place("GET", GOOGLE, &format!("{ROOT}/users")),
        200,
        &page.to_string(),
    );
    let listed = rig
        .run(
            "firestore.documents.list",
            &json!({"connection": id, "collection": "users"}),
        )
        .unwrap();
    assert_eq!(listed["entries"].as_array().unwrap().len(), 2, "{listed}");
    assert_eq!(
        (&listed["unread"], &listed["loaded"]),
        (&json!(1), &json!(3))
    );
}

// The query commands (FS-009 to FS-057, FS-211), on the same rig.
mod activity;
mod large_reads;
mod look_up;
mod queries;
mod query_files;
mod saved_queries;
mod undo;
mod writes;
