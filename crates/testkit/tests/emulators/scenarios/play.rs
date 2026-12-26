//! What the scenarios share: the interface mounted without a window over the engine as the desktop
//! app makes it, on a suite of the test's own, every request it sends written down, and the
//! emulator asked beside it for what it holds.
//!
//! One thread runs all of it. The runtime of the engine turns only while the test waits
//! ([`Play::settle`]), so what the screen says when a step ends does not depend on how fast the
//! machine is. No step waits for a fixed time.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use firecraft_engine::{Caller, Engine, Options};
use firecraft_gui::app::{AppView, Wake};
use firecraft_model::{Error, SecretBytes};
use firecraft_platform_native::{NativeHttpClient, SystemClock, TokioSpawner};
use firecraft_ports::fakes::FakeTimeFormat;
use firecraft_ports::{
    BodyStream, BoxFuture, CapabilityReport, DestinationClass, EgressPolicy, HttpClient,
    HttpRequest, HttpResponse, Method, PlatformKind, PortKind, Spawner, Support, Url,
};
use firecraft_testkit::emulators::{ADMIN_TOKEN, EmulatorSuite, Service};
use firecraft_testkit::gui::{Node, Setup, Stage};
use firecraft_ui_core::app::System;
use firecraft_ui_core::app::front::Host;
use firecraft_ui_core::appearance::Motion;
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::discovery::engine_over;

/// The name of the connection to the suite.
pub const NAME: &str = "Scenario shop";
pub const DEFAULT: &str = "(default)";

/// How long a step may take. Only a step that hangs meets it.
const LIMIT: Duration = Duration::from_secs(90);
/// How often in a row nothing may have moved before a step is over.
const QUIET: usize = 4;

/// One request of the application to the Firestore emulator.
#[derive(Clone, Debug)]
pub struct Sent {
    /// What it calls: `runQuery`, `commit`, `listCollectionIds`; `documents` for a listing.
    pub call: String,
    pub body: Value,
}

/// What passes between the application and the emulator.
#[derive(Clone, Default)]
struct Traffic {
    sent: Arc<Mutex<Vec<Sent>>>,
    /// The requests whose answer has not been read to its end.
    open: Arc<AtomicU64>,
}

/// An open request; it ends when this is dropped, however it ends.
struct Open(Arc<AtomicU64>);

impl Open {
    fn new(count: &Arc<AtomicU64>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(count))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The desktop HTTP adapter, with what goes through it written down.
struct Recorded {
    adapter: NativeHttpClient,
    traffic: Traffic,
}

struct RecordedBody {
    body: Box<dyn BodyStream>,
    _open: Open,
}

impl BodyStream for RecordedBody {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        self.body.next_chunk()
    }
}

impl HttpClient for Recorded {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let path = request.url().path();
        let last = path.rsplit('/').next().unwrap_or_default();
        let call = last.rsplit(':').next().unwrap_or_default().to_owned();
        let body = serde_json::from_slice(request.body()).unwrap_or(Value::Null);
        self.traffic.sent.lock().unwrap().push(Sent { call, body });
        let open = Open::new(&self.traffic.open);
        Box::pin(async move {
            let response = self.adapter.send(request).await?;
            Ok(HttpResponse {
                body: Box::new(RecordedBody {
                    body: response.body,
                    _open: open,
                }),
                ..response
            })
        })
    }
}

/// The spawner of the desktop app, which counts how often a task has had its turn.
struct Watched {
    spawner: TokioSpawner,
    turns: Arc<AtomicU64>,
}

impl Spawner for Watched {
    fn spawn(&self, mut task: BoxFuture<'static, ()>) -> Result<(), Error> {
        let turns = Arc::clone(&self.turns);
        self.spawner
            .spawn(Box::pin(std::future::poll_fn(move |context| {
                turns.fetch_add(1, Ordering::SeqCst);
                task.as_mut().poll(context)
            })))
    }

    fn yield_now(&self) -> BoxFuture<'static, ()> {
        self.spawner.yield_now()
    }
}

