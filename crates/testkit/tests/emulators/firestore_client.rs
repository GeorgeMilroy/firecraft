//! The Firestore client of `firecraft-clients` against the pinned Firestore emulator, through the
//! desktop HTTP adapter: every request it sends, with paging across three pages and more, the
//! refusals the emulator gives (KC-541), and the outcomes of a commit whose answer is lost
//! (ARC-053).
//!
//! Every request goes through [`Transport`], an `HttpClient` made here that does what the
//! engine's transport does for an emulator: it attaches the admin token with `attach_admin` and
//! runs `check_emulator_request` before anything is sent. It counts the commits it passed on, and
//! when a test asks, it passes the next commit to the emulator, lets another client write while
//! the answer is on its way, and then drops the answer as a broken connection would: the commit
//! was applied and FireCraft cannot know it.
//!
//! Starting a suite takes tens of seconds, so one test runs every request in steps, and the lost
//! answers have a test of their own.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use firecraft_clients::firestore::address::request_line_len;
use firecraft_clients::firestore::{
    CommitOutcome, Destination, Entry, FirestoreDatabase, Precondition, Write, batch_get, commit,
    list_collection_ids, list_collection_ids_request, list_databases, list_documents,
    list_with_missing,
};
use firecraft_clients::{
    EmulatorAddress, EmulatorHost, EmulatorService, ProjectId, RefusalKind, Retrier, RetryAttempts,
    RetryWait, Target, attach_admin, check_emulator_request,
};
use firecraft_model::firestore::{
    CollectionPath, DatabaseName, DocumentPath, FieldPath, GeoPoint, Map, Reference, Timestamp,
    Value,
};
use firecraft_model::{Category, Error, error_code};
use firecraft_platform_native::{NativeHttpClient, OsRandom, SystemClock};
use firecraft_ports::{BoxFuture, Clock, EgressPolicy, HttpClient, HttpRequest, HttpResponse};
use firecraft_testkit::emulators::{EmulatorSuite, Service};

fn never_cancelled() -> bool {
    false
}

fn no_progress(_: &RetryWait) {}

/// A write another client makes while the answer of FireCraft's commit is on its way.
type Meanwhile = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

/// The engine's transport for an emulator, as far as these tests need it.
struct Transport {
    adapter: NativeHttpClient,
    sent: AtomicU32,
    commits: AtomicU32,
    /// When set, the next commit is applied and its answer lost, after this write.
    lose_next_commit: Mutex<Option<Meanwhile>>,
}

impl Transport {
    fn new() -> Self {
        Self {
            adapter: NativeHttpClient::new(EgressPolicy::fixed()).unwrap(),
            sent: AtomicU32::new(0),
            commits: AtomicU32::new(0),
            lose_next_commit: Mutex::new(None),
        }
    }

    fn sent(&self) -> u32 {
        self.sent.load(Ordering::SeqCst)
    }

    fn commits(&self) -> u32 {
        self.commits.load(Ordering::SeqCst)
    }

    /// The next commit reaches the emulator, `meanwhile` runs, and the answer is lost.
    fn lose_next_commit(&self, meanwhile: Meanwhile) {
        *self.lose_next_commit.lock().unwrap() = Some(meanwhile);
    }
}

impl HttpClient for Transport {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(async move {
            let request = attach_admin(request, Target::Service(EmulatorService::Firestore))?;
            check_emulator_request(&request)?;
            self.sent.fetch_add(1, Ordering::SeqCst);
            if !request.url().path().ends_with(":commit") {
                return self.adapter.send(request).await;
            }
            self.commits.fetch_add(1, Ordering::SeqCst);
            let lose = self.lose_next_commit.lock().unwrap().take();
            let answer = self.adapter.send(request).await;
            match lose {
                None => answer,
                Some(meanwhile) => {
                    // The emulator answered: the commit was applied before the answer left.
                    assert_eq!(answer.unwrap().status, 200);
                    meanwhile().await;
                    Err(Error::new(
                        Category::Network,
                        error_code!("test.connection_reset"),
                    ))
                }
            }
        })
    }
}

/// The suite's Firestore emulator as the client addresses it.
struct Emulator {
    transport: Transport,
    clock: SystemClock,
    random: OsRandom,
    project: ProjectId,
    port: u16,
}

