//! The query calls of `firecraft-clients` against the pinned Firestore emulator, through the
//! desktop HTTP adapter: pages of a query in each direction and at the first page's read time,
//! limits, offsets, the cursors of FS-207, the document-name forms of FS-305, collection groups,
//! projections, aggregations, a stop in mid-stream, and the refusals the emulator gives.
//!
//! A second test seeds a collection with every type of value and runs each operator of FS-040
//! and each single-field order through the emulator and through the local filter and sort of the
//! query model (FS-053, UX-202), and compares the documents returned, in order.
//!
//! Every request goes through [`Transport`], an `HttpClient` made here that does what the
//! engine's transport does for an emulator: it attaches the admin token with `attach_admin` and
//! runs `check_emulator_request` before anything is sent.

use std::fmt::Write as _;
use std::ops::ControlFlow;
use std::time::Duration;

use firecraft_clients::firestore::{
    AggregateResult, AggregateValue, Arrival, CommitOutcome, Destination, FirestoreDatabase,
    Precondition, QueryFailure, QueryPage, Write, commit, run_aggregation, run_query,
};
use firecraft_clients::{
    EmulatorAddress, EmulatorHost, EmulatorService, ProjectId, RefusalKind, Retrier, RetryAttempts,
    RetryWait, Target as Address, attach_admin, check_emulator_request,
};
use firecraft_model::Error;
use firecraft_model::firestore::query::{
    Aggregation, AggregationFunction, Condition, Cursor, Direction, FieldOperator, Filter,
    GroupOperator, MIN_PAGE_SIZE, Operand, Order, Page, ParentSegment, Query, SortColumn, SortKey,
    Target, UnaryOperator, document_name_field, field_value, filter_documents, is_document_name,
    prepare_aggregation, prepare_page, sort_documents, start_after_document, written_order,
};
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, FieldPath, GeoPoint, Map, Reference, Timestamp, Value,
};
use firecraft_platform_native::{NativeHttpClient, OsRandom, SystemClock};
use firecraft_ports::{BoxFuture, Clock, EgressPolicy, HttpClient, HttpRequest, HttpResponse};
use firecraft_testkit::emulators::{EmulatorSuite, Service};

/// The document of `arrival`: the emulator serves none that cannot be read.
fn read_whole(arrival: Arrival) -> Document {
    match arrival {
        Arrival::Document(document) => document,
        Arrival::Unread => panic!("a document of the emulator cannot be read"),
    }
}

fn never_cancelled() -> bool {
    false
}

fn no_progress(_: &RetryWait) {}

/// The engine's transport for an emulator, as far as these tests need it.
struct Transport {
    adapter: NativeHttpClient,
}

impl HttpClient for Transport {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(async move {
            let request = attach_admin(request, Address::Service(EmulatorService::Firestore))?;
            check_emulator_request(&request)?;
            self.adapter.send(request).await
        })
    }
}

/// The suite's Firestore emulator as the client addresses it.
struct Emulator {
    transport: Transport,
    clock: SystemClock,
    random: OsRandom,
    database: FirestoreDatabase,
}

impl Emulator {
    fn new(suite: &EmulatorSuite) -> Self {
        let project = ProjectId::parse(suite.project_id()).unwrap();
        let port = suite.endpoint(Service::Firestore).port();
        let destination =
            Destination::Emulator(EmulatorAddress::http(EmulatorHost::LOOPBACK_V4, port));
        Self {
            transport: Transport {
                adapter: NativeHttpClient::new(EgressPolicy::fixed()).unwrap(),
            },
            clock: SystemClock::new(),
            random: OsRandom,
            database: FirestoreDatabase::new(&project, "(default)", destination).unwrap(),
        }
    }