/// A scenario being played: one user, one window and one suite.
pub struct Play {
    pub stage: Stage<AppView>,
    engine: Engine,
    traffic: Traffic,
    turns: Arc<AtomicU64>,
    /// For what others do to the documents, beside the application.
    others: NativeHttpClient,
    suite: EmulatorSuite,
    // Last: what the others hold lives on it.
    runtime: tokio::runtime::Runtime,
}

impl Play {
    /// Starts a suite that holds `documents`, each a path and its fields as the REST interface
    /// writes them, and opens the window over a saved connection to it.
    pub fn start(documents: &[(String, Value)]) -> Self {
        Self::start_with(documents, &[])
    }

    /// Starts as [`Play::start`] does, with `saved` queries kept from before, each as the
    /// parameters of `firestore.queries.save`.
    pub fn start_with(documents: &[(String, Value)], saved: &[Value]) -> Self {
        let suite = EmulatorSuite::start().unwrap();
        let mut builder = tokio::runtime::Builder::new_current_thread();
        let runtime = firecraft_platform_native::enable_drivers(&mut builder)
            .build()
            .unwrap();
        let entered = runtime.enter();
        let (traffic, turns) = (Traffic::default(), Arc::<AtomicU64>::default());
        let spawner: Arc<dyn Spawner> = Arc::new(Watched {
            spawner: TokioSpawner::current().unwrap(),
            turns: Arc::clone(&turns),
        });
        let wake = Wake::new();
        let of_app = traffic.clone();
        let engine = engine_over(
            &suite,
            Arc::clone(&spawner),
            |adapter| {
                Arc::new(Recorded {
                    adapter,
                    traffic: of_app,
                })
            },
            Some(wake.notify()),
        );
        let others = NativeHttpClient::new(EgressPolicy::fixed()).unwrap();
        write(&runtime, &others, &suite, documents);
        let command = |id: &str, params: Value, confirm: Option<&str>| {
            let options = Options {
                confirm: confirm.map(str::to_owned),
            };
            let mut invocation = engine
                .by(Caller::Interface)
                .invoke_with(id, &params, options);
            runtime
                .block_on(invocation.outcome())
                .unwrap_or_else(|error| panic!("{id}: {error:?}"))
        };
        for (key, value) in [
            ("behavior.first_run_completed", true),
            ("behavior.find_emulators_at_start", false),
        ] {
            let set = json!({"key": key, "value": value});
            command("settings.set", set, Some(key));
        }
        let firestore = suite.endpoint(Service::Firestore).port();
        command(
            "connections.add_emulator",
            json!({
                "name": NAME,
                "project_id": suite.project_id(),
                "firestore": format!("127.0.0.1:{firestore}"),
            }),
            None,
        );
        for query in saved {
            command("firestore.queries.save", query.clone(), None);
        }
        let capabilities = PortKind::ALL
            .into_iter()
            .fold(CapabilityReport::new(), |report, port| {
                report.with(port, None, Support::Supported)
            });
        let host = Host {
            platform: PlatformKind::Desktop,
            capabilities,
            engine: engine.by(Caller::Interface),
            spawner,
            files: None,
            opener: None,
            storage: None,
            clock: Arc::new(SystemClock::new()),
            time_format: Arc::new(FakeTimeFormat::default()),
            browser: None,
            not_canonical: None,
            origin: None,
            take_over: None,
        };
        let system = System {
            motion: Some(Motion::Reduced),
            ..System::default()
        };
        let stage = Setup::new(1_280.0, 1_600.0)
            .mount(|window, cx| AppView::new(host, wake, system, window, cx));
        drop(entered);
        let mut play = Self {
            stage,
            engine,
            traffic,
            turns,
            others,
            suite,
            runtime,
        };
        play.settle();
        play
    }

