//! Reading the `Date` header of an answer (RFC 9110 section 5.6.7), which tells whether the
//! device clock is the cause of a refused assertion (CON-015, KC-270), with the reader every
//! crate shares ([`firecraft_model::http_date`]).

use firecraft_model::UtcTime;

/// The instant `value` names, if it is an HTTP date; `now` decides the century of a two-digit
/// year ([`firecraft_model::http_date::parse`]).
pub(crate) fn parse(value: &str, now: UtcTime) -> Option<UtcTime> {
    let seconds = firecraft_model::http_date::parse(value, now)?;
    Some(UtcTime::from_millis_since_epoch(seconds.checked_mul(1000)?))
}
