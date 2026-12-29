//! The frames of the table with Find open (UX-108): rows of thirty short strings and numbers,
//! searched, and scrolled from top to bottom at 40 rows a frame and back.
//!
//! An optimized build loads 100,000 rows, scrolls the whole way, and holds that a frame takes no
//! longer than over the first page alone. A debug build, many times slower, takes two pages and
//! holds no time, which other tests beside it would disturb: it counts the rows that each frame
//! draws and the items of the loaded rows that it reads, and holds both to those of the first
//! page. The figures are printed. A frame is the event and what it makes the app draw, with the
//! accessibility tree and without what the graphics device does: they are no proof of the budget
//! of ARC-061. It takes about a minute; run it as the benchmarks run:
//!
//! ```text
//! cargo nextest run -p firecraft-gui --all-features --profile bench --cargo-profile release \
//!     --test app -E 'test(frame_time)' --no-capture
//! ```

#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::indexing_slicing,
    clippy::print_stdout,
    reason = "the figures are the record of the test"
)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::data_views::list::touched;
use firecraft_ui_core::dates::number;
use firecraft_ui_core::tokens::data::FIND_PAUSE;
use serde_json::{Value, json};

use crate::finding::position;
use crate::firestore::{DEFAULT, collection, stocked};
use crate::pictures::first;
use crate::rig::Rig;
use crate::say::{has, says};
use crate::typed_json::{in_one_line, paste, with_flags};

const PAGE: usize = 1_000;
const PAGES: usize = if cfg!(debug_assertions) { 2 } else { 100 };
/// How often the first page alone is scrolled.
const ROUNDS: usize = if cfg!(debug_assertions) { 1 } else { 20 };
/// How often the whole way is scrolled at most, while other work on the machine slows it.
const AGAIN: usize = 5;
const FIELDS: usize = 30;
/// How many rows each frame scrolls.
const STEP: usize = 40;

