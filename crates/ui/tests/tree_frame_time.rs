//! The frame time of the tree view (UX-110, ARC-061): 10,000 loaded records of nine fields,
//! every record open, which is 100,000 nodes shown, scrolled from top to bottom at 40 nodes a
//! frame and back.
//!
//! The tree lays out and draws only the nodes in view, so a frame costs the same whether 1,000
//! nodes are shown or 100,000: the test scrolls a tree of each at once, frame for frame. It
//! counts the nodes that each frame puts in the accessibility tree, which are those it laid out,
//! and holds the most of the large tree to the most of the small one.
//!
//! Work that lays nothing out, such as a walk past all nodes, is not in that count: the tree
//! cannot tell of it, so the time has to. Both trees are drawn in the same loop, and what else the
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
//!     --test tree_frame_time --no-capture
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
use firecraft_model::firestore::{DatabaseName, Map, Value};
use firecraft_testkit::covers;
use firecraft_testkit::ui::Mount;
use firecraft_ui::data_views::{
    DataRow, DisplaySettings, LoadedChildren, More, NodePath, RecordPreview, TreeInput, TreeState,
    tree,
};

/// The records of the large tree.
const LARGE: usize = 10_000;
/// The records of the tree it is held to.
const SMALL: usize = 100;
/// Each record's fields: with the record's own node, ten nodes a record.
const FIELDS: usize = 9;
/// How far each frame scrolls.
const STEP: usize = 40;
/// The window: a desktop's.
const WIDTH: f32 = 1280.0;
const HEIGHT: f32 = 720.0;

type Rig = Harness<'static, (TreeState, Vec<DataRow>)>;

/// `count` records of `FIELDS` fields: short strings and numbers, by turns.
fn rows(count: usize) -> Vec<DataRow> {
    let names = (0..FIELDS)
        .map(|field| format!("field{field:02}"))
        .collect::<Vec<_>>();
    (0..count)
        .map(|index| {
            let fields = names
                .iter()
                .enumerate()
                .map(|(field, name)| {
                    let value = if field % 2 == 0 {
                        Value::String(format!("v{}", (index * 7 + field) % 1_000))
                    } else {
                        Value::Integer(i64::try_from(index * 31 + field).unwrap())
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
    let children = LoadedChildren::default();
    let mut state = TreeState::new(None, None);
    for index in 0..count {
        state.expand(NodePath::row(index));
    }
    Mount::new(WIDTH).height(HEIGHT).still().build(
        (state, rows(count)),
        move |ui, (state, rows)| {
            let input = TreeInput {
                label: "Benchmark",
                rows,
                more: More::None,
                count: None,
                editable: false,
                lazy: false,
                children: &children,
                record_kind: "Document",
                group_kind: "Collection",
                metadata: &[],
                system_fields: &[],
                record_preview: &RecordPreview::None,
                expand_all_requests: 20,
                settings: &settings,
                this: &this,
                system: None,
            };
            let _ = tree(ui, "benchmark", state, &input);
        },
    )
}

/// Moves the keyboard to the node at `position`, which scrolls it into view, and times the
/// frame that does it.
fn scroll_to(harness: &mut Rig, position: usize) -> Duration {
    harness.state_mut().0.focus_node(position);
    let start = Instant::now();
    harness.step();
    start.elapsed()
}

/// Of the frames of a debug build's scroll, the one in this many that is timed.
const DEBUG_SAMPLE: usize = 16;

/// The positions a scroll from top to bottom at `STEP` nodes a frame and back passes through:
/// in a debug build, every `DEBUG_SAMPLE`th of them, the last node and the first included.
fn path(nodes: usize) -> Vec<usize> {
    let down = (0..nodes).step_by(STEP).chain(std::iter::once(nodes - 1));
    let mut positions = down.collect::<Vec<_>>();
    let back = positions.iter().rev().skip(1).copied().collect::<Vec<_>>();
    positions.extend(back);
    if cfg!(debug_assertions) {
        let last = positions.len() - 1;
        positions = positions
            .iter()
            .enumerate()
            .filter(|(index, position)| {
                index % DEBUG_SAMPLE == 0 || **position == nodes - 1 || *index == last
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

/// The most nodes a frame may lay out: those in view, plus at most one screen above and below
/// (ARC-061).
fn most_nodes(harness: &Rig) -> usize {
    let node_height = harness
        .query_all_by_role(Role::TreeItem)
        .next()
        .map(|node| node.accesskit_node().bounding_box())
        .and_then(|bounds| bounds.map(|bounds| (bounds.y1 - bounds.y0) as f32))
        .unwrap();
    let screen = (HEIGHT / node_height).ceil() as usize;
    screen * 3
}

#[test]
fn scrolling_100000_nodes_lays_out_only_what_is_in_view() {
    covers!(B: "UX-110");
    let built = Instant::now();
    let mut large = mount(LARGE);
    let mut small = mount(SMALL);
    let setup = built.elapsed();
    let large_nodes = large.state().0.shown();
    let small_nodes = small.state().0.shown();
    assert_eq!(large_nodes, LARGE * (FIELDS + 1));
    assert_eq!(small_nodes, SMALL * (FIELDS + 1));
    let limit = most_nodes(&large);

    let large_path = path(large_nodes);
    let small_path = path(small_nodes);
    let mut large_times = Vec::with_capacity(large_path.len());
    let mut small_times = Vec::with_capacity(large_path.len());
    let mut most_laid_out = 0;
    let mut most_of_small = 0;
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
        let laid_out = large.query_all_by_role(Role::TreeItem).count();
        assert!(
            laid_out <= limit,
            "frame {frame} laid out {laid_out} nodes, more than the {limit} in and around view"
        );
        most_laid_out = most_laid_out.max(laid_out);
        most_of_small = most_of_small.max(small.query_all_by_role(Role::TreeItem).count());
    }
    // The scroll reached the last node and came back to the first.
    assert_eq!(large.state().0.focused(), Some(0));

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
        "tree frame time: {} frames over {large_nodes} nodes ({LARGE} records of {FIELDS} \
         fields, all open) at {} nodes a frame, {}: p50 {p50:?}, p95 {p95:?}, p99 {p99:?}, max \
         {max:?}, quickest {quickest:?}; {small_nodes} nodes p50 {small_p50:?}, quickest \
         {small_quickest:?}; at most {most_laid_out} nodes laid out \
         a frame; set up in {setup:?}",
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
    );

    // What a frame lays out does not grow with the nodes shown: a count, which no other work on
    // the machine changes.
    assert!(most_of_small > 0);
    assert!(
        most_laid_out <= most_of_small,
        "a frame over {large_nodes} nodes laid out up to {most_laid_out}, over {small_nodes} \
         nodes {most_of_small}"
    );
    // Nor does its time.
    let bound = |small: Duration| small * 3 / 2 + Duration::from_millis(2);
    assert!(
        quickest <= bound(small_quickest),
        "the quickest frame over {large_nodes} nodes took {quickest:?}, over {small_nodes} nodes \
         {small_quickest:?}: more than the bound of {:?}",
        bound(small_quickest)
    );
    if !cfg!(debug_assertions) {
        let bound = bound(small_p50);
        assert!(
            p50 <= bound,
            "a frame over {large_nodes} nodes took {p50:?} (median), over {small_nodes} nodes \
             {small_p50:?}: more than the bound of {bound:?}"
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
