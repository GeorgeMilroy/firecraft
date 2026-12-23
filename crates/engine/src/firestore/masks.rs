//! What an update mask names (FS-084, FS-087): the values at its field paths, a document with
//! them changed, and the mask that puts them back (JOB-133). Pure functions on the model's types.

use firecraft_model::firestore::{FieldPath, Map, Value, WRITE_INVALID};
use firecraft_model::{Category, Error, StaticText, text};

/// The refusal of a write whose parameters break `rule` (FS-093).
pub(crate) fn invalid(rule: StaticText) -> Error {
    Error::new(Category::InvalidInput, WRITE_INVALID).with_fact(text!("rule"), rule)
}

/// The mask written as `texts`, each a field path with the quoting of KC-480: never empty, since an
/// empty mask would overwrite the document, and no path at or below another.
///
/// # Errors
///
/// [`WRITE_INVALID`] with `rule` and the `position` of the path, from 1; never its text.
pub(crate) fn read_mask(texts: &[String]) -> Result<Vec<FieldPath>, Error> {
    if texts.is_empty() {
        return Err(invalid(text!("mask_empty")));
    }
    let mut mask = Vec::with_capacity(texts.len());
    for (index, text) in texts.iter().enumerate() {
        let path = FieldPath::parse(text).map_err(|error| {
            invalid(error.rule.name()).with_fact(text!("position"), index.saturating_add(1))
        })?;
        mask.push(path);
    }
    if overlaps(&mask) {
        return Err(invalid(text!("mask_overlaps")));
    }
    Ok(mask)
}

/// Whether two paths of `mask` are the same or one is above the other.
pub(crate) fn overlaps(mask: &[FieldPath]) -> bool {
    let mut sorted: Vec<&[String]> = mask.iter().map(FieldPath::segments).collect();
    sorted.sort_unstable();
    // A path sorts directly before the first of those below it.
    sorted
        .windows(2)
        .any(|pair| matches!(pair, [above, below] if below.starts_with(above)))
}

fn at<'a>(fields: &'a Map, segments: &[String]) -> Option<&'a Value> {
    let (first, rest) = segments.split_first()?;
    let value = fields.get(first)?;
    if rest.is_empty() {
        return Some(value);
    }
    match value {
        Value::Map(inner) => at(inner, rest),
        _ => None,
    }
}

/// The value at `path`.
pub(crate) fn value_at<'a>(fields: &'a Map, path: &FieldPath) -> Option<&'a Value> {
    at(fields, path.segments())
}

/// Sets the value at `segments`, making the maps above it, or removes it.
fn put(fields: &mut Map, segments: &[String], value: Option<Value>) {
    let Some((first, rest)) = segments.split_first() else {
        return;
    };
    if rest.is_empty() {
        match value {
            Some(value) => _ = fields.insert(first.clone(), value),
            None => _ = fields.remove(first),
        }
        return;
    }
    if let Some(Value::Map(inner)) = fields.get_mut(first) {
        put(inner, rest, value);
    } else if value.is_some() {
        let mut inner = Map::new();
        put(&mut inner, rest, value);
        fields.insert(first.clone(), Value::Map(inner));
    }
}

/// Sets the value at `path`, making the maps above it, or removes it.
pub(crate) fn set(fields: &mut Map, path: &FieldPath, value: Option<Value>) {
    put(fields, path.segments(), value);
}

/// The values at the paths of `mask`, nested as the paths are, one absent from `fields` absent:
/// the body of a masked update, and what its hash is taken of (JOB-120).
pub(crate) fn project(fields: &Map, mask: &[FieldPath]) -> Map {
    let mut projected = Map::new();
    for path in mask {
        if let Some(value) = value_at(fields, path) {
            set(&mut projected, path, Some(value.clone()));
        }
    }
    projected
}

/// Whether every value above a path of `mask` in `fields` is a map or absent. A value above that is
/// something else would be replaced as a whole, which the mask does not say.
pub(crate) fn fits(fields: &Map, mask: &[FieldPath]) -> bool {
    mask.iter().all(|path| {
        let segments = path.segments();
        (1..segments.len()).all(|end| {
            segments
                .get(..end)
                .and_then(|above| at(fields, above))
                .is_none_or(|value| matches!(value, Value::Map(_)))
        })
    })
}

/// Whether `body` holds a value that no path of `mask` names: the service would drop it unsaid.
pub(crate) fn exceeds(body: &Map, mask: &[FieldPath]) -> bool {
    let mut rest = body.clone();
    for path in mask {
        remove_emptied(&mut rest, path.segments());
    }
    !rest.is_empty()
}

/// Removes the value at `segments` and every map above it that this leaves empty. Returns the path
/// of the uppermost value removed.
fn remove_emptied(fields: &mut Map, segments: &[String]) -> Vec<String> {
    put(fields, segments, None);
    let mut removed = segments.len();
    while let Some(above) = removed.checked_sub(1).filter(|above| *above > 0) {
        let Some(parent) = segments.get(..above) else {
            break;
        };
        if !matches!(at(fields, parent), Some(Value::Map(map)) if map.is_empty()) {
            break;
        }
        put(fields, parent, None);
        removed = above;
    }
    segments.get(..removed).unwrap_or(segments).to_vec()
}