/// The fields of a document: short strings and numbers, by turns.
fn fields(row: usize) -> Value {
    let field = |field: usize| {
        let value = if field.is_multiple_of(2) {
            json!({"stringValue": format!("v{}", (row * 7 + field) % 1_000)})
        } else {
            json!({"integerValue": (row * 31 + field).to_string()})
        };
        (format!("field{field:02}"), value)
    };
    (0..FIELDS)
        .map(field)
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// Prints how long most of the frames took, and the longest. The time that half of them kept.
pub fn figures(what: &str, mut times: Vec<Duration>) -> Duration {
    times.sort_unstable();
    let at = |percent: usize| times[(times.len() * percent / 100).min(times.len() - 1)];
    println!(
        "{what}: {} frames, p50 {:?}, p95 {:?}, p99 {:?}, longest {:?}",
        times.len(),
        at(50),
        at(95),
        at(99),
        at(100)
    );
    at(50)
}

/// The most that one frame did, counted.
#[derive(Clone, Copy, Debug, Default)]
struct Most {
    /// The rows it drew.
    drawn: usize,
    /// The items of the loaded rows and of their order that it read. An optimized build does not
    /// count them.
    read: u64,
}

/// Scrolls down to the last row and back, times each frame, and counts what it did.
fn there_and_back(stage: &mut Stage<AppView>, rows: usize) -> (Vec<Duration>, Most) {
    let row = stage.node("GridCell", "row000001");
    let at = row.middle();
    let next = stage.node("GridCell", "row000002").middle();
    let step = (next.1 - at.1) * STEP as f32;
    let frames = rows.div_ceil(STEP);
    stage.point_at(at);
    let mut times = Vec::with_capacity(frames * 2);
    let mut most = Most::default();
    for by in [-step, step] {
        for frame in 0..frames {
            let before = touched();
            let start = Instant::now();
            stage.wheel(at, (0.0, by));
            times.push(start.elapsed());
            most.read = most.read.max(touched() - before);
            if cfg!(debug_assertions) || frame % 100 == 0 {
                let drawn = stage.tree().all("Row").count();
                assert!((1..=STEP * 3).contains(&drawn), "{drawn} rows are drawn");
                most.drawn = most.drawn.max(drawn);
            }
        }
        let end = if by < 0.0 { rows - 1 } else { 0 };
        assert!(says(stage, &format!("row{end:06}")), "row {end} is reached");
    }
    (times, most)
}

/// Holds the page `page` and the next one on the server, and no other: it reads all that it has
/// for each page that it gives.
fn serve(rig: &Rig, page: usize) {
    rig.network.firestore(|firestore| {
        let name = |row: usize| format!("many/row{row:06}");
        for row in (page * PAGE..(page + 2) * PAGE).filter(|row| *row < PAGE * PAGES) {
            firestore.put(DEFAULT, &name(row), fields(row));
        }
        for row in page.saturating_sub(1) * PAGE..page * PAGE {
            firestore.remove(DEFAULT, &name(row));
        }
    });
}

/// Where the time of loading goes: to the application, which is what is measured, or to the rest.
#[derive(Default)]
struct Spent {
    /// Each frame in which a part of a page arrived, or that asked for one.
    frames: Vec<Duration>,
    /// The engine, with the stand-in for the server that writes the pages.
    engine: Duration,
    /// Filling that server, and reading the accessibility tree.
    rig: Duration,
}

impl Spent {
    fn app(&self) -> Duration {
        self.frames.iter().sum()
    }

    fn and(mut self, other: Self) -> Self {
        self.frames.extend(other.frames);
        self.engine += other.engine;
        self.rig += other.rig;
        self
    }
}

fn timed<T>(spent: &mut Duration, act: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let done = act();
    *spent += start.elapsed();
    done
}

/// Draws a frame after `act` and notes how long both took.
fn frame(spent: &mut Spent, act: impl FnOnce()) {
    let start = Instant::now();
    act();
    spent.frames.push(start.elapsed());
}

/// Waits until the page that was asked for is there, which takes a large one several turns.
fn arrives(rig: &Rig, stage: &mut Stage<AppView>, spent: &mut Spent) {
    while timed(&mut spent.rig, || has(stage, "Button", "Stop")) {
        timed(&mut spent.engine, || rig.spawner.run_until_stalled());
        frame(spent, || stage.settle());
    }
}

/// Loads the page `page` as the user does.
fn load(rig: &Rig, stage: &mut Stage<AppView>, page: usize) -> Spent {
    let mut spent = Spent::default();
    let button = timed(&mut spent.rig, || {
        serve(rig, page);
        Rig::comes(stage, "Load more");
        stage.node("Button", "Load more")
    });
    frame(&mut spent, || stage.click(&button));
    arrives(rig, stage, &mut spent);
    spent
}

#[test]
fn the_table_draws_what_is_in_view_with_find_open_over_all_rows() {
    covers!(UI: "UX-108");
    let rows = PAGE * PAGES;
    let rig: Rig = stocked();
    rig.set("behavior.firestore_page_size", PAGE);
    rig.set("safety.large_read_items", 1_000_000);
    serve(&rig, 0);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "many");
    arrives(&rig, &mut stage, &mut Spent::default());
    let mut few = Vec::new();
    let mut of_few = Most::default();
    for _ in 0..ROUNDS {
        let (times, most) = there_and_back(&mut stage, PAGE);
        few.extend(times);
        of_few = most;
    }
    let few = figures("One page, Find closed", few);
    let start = Instant::now();
    let mut spent = Spent::default();
    for page in 1..PAGES {
        let one = load(&rig, &mut stage, page);
        if page % 10 == 9 || page < 3 {
            println!(
                "page {}: app {:?} in {} frames, engine and server {:?}, rig {:?}",
                page + 1,
                one.app(),
                one.frames.len(),
                one.engine,
                one.rig
            );
        }
        spent = spent.and(one);
    }
    assert!(says(
        &mut stage,
        &format!("{} documents loaded", number(rows))
    ));
    println!(
        "the other pages loaded in {:?}: app {:?}, engine and server {:?}, rig {:?}",
        start.elapsed(),
        spent.app(),
        spent.engine,
        spent.rig
    );
    figures("Loading", spent.frames);
    let (times, closed) = there_and_back(&mut stage, rows);
    figures("Find closed", times);

    rig.press(&mut stage, "secondary-f");
    let start = Instant::now();
    stage.enter("v77");
    let mut slices = vec![start.elapsed()];
    while position(&mut stage).ends_with('…') || position(&mut stage).ends_with("so far") {
        let slice = Instant::now();
        stage.advance(FIND_PAUSE);
        slices.push(slice.elapsed());
    }
    println!(
        "searched in {:?}: {}",
        start.elapsed(),
        position(&mut stage)
    );
    figures("Searching", slices);
    if cfg!(debug_assertions) {
        // Counts, which no other work on the machine changes.
        let (times, open) = there_and_back(&mut stage, rows);
        figures("Find open", times);
        println!("the most a frame did: one page {of_few:?}, all {closed:?}, Find open {open:?}");
        assert!(of_few.read > 0, "what is read is counted");
        for all in [closed, open] {
            assert!(
                all.drawn <= of_few.drawn && all.read <= of_few.read,
                "a frame over {rows} rows did {all:?}, over {PAGE} {of_few:?}"
            );
        }
        return;
    }
    let bound = few * 3 / 2 + Duration::from_millis(2);
    // What else the machine does only adds to the time, and may begin after the first page was
    // measured: the quickest round tells the most. Work over all rows would be in every one.
    let mut all = Duration::MAX;
    for _ in 0..AGAIN {
        all = all.min(figures("Find open", there_and_back(&mut stage, rows).0));
        if all <= bound {
            break;
        }
    }
    assert!(
        all <= bound,
        "a frame over {rows} rows takes {all:?}, over {PAGE} {few:?}"
    );
}