impl Emulator {
    fn new(suite: &EmulatorSuite) -> Self {
        Self {
            transport: Transport::new(),
            clock: SystemClock::new(),
            random: OsRandom,
            project: ProjectId::parse(suite.project_id()).unwrap(),
            port: suite.endpoint(Service::Firestore).port(),
        }
    }

    fn destination(&self) -> Destination {
        Destination::Emulator(EmulatorAddress::http(EmulatorHost::LOOPBACK_V4, self.port))
    }

    fn database(&self, id: &str) -> FirestoreDatabase {
        FirestoreDatabase::new(&self.project, id, self.destination()).unwrap()
    }

    fn retrier(&self) -> Retrier<'_> {
        Retrier {
            http: &self.transport,
            clock: &self.clock,
            random: &self.random,
            attempts: RetryAttempts::DEFAULT,
            cancellation: &never_cancelled,
            progress: &no_progress,
        }
    }

    async fn commit(&self, database: &FirestoreDatabase, writes: &[Write]) -> CommitOutcome {
        let start_by = self
            .clock
            .monotonic()
            .saturating_add(Duration::from_secs(60));
        commit(&self.retrier(), database, writes, start_by).await
    }

    /// Commits `writes`, which must be applied.
    async fn apply(&self, database: &FirestoreDatabase, writes: &[Write]) {
        match self.commit(database, writes).await {
            CommitOutcome::Applied(committed) => {
                assert_eq!(committed.update_times.len(), writes.len());
            }
            other => panic!("not applied: {other:?}"),
        }
    }

    /// The document at `path`, which must exist.
    async fn read(
        &self,
        database: &FirestoreDatabase,
        path: &str,
    ) -> firecraft_model::firestore::Document {
        let got = batch_get(&self.retrier(), database, &[document(path)], None)
            .await
            .unwrap();
        match got.entries.as_slice() {
            [Entry::Found(found)] => found.clone(),
            other => panic!("{path}: {other:?}"),
        }
    }
}

fn document(path: &str) -> DocumentPath {
    DocumentPath::from_text(path).unwrap()
}

fn collection(path: &str) -> CollectionPath {
    CollectionPath::from_text(path).unwrap()
}

fn page_size(size: u32) -> std::num::NonZeroU32 {
    std::num::NonZeroU32::new(size).unwrap()
}

fn create(path: &str, fields: Map) -> Write {
    Write::Update {
        path: document(path),
        fields,
        mask: None,
        precondition: Precondition::Missing,
    }
}

fn one(name: &str, value: Value) -> Map {
    std::iter::once((name.to_owned(), value)).collect()
}

/// A map holding every type of value, with `zero` the double −0.0 when `negative_zero`.
fn every_type(project: &ProjectId, negative_zero: bool) -> Map {
    let mut map = Map::new();
    map.insert("null", Value::Null);
    map.insert("boolean", Value::Boolean(false));
    map.insert("integer", Value::Integer(i64::MIN));
    map.insert("bigInteger", Value::Integer(9_007_199_254_740_993));
    map.insert("double", Value::Double(0.1));
    // Written by the emulator in exponent notation (KC-617).
    map.insert("bigDouble", Value::Double(9_007_199_254_740_992.0));
    map.insert(
        "zero",
        Value::Double(if negative_zero { -0.0 } else { 0.0 }),
    );
    map.insert("notANumber", Value::Double(f64::NAN));
    map.insert("infinity", Value::Double(f64::NEG_INFINITY));
    map.insert(
        "timestamp",
        Value::Timestamp(Timestamp::parse_rfc3339("2026-12-19T10:15:30.123456Z").unwrap()),
    );
    map.insert("string", Value::String("é \u{1F600} \"quoted\"".to_owned()));
    map.insert("bytes", Value::Bytes(vec![0, 0xfb, 0xff]));
    map.insert(
        "reference",
        Value::Reference(Reference {
            database: DatabaseName::new(project.as_str(), "(default)").unwrap(),
            path: document("special/per%cent"),
        }),
    );
    map.insert(
        "geoPoint",
        Value::GeoPoint(GeoPoint {
            latitude: -33.75,
            longitude: 151.25,
        }),
    );
    map.insert("vector", Value::Vector(vec![1.0, -2.5]));
    map.insert("emptyArray", Value::Array(Vec::new()));
    map.insert("emptyMap", Value::Map(Map::new()));
    map.insert(
        "array",
        Value::Array(vec![
            Value::Integer(1),
            Value::Double(if negative_zero { -0.0 } else { 0.0 }),
            Value::Map(one("a.b", Value::Boolean(true))),
        ]),
    );
    map
}