    fn name(&self) -> &DatabaseName {
        self.database.name()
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

    /// Creates each document of `documents`, which must be applied.
    async fn seed(&self, documents: Vec<(String, Map)>) {
        let writes: Vec<Write> = documents
            .into_iter()
            .map(|(path, fields)| Write::Update {
                path: document(&path),
                fields,
                mask: None,
                precondition: Precondition::Missing,
            })
            .collect();
        let start_by = self
            .clock
            .monotonic()
            .saturating_add(Duration::from_secs(60));
        match commit(&self.retrier(), &self.database, &writes, start_by).await {
            CommitOutcome::Applied(committed) => {
                assert_eq!(committed.update_times.len(), writes.len());
            }
            other => panic!("not applied: {other:?}"),
        }
    }

    /// One page of `query`, after `after`, at `read_time`; `None` once its limit is reached.
    async fn page(
        &self,
        query: &Query,
        size: u32,
        loaded: u64,
        after: Option<&Document>,
        read_time: Option<Timestamp>,
    ) -> Option<Result<(QueryPage, Vec<Document>), Box<QueryFailure>>> {
        // A page holds 10 to 1,000 documents (FS-009); the contract pages through a few
        // documents in smaller pages, so a page is prepared at the smallest size and its limit
        // on the wire lowered to `size`.
        let mut prepared = prepare_page(
            query,
            self.name(),
            &Page {
                page_size: size.max(MIN_PAGE_SIZE),
                loaded,
                after,
            },
        )
        .unwrap()?;
        if size < MIN_PAGE_SIZE {
            let limit = &mut prepared.request.structured_query.limit;
            *limit = limit.map(|limit| limit.min(size));
        }
        let mut documents = Vec::new();
        let answer = run_query(
            &self.retrier(),
            &self.database,
            &prepared.request,
            read_time,
            |arrival| {
                documents.push(read_whole(arrival));
                ControlFlow::Continue(())
            },
        )
        .await;
        Some(answer.map(|page| (page, documents)))
    }

    /// Every page of `query`, `size` at a time, each after the first at the first one's read
    /// time; `between` runs after the first page.
    async fn all_pages(
        &self,
        query: &Query,
        size: u32,
        between: impl AsyncOnce,
    ) -> (Vec<Document>, Vec<QueryPage>) {
        let mut documents: Vec<Document> = Vec::new();
        let mut pages: Vec<QueryPage> = Vec::new();
        let mut read_time = None;
        let mut between = Some(between);
        loop {
            let Some(answer) = self
                .page(
                    query,
                    size,
                    documents.len() as u64,
                    documents.last(),
                    read_time,
                )
                .await
            else {
                break;
            };
            let (page, found) = answer.unwrap();
            assert_eq!(page.received, found.len() as u64);
            assert_eq!(page.last.as_ref(), found.last());
            if read_time.is_none() {
                read_time = page.read_time;
                assert!(read_time.is_some());
            }
            documents.extend(found);
            let more = page.more_may_follow;
            pages.push(page);
            if let Some(between) = between.take() {
                between.run(self).await;
            }
            if !more {
                break;
            }
            assert!(pages.len() < 50, "the pages do not end");
        }
        (documents, pages)
    }

    async fn refused(&self, query: &Query) -> Box<QueryFailure> {
        match self.page(query, 50, 0, None, None).await.unwrap() {
            Ok((page, _)) => panic!("answered with {} documents", page.received),
            Err(failure) => failure,
        }
    }

    async fn aggregate(&self, query: &Query) -> Vec<AggregateResult> {
        let request = prepare_aggregation(query, self.name()).unwrap();
        let answer = run_aggregation(&self.retrier(), &self.database, &request, None)
            .await
            .unwrap();
        assert!(answer.read_time.is_some());
        assert!(answer.counts.estimated_reads >= 1);
        answer.results
    }
}

/// Something to do once, between the first page and the next.
trait AsyncOnce {
    fn run(self, emulator: &Emulator) -> BoxFuture<'_, ()>;
}

/// Nothing between pages.
struct Nothing;

impl AsyncOnce for Nothing {
    fn run(self, _: &Emulator) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// Another document written between the pages.
struct Written(String, Map);

impl AsyncOnce for Written {
    fn run(self, emulator: &Emulator) -> BoxFuture<'_, ()> {
        Box::pin(async move { emulator.seed(vec![(self.0, self.1)]).await })
    }
}

fn document(path: &str) -> DocumentPath {
    DocumentPath::from_text(path).unwrap()
}

fn field(text: &str) -> FieldPath {
    FieldPath::parse(text).unwrap()
}

fn fields(pairs: &[(&str, Value)]) -> Map {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn collection(path: &str) -> Query {
    Query::new(Target::collection(path).unwrap())
}

fn cond(path: &str, op: FieldOperator, value: Value) -> Filter {
    Filter::Condition(Condition::field(field(path), op, value))
}

fn unary(path: &str, op: UnaryOperator) -> Filter {
    Filter::Condition(Condition::Unary {
        field: field(path),
        op,
    })
}

fn order(path: &str, direction: Direction) -> Order {
    Order {
        field: field(path),
        direction,
    }
}

fn cursor(values: Vec<Value>, before: bool) -> Option<Cursor> {
    Some(Cursor {
        values: values.into_iter().map(Operand::Value).collect(),
        before,
    })
}

fn paths(documents: &[Document]) -> Vec<String> {
    documents.iter().map(|found| found.path.format()).collect()
}

fn ids(documents: &[&Document]) -> Vec<String> {
    documents
        .iter()
        .map(|found| found.path.id().to_owned())
        .collect()
}

const ASC: Direction = Direction::Ascending;
const DESC: Direction = Direction::Descending;

/// The paged collection: ten documents whose `n` repeats in runs, and `tag` alternates.
fn paged_n(index: i64) -> i64 {
    (index * 7) % 4
}

/// The paths of `paged`, ordered by `key` and then by name, in that name direction.
fn paged_expected(key: impl Fn(i64) -> (i64, i64), names_descending: bool) -> Vec<String> {
    let mut rows: Vec<(i64, i64, i64)> = (0..10)
        .map(|index| {
            let (first, second) = key(index);
            (first, second, index)
        })
        .collect();
    rows.sort_by(|left, right| {
        let name = left.2.cmp(&right.2);
        (left.0, left.1)
            .cmp(&(right.0, right.1))
            .then(if names_descending {
                name.reverse()
            } else {
                name
            })
    });
    rows.into_iter()
        .map(|(_, _, index)| format!("paged/p{index:02}"))
        .collect()
}

/// Pages of three in each direction, with mixed directions, at the first page's read time
/// (FS-009, FS-011, FS-044, KC-562, KC-563, KC-569); a limit across pages (FS-043); an offset
/// counted as reads (FS-140, KC-533); and a query that returns nothing counted as one read.
async fn paging(emulator: &Emulator) {
    emulator
        .seed(
            (0..10)
                .map(|index| {
                    (
                        format!("paged/p{index:02}"),
                        fields(&[
                            ("n", Value::Integer(paged_n(index))),
                            ("tag", Value::Integer(index % 2)),
                        ]),
                    )
                })
                .collect(),
        )
        .await;

    // Ascending, a document written after the first page not seen by the later ones, which
    // are read at the first page's time.
    let mut query = collection("paged");
    query.orders = vec![order("n", ASC)];
    let late = Written(
        "paged/p99".to_owned(),
        fields(&[("n", Value::Integer(9)), ("tag", Value::Integer(0))]),
    );
    let (documents, pages) = emulator.all_pages(&query, 3, late).await;
    let ascending = paged_expected(|index| (paged_n(index), 0), false);
    assert_eq!(paths(&documents), ascending);
    assert_eq!(pages.len(), 4);
    let first_time = pages[0].read_time;
    for (index, page) in pages.iter().enumerate() {
        // Every page full but the last; one read per document (FS-140).
        assert_eq!(page.more_may_follow, index < 3, "page {index}");
        assert_eq!(page.counts.reads, page.received);
        assert_eq!(page.read_time, first_time, "page {index} (KC-569)");
    }

    // Descending, now with the late document, read at the current time.
    query.orders = vec![order("n", DESC)];
    let (documents, pages) = emulator.all_pages(&query, 3, Nothing).await;
    let mut descending = vec!["paged/p99".to_owned()];
    descending.extend(ascending.iter().rev().cloned());
    assert_eq!(paths(&documents), descending);
    assert!(pages.len() >= 3);

    // Mixed directions: `n` descending, `tag` ascending, the name ascending after them.
    query.orders = vec![order("n", DESC), order("tag", ASC)];
    let (documents, pages) = emulator.all_pages(&query, 3, Nothing).await;
    let mut mixed = vec!["paged/p99".to_owned()];
    mixed.extend(paged_expected(|index| (-paged_n(index), index % 2), false));
    assert_eq!(paths(&documents), mixed);
    assert!(pages.len() >= 3);

    // The query's own limit caps the pages: 3, 3, then 1, and no page after it.
    let mut limited = collection("paged");
    limited.orders = vec![order("n", ASC)];
    limited.limit = Some(7);
    let (documents, pages) = emulator.all_pages(&limited, 3, Nothing).await;
    assert_eq!(paths(&documents), ascending[..7]);
    assert_eq!(
        pages.iter().map(|page| page.received).collect::<Vec<_>>(),
        [3, 3, 1]
    );
    assert!(
        emulator
            .page(&limited, 3, 7, documents.last(), None)
            .await
            .is_none()
    );

    // An offset, sent with the first page only: the skipped documents are counted as reads.
    let mut offset = collection("paged");
    offset.orders = vec![order("n", ASC)];
    offset.offset = Some(2);
    let (documents, pages) = emulator.all_pages(&offset, 3, Nothing).await;
    let mut after_two: Vec<String> = ascending[2..].to_vec();
    after_two.push("paged/p99".to_owned());
    assert_eq!(paths(&documents), after_two);
    assert_eq!(pages[0].skipped, 2);
    assert_eq!(pages[0].counts.reads, 5);
    assert!(pages[1..].iter().all(|page| page.skipped == 0));

    // Nothing returned: one read (FS-140).
    let mut none = collection("paged");
    none.filter = Some(cond("n", FieldOperator::Equal, Value::Integer(99)));
    let (documents, pages) = emulator.all_pages(&none, 3, Nothing).await;
    assert!(documents.is_empty());
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].counts.reads, 1);
    assert!(!pages[0].more_may_follow && pages[0].last.is_none());
}

