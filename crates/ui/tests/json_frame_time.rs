//! The JSON view's first show and frame time (UX-111, ARC-061, ARC-064): a document whose
//! Typed JSON is just under 1 MiB, the most the view colors and folds, shown for the first time
//! and then scrolled from top to bottom at 40 lines a frame and back.
//!
//! The view writes the text once per revision and lays out only the lines in view, so a frame
//! costs the same wherever it is in the text: the test counts the lines each frame puts in the
//! accessibility tree, which are those it laid out, and holds them to the lines in view and a
//! screen above and below.
//!
//! The budgets (100 ms to show a value up to 1 MiB, ARC-064; 16.7 ms at the 95th percentile and
//! 33 ms at the 99th while scrolling, ARC-061) are promises of an optimized build on the
//! reference machine (QA-067). A debug build is many times slower: there the test checks the
//! budgets not at all, and times only every sixteenth frame of the scroll. The figures are
//! printed either way. Run it as the benchmarks run:
//!
//! ```text
//! cargo nextest run -p firecraft-ui --all-features --profile bench --cargo-profile release \
//!     --test json_frame_time --no-capture
//! ```

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::print_stdout,
    reason = "a failed unwrap or assertion is how a test reports, and the figures are its record"
)]

use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{DatabaseName, Map, Timestamp, Value};
use firecraft_testkit::covers;
use firecraft_testkit::ui::Mount;
use firecraft_ui::data_views::json::fields_text;
use firecraft_ui::data_views::{
    DisplaySettings, EditOffer, JsonSource, JsonViewInput, JsonViewState, json_view,
};

/// The most bytes the view colors and folds (UX-111).
const MIB: usize = 1_024 * 1_024;
/// How far each frame scrolls.
const STEP: usize = 40;
/// The window: a desktop's.
const WIDTH: f32 = 1280.0;
const HEIGHT: f32 = 720.0;
/// Of the frames of a debug build's scroll, the one in this many that is timed.
const DEBUG_SAMPLE: usize = 16;

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

/// One item of the document: a map of a name, a count, a time and a short array, so that the
/// text has every color and a fold on every few lines.
fn item(index: usize) -> Value {
    Value::Map(
        [
            (
                "name".to_owned(),
                Value::String(format!("customer {index:06} of the example shop")),
            ),
            (
                "count".to_owned(),
                Value::Integer(i64::try_from(index).unwrap() * 7),
            ),
            (
                "placed".to_owned(),
                Value::Timestamp(
                    Timestamp::new(1_714_566_896 + i64::try_from(index).unwrap(), 0).unwrap(),
                ),
            ),
            (
                "tags".to_owned(),
                Value::Array(vec![
                    Value::String("new".to_owned()),
                    Value::Boolean(index.is_multiple_of(2)),
                ]),
            ),
        ]
        .into_iter()
        .collect(),
    )
}

/// The largest document of such items whose Typed JSON is at most 1 MiB, and its text's size.
fn document() -> (Map, usize) {
    let this = this();
    let per_item = fields_text(
        &[("i000000".to_owned(), item(0))].into_iter().collect(),
        &this,
    )
    .len();
    let mut count = MIB / per_item;
    loop {
        let fields = (0..count)
            .map(|index| (format!("i{index:06}"), item(index)))
            .collect::<Map>();
        let size = fields_text(&fields, &this).len();
        if size <= MIB {
            return (fields, size);
        }
        count -= 1 + (size - MIB) / per_item;
    }
}

/// What the view is given: nothing at first, then the document.
struct View {
    state: JsonViewState,
    fields: Map,
    revision: u64,
}

type Rig = Harness<'static, View>;

fn mount() -> Rig {
    let settings = DisplaySettings::default();
    let this = this();
    let view = View {
        state: JsonViewState::default(),
        fields: Map::new(),
        revision: 0,
    };
    Mount::new(WIDTH)
        .height(HEIGHT)
        .still()
        .build(view, move |ui, view| {
            let input = JsonViewInput {
                label: "Benchmark",
                source: JsonSource::Fields(&view.fields),
                revision: view.revision,
                edit: EditOffer::NotOffered,
                settings: &settings,
                this: &this,
                system: None,
            };
            let _ = json_view(ui, "benchmark", &mut view.state, &input);
        })
}

