//! The frame time of the data table (UX-100, ARC-061): 100,000 loaded rows of 30 columns of
//! short strings and numbers, scrolled from top to bottom at 40 rows a frame and back.
//!
//! The table lays out and draws only the rows and columns in view, so a frame costs the same
//! whether 1,000 rows are loaded or 100,000: the test scrolls a table of each at once, frame
//! for frame. It counts the rows and cells that each frame puts in the accessibility tree, which
//! are those it laid out, and holds the most of the large table to the most of the small one.
//!
//! Work that lays nothing out, such as a walk past all rows, is not in that count: the table
//! cannot tell of it, so the time has to. Both tables are drawn in the same loop, and what else the
//! machine does only adds to a frame, so their quickest frames are compared, which it disturbs
//! least.
//!
//! An optimized build, as a benchmark, holds the medians to the same bound, and the frames to the
//! budget of ARC-061 (16.7 ms at the 95th percentile, 33 ms at the 99th), which is a promise on
//! the reference machine (QA-067). A debug build, that of the ordinary tests, draws only every
//! sixteenth frame of the scroll, so that it ends within the time those tests are given. The
//! figures are printed either way. Run it as the benchmarks run:
//!
//! ```text
//! cargo nextest run -p firecraft-ui --all-features --profile bench --cargo-profile release \
//!     --test table_frame_time --no-capture
//! ```

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::print_stdout,
    reason = "a failed unwrap or assertion is how a test reports, and the figures are its record"
)]

use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{DatabaseName, Map, Value};
use firecraft_testkit::covers;
use firecraft_testkit::ui::Mount;
use firecraft_ui::data_views::{DataRow, DisplaySettings, More, TableInput, TableState, table};

/// The rows of ARC-061's table.
const LARGE: usize = 100_000;
/// The rows of the table it is held to.
const SMALL: usize = 1_000;
/// Its columns, besides the identifier.
const COLUMNS: usize = 30;
/// How far each frame scrolls.
const STEP: usize = 40;
/// The window: a desktop's.
const WIDTH: f32 = 1280.0;
const HEIGHT: f32 = 720.0;

type Rig = Harness<'static, (TableState, Vec<DataRow>)>;

/// `count` rows of `COLUMNS` fields: short strings and numbers, by turns.
fn rows(count: usize) -> Vec<DataRow> {
    let names = (0..COLUMNS)
        .map(|column| format!("field{column:02}"))
        .collect::<Vec<_>>();
    (0..count)
        .map(|index| {
            let fields = names
                .iter()
                .enumerate()
                .map(|(column, name)| {
                    let value = if column % 2 == 0 {
                        Value::String(format!("v{}", (index * 7 + column) % 1_000))
                    } else {
                        Value::Integer(i64::try_from(index * 31 + column).unwrap())
                    };
                    (name.clone(), value)
                })
                .collect::<Map>();
            DataRow {
                mark: None,
                gone: None,
                id: format!("doc{index:06}"),
                fields,
                metadata: Vec::new(),
            }
        })
        .collect()
}

fn mount(count: usize) -> Rig {
    let settings = DisplaySettings::default();
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
    Mount::new(WIDTH).height(HEIGHT).still().build(
        (TableState::new(None), rows(count)),
        move |ui, (state, rows)| {
            let input = TableInput {
                label: "Benchmark",
                rows,
                more: More::None,
                count: None,
                requeryable: true,
                editable: false,
                field_actions: false,
                metadata: &[],
                card_fields: 4,
                compact: false,
                settings: &settings,
                this: &this,
                system: None,
            };
            let _ = table(ui, "benchmark", state, &input);
        },
    )
}

/// Moves the keyboard to the row at `position`, which scrolls it into view, and times the
/// frame that does it.
fn scroll_to(harness: &mut Rig, position: usize) -> Duration {
    harness.state_mut().0.focus_cell(position, 1);
    let start = Instant::now();
    harness.step();
    start.elapsed()
}

/// Of the frames of a debug build's scroll, the one in this many that is timed.
const DEBUG_SAMPLE: usize = 16;

/// The positions a scroll from top to bottom at `STEP` rows a frame and back passes through:
/// in a debug build, every `DEBUG_SAMPLE`th of them, the last row and the first included.
fn path(rows: usize) -> Vec<usize> {
    let down = (0..rows).step_by(STEP).chain(std::iter::once(rows - 1));
    let mut positions = down.collect::<Vec<_>>();
    let back = positions.iter().rev().skip(1).copied().collect::<Vec<_>>();
    positions.extend(back);
    if cfg!(debug_assertions) {
        let last = positions.len() - 1;
        positions = positions
            .iter()
            .enumerate()
            .filter(|(index, position)| {
                index % DEBUG_SAMPLE == 0 || **position == rows - 1 || *index == last
            })
            .map(|(_, position)| *position)
            .collect();
    }
    positions
}