/// The seven IDs of KC-547.
const SPECIAL_IDS: [&str; 7] = [
    "per%cent",
    "hash#tag",
    "what?",
    "with space",
    "plus+sign",
    "café",
    "a.b",
];

/// Writes and reads back every type, and reads the special IDs and a missing document by name.
async fn commit_and_batch_get(emulator: &Emulator) {
    let database = emulator.database("(default)");
    // Every type, read back as written but −0.0, which the emulator answers as 0.0 (KC-610).
    let written = every_type(&emulator.project, true);
    emulator
        .apply(&database, &[create("types/every", written)])
        .await;
    let read = emulator.read(&database, "types/every").await;
    assert_eq!(read.fields, every_type(&emulator.project, false));
    assert!(read.create_time.is_some() && read.update_time.is_some());

    // The special IDs of KC-547 and a long one, each addressed as one segment.
    let long = "l".repeat(1500);
    let mut paths: Vec<String> = SPECIAL_IDS
        .iter()
        .map(|id| format!("special/{id}"))
        .collect();
    paths.push(format!("special/{long}"));
    let writes: Vec<Write> = paths
        .iter()
        .map(|path| create(path, one("id", Value::String(path.clone()))))
        .collect();
    emulator.apply(&database, &writes).await;
    // Asked with a missing document and a repeat: answered in the order asked (KC-494).
    let mut asked: Vec<DocumentPath> = paths.iter().map(|path| document(path)).collect();
    asked.push(document("special/missing"));
    asked.push(document("special/what?"));
    let got = batch_get(&emulator.retrier(), &database, &asked, None)
        .await
        .unwrap();
    assert_eq!(got.entries.len(), asked.len());
    for (entry, path) in got.entries.iter().zip(&asked) {
        assert_eq!(entry.path(), path);
        match entry {
            Entry::Found(found) => {
                assert_eq!(found.fields.get("id"), Some(&Value::String(path.format())));
            }
            Entry::Missing(_) => assert_eq!(path.format(), "special/missing"),
        }
    }
    // Eight found, the repeat sent once; the missing one counted as an estimate (KC-504).
    assert_eq!(got.counts.reads, 8);
    assert_eq!(got.counts.estimated_reads, 1);
    assert!(got.read_time.is_some());
}

/// Pages through the collection IDs of the root and of a document, two at a time.
async fn collection_ids(emulator: &Emulator) {
    let database = emulator.database("(default)");
    let ids = ["c0", "c1", "c2", "c3", "c4"];
    let writes: Vec<Write> = ids
        .iter()
        .map(|id| create(&format!("parent/p/{id}/d"), Map::new()))
        .collect();
    emulator.apply(&database, &writes).await;
    let parent = document("parent/p");
    let mut seen = Vec::new();
    let mut page = None;
    let mut pages = 0;
    loop {
        let answer = list_collection_ids(
            &emulator.retrier(),
            &database,
            Some(&parent),
            page_size(2),
            page.as_ref(),
        )
        .await
        .unwrap();
        pages += 1;
        // One read per page, whatever it holds (KC-502).
        assert_eq!(answer.counts.reads, 1);
        seen.extend(answer.collections.iter().map(CollectionPath::format));
        match answer.next {
            Some(next) => page = Some(next),
            None => break,
        }
        assert!(pages < 10, "the pages do not end");
    }
    assert!(pages >= 3, "{pages} pages");
    assert_eq!(
        seen,
        ids.iter()
            .map(|id| format!("parent/p/{id}"))
            .collect::<Vec<_>>()
    );
    // The root, at one per page.
    let mut root = Vec::new();
    let mut page = None;
    for _ in 0..20 {
        let answer = list_collection_ids(
            &emulator.retrier(),
            &database,
            None,
            page_size(1),
            page.as_ref(),
        )
        .await
        .unwrap();
        root.extend(answer.collections.iter().map(CollectionPath::format));
        page = answer.next;
        if page.is_none() {
            break;
        }
    }
    assert!(page.is_none());
    for expected in ["parent", "special", "types"] {
        assert!(root.iter().any(|id| id == expected), "{root:?}");
    }
}