/// The quickest of a few times: what else the machine does only adds to them.
#[derive(Clone, Copy)]
struct Quickest(Duration);

impl Quickest {
    const NONE: Self = Self(Duration::MAX);

    fn of(&mut self, act: impl FnOnce()) {
        let start = Instant::now();
        act();
        self.0 = self.0.min(start.elapsed());
    }
}

/// What is done to a text and timed.
type Act = dyn Fn(&mut Stage<AppView>);

/// The two texts of a comparison and what the slower of two acts took on each. Both are timed in
/// the same loop, so that both see the same load of the machine.
struct Pair {
    short: Stage<AppView>,
    long: Stage<AppView>,
}

impl Pair {
    /// Does each of `acts` `rounds` times on both texts by turns. It ends after three rounds in
    /// which the long one took `hopeless` times as long as the short one, so that a test does not
    /// go on and on when the long one stands still.
    fn quickest(&mut self, rounds: usize, hopeless: u32, acts: [&Act; 2]) -> (Duration, Duration) {
        let mut slowest = (Duration::ZERO, Duration::ZERO);
        for act in acts {
            let (mut short, mut long) = (Quickest::NONE, Quickest::NONE);
            for round in 0..rounds {
                short.of(|| act(&mut self.short));
                long.of(|| act(&mut self.long));
                if round >= 2 && long.0 >= short.0 * hopeless {
                    break;
                }
            }
            slowest = (slowest.0.max(short.0), slowest.1.max(long.0));
        }
        slowest
    }
}

/// JSON without line breaks, as it is pasted, is one line. What is drawn of it is walked through
/// once: when each cut looked through all pieces, ten times the text took a hundred times as long.
#[test]
fn frame_time_of_json_in_one_long_line_grows_no_faster_than_the_line() {
    covers!(UI: "UX-112", "UX-216");
    let rigs = [stocked(), stocked()];
    let [short, long] = [(&rigs[0], 10_000), (&rigs[1], 100_000)].map(|(rig, size)| {
        let mut stage = with_flags(rig, 3);
        paste(&mut stage, &in_one_line(size));
        stage
    });
    let (short, long) = Pair { short, long }.quickest(
        9,
        60,
        [&|stage| stage.enter(" "), &|stage| stage.hold("left")],
    );
    println!("one line: {long:?} for 100 KB, {short:?} for 10 KB");
    assert!(
        long < short * 15,
        "{long:?} for 100 KB, {short:?} for 10 KB"
    );
}

/// The app around the field, with assistive technology listening as in every test of the app. All
/// that it draws beside the text takes most of the time, so that this sees only what slows a large
/// text very much; how the time grows with the text is held by the tests of the field alone.
#[test]
fn frame_time_of_a_caret_in_the_app_is_less_than_four_times_as_long_in_four_times_the_text() {
    covers!(UI: "UX-112", "UX-216");
    let rigs = [stocked(), stocked()];
    let [short, long] = [(&rigs[0], 50_000), (&rigs[1], 200_000)].map(|(rig, count)| {
        let mut stage = with_flags(rig, count);
        stage.press("ctrl-end");
        stage
    });
    let (short, long) = Pair { short, long }.quickest(
        27,
        60,
        [&|stage| stage.hold("left"), &|stage| stage.hold("up")],
    );
    println!("a move of the caret: {long:?} in 200,000 lines, {short:?} in 50,000");
    assert!(
        long < short * 4,
        "a move takes {long:?} in 200,000 lines, {short:?} in 50,000"
    );
}