fn percentile(sorted: &[Duration], percent: usize) -> Duration {
    let at = (sorted.len() * percent).div_ceil(100).saturating_sub(1);
    sorted.get(at).copied().unwrap_or_default()
}

/// The most rows a frame may lay out: those in view, plus at most one screen above and below
/// (ARC-061).
fn most_rows(harness: &Rig) -> usize {
    let row_height = harness
        .query_all_by_role(Role::Row)
        .next()
        .map(|node| node.accesskit_node().bounding_box())
        .and_then(|bounds| bounds.map(|bounds| (bounds.y1 - bounds.y0) as f32))
        .unwrap();
    let screen = (HEIGHT / row_height).ceil() as usize;
    screen * 3
}

/// What the last frame laid out.
#[derive(Clone, Copy, Debug, Default)]
struct Laid {
    rows: usize,
    cells: usize,
}

impl Laid {
    fn by(harness: &Rig) -> Self {
        Self {
            rows: harness.query_all_by_role(Role::Row).count(),
            cells: harness.query_all_by_role(Role::Cell).count(),
        }
    }

    fn or_more(self, other: Self) -> Self {
        Self {
            rows: self.rows.max(other.rows),
            cells: self.cells.max(other.cells),
        }
    }
}

#[test]
fn scrolling_100000_rows_lays_out_only_what_is_in_view() {
    covers!(B: "UX-100");
    let built = Instant::now();
    let mut large = mount(LARGE);
    let mut small = mount(SMALL);
    let setup = built.elapsed();
    let limit = most_rows(&large);

    let large_path = path(LARGE);
    let small_path = path(SMALL);
    let mut large_times = Vec::with_capacity(large_path.len());
    let mut small_times = Vec::with_capacity(large_path.len());
    let mut most = Laid::default();
    let mut most_of_small = Laid::default();
    for (frame, position) in large_path.iter().enumerate() {
        let small_position = small_path[frame % small_path.len()];
        // Each first in turn, so that both see the same load of the machine.
        if frame % 2 == 0 {
            large_times.push(scroll_to(&mut large, *position));
            small_times.push(scroll_to(&mut small, small_position));
        } else {
            small_times.push(scroll_to(&mut small, small_position));
            large_times.push(scroll_to(&mut large, *position));
        }
        let laid = Laid::by(&large);
        assert!(
            laid.rows <= limit,
            "frame {frame} laid out {} rows, more than the {limit} in and around view",
            laid.rows
        );
        most = most.or_more(laid);
        most_of_small = most_of_small.or_more(Laid::by(&small));
    }
    // The scroll reached the last row and came back to the first.
    assert_eq!(large.state().0.focused_cell(), Some((0, 1)));

    let mut sorted = large_times.clone();
    sorted.sort_unstable();
    let (p50, p95, p99) = (
        percentile(&sorted, 50),
        percentile(&sorted, 95),
        percentile(&sorted, 99),
    );
    let max = sorted.last().copied().unwrap_or_default();
    let mut small_sorted = small_times.clone();
    small_sorted.sort_unstable();
    let small_p50 = percentile(&small_sorted, 50);
    let quickest = sorted.first().copied().unwrap();
    let small_quickest = small_sorted.first().copied().unwrap();
    println!(
        "table frame time: {} frames over {LARGE} rows x {COLUMNS} columns at {} rows a \
         frame, {}: p50 {p50:?}, p95 {p95:?}, p99 {p99:?}, max {max:?}, quickest {quickest:?}; \
         {SMALL} rows p50 {small_p50:?}, quickest {small_quickest:?}; at most {} rows and {} cells laid out a frame; \
         set up in {setup:?}",
        large_times.len(),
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
        most.rows,
        most.cells,
    );

    // What a frame lays out does not grow with the rows loaded: a count, which no other work on
    // the machine changes.
    assert!(most_of_small.rows > 0 && most_of_small.cells > most_of_small.rows);
    assert!(
        most.rows <= most_of_small.rows && most.cells <= most_of_small.cells,
        "a frame over {LARGE} rows laid out up to {most:?}, over {SMALL} rows {most_of_small:?}"
    );
    // Nor does its time.
    let bound = |small: Duration| small * 3 / 2 + Duration::from_millis(2);
    assert!(
        quickest <= bound(small_quickest),
        "the quickest frame over {LARGE} rows took {quickest:?}, over {SMALL} rows \
         {small_quickest:?}: more than the bound of {:?}",
        bound(small_quickest)
    );
    if !cfg!(debug_assertions) {
        let bound = bound(small_p50);
        assert!(
            p50 <= bound,
            "a frame over {LARGE} rows took {p50:?} (median), over {SMALL} rows {small_p50:?}: \
             more than the bound of {bound:?}"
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