    /// Runs the engine's command `id` beside the interface, as the command line would, and gives
    /// its result.
    #[track_caller]
    pub fn command(&self, id: &str, params: &Value) -> Value {
        let _entered = self.runtime.enter();
        let engine = self.engine.by(Caller::Cli);
        let mut invocation = engine.invoke_with(id, params, Options::default());
        let outcome = self.runtime.block_on(invocation.outcome());
        let output = outcome.unwrap_or_else(|error| panic!("{id}: {error:?}"));
        serde_json::to_value(output).unwrap()
    }

    /// Ends the scenario: the suite must stop whole.
    pub fn end(self) {
        let Self {
            stage,
            engine,
            others,
            suite,
            runtime,
            ..
        } = self;
        drop((stage, engine, others));
        drop(runtime);
        suite.stop().unwrap();
    }

    /// Runs the engine and the view until every request is answered and neither has more to do.
    #[track_caller]
    pub fn settle(&mut self) {
        let until = Instant::now() + LIMIT;
        let (mut quiet, mut seen) = (0, None);
        while quiet < QUIET {
            assert!(Instant::now() < until, "the step does not end");
            let _entered = self.runtime.enter();
            self.runtime
                .block_on(tokio::time::sleep(Duration::from_millis(2)));
            self.stage.settle();
            let turns = self.turns.load(Ordering::SeqCst);
            let waits = self.traffic.open.load(Ordering::SeqCst) > 0;
            quiet = if waits || seen != Some(turns) {
                0
            } else {
                quiet + 1
            };
            seen = Some(turns);
        }
    }

    // ----- what the application sent ------------------------------------------------------------

    pub fn forget_sent(&self) {
        self.traffic.sent.lock().unwrap().clear();
    }

    pub fn sent(&self) -> Vec<Sent> {
        self.traffic.sent.lock().unwrap().clone()
    }

    /// The calls that were sent since [`Play::forget_sent`], in their order.
    pub fn calls(&self) -> Vec<String> {
        self.sent().into_iter().map(|sent| sent.call).collect()
    }

    // ----- what the emulator holds --------------------------------------------------------------

    /// The fields of the document at `path`, as the emulator holds them; none when there is no
    /// document.
    pub fn held(&self, path: &str) -> Option<Value> {
        let (status, answer) = self.asks(Method::Get, &format!("/{path}"), None);
        match status {
            200 => Some(answer.get("fields").cloned().unwrap_or_else(|| json!({}))),
            404 => None,
            _ => panic!("{path}: {status} {answer}"),
        }
    }

    /// The names of the documents of the collection at `path`.
    pub fn listed(&self, path: &str) -> Vec<String> {
        let (status, answer) = self.asks(Method::Get, &format!("/{path}?pageSize=300"), None);
        assert_eq!(status, 200, "{answer}");
        let documents = answer["documents"].as_array().cloned().unwrap_or_default();
        documents
            .iter()
            .map(|it| it["name"].as_str().unwrap().rsplit('/').next().unwrap())
            .map(str::to_owned)
            .collect()
    }

    /// Somebody else sets the field `name` of the document at `path`.
    pub fn others_set(&self, path: &str, name: &str, value: &Value) {
        let place = format!("/{path}?updateMask.fieldPaths={name}&currentDocument.exists=true");
        let body = json!({"fields": {name: value}});
        let (status, answer) = self.asks(Method::Patch, &place, Some(&body));
        assert_eq!(status, 200, "{answer}");
    }

    fn asks(&self, method: Method, place: &str, body: Option<&Value>) -> (u16, Value) {
        let place = format!("{}{place}", documents_of(&self.suite));
        ask(&self.runtime, &self.others, method, &place, body)
    }

    // ----- what the user does -------------------------------------------------------------------

    /// Opens the project and its default database.
    pub fn open_database(&mut self) {
        let row = self
            .stage
            .tree()
            .starting("Button", &format!("{NAME}, project "));
        self.press_on(&row);
        self.click("Button", "Open Firestore");
        self.click("TreeItem", DEFAULT);
    }

