//! The response headers the browser hands over, turned into the port's [`Header`]s. Plain data,
//! so that it compiles and is tested on every target.
//!
//! `fetch` gives each header value as a JavaScript string that holds one byte per character
//! (WebIDL `ByteString`): a byte above ASCII arrives as the character with that code. Each
//! character is turned back into its byte, so that a value reaches the caller with the bytes
//! the server sent, as the desktop adapter gives them; re-encoding it as UTF-8 would change them.
//!
//! A header the port refuses (a name that is not a token, a value with a control character other
//! than a tab, or a character above U+00FF, which a `ByteString` cannot hold) is dropped and
//! counted, and the rest of the response is kept: one odd header of a proxy must not make a
//! good answer fail. The caller logs how many were dropped, never a name or a value (SEC-040).

use firecraft_ports::Header;

/// The headers kept, and how many were dropped.
#[derive(Debug, Default)]
pub struct ResponseHeaders {
    pub headers: Vec<Header>,
    pub dropped: usize,
}

/// The bytes of a `ByteString` value, or `None` if a character is above U+00FF.
fn byte_string(value: &str) -> Option<Vec<u8>> {
    value
        .chars()
        .map(|c| u8::try_from(u32::from(c)).ok())
        .collect()
}

/// Reads the name and value pairs of a response's headers: see the module documentation.
pub fn response_headers(pairs: impl IntoIterator<Item = (String, String)>) -> ResponseHeaders {
    let mut read = ResponseHeaders::default();
    for (name, value) in pairs {
        match byte_string(&value).and_then(|bytes| Header::new(&name, bytes).ok()) {
            Some(header) => read.headers.push(header),
            None => read.dropped = read.dropped.saturating_add(1),
        }
    }
    read
}

#[cfg(test)]
mod tests {
    use super::response_headers;
    use firecraft_testkit::covers;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_header_the_port_refuses_is_dropped_and_the_response_kept() {
        covers!("ARC-004", "SEC-020");
        let read = response_headers(pairs(&[
            ("Content-Type", "application/json"),
            ("x-odd", "a\u{1}b"),
            ("x-delete", "a\u{7f}"),
            ("bad name", "x"),
            ("x-wide", "\u{20ac}"),
            ("etag", "\"1\""),
        ]));
        let kept: Vec<(&str, &[u8])> = read
            .headers
            .iter()
            .map(|header| (header.name(), header.value()))
            .collect();
        assert_eq!(
            kept,
            [
                ("content-type", b"application/json".as_slice()),
                ("etag", b"\"1\"".as_slice())
            ]
        );
        assert_eq!(read.dropped, 4);
    }

    #[test]
    fn a_value_keeps_the_bytes_the_server_sent() {
        covers!("ARC-004", "SEC-020");
        // `fetch` hands over the byte 0xE9 as the character U+00E9; UTF-8 would make it two bytes.
        let read = response_headers(pairs(&[("x-name", "caf\u{e9}\tx")]));
        assert_eq!(read.dropped, 0);
        assert_eq!(read.headers[0].value(), b"caf\xe9\tx");
    }
}