fn percentile(sorted: &[Duration], percent: usize) -> Duration {
    let at = (sorted.len() * percent).div_ceil(100).saturating_sub(1);
    sorted.get(at).copied().unwrap_or_default()
}

/// The lines laid out in the last frame.
fn laid_out(harness: &Rig) -> usize {
    harness.query_all_by_role(Role::ListItem).count()
}

/// The most lines a frame may lay out: those in view, and a screen above and below.
fn most_lines(harness: &Rig) -> usize {
    let line_height = harness
        .query_all_by_role(Role::ListItem)
        .next()
        .and_then(|node| node.accesskit_node().bounding_box())
        .map(|bounds| (bounds.y1 - bounds.y0) as f32)
        .unwrap();
    let screen = (HEIGHT / line_height).ceil() as usize;
    screen * 3
}

/// The lines a scroll from top to bottom at `STEP` lines a frame and back passes through: in a
/// debug build, every `DEBUG_SAMPLE`th of them, the last and the first included.
fn path(lines: usize) -> Vec<usize> {
    let down = (0..lines).step_by(STEP).chain(std::iter::once(lines - 1));
    let mut positions = down.collect::<Vec<_>>();
    let back = positions.iter().rev().skip(1).copied().collect::<Vec<_>>();
    positions.extend(back);
    if cfg!(debug_assertions) {
        let last = positions.len() - 1;
        positions = positions
            .iter()
            .enumerate()
            .filter(|(index, position)| {
                index % DEBUG_SAMPLE == 0 || **position == lines - 1 || *index == last
            })
            .map(|(_, position)| *position)
            .collect();
    }
    positions
}

#[test]
fn a_1_mib_document_is_shown_and_scrolled_within_the_budgets() {
    covers!(B: "UX-111");
    let built = Instant::now();
    let (fields, size) = document();
    let mut harness = mount();
    let setup = built.elapsed();

    // The first show: the text written, its lines and folds found, and the first screen drawn.
    harness.state_mut().fields = fields;
    harness.state_mut().revision = 1;
    let start = Instant::now();
    harness.step();
    let first_show = start.elapsed();
    let state = &harness.state().state;
    assert!(!state.is_large(), "{size} bytes are colored and folded");
    assert_eq!(state.text().len(), size);
    let lines = state.line_count();
    let limit = most_lines(&harness);
    assert!(laid_out(&harness) <= limit);

    let positions = path(lines);
    let mut times = Vec::with_capacity(positions.len());
    let mut most_laid_out = 0;
    for (frame, line) in positions.iter().enumerate() {
        harness.state_mut().state.go_to_line(*line);
        let start = Instant::now();
        harness.step();
        times.push(start.elapsed());
        if frame % 10 == 0 {
            let count = laid_out(&harness);
            most_laid_out = most_laid_out.max(count);
            assert!(
                count <= limit,
                "frame {frame} laid out {count} lines, more than the {limit} in and around view"
            );
        }
    }
    // The scroll reached the last line and came back to the first.
    assert_eq!(harness.state().state.cursor(), 0);

    let mut sorted = times.clone();
    sorted.sort_unstable();
    let (p50, p95, p99) = (
        percentile(&sorted, 50),
        percentile(&sorted, 95),
        percentile(&sorted, 99),
    );
    let max = sorted.last().copied().unwrap_or_default();
    println!(
        "json frame time: first show of {size} bytes ({lines} lines) in {first_show:?}; {} \
         frames at {} lines a frame, {}: p50 {p50:?}, p95 {p95:?}, p99 {p99:?}, max {max:?}; at \
         most {most_laid_out} lines laid out a frame (limit {limit}); set up in {setup:?}",
        times.len(),
        if cfg!(debug_assertions) {
            STEP * DEBUG_SAMPLE
        } else {
            STEP
        },
        if cfg!(debug_assertions) {
            "debug build"
        } else {
            "optimized build"
        },
    );

    if !cfg!(debug_assertions) {
        assert!(
            first_show <= Duration::from_millis(100),
            "the first show took {first_show:?}, over 100 ms"
        );
        assert!(
            p95 <= Duration::from_micros(16_700),
            "p95 {p95:?} is over 16.7 ms"
        );
        assert!(
            p99 <= Duration::from_millis(33),
            "p99 {p99:?} is over 33 ms"
        );
    }
}
