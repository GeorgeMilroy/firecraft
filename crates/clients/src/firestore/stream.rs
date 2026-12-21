//! A streamed answer over REST: one JSON array of messages (KC-033, KC-494), read one message at
//! a time, so that each is parsed and converted while the tree of the others is never built.

use firecraft_model::json::{self, Limits, Location, ReadError};

/// The messages of `body`, a JSON array, each handed to `each` with its index as soon as it is
/// read. Reading stops at the first error `each` returns.
///
/// # Errors
///
/// [`StreamError::Read`] when the text is not an array of JSON values within `limits` (the place
/// is the message's, from its own start), and [`StreamError::Each`] with what `each` returned.
pub(crate) fn for_each_message<E>(
    body: &[u8],
    limits: Limits,
    mut each: impl FnMut(usize, json::Value) -> Result<(), E>,
) -> Result<(), StreamError<E>> {
    if body.len() > limits.max_bytes {
        return Err(StreamError::Read(None, ReadError::TooLarge));
    }
    let mut at = skip_space(body, 0);
    if body.get(at) != Some(&b'[') {
        return Err(StreamError::Read(None, not_json(body, at)));
    }
    at = skip_space(body, at.saturating_add(1));
    if body.get(at) == Some(&b']') {
        return end(body, at.saturating_add(1));
    }
    let mut index = 0_usize;
    loop {
        let start = at;
        let stop = element_end(body, start)
            .ok_or_else(|| StreamError::Read(None, not_json(body, start)))?;
        let text = body.get(start..stop).unwrap_or_default();
        let message =
            json::read(text, limits).map_err(|read| StreamError::Read(Some(index), read))?;
        each(index, message).map_err(StreamError::Each)?;
        index = index.saturating_add(1);
        at = skip_space(body, stop);
        match body.get(at) {
            Some(b',') => at = skip_space(body, at.saturating_add(1)),
            Some(b']') => return end(body, at.saturating_add(1)),
            _ => return Err(StreamError::Read(None, not_json(body, at))),
        }
    }
}

/// Why a streamed answer could not be read.
#[derive(Debug)]
pub(crate) enum StreamError<E> {
    /// The text: the message's index when the error is inside one.
    Read(Option<usize>, ReadError),
    /// What the caller's function returned.
    Each(E),
}

fn end<E>(body: &[u8], at: usize) -> Result<(), StreamError<E>> {
    let at = skip_space(body, at);
    if at < body.len() {
        Err(StreamError::Read(None, not_json(body, at)))
    } else {
        Ok(())
    }
}

/// The refusal of the text at byte `at`, placed as the JSON reader places one.
fn not_json(body: &[u8], at: usize) -> ReadError {
    let before = body.get(..at).unwrap_or(body);
    let mut location = Location { line: 1, column: 1 };
    for byte in before {
        if *byte == b'\n' {
            location.line = location.line.saturating_add(1);
            location.column = 1;
        } else if *byte & 0xc0 != 0x80 {
            location.column = location.column.saturating_add(1);
        }
    }
    ReadError::NotJson(location)
}

fn skip_space(body: &[u8], mut at: usize) -> usize {
    while body
        .get(at)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
    {
        at = at.saturating_add(1);
    }
    at
}

/// Where the JSON value starting at `start` ends: after its closing bracket or quote, or before
/// the `,`, `]` or space that follows a bare token. Only brackets and strings are followed here;
/// the value's own reader checks everything else.
fn element_end(body: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut at = start;
    while let Some(&byte) = body.get(at) {
        let next = at.saturating_add(1);
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
                if depth == 0 {
                    return Some(next);
                }
            }
        } else {
            match byte {
                b'"' => in_string = true,
                b'{' | b'[' => depth = depth.saturating_add(1),
                b'}' | b']' if depth == 0 => return (at > start).then_some(at),
                b'}' | b']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(next);
                    }
                }
                b',' | b' ' | b'\t' | b'\n' | b'\r' if depth == 0 => {
                    return (at > start).then_some(at);
                }
                _ => {}
            }
        }
        at = next;
    }
    (depth == 0 && !in_string && at > start).then_some(at)
}