/// The document `now` with the values that `before` had at the paths of `mask` put back, and the
/// mask of that change (JOB-133). A field that was added inside a map the change made goes with
/// that map, unless something else is in it by now.
pub(crate) fn restored(before: &Map, now: &Map, mask: &[FieldPath]) -> (Map, Vec<FieldPath>) {
    let mut after = now.clone();
    let mut changed: Vec<Vec<String>> = Vec::new();
    let (kept, added): (Vec<_>, Vec<_>) = mask
        .iter()
        .partition(|path| value_at(before, path).is_some());
    for path in kept {
        set(&mut after, path, value_at(before, path).cloned());
        changed.push(path.segments().to_vec());
    }
    for path in &added {
        set(&mut after, path, None);
    }
    for path in added {
        let segments = path.segments();
        // Only what `before` did not have may go with the field.
        let there = (1..segments.len())
            .take_while(|end| {
                segments
                    .get(..*end)
                    .is_some_and(|above| at(before, above).is_some())
            })
            .count();
        let mut end = segments.len();
        while let Some(above) = end.checked_sub(1).filter(|above| *above > there) {
            let Some(parent) = segments.get(..above) else {
                break;
            };
            match at(&after, parent) {
                Some(Value::Map(map)) if map.is_empty() => put(&mut after, parent, None),
                None => {}
                Some(_) => break,
            }
            end = above;
        }
        changed.push(segments.get(..end).unwrap_or(segments).to_vec());
    }
    changed.sort_unstable();
    let mut mask: Vec<Vec<String>> = Vec::new();
    for path in changed {
        if !mask.last().is_some_and(|above| path.starts_with(above)) {
            mask.push(path);
        }
    }
    (after, mask.into_iter().filter_map(FieldPath::new).collect())
}

/// The paths of `mask` whose value differs between `before` and `after`: an edit names the changed
/// paths only (FS-087).
pub(crate) fn changed(before: &Map, after: &Map, mask: Vec<FieldPath>) -> Vec<FieldPath> {
    mask.into_iter()
        .filter(|path| value_at(before, path) != value_at(after, path))
        .collect()
}

/// The most bytes of field paths that [`differing`] names one by one.
const MAX_PATH_BYTES: usize = 256 * 1024;

/// The fields that differ between `before` and `after`, each as deep as both have maps: what a
/// change of the whole document really changed (JOB-133). Where these would take more than
/// [`MAX_PATH_BYTES`], or hold a name that no path can, it is the top-level fields that differ.
pub(crate) fn differing(before: &Map, after: &Map) -> Vec<FieldPath> {
    let mut found = Vec::new();
    let mut room = MAX_PATH_BYTES;
    match differ_below(None, before, after, &mut room, &mut found) {
        Some(()) => found,
        None => differing_names(before, after),
    }
}

fn differ_below(
    above: Option<&FieldPath>,
    before: &Map,
    after: &Map,
    room: &mut usize,
    found: &mut Vec<FieldPath>,
) -> Option<()> {
    let mut names: Vec<&String> = before.names().chain(after.names()).collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        let (was, is) = (before.get(name), after.get(name));
        if was == is {
            continue;
        }
        let path = match above {
            Some(above) => above.child(name)?,
            None => FieldPath::of(name)?,
        };
        *room = room.checked_sub(path.formatted_len())?;
        if let (Some(Value::Map(was)), Some(Value::Map(is))) = (was, is) {
            differ_below(Some(&path), was, is, room, found)?;
        } else {
            found.push(path);
        }
    }
    Some(())
}

/// The top-level fields that differ between `before` and `after`.
fn differing_names(before: &Map, after: &Map) -> Vec<FieldPath> {
    let mut names: Vec<&String> = before.names().chain(after.names()).collect();
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .filter(|name| before.get(name) != after.get(name))
        .filter_map(|name| FieldPath::of(name))
        .collect()
}

/// Whether going from `before` to `after` takes away a field: one of a map, at any depth outside
/// arrays, or a whole map with what it holds.
pub(crate) fn removes_field(before: &Map, after: &Map) -> bool {
    before
        .iter()
        .any(|(name, was)| match (was, after.get(name)) {
            (_, None) => true,
            (Value::Map(was), Some(Value::Map(is))) => removes_field(was, is),
            (Value::Map(was), Some(_)) => !was.is_empty(),
            _ => false,
        })
}

/// Every value FireCraft does not edit in `value`, at any depth, each whole (FS-094).
fn read_only_in<'a>(value: &'a Value, found: &mut Vec<&'a Value>) {
    if value.is_read_only() {
        found.push(value);
        return;
    }
    match value {
        Value::Map(map) => map.iter().for_each(|(_, inner)| read_only_in(inner, found)),
        Value::Array(items) => items.iter().for_each(|inner| read_only_in(inner, found)),
        _ => {}
    }
}

/// Whether an edit from `before` to `after` leaves every value FireCraft does not edit as it is, or
/// removes it with its field (FS-094): none is added, changed, renamed or replaced.
pub(crate) fn keeps_read_only(before: &Map, after: &Map) -> bool {
    after
        .iter()
        .all(|(name, is)| keeps_read_only_value(before.get(name), is))
}

fn keeps_read_only_value(before: Option<&Value>, after: &Value) -> bool {
    let Some(before) = before else {
        return !after.holds_read_only();
    };
    if before.is_read_only() || after.is_read_only() {
        return before == after;
    }
    match (before, after) {
        (Value::Map(before), Value::Map(after)) => keeps_read_only(before, after),
        // An array is sent whole: its items may move and go, and none of these may appear.
        (Value::Array(_), Value::Array(_)) => {
            let (mut had, mut has) = (Vec::new(), Vec::new());
            read_only_in(before, &mut had);
            read_only_in(after, &mut has);
            has.into_iter().all(|value| {
                had.iter()
                    .position(|one| *one == value)
                    .map(|index| had.swap_remove(index))
                    .is_some()
            })
        }
        _ => !before.holds_read_only() && !after.holds_read_only(),
    }
}

#[cfg(test)]
mod tests;