/// A start cursor, an end cursor, and which values of `n` they keep.
type CursorCase<'a> = (Option<Cursor>, Option<Cursor>, &'a dyn Fn(i64) -> bool);

/// The cursors of FS-207 over `paged`: start at, start after, end at, end before, together, and
/// **Start after this document**.
async fn cursors(emulator: &Emulator) {
    let names_where = |keep: &dyn Fn(i64) -> bool| -> Vec<String> {
        let mut expected: Vec<String> = paged_expected(|index| (paged_n(index), 0), false)
            .into_iter()
            .filter(|path| {
                let index: i64 = path["paged/p".len()..].parse().unwrap();
                keep(paged_n(index))
            })
            .collect();
        if keep(9) {
            expected.push("paged/p99".to_owned());
        }
        expected
    };
    let run = |start: Option<Cursor>, end: Option<Cursor>| {
        let mut query = collection("paged");
        query.orders = vec![order("n", ASC)];
        query.start_at = start;
        query.end_at = end;
        query
    };
    let cases: [CursorCase<'_>; 5] = [
        (cursor(vec![Value::Integer(1)], true), None, &|n| n >= 1),
        (cursor(vec![Value::Integer(1)], false), None, &|n| n > 1),
        (None, cursor(vec![Value::Integer(2)], false), &|n| n <= 2),
        (None, cursor(vec![Value::Integer(2)], true), &|n| n < 2),
        (
            cursor(vec![Value::Integer(1)], true),
            cursor(vec![Value::Integer(3)], true),
            &|n| (1..3).contains(&n),
        ),
    ];
    for (index, (start, end, keep)) in cases.into_iter().enumerate() {
        // Pages of two, so that the end cursor is sent with every page (FS-044).
        let (documents, _) = emulator.all_pages(&run(start, end), 2, Nothing).await;
        assert_eq!(paths(&documents), names_where(keep), "case {index}");
    }

    // Start after a loaded document, inside a run of equal values.
    let mut query = run(None, None);
    let (all, _) = emulator.all_pages(&query, 50, Nothing).await;
    let after = &all[3];
    start_after_document(&mut query, after, emulator.name()).unwrap();
    assert_eq!(query.orders.len(), 2);
    let (documents, _) = emulator.all_pages(&query, 2, Nothing).await;
    assert_eq!(paths(&documents), paths(&all[4..]));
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

fn name_of(emulator: &Emulator, path: &str) -> Value {
    Value::Reference(Reference {
        database: emulator.name().clone(),
        path: document(path),
    })
}

/// The document name in conditions, orders and cursors (FS-305, KC-544), the special IDs of
/// KC-547 among them; a collection group below the root and below a document (FS-046), and a
/// query under a document.
async fn names_and_groups(emulator: &Emulator) {
    emulator
        .seed(
            SPECIAL_IDS
                .iter()
                .map(|id| (format!("names/{id}"), fields(&[("k", Value::Integer(1))])))
                .collect(),
        )
        .await;
    let mut by_bytes: Vec<String> = SPECIAL_IDS.iter().map(|id| format!("names/{id}")).collect();
    by_bytes.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    let name = document_name_field().unwrap();

    // Ordered by name in pages of two, each next page after a cursor holding the name.
    let mut query = collection("names");
    query.orders = vec![Order::new(name.clone(), ASC)];
    let (documents, pages) = emulator.all_pages(&query, 2, Nothing).await;
    assert_eq!(paths(&documents), by_bytes);
    assert!(pages.len() >= 3);

    let with = |filter: Filter| {
        let mut query = collection("names");
        query.filter = Some(filter);
        query
    };
    let equal = Filter::Condition(Condition::field(
        name.clone(),
        FieldOperator::Equal,
        name_of(emulator, "names/what?"),
    ));
    let (documents, _) = emulator.all_pages(&with(equal), 50, Nothing).await;
    assert_eq!(paths(&documents), ["names/what?"]);
    let listed = Filter::Condition(Condition::field(
        name.clone(),
        FieldOperator::In,
        Value::Array(vec![
            name_of(emulator, "names/hash#tag"),
            name_of(emulator, "names/per%cent"),
            name_of(emulator, "names/missing"),
        ]),
    ));
    let (documents, _) = emulator.all_pages(&with(listed), 50, Nothing).await;
    assert_eq!(paths(&documents), ["names/hash#tag", "names/per%cent"]);
    let above = Filter::Condition(Condition::field(
        name.clone(),
        FieldOperator::GreaterThan,
        name_of(emulator, "names/p"),
    ));
    let (documents, _) = emulator.all_pages(&with(above), 2, Nothing).await;
    let expected: Vec<String> = by_bytes
        .iter()
        .filter(|path| path.as_bytes() > b"names/p".as_slice())
        .cloned()
        .collect();
    assert_eq!(paths(&documents), expected);
    // A start cursor on the name.
    let mut started = collection("names");
    started.orders = vec![Order::new(name.clone(), ASC)];
    started.start_at = cursor(vec![name_of(emulator, "names/hash#tag")], false);
    let (documents, _) = emulator.all_pages(&started, 50, Nothing).await;
    let position = by_bytes.iter().position(|path| path == "names/hash#tag");
    assert_eq!(paths(&documents), by_bytes[position.unwrap() + 1..]);

    // Collection groups: `items` anywhere, then below one document; and one collection under a
    // document.
    emulator
        .seed(
            [
                "g1/a/items/x",
                "g2/b/items/y",
                "items/z",
                "g1/a/other/q/items/w",
            ]
            .iter()
            .map(|path| ((*path).to_owned(), fields(&[("k", Value::Integer(1))])))
            .collect(),
        )
        .await;
    let group = Query::new(Target::group(Vec::new(), "items").unwrap());
    let (documents, _) = emulator.all_pages(&group, 2, Nothing).await;
    let mut everywhere = paths(&documents);
    everywhere.sort();
    assert_eq!(
        everywhere,
        [
            "g1/a/items/x",
            "g1/a/other/q/items/w",
            "g2/b/items/y",
            "items/z"
        ]
    );
    let below = Query::new(
        Target::group(
            vec![
                ParentSegment::Id("g1".to_owned()),
                ParentSegment::Id("a".to_owned()),
            ],
            "items",
        )
        .unwrap(),
    );
    let (documents, _) = emulator.all_pages(&below, 50, Nothing).await;
    let mut under = paths(&documents);
    under.sort();
    assert_eq!(under, ["g1/a/items/x", "g1/a/other/q/items/w"]);
    // In a collection group the document is named by its full path (FS-305).
    let mut one = Query::new(Target::group(Vec::new(), "items").unwrap());
    one.filter = Some(Filter::Condition(Condition::field(
        name,
        FieldOperator::Equal,
        name_of(emulator, "g2/b/items/y"),
    )));
    let (documents, _) = emulator.all_pages(&one, 50, Nothing).await;
    assert_eq!(paths(&documents), ["g2/b/items/y"]);
    let (documents, _) = emulator
        .all_pages(&collection("g1/a/items"), 50, Nothing)
        .await;
    assert_eq!(paths(&documents), ["g1/a/items/x"]);
}

/// A projection returns the fields it names; a field of the order it does not name is added to
/// it and returned, for the cursor (FS-045, FS-044).
async fn projection(emulator: &Emulator) {
    emulator
        .seed(
            (0..5)
                .map(|index| {
                    (
                        format!("shaped/s{index}"),
                        fields(&[
                            ("shown", Value::Integer(index)),
                            ("rank", Value::Integer(4 - index)),
                            ("hidden", Value::String("not asked".to_owned())),
                        ]),
                    )
                })
                .collect(),
        )
        .await;
    let mut query = collection("shaped");
    query.projection = Some(vec![field("shown")]);
    let (documents, _) = emulator.all_pages(&query, 2, Nothing).await;
    assert_eq!(documents.len(), 5);
    for found in &documents {
        assert_eq!(found.fields.len(), 1, "{}", found.path.format());
        assert!(found.fields.get("shown").is_some());
    }
    query.orders = vec![order("rank", ASC)];
    let prepared = prepare_page(
        &query,
        emulator.name(),
        &Page {
            page_size: MIN_PAGE_SIZE,
            loaded: 0,
            after: None,
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(prepared.hidden_fields, [field("rank")]);
    let (documents, pages) = emulator.all_pages(&query, 2, Nothing).await;
    assert_eq!(
        paths(&documents),
        [
            "shaped/s4",
            "shaped/s3",
            "shaped/s2",
            "shaped/s1",
            "shaped/s0"
        ]
    );
    assert!(pages.len() >= 3);
    for found in &documents {
        assert_eq!(found.fields.len(), 2);
        assert!(found.fields.get("hidden").is_none());
    }
    nested_projection(emulator).await;
}

/// Of a map of which one field is chosen comes that field alone, in the map (KC-630).
async fn nested_projection(emulator: &Emulator) {
    let text = |text: &str| Value::String(text.to_owned());
    let map = |of: &[(&str, Value)]| Value::Map(fields(of));
    let both = map(&[("city", text("Lisbon")), ("zip", text("1000"))]);
    let without = map(&[("zip", text("4000"))]);
    let seeded = [
        ("both", vec![("address", both), ("name", text("a"))]),
        ("map-without", vec![("address", without)]),
        ("empty-map", vec![("address", map(&[]))]),
        ("no-map", vec![("address", text("Lisbon"))]),
        ("nothing", vec![("name", text("b"))]),
    ];
    let seeded = seeded.map(|(id, of)| (format!("nested/{id}"), fields(&of)));
    emulator.seed(seeded.to_vec()).await;
    let mut query = collection("nested");
    query.projection = Some(vec![field("address.city")]);
    let (documents, _) = emulator.all_pages(&query, 2, Nothing).await;
    let found: Vec<_> = documents
        .iter()
        .map(|it| (it.path.format(), it.fields.clone()))
        .collect();
    let city = map(&[("city", text("Lisbon"))]);
    assert_eq!(
        found,
        [
            ("nested/both".to_owned(), fields(&[("address", city)])),
            ("nested/empty-map".to_owned(), fields(&[])),
            ("nested/map-without".to_owned(), fields(&[])),
            ("nested/no-map".to_owned(), fields(&[])),
            ("nested/nothing".to_owned(), fields(&[])),
        ]
    );
}

fn aggregation(alias: Option<&str>, function: AggregationFunction) -> Aggregation {
    Aggregation {
        alias: alias.map(str::to_owned),
        function,
    }
}

fn results(found: &[AggregateResult]) -> Vec<(String, AggregateValue)> {
    found
        .iter()
        .map(|result| (result.alias.clone(), result.value))
        .collect()
}

/// A document of `agg`: its ID, and its integer, double and string, each when it holds one.
type AggregatedRow<'a> = (&'a str, Option<i64>, Option<f64>, Option<&'a str>);

/// The aggregations asked, and the results expected by alias.
type AggregationCase<'a> = (Vec<Aggregation>, Vec<(&'a str, AggregateValue)>);

/// Aggregations with their value rules (FS-047, FS-010, KC-460 to KC-463, KC-530).
async fn aggregations(emulator: &Emulator) {
    let rows: [AggregatedRow<'_>; 5] = [
        ("a0", Some(1), Some(0.5), Some("x")),
        ("a1", Some(2), Some(1.5), Some("y")),
        ("a2", Some(3), None, Some("z")),
        ("a3", Some(4), Some(2.0), None),
        ("a4", None, Some(-1.0), None),
    ];
    emulator
        .seed(
            rows.iter()
                .map(|(id, integer, double, text)| {
                    let mut map = Map::new();
                    if let Some(integer) = integer {
                        map.insert("i", Value::Integer(*integer));
                    }
                    if let Some(double) = double {
                        map.insert("d", Value::Double(*double));
                    }
                    if let Some(text) = text {
                        map.insert("s", Value::String((*text).to_owned()));
                    }
                    (format!("agg/{id}"), map)
                })
                .collect(),
        )
        .await;
    let of = |aggregations: Vec<Aggregation>| {
        let mut query = collection("agg");
        query.aggregations = aggregations;
        query
    };
    let count = |up_to| AggregationFunction::Count { up_to };
    let sum = |path: &str| AggregationFunction::Sum(field(path));
    let average = |path: &str| AggregationFunction::Average(field(path));
    let integer = AggregateValue::Integer;
    let double = AggregateValue::Double;

    let cases: Vec<AggregationCase<'_>> = vec![
        (
            vec![aggregation(Some("n"), count(None))],
            vec![("n", integer(5))],
        ),
        (
            vec![aggregation(Some("n"), count(Some(2)))],
            vec![("n", integer(2))],
        ),
        // A sum of integers is an integer, of doubles a double (KC-462).
        (
            vec![aggregation(Some("t"), sum("i"))],
            vec![("t", integer(10))],
        ),
        (
            vec![aggregation(Some("t"), sum("d"))],
            vec![("t", double(3.0))],
        ),
        (
            vec![aggregation(Some("m"), average("i"))],
            vec![("m", double(2.5))],
        ),
        // No numeric value: the average is null (KC-463).
        (
            vec![aggregation(Some("m"), average("s"))],
            vec![("m", AggregateValue::Null)],
        ),
        // Fields combined: only documents that hold each one (KC-530): a0, a1 and a3.
        (
            vec![
                aggregation(Some("n"), count(None)),
                aggregation(Some("total"), sum("i")),
                aggregation(Some("mean"), average("d")),
                aggregation(Some("dsum"), sum("d")),
                aggregation(Some("few"), count(Some(2))),
            ],
            vec![
                ("n", integer(3)),
                ("total", integer(7)),
                ("mean", double(4.0 / 3.0)),
                ("dsum", double(4.0)),
                ("few", integer(2)),
            ],
        ),
        // Without aliases, the server's names.
        (
            vec![aggregation(None, count(None)), aggregation(None, sum("i"))],
            vec![("field_1", integer(4)), ("field_2", integer(10))],
        ),
        (
            vec![
                aggregation(Some("c"), count(None)),
                aggregation(None, average("i")),
            ],
            vec![("c", integer(4)), ("field_1", double(2.5))],
        ),
    ];
    for (index, (asked, expected)) in cases.into_iter().enumerate() {
        let found = emulator.aggregate(&of(asked)).await;
        let expected: Vec<(String, AggregateValue)> = expected
            .into_iter()
            .map(|(alias, value)| (alias.to_owned(), value))
            .collect();
        assert_eq!(results(&found), expected, "case {index}");
    }
}