/// Pages through a collection with a path that has no document, three pages and more.
async fn documents_with_missing(emulator: &Emulator) {
    let database = emulator.database("(default)");
    let mut writes: Vec<Write> = (0..5)
        .map(|n| create(&format!("shown/d{n}"), one("n", Value::Integer(n))))
        .collect();
    writes.push(create("shown/ghost/below/x", Map::new()));
    emulator.apply(&database, &writes).await;
    let mut entries = Vec::new();
    let mut page = None;
    let mut pages = 0;
    let (mut reads, mut estimated) = (0, 0);
    loop {
        let answer = list_with_missing(
            &emulator.retrier(),
            &database,
            &collection("shown"),
            page_size(2),
            page.as_ref(),
        )
        .await
        .unwrap();
        pages += 1;
        reads += answer.counts.reads;
        estimated += answer.counts.estimated_reads;
        entries.extend(answer.entries);
        match answer.next {
            Some(next) => page = Some(next),
            None => break,
        }
        assert!(pages < 10, "the pages do not end");
    }
    assert!(pages >= 3, "{pages} pages");
    let paths: Vec<String> = entries.iter().map(|entry| entry.path().format()).collect();
    assert_eq!(
        paths,
        [
            "shown/d0",
            "shown/d1",
            "shown/d2",
            "shown/d3",
            "shown/d4",
            "shown/ghost"
        ]
    );
    // The path with no document is listed with its name only (KC-532).
    assert!(matches!(entries.last(), Some(Entry::Missing(_))));
    assert!(
        entries
            .iter()
            .take(5)
            .all(|entry| matches!(entry, Entry::Found(_)))
    );
    assert_eq!((reads, estimated), (5, 1));
    // Without `showMissing`, the same collection lists its documents alone, each one read.
    let mut found = Vec::new();
    let mut page = None;
    let mut pages = 0;
    let mut reads = 0;
    loop {
        let answer = list_documents(
            &emulator.retrier(),
            &database,
            &collection("shown"),
            page_size(2),
            page.as_ref(),
        )
        .await
        .unwrap();
        pages += 1;
        reads += answer.counts.reads;
        assert_eq!(answer.counts.estimated_reads, 0);
        found.extend(answer.entries);
        match answer.next {
            Some(next) => page = Some(next),
            None => break,
        }
        assert!(pages < 10, "the pages do not end");
    }
    assert!(pages >= 3, "{pages} pages");
    let paths: Vec<String> = found.iter().map(|entry| entry.path().format()).collect();
    assert_eq!(
        paths,
        ["shown/d0", "shown/d1", "shown/d2", "shown/d3", "shown/d4"]
    );
    assert!(found.iter().all(|entry| matches!(entry, Entry::Found(_))));
    assert_eq!(reads, 5);
}

/// The refusals of a commit the emulator gives (KC-541): nothing is applied.
async fn refused_commits(emulator: &Emulator) {
    let database = emulator.database("(default)");
    emulator
        .apply(
            &database,
            &[create("refused/doc", one("v", Value::Integer(1)))],
        )
        .await;
    let first = emulator
        .read(&database, "refused/doc")
        .await
        .update_time
        .unwrap();
    let edit = |value: i64, precondition: Precondition| Write::Update {
        path: document("refused/doc"),
        fields: one("v", Value::Integer(value)),
        mask: Some(vec![FieldPath::of("v").unwrap()]),
        precondition,
    };
    emulator
        .apply(&database, &[edit(2, Precondition::UpdateTime(first))])
        .await;
    let cases = [
        // A stale update time: 400 FAILED_PRECONDITION.
        (
            edit(3, Precondition::UpdateTime(first)),
            RefusalKind::PreconditionFailed,
            400,
        ),
        // A create over an existing document: 409 ALREADY_EXISTS.
        (
            create("refused/doc", one("v", Value::Integer(4))),
            RefusalKind::AlreadyExists,
            409,
        ),
        // A delete of a missing document that must exist: 404 NOT_FOUND.
        (
            Write::Delete {
                path: document("refused/none"),
                precondition: Precondition::Exists,
            },
            RefusalKind::NotFound,
            404,
        ),
    ];
    for (write, kind, status) in cases {
        let before = emulator.transport.commits();
        match emulator
            .commit(&database, std::slice::from_ref(&write))
            .await
        {
            CommitOutcome::NotApplied(error, counts) => {
                let refusal = error.refusal().unwrap();
                assert_eq!((refusal.kind(), refusal.status()), (kind, status));
                assert_eq!((counts.failed, counts.writes, counts.unknown), (1, 0, 0));
            }
            other => panic!("{kind:?}: {other:?}"),
        }
        // A refusal is not retried.
        assert_eq!(emulator.transport.commits(), before + 1);
    }
    assert_eq!(
        emulator.read(&database, "refused/doc").await.fields,
        one("v", Value::Integer(2))
    );
}