    /// Opens `path` by Go to path, with the keyboard alone.
    pub fn go_to(&mut self, path: &str) {
        self.keys("secondary-p");
        assert!(self.has("Dialog", "Go to path"));
        self.types(path);
        self.keys("enter");
        assert!(!self.has("Dialog", "Go to path"), "{path} is not opened");
    }

    /// Clicks the control of `role` named `name`.
    #[track_caller]
    pub fn click(&mut self, role: &str, name: &str) {
        self.reads_the_dialog();
        self.stage.click_on(role, name);
        self.settle();
    }

    /// Clicks the first control of `role` named `name`: that of a group in the group around it.
    #[track_caller]
    pub fn click_first(&mut self, role: &str, name: &str) {
        let node = self
            .stage
            .tree()
            .all(role)
            .find(|it| it.name == name)
            .cloned();
        self.press_on(&node.unwrap());
    }

    /// Clicks the last control of `role` named `name`: that of the part that was added last, or of
    /// what lies over the others.
    #[track_caller]
    pub fn click_last(&mut self, role: &str, name: &str) {
        self.reads_the_dialog();
        let node = self.last(role, name);
        self.press_on(&node);
    }

    pub fn press_on(&mut self, node: &Node) {
        self.stage.click(node);
        self.settle();
    }

    /// Lets the time pass that a dialog takes before it takes a press that destroys something.
    fn reads_the_dialog(&mut self) {
        let tree = self.stage.tree();
        if tree.nodes.iter().any(|node| node.role.ends_with("Dialog")) {
            self.stage.advance(Duration::from_millis(600));
        }
    }

    pub fn keys(&mut self, keys: &str) {
        self.stage.press(keys);
        self.settle();
    }

    /// Types `text` where the focus is.
    pub fn types(&mut self, text: &str) {
        self.stage.enter(text);
        self.settle();
    }

    /// Types `text` into the last field named `name` in place of what it holds.
    #[track_caller]
    pub fn fill(&mut self, name: &str, text: &str) {
        self.click_last("TextInput", name);
        self.keys("secondary-a");
        self.types(text);
    }

    /// Chooses `option` in the last select named `name`, with the arrow keys: a long list scrolls.
    #[track_caller]
    pub fn choose(&mut self, name: &str, option: &str) {
        self.click_last("ComboBox", name);
        let tree = self.stage.tree();
        let offered: Vec<_> = tree.all("ListBoxOption").collect();
        let from = offered.iter().position(|it| it.selected == Some(true));
        let to = offered.iter().position(|it| it.name == option);
        let (from, to) = (from.unwrap_or(0), to.unwrap());
        let key = if to > from { "down" } else { "up" };
        for _ in 0..to.abs_diff(from) {
            self.keys(key);
        }
        self.keys("enter");
        assert_eq!(self.last("ComboBox", name).value, option);
    }

    /// Selects the row whose document is `id`, with the `modifiers` held.
    #[track_caller]
    pub fn select(&mut self, id: &str, modifiers: Modifiers) {
        let row = self.node("GridCell", id);
        self.stage
            .click_with(row.middle(), MouseButton::Left, modifiers);
        self.settle();
    }

    /// Chooses `offer` in the menu of the row whose document is `id`.
    #[track_caller]
    pub fn act(&mut self, id: &str, offer: &str) {
        let row = self.node("GridCell", id);
        self.stage
            .click_with(row.middle(), MouseButton::Right, Modifiers::none());
        self.settle();
        self.click("MenuItem", offer);
    }

    // ----- what the screen says -----------------------------------------------------------------

    #[track_caller]
    pub fn node(&mut self, role: &str, name: &str) -> Node {
        self.stage.node(role, name)
    }

    #[track_caller]
    pub fn last(&mut self, role: &str, name: &str) -> Node {
        let tree = self.stage.tree();
        let named = tree.all(role).filter(|node| node.name == name).last();
        named
            .unwrap_or_else(|| panic!("no {role} {name:?} in\n{}", said(&tree.nodes)))
            .clone()
    }