/// How many frames are timed while a command runs, and as many without one.
const TURNS: usize = 60;

/// How long [`frames_keep_their_time_while_a_command_runs_and_its_end_wakes_the_window`] may take. A
/// frame that waits for the command without an end never returns, since the command ends only once
/// the frames are timed.
const DEADLINE: Duration = Duration::from_secs(120);

/// Ends the process, saying why, unless what this returns is dropped before [`DEADLINE`].
#[allow(
    clippy::print_stderr,
    reason = "the process ends here, and the message is how the test reports why"
)]
fn watched() -> mpsc::Sender<()> {
    let (alive, watching) = mpsc::channel();
    std::thread::spawn(move || {
        if watching.recv_timeout(DEADLINE) == Err(mpsc::RecvTimeoutError::Timeout) {
            eprintln!("not done after {DEADLINE:?}: a frame waits for the command (ARC-040)");
            std::process::exit(1);
        }
    });
    alive
}

/// Runs the tasks of the engine on a thread of its own, as a host does, until it is dropped.
struct Worker {
    ends: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    fn of(rig: &Rig) -> Self {
        let ends = Arc::new(AtomicBool::new(false));
        let (spawner, ended) = (rig.spawner.clone(), Arc::clone(&ends));
        let thread = std::thread::spawn(move || {
            while !ended.load(Ordering::SeqCst) {
                spawner.run_until_stalled();
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        Self {
            ends,
            thread: Some(thread),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.ends.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The interface thread waits for no command (ARC-040): a frame, with a look at the engine before
/// it, takes as long while one runs on another thread as without one, and the end of the command
/// has the window drawn without anything else that happens.
///
/// The quickest frames are compared, since other work on the machine makes some slower: a wait in
/// every frame, with an end or without, is in the quickest too.
#[test]
fn frames_keep_their_time_while_a_command_runs_and_its_end_wakes_the_window() {
    covers!("ARC-040");
    let _alive = watched();
    let shows = |rig: &Rig| {
        let mut stage = rig.mount(first());
        collection(rig, &mut stage, "users");
        stage
    };
    let (quiet_rig, rig) = (stocked(), stocked());
    let (mut quiet, mut busy) = (shows(&quiet_rig), shows(&rig));
    busy.follow_other_threads();
    let _worker = Worker::of(&rig);
    rig.network.firestore(|firestore| {
        firestore.put(
            DEFAULT,
            "users/ada",
            json!({"name": {"stringValue": "Anew"}}),
        );
    });
    rig.network.gate.hold();
    let refresh = busy.node("Button", "Refresh");
    busy.click(&refresh);

    let time = |rig: &Rig, stage: &mut Stage<AppView>| {
        let start = Instant::now();
        rig.looks(stage);
        start.elapsed()
    };
    let (mut without, mut with) = (Duration::MAX, Duration::MAX);
    for turn in 0..TURNS {
        // Each first in turn, so that both see the same load of the machine.
        if turn % 2 == 0 {
            without = without.min(time(&quiet_rig, &mut quiet));
            with = with.min(time(&rig, &mut busy));
        } else {
            with = with.min(time(&rig, &mut busy));
            without = without.min(time(&quiet_rig, &mut quiet));
        }
    }
    assert!(has(&mut busy, "Button", "Stop"), "the command still runs");
    let bound = without * 3 / 2 + Duration::from_millis(2);
    println!("a frame while a command runs {with:?}, without one {without:?}, at most {bound:?}");
    assert!(
        with <= bound,
        "{with:?} with a command, {without:?} without"
    );

    // Nothing is drawn while it goes on, and its end alone has the window drawn.
    while busy.wait(Duration::from_millis(100)) > 0 {}
    let drawn = busy.drawn();
    rig.network.gate.release();
    let since = Instant::now();
    while busy.drawn() == drawn || has(&mut busy, "Button", "Stop") {
        assert!(since.elapsed() < DEADLINE / 4, "its end wakes nothing");
        std::thread::sleep(Duration::from_millis(1));
        busy.wait(Duration::from_millis(1));
    }
    assert!(says(&mut busy, "Anew"), "its result is shown");
}