/// The emulator's request-line limit (KC-619): a line of 4,096 bytes is sent and served, one
/// byte more is refused before anything is sent.
async fn request_line_limit(emulator: &Emulator) {
    let database = emulator.database("(default)");
    // Three long segments, so that no ID is above the 1,500 bytes of KC-517.
    let path_of = |id_len: usize| {
        document(&format!(
            "long/{}/more/{}/end/{}",
            "a".repeat(1400),
            "b".repeat(1400),
            "c".repeat(id_len)
        ))
    };
    let base = {
        let built =
            list_collection_ids_request(&database, Some(&path_of(1)), page_size(1), None).unwrap();
        request_line_len(built.method(), built.url())
    };
    let at_limit = path_of(4096 - base + 1);
    let built =
        list_collection_ids_request(&database, Some(&at_limit), page_size(1), None).unwrap();
    assert_eq!(request_line_len(built.method(), built.url()), 4096);
    let sent = emulator.transport.sent();
    let answer = list_collection_ids(
        &emulator.retrier(),
        &database,
        Some(&at_limit),
        page_size(1),
        None,
    )
    .await
    .unwrap();
    assert!(answer.collections.is_empty());
    assert_eq!(emulator.transport.sent(), sent + 1);
    let over = path_of(4096 - base + 2);
    let error = list_collection_ids(
        &emulator.retrier(),
        &database,
        Some(&over),
        page_size(1),
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(error.error().code().as_str(), "firestore.address_too_long");
    assert_eq!(emulator.transport.sent(), sent + 1);
}

/// A database typed by hand is served by the emulator, which reads no database list (KC-321,
/// KC-526): the listing is never sent to it.
async fn typed_database(emulator: &Emulator) {
    let sent = emulator.transport.sent();
    let error = list_databases(
        &emulator.retrier(),
        &emulator.project,
        &emulator.destination(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.error().code().as_str(),
        "firestore.database_list_unsupported"
    );
    assert_eq!(emulator.transport.sent(), sent);
    let typed = emulator.database("typed-db");
    emulator
        .apply(&typed, &[create("t/d", one("v", Value::Boolean(true)))])
        .await;
    assert_eq!(
        emulator.read(&typed, "t/d").await.fields,
        one("v", Value::Boolean(true))
    );
    // And `(default)` does not hold it.
    let got = batch_get(
        &emulator.retrier(),
        &emulator.database("(default)"),
        &[document("t/d")],
        None,
    )
    .await
    .unwrap();
    assert!(matches!(got.entries.as_slice(), [Entry::Missing(_)]));
}

#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn every_request_of_the_firestore_client_is_served_by_the_emulator() {
    firecraft_testkit::covers!(
        C: "FS-005", "FS-007", "FS-008", "FS-009", "FS-025", "FS-080", "FS-087", "FS-088",
        "FS-140", "FS-141", "FS-173", "FS-306", "ARC-051", "CON-128", "CON-032"
    );
    let suite = EmulatorSuite::start().unwrap();
    let emulator = Emulator::new(&suite);
    commit_and_batch_get(&emulator).await;
    collection_ids(&emulator).await;
    documents_with_missing(&emulator).await;
    refused_commits(&emulator).await;
    request_line_limit(&emulator).await;
    typed_database(&emulator).await;
}

/// A write by "another client": a second transport and runner, so that it is not counted.
fn other_client_sets(port: u16, project: ProjectId, path: &'static str, value: i64) -> Meanwhile {
    Box::new(move || {
        Box::pin(async move {
            let suite_like = OtherClient::new(port, project);
            let writes = [Write::Update {
                path: document(path),
                fields: one("v", Value::Integer(value)),
                mask: None,
                precondition: Precondition::None,
            }];
            match suite_like
                .emulator
                .commit(&suite_like.database(), &writes)
                .await
            {
                CommitOutcome::Applied(_) => {}
                other => panic!("the other client's write: {other:?}"),
            }
        })
    })
}

/// Another client of the same emulator.
struct OtherClient {
    emulator: Emulator,
}

impl OtherClient {
    fn new(port: u16, project: ProjectId) -> Self {
        Self {
            emulator: Emulator {
                transport: Transport::new(),
                clock: SystemClock::new(),
                random: OsRandom,
                project,
                port,
            },
        }
    }

    fn database(&self) -> FirestoreDatabase {
        self.emulator.database("(default)")
    }
}

#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn a_commit_whose_answer_is_lost_is_retried_only_when_its_writes_allow_it() {
    firecraft_testkit::covers!(C: "ARC-053");
    let suite = EmulatorSuite::start().unwrap();
    let emulator = Emulator::new(&suite);
    let database = emulator.database("(default)");
    emulator
        .apply(
            &database,
            &[
                create("lost/exists", one("v", Value::Integer(0))),
                create("lost/edited", one("v", Value::Integer(0))),
            ],
        )
        .await;

    // `exists: true` is never retried: the commit is applied, another client writes before the
    // answer would have come, and the answer is lost. FireCraft sends it once, reports the
    // outcome unknown, and the other client's newer value stays.
    emulator.transport.lose_next_commit(other_client_sets(
        emulator.port,
        emulator.project.clone(),
        "lost/exists",
        2,
    ));
    let before = emulator.transport.commits();
    let mine = Write::Update {
        path: document("lost/exists"),
        fields: one("v", Value::Integer(1)),
        mask: None,
        precondition: Precondition::Exists,
    };
    match emulator.commit(&database, &[mine]).await {
        CommitOutcome::Unknown(_, counts) => assert_eq!(counts.unknown, 1),
        other => panic!("{other:?}"),
    }
    assert_eq!(emulator.transport.commits(), before + 1);
    assert_eq!(
        emulator.read(&database, "lost/exists").await.fields,
        one("v", Value::Integer(2))
    );

    // The two shapes that are retried: each is applied, its answer lost, and the retry refused
    // because the first attempt was applied (KC-478, KC-541). Reported as unknown, never failed.
    let read = emulator
        .read(&database, "lost/edited")
        .await
        .update_time
        .unwrap();
    let edit = Write::Update {
        path: document("lost/edited"),
        fields: one("v", Value::Integer(1)),
        mask: Some(vec![FieldPath::of("v").unwrap()]),
        precondition: Precondition::UpdateTime(read),
    };
    let created = create("lost/created", one("v", Value::Integer(1)));
    for (write, path) in [(edit, "lost/edited"), (created, "lost/created")] {
        emulator
            .transport
            .lose_next_commit(Box::new(|| Box::pin(async {})));
        let before = emulator.transport.commits();
        match emulator
            .commit(&database, std::slice::from_ref(&write))
            .await
        {
            CommitOutcome::Unknown(error, counts) => {
                assert_eq!(counts.unknown, 1, "{path}");
                assert_eq!(counts.failed, 0, "{path}");
                let kind = error.refusal().map(firecraft_clients::Refusal::kind);
                assert!(
                    matches!(
                        kind,
                        Some(RefusalKind::PreconditionFailed | RefusalKind::AlreadyExists)
                    ),
                    "{path}: {error:?}"
                );
            }
            other => panic!("{path}: {other:?}"),
        }
        assert_eq!(emulator.transport.commits(), before + 2, "{path}");
        // The first attempt was applied.
        assert_eq!(
            emulator.read(&database, path).await.fields,
            one("v", Value::Integer(1))
        );
    }
}