    pub fn has(&mut self, role: &str, name: &str) -> bool {
        self.stage.tree().find(role, name).is_some()
    }

    /// Whether anything on the screen says `text`, in part.
    pub fn says(&mut self, text: &str) -> bool {
        self.stage.tree().nodes.iter().any(|node| {
            [&node.name, &node.value, &node.description]
                .iter()
                .any(|said| said.contains(text))
        })
    }

    #[track_caller]
    pub fn assert_says(&mut self, text: &str) {
        let told = self.says(text);
        assert!(
            told,
            "nothing says {text:?} in\n{}",
            said(&self.stage.tree().nodes)
        );
    }

    /// All that is said inside of the control of `role` named `name`.
    #[track_caller]
    pub fn within(&mut self, role: &str, name: &str) -> String {
        let tree = self.stage.tree();
        let of = tree.get(role, name);
        let inside = tree.nodes.iter().filter(|it| tree.is_inside(it, of));
        said(&inside.cloned().collect::<Vec<_>>())
    }

    /// The first column of the table: the documents in view, in the order of the rows.
    pub fn ids(&mut self) -> Vec<String> {
        self.column(None)
    }

    /// The cells in view of the column `header`, or of the first.
    pub fn column(&mut self, header: Option<&str>) -> Vec<String> {
        let tree = self.stage.tree();
        let of = match header {
            Some(name) => tree.starting("ColumnHeader", name).column,
            None => tree.all("GridCell").filter_map(|cell| cell.column).min(),
        };
        tree.all("GridCell")
            .filter(|cell| cell.column == of)
            .map(|cell| cell.name.clone())
            .collect()
    }
}

/// What `nodes` say, a line each, for a step that failed.
fn said(nodes: &[Node]) -> String {
    let lines: Vec<String> = nodes
        .iter()
        .map(|it| {
            format!(
                "{} {:?} {:?} {:?}",
                it.role, it.name, it.value, it.description
            )
        })
        .collect();
    lines.join("\n")
}

/// The address below which the documents of the suite's default database are.
fn documents_of(suite: &EmulatorSuite) -> String {
    format!(
        "{}/v1/projects/{}/databases/{DEFAULT}/documents",
        suite.endpoint(Service::Firestore).origin(),
        suite.project_id()
    )
}

/// Writes `documents` in one commit.
fn write(
    runtime: &tokio::runtime::Runtime,
    client: &NativeHttpClient,
    suite: &EmulatorSuite,
    documents: &[(String, Value)],
) {
    let project = suite.project_id();
    let writes: Vec<Value> = documents
        .iter()
        .map(|(path, fields)| {
            let name = format!("projects/{project}/databases/{DEFAULT}/documents/{path}");
            json!({"update": {"name": name, "fields": fields}})
        })
        .collect();
    let place = format!("{}:commit", documents_of(suite));
    let body = json!({"writes": writes});
    let (status, answer) = ask(runtime, client, Method::Post, &place, Some(&body));
    assert_eq!(status, 200, "{answer}");
}

/// Asks the emulator as its owner, beside the application.
fn ask(
    runtime: &tokio::runtime::Runtime,
    client: &NativeHttpClient,
    method: Method,
    place: &str,
    body: Option<&Value>,
) -> (u16, Value) {
    let owner = SecretBytes::new(format!("Bearer {ADMIN_TOKEN}").into_bytes());
    let url = Url::parse(place).unwrap();
    let mut request = HttpRequest::new(DestinationClass::Emulator, method, url)
        .unwrap()
        .with_secret_header("authorization", owner)
        .unwrap();
    if let Some(body) = body {
        request = request
            .with_header("content-type", "application/json")
            .unwrap()
            .with_body(serde_json::to_vec(body).unwrap());
    }
    runtime.block_on(async {
        let mut response = client.send(request).await.unwrap();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.body.next_chunk().await.unwrap() {
            bytes.extend_from_slice(&chunk);
        }
        let answer = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (response.status, answer)
    })
}
