//! What a mask names, sets, removes and puts back.

use firecraft_testkit::covers;

use super::*;

fn map(fields: &[(&str, Value)]) -> Map {
    let mut map = Map::new();
    for (name, value) in fields {
        map.insert(*name, value.clone());
    }
    map
}

fn inner(fields: &[(&str, Value)]) -> Value {
    Value::Map(map(fields))
}

fn mask(paths: &[&str]) -> Vec<FieldPath> {
    paths
        .iter()
        .map(|path| FieldPath::parse(path).unwrap())
        .collect()
}

const ONE: Value = Value::Integer(1);
const TWO: Value = Value::Integer(2);

#[test]
fn a_mask_is_read_with_its_quotes_and_never_empty_or_overlapping() {
    covers!("FS-084");
    let read = |paths: &[&str]| {
        read_mask(
            &paths
                .iter()
                .map(|path| (*path).to_owned())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(read(&["a.b", "`a.b`"]).unwrap(), mask(&["a.b", "`a.b`"]));
    // `a-b` sorts between `a` and `a.b` as text, and not as a path.
    for wrong in [
        &[][..],
        &["a", "a"],
        &["a.b", "`a-b`", "a"],
        &["a..b"],
        &[""],
    ] {
        assert_eq!(read(wrong).unwrap_err().code(), WRITE_INVALID, "{wrong:?}");
    }
}

#[test]
fn a_projection_holds_what_the_mask_names_and_leaves_out_what_is_absent() {
    covers!("FS-084");
    let fields = map(&[("a", inner(&[("b", ONE), ("c", TWO)])), ("d", ONE)]);
    assert_eq!(
        project(&fields, &mask(&["a.b", "x.y"])),
        map(&[("a", inner(&[("b", ONE)]))])
    );
    assert!(exceeds(&fields, &mask(&["a"])));
    assert!(!exceeds(&fields, &mask(&["a", "d"])));
    assert!(fits(&fields, &mask(&["a.x", "x.y"])));
    assert!(!fits(&fields, &mask(&["d.x"])));
}

#[test]
fn what_is_put_back_takes_away_only_what_the_change_made() {
    covers!(C: "JOB-133");
    let before = map(&[("keep", ONE)]);
    let now = map(&[("keep", ONE), ("m", inner(&[("n", inner(&[("x", ONE)]))]))]);
    // The maps made for the field go with it.
    let (after, paths) = restored(&before, &now, &mask(&["m.n.x"]));
    assert_eq!((after, paths), (before.clone(), mask(&["m"])));
    // One that holds something else by now stays.
    let now = map(&[
        ("keep", ONE),
        ("m", inner(&[("n", inner(&[("x", ONE)])), ("other", TWO)])),
    ]);
    let (after, paths) = restored(&before, &now, &mask(&["m.n.x"]));
    assert_eq!(
        after,
        map(&[("keep", ONE), ("m", inner(&[("other", TWO)]))])
    );
    assert_eq!(paths, mask(&["m.n"]));
    // A map that was there before, empty, is kept empty.
    let before = map(&[("m", inner(&[]))]);
    let now = map(&[("m", inner(&[("x", ONE)]))]);
    let (after, paths) = restored(&before, &now, &mask(&["m.x"]));
    assert_eq!((after, paths), (before, mask(&["m.x"])));
}

#[test]
fn a_field_lost_inside_a_replaced_map_is_seen() {
    covers!("ARC-032");
    let before = map(&[("m", inner(&[("x", ONE), ("y", ONE)]))]);
    assert!(removes_field(&before, &map(&[("m", inner(&[("x", TWO)]))])));
    assert!(removes_field(&before, &map(&[("m", ONE)])));
    assert!(removes_field(&before, &Map::new()));
    let more = map(&[("m", inner(&[("x", TWO), ("y", ONE), ("z", ONE)]))]);
    assert!(!removes_field(&before, &more));
}

#[test]
fn what_differs_is_named_as_deep_as_both_have_maps() {
    covers!(C: "JOB-133");
    let before = map(&[
        ("same", ONE),
        ("gone", ONE),
        ("m", inner(&[("x", ONE), ("y", ONE), ("n", inner(&[]))])),
        ("was", inner(&[("x", ONE)])),
    ]);
    let after = map(&[
        ("same", ONE),
        ("new", inner(&[("x", ONE)])),
        (
            "m",
            inner(&[("x", TWO), ("y", ONE), ("n", inner(&[("z", ONE)]))]),
        ),
        ("was", ONE),
    ]);
    let differs = differing(&before, &after).unwrap();
    assert_eq!(differs, mask(&["gone", "m.n.z", "m.x", "new", "was"]));
    let (restored, _) = restored(&before, &after, &differs);
    assert_eq!(restored, before);
    assert_eq!(differing(&before, &before), Some(Vec::new()));

    // Too many to be listed: none is named, rather than the field that holds others too.
    let deep = |value: &Value| {
        let long = "n".repeat(1_000);
        let fields = (0..300).map(|n| (format!("{long}{n}"), value.clone()));
        let mut held = Map::new();
        for (name, value) in fields {
            held.insert(name, value);
        }
        map(&[("m", Value::Map(held)), ("same", ONE)])
    };
    assert_eq!(differing(&deep(&ONE), &deep(&TWO)), None);
}
