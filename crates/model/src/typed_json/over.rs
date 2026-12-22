//! Typed JSON read over the value it replaces (UX-206).

use std::collections::{HashMap, VecDeque};

use crate::firestore::{DatabaseName, MAX_VALUE_DEPTH, Map, Value};
use crate::json::{self, Style};

use super::decode::{DecodeError, DecodeRule, Decoded, Step, decode_at, fail, member};
use super::plain::plain;

/// Decodes Typed JSON that is to replace `before`, keeping every part that did not change: where
/// the JSON is the plain JSON of the value it stands for ([`plain`], what a copy writes), that
/// value stays as it is, with its type, at any depth (UX-206). Every other part is read as
/// [`decode`](super::decode) reads it. So a plain copy with one field edited changes that field
/// alone, though plain JSON does not say which strings were timestamps.
///
/// A map's fields are paired by name. An array's items are paired first where they are the same
/// at its start and its end, then with the first unused item of the same JSON, so that removing,
/// adding or moving items leaves the others alone; the items left over are paired in their order.
///
/// # Errors
///
/// [`DecodeError`]: the rule and where.
pub fn decode_over(
    json: &json::Value,
    before: &Value,
    this: &DatabaseName,
) -> Result<Value, DecodeError> {
    over(json, before, &plain(before, this), this, 0)
}

/// Reads `json` over `before`, whose plain JSON is `was`, inside `outer` levels.
fn over(
    json: &json::Value,
    before: &Value,
    was: &json::Value,
    this: &DatabaseName,
    outer: usize,
) -> Decoded<Value> {
    if json == was {
        return Ok(before.clone());
    }
    let depth = outer.saturating_add(1);
    match (before, was, json) {
        (Value::Map(fields), json::Value::Object(was), json::Value::Object(members)) => {
            match members.as_slice() {
                [(name, json::Value::Object(inner))] if name == "$map" => {
                    over_map(inner, fields, was, this, depth)
                        .map_err(|error| error.within(member(name)))
                }
                _ if members.iter().any(|(name, _)| name.starts_with('$')) => {
                    decode_at(json, this, outer)
                }
                _ => over_map(members, fields, was, this, depth),
            }
        }
        (Value::Array(before), json::Value::Array(was), json::Value::Array(items)) => {
            over_array(items, before, was, this, depth)
        }
        _ => decode_at(json, this, outer),
    }
}

fn over_map(
    members: &[(String, json::Value)],
    fields: &Map,
    was: &[(String, json::Value)],
    this: &DatabaseName,
    depth: usize,
) -> Decoded<Value> {
    if depth > MAX_VALUE_DEPTH {
        return fail(DecodeRule::TooDeep);
    }
    // The plain JSON of a map holds its fields in the map's order.
    let known: HashMap<&str, (&Value, &json::Value)> = fields
        .iter()
        .zip(was)
        .map(|((name, value), (_, was))| (name.as_str(), (value, was)))
        .collect();
    let mut map = Map::new();
    for (name, json) in members {
        let read = match known.get(name.as_str()) {
            Some((before, was)) => over(json, before, was, this, depth),
            None => decode_at(json, this, depth),
        };
        map.insert(
            name.clone(),
            read.map_err(|error| error.within(member(name)))?,
        );
    }
    Ok(Value::Map(map))
}

fn over_array(
    items: &[json::Value],
    before: &[Value],
    was: &[json::Value],
    this: &DatabaseName,
    depth: usize,
) -> Decoded<Value> {
    if depth > MAX_VALUE_DEPTH {
        return fail(DecodeRule::TooDeep);
    }
    let mut array = Vec::with_capacity(items.len());
    for (index, (json, pair)) in items.iter().zip(pairs(items, was)).enumerate() {
        let read = match pair.and_then(|at| before.get(at).zip(was.get(at))) {
            Some((before, was)) => over(json, before, was, this, depth),
            None => decode_at(json, this, depth),
        };
        array.push(read.map_err(|error| error.within(Step::Index(index)))?);
    }
    Ok(Value::Array(array))
}

/// For each of `items`, the index of the item of `was` it stands for.
fn pairs(items: &[json::Value], was: &[json::Value]) -> Vec<Option<usize>> {
    let start = items.iter().zip(was).take_while(|(a, b)| a == b).count();
    let end = items
        .iter()
        .skip(start)
        .rev()
        .zip(was.iter().skip(start).rev())
        .take_while(|(a, b)| a == b)
        .count();
    let items_end = items.len().saturating_sub(end);
    let was_end = was.len().saturating_sub(end);
    let mut pairs: Vec<Option<usize>> = (0..items.len())
        .map(|index| {
            if index < start {
                Some(index)
            } else {
                index
                    .checked_sub(items_end)
                    .map(|after| was_end.saturating_add(after))
            }
        })
        .collect();
    let mut same: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (index, json) in was.iter().enumerate().take(was_end).skip(start) {
        same.entry(json::write(json, Style::Compact))
            .or_default()
            .push_back(index);
    }
    for (json, pair) in items.iter().zip(&mut pairs) {
        if pair.is_none() {
            *pair = same
                .get_mut(&json::write(json, Style::Compact))
                .and_then(VecDeque::pop_front);
        }
    }
    let mut left: Vec<usize> = same.into_values().flatten().collect();
    left.sort_unstable();
    let mut left = left.into_iter();
    for pair in &mut pairs {
        if pair.is_none() {
            *pair = left.next();
        }
    }
    pairs
}