/// A stop between two documents keeps what arrived (ARC-037, FS-052).
async fn stopped_in_mid_stream(emulator: &Emulator) {
    let mut query = collection("paged");
    query.orders = vec![order("n", ASC)];
    let prepared = prepare_page(
        &query,
        emulator.name(),
        &Page {
            page_size: 50,
            loaded: 0,
            after: None,
        },
    )
    .unwrap()
    .unwrap();
    let mut seen = Vec::new();
    let page = run_query(
        &emulator.retrier(),
        &emulator.database,
        &prepared.request,
        None,
        |arrival| {
            seen.push(read_whole(arrival).path.format());
            if seen.len() == 2 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .await
    .unwrap();
    assert!(page.stopped);
    assert_eq!(page.received, 2);
    assert_eq!(page.counts.reads, 2);
    assert_eq!(seen.len(), 2);
    assert_eq!(
        page.last.map(|last| last.path.format()),
        seen.last().cloned()
    );
    assert!(page.more_may_follow);
}

/// The refusals the emulator gives a query: a descending order on the name alone (KC-562,
/// FS-305), a cursor with more values than the order (KC-469, KC-564), and a name sent as a
/// string (KC-544), each read with the server's message.
async fn refusals(emulator: &Emulator) {
    let name = document_name_field().unwrap();
    let mut descending = collection("names");
    descending.orders = vec![Order::new(name.clone(), DESC)];
    let failure = emulator.refused(&descending).await;
    let refusal = failure.error.refusal().unwrap();
    assert_eq!(refusal.kind(), RefusalKind::PreconditionNotMet);
    assert!(
        refusal
            .message()
            .unwrap()
            .as_received()
            .contains("descending key scans")
    );
    assert_eq!(failure.page.received, 0);

    // A cursor of two values on a query of one order, sent as it was written.
    let mut query = collection("paged");
    query.orders = vec![order("n", ASC)];
    let mut prepared = prepare_page(
        &query,
        emulator.name(),
        &Page {
            page_size: MIN_PAGE_SIZE,
            loaded: 0,
            after: None,
        },
    )
    .unwrap()
    .unwrap();
    let orders = prepared.request.structured_query.order_by.len();
    prepared.request.structured_query.order_by.truncate(1);
    assert_eq!(orders, 2);
    prepared.request.structured_query.start_at =
        Some(firecraft_model::firestore::query::wire::WireCursor {
            values: vec![Value::Integer(1), name_of(emulator, "paged/p01")],
            before: true,
        });
    let failure = run_query(
        &emulator.retrier(),
        &emulator.database,
        &prepared.request,
        None,
        |_| ControlFlow::Continue(()),
    )
    .await
    .unwrap_err();
    let refusal = failure.error.refusal().unwrap();
    assert_eq!(refusal.kind(), RefusalKind::InvalidArgument);
    assert!(refusal.message().is_some());

    // The document name compared with a string.
    let mut query = collection("names");
    query.filter = Some(Filter::Condition(Condition::field(
        name,
        FieldOperator::Equal,
        Value::String("what?".to_owned()),
    )));
    let failure = emulator.refused(&query).await;
    let refusal = failure.error.refusal().unwrap();
    assert_eq!(refusal.kind(), RefusalKind::InvalidArgument);
}

#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn every_query_call_is_served_by_the_emulator() {
    firecraft_testkit::covers!(
        C: "FS-009", "FS-010", "FS-011", "FS-012", "FS-043", "FS-044", "FS-045", "FS-046",
        "FS-047", "FS-052", "FS-140", "FS-207", "FS-305", "FS-051", "ARC-037", "QA-063"
    );
    let suite = EmulatorSuite::start().unwrap();
    let emulator = Emulator::new(&suite);
    paging(&emulator).await;
    cursors(&emulator).await;
    names_and_groups(&emulator).await;
    projection(&emulator).await;
    aggregations(&emulator).await;
    stopped_in_mid_stream(&emulator).await;
    refusals(&emulator).await;
}

/// The values of `mix`, one document each, `None` for a document without the field.
fn mixed_values(this: &DatabaseName) -> Vec<Option<Value>> {
    let reference = |path: &str| {
        Value::Reference(Reference {
            database: this.clone(),
            path: document(path),
        })
    };
    let time = |text: &str| Value::Timestamp(Timestamp::parse_rfc3339(text).unwrap());
    let map = |pairs: &[(&str, Value)]| Value::Map(fields(pairs));
    let two_53: i64 = 1 << 53;
    let values = vec![
        Value::Null,
        Value::Null,
        Value::Boolean(false),
        Value::Boolean(true),
        Value::Double(f64::NAN),
        Value::Double(f64::NEG_INFINITY),
        Value::Double(f64::INFINITY),
        Value::Double(0.0),
        Value::Double(-0.0),
        Value::Integer(0),
        Value::Integer(1),
        Value::Double(1.0),
        Value::Integer(2),
        Value::Double(2.5),
        Value::Integer(-3),
        Value::Integer(i64::MIN),
        Value::Integer(i64::MAX),
        Value::Integer(two_53),
        Value::Integer(two_53 + 1),
        Value::Double(9_007_199_254_740_992.0),
        Value::Double(1e300),
        time("2026-01-01T00:00:00Z"),
        time("2026-01-01T00:00:00.000001Z"),
        time("1970-01-01T00:00:00Z"),
        Value::String(String::new()),
        Value::String("a".to_owned()),
        Value::String("B".to_owned()),
        Value::String("aa".to_owned()),
        Value::String("1".to_owned()),
        Value::String("é".to_owned()),
        // UTF-8 order puts U+FF61 first, UTF-16 order the emoji.
        Value::String("\u{FF61}".to_owned()),
        Value::String("\u{1F600}".to_owned()),
        Value::Bytes(Vec::new()),
        Value::Bytes(vec![0]),
        Value::Bytes(vec![1, 2]),
        Value::Bytes(vec![255]),
        reference("mix/v00"),
        reference("mix/v01"),
        reference("mix/v01/sub/x"),
        reference("other/x"),
        Value::GeoPoint(GeoPoint {
            latitude: 0.0,
            longitude: 0.0,
        }),
        Value::GeoPoint(GeoPoint {
            latitude: -1.0,
            longitude: 5.0,
        }),
        Value::GeoPoint(GeoPoint {
            latitude: 0.0,
            longitude: -1.0,
        }),
        Value::Array(Vec::new()),
        Value::Array(vec![Value::Integer(1)]),
        Value::Array(vec![Value::Double(1.0)]),
        Value::Array(vec![Value::Integer(2)]),
        Value::Array(vec![Value::Integer(1), Value::Integer(2)]),
        Value::Array(vec![Value::String("a".to_owned())]),
        Value::Array(vec![Value::Null]),
        Value::Array(vec![Value::Double(f64::NAN)]),
        Value::Array(vec![Value::Integer(1), Value::String("a".to_owned())]),
        Value::Vector(vec![1.0, 2.0]),
        Value::Vector(vec![3.0]),
        Value::Vector(vec![0.5, 9.0]),
        map(&[]),
        map(&[("a", Value::Integer(1))]),
        map(&[("a", Value::Integer(2))]),
        map(&[("b", Value::Integer(0))]),
        map(&[("a", Value::Integer(1)), ("b", Value::Integer(1))]),
        map(&[("a", Value::Double(1.0))]),
    ];
    let mut all: Vec<Option<Value>> = values.into_iter().map(Some).collect();
    all.extend([None, None, None]);
    all
}

/// The conditions run through both: each operator of FS-040 with operands of several types.
fn conditions(this: &DatabaseName) -> Vec<Filter> {
    use FieldOperator::{
        ArrayContains, ArrayContainsAny, Equal, GreaterThan, GreaterThanOrEqual, In, LessThan,
        LessThanOrEqual, NotEqual, NotIn,
    };
    let reference = |path: &str| {
        Value::Reference(Reference {
            database: this.clone(),
            path: document(path),
        })
    };
    let list = |values: Vec<Value>| Value::Array(values);
    let two_53: i64 = 1 << 53;
    let mut filters = Vec::new();
    for op in [LessThan, LessThanOrEqual, GreaterThan, GreaterThanOrEqual] {
        for operand in [
            Value::Integer(1),
            Value::Double(1.0),
            Value::Double(2.5),
            Value::Integer(two_53),
            Value::String("a".to_owned()),
            Value::String("\u{FF61}".to_owned()),
            Value::Bytes(vec![1]),
            Value::Boolean(false),
            reference("mix/v01"),
            Value::GeoPoint(GeoPoint {
                latitude: 0.0,
                longitude: 0.0,
            }),
            list(vec![Value::Integer(1)]),
            Value::Map(fields(&[("a", Value::Integer(1))])),
            Value::Vector(vec![1.0, 2.0]),
            Value::Timestamp(Timestamp::parse_rfc3339("2026-01-01T00:00:00Z").unwrap()),
            Value::Double(f64::NAN),
            Value::Null,
        ] {
            filters.push(cond("v", op, operand));
        }
    }
    for op in [Equal, NotEqual] {
        for operand in [
            Value::Null,
            Value::Double(f64::NAN),
            Value::Double(0.0),
            Value::Integer(1),
            Value::Double(1.0),
            Value::Integer(two_53),
            Value::Integer(two_53 + 1),
            Value::String("a".to_owned()),
            Value::Boolean(true),
            Value::Bytes(Vec::new()),
            reference("mix/v01"),
            list(vec![Value::Integer(1)]),
            list(Vec::new()),
            Value::Map(fields(&[("a", Value::Integer(1))])),
            Value::Map(Map::new()),
            Value::Vector(vec![3.0]),
        ] {
            filters.push(cond("v", op, operand));
        }
    }
    for op in [In, NotIn] {
        for operand in [
            list(vec![Value::Integer(1)]),
            list(vec![Value::Null]),
            list(vec![Value::Double(f64::NAN)]),
            list(vec![Value::Integer(1), Value::String("a".to_owned())]),
            list(vec![Value::Null, Value::Integer(2)]),
            list(vec![list(vec![Value::Integer(1)])]),
        ] {
            filters.push(cond("v", op, operand));
        }
    }
    for operand in [
        Value::Integer(1),
        Value::Double(1.0),
        Value::Null,
        Value::String("a".to_owned()),
        Value::Double(f64::NAN),
    ] {
        filters.push(cond("v", ArrayContains, operand));
    }
    for operand in [
        list(vec![Value::Integer(1)]),
        list(vec![Value::Null, Value::String("a".to_owned())]),
        list(vec![Value::Double(f64::NAN)]),
        list(vec![Value::Integer(2), Value::Double(1.0)]),
    ] {
        filters.push(cond("v", ArrayContainsAny, operand));
    }
    for op in UnaryOperator::ALL {
        filters.push(unary("v", op));
    }
    // A group of each kind, for the local evaluation of groups.
    filters.push(Filter::group(
        GroupOperator::Or,
        vec![
            cond("v", Equal, Value::Integer(1)),
            unary("v", UnaryOperator::IsNull),
        ],
    ));
    filters.push(Filter::group(
        GroupOperator::And,
        vec![
            cond("v", GreaterThan, Value::Integer(0)),
            cond("v", LessThan, Value::Integer(3)),
        ],
    ));
    filters
}

/// The text a difference is reported in: the operator and the operand's type, and the IDs.
fn describe(filter: &Filter) -> String {
    match filter {
        Filter::Condition(Condition::Field { op, operand, .. }) => {
            format!("v {} {:?}", op.rest_name(), operand.value())
        }
        Filter::Condition(Condition::Unary { op, .. }) => format!("v {}", op.rest_name()),
        Filter::Group { op, .. } => format!("{} group", op.rest_name()),
    }
}

/// The local sort keys of the order the emulator was sent.
fn local_keys(query: &Query) -> Vec<SortKey> {
    written_order(query)
        .into_iter()
        .map(|order| SortKey {
            column: if is_document_name(&order.field) {
                SortColumn::Id
            } else {
                SortColumn::Field(order.field)
            },
            direction: order.direction,
        })
        .collect()
}

#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn the_local_filter_and_sort_return_what_the_emulator_returns() {
    firecraft_testkit::covers!(C: "FS-040", "QA-063");
    let suite = EmulatorSuite::start().unwrap();
    let emulator = Emulator::new(&suite);
    let this = emulator.name().clone();
    let values = mixed_values(&this);
    assert!(values.len() >= 60);
    emulator
        .seed(
            values
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    let mut map = Map::new();
                    match value {
                        Some(value) => {
                            map.insert("v", value.clone());
                        }
                        None => {
                            map.insert("other", Value::Integer(1));
                        }
                    }
                    (format!("mix/v{index:02}"), map)
                })
                .collect(),
        )
        .await;
    // The documents as loaded, in name order: what the local functions run on.
    let (loaded, _) = emulator.all_pages(&collection("mix"), 1000, Nothing).await;
    assert_eq!(loaded.len(), values.len());

    let mut differences = String::new();
    let mut refused = String::new();
    let mut compared = 0;
    for filter in conditions(&this) {
        let mut query = collection("mix");
        query.filter = Some(filter.clone());
        let Some(answer) = emulator.page(&query, 1000, 0, None, None).await else {
            panic!("no page");
        };
        let remote = match answer {
            Ok((_, found)) => found,
            Err(failure) => {
                let kind = failure
                    .error
                    .refusal()
                    .map(firecraft_clients::Refusal::kind);
                writeln!(refused, "{}: refused as {kind:?}", describe(&filter)).unwrap();
                continue;
            }
        };
        let mut local: Vec<Document> = filter_documents(&loaded, &filter, &this)
            .into_iter()
            .cloned()
            .collect();
        sort_documents(&mut local, &local_keys(&query), &this);
        let remote: Vec<&Document> = remote.iter().collect();
        let local: Vec<&Document> = local.iter().collect();
        compared += 1;
        if ids(&remote) != ids(&local) {
            writeln!(
                differences,
                "{}: emulator {:?}, local {:?}",
                describe(&filter),
                ids(&remote),
                ids(&local)
            )
            .unwrap();
        }
    }
    for direction in [ASC, DESC] {
        let mut query = collection("mix");
        query.orders = vec![order("v", direction)];
        let (remote, _) = emulator.all_pages(&query, 1000, Nothing).await;
        // An order excludes the documents without its field (KC-490); the local sort keeps
        // them first, so they are left out here.
        let field = field("v");
        let mut local: Vec<Document> = loaded
            .iter()
            .filter(|found| field_value(found, &field, &this).is_some())
            .cloned()
            .collect();
        sort_documents(&mut local, &local_keys(&query), &this);
        compared += 1;
        let remote: Vec<&Document> = remote.iter().collect();
        let local: Vec<&Document> = local.iter().collect();
        if ids(&remote) != ids(&local) {
            let first = remote
                .iter()
                .zip(&local)
                .position(|(left, right)| left.path != right.path)
                .unwrap_or(0);
            writeln!(
                differences,
                "order v {direction:?}: emulator {:?}, local {:?} (from position {first})",
                ids(&remote[first..]),
                ids(&local[first..])
            )
            .unwrap();
        }
    }
    eprintln!("compared {compared}; refused by the emulator:\n{refused}");
    assert!(compared > 100, "{compared}");
    assert!(differences.is_empty(), "differences:\n{differences}");
}
