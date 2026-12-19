//! A minimal HTTP/1.1 client for the harness's own calls to the emulators: the hub's list of
//! running emulators and the reset endpoints.
//!
//! The test kit may not depend on the app's HTTP adapter (`firecraft-platform-native` is an
//! adapter, and only apps and tests depend on adapters, ARC-010), and these calls go only to
//! `127.0.0.1` on ports the harness chose, so a blocking request over a standard-library socket is
//! enough. It sends `Connection: close`, but not every emulator closes the connection after its
//! answer (the Firestore emulator keeps it open), so it reads until the body is complete by its
//! `Content-Length` or its last chunk, or until the server closes the connection.

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// How long one harness request may take to connect, and to wait between reads.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The largest response the harness reads: far above the hub's list or a reset's answer.
const MAX_RESPONSE: usize = 4 * 1024 * 1024;

/// A response: the status code and the body, de-chunked.
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Sends one request to `127.0.0.1:port`.
pub fn request(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<Response> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    #[expect(
        clippy::disallowed_methods,
        reason = "the harness talks to emulators it started, on 127.0.0.1 only; the test kit may \
                  not use the HttpClient adapter (ARC-010) and never reaches a release build"
    )]
    let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
         Content-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    let mut raw = Vec::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        raw.extend_from_slice(buffer.get(..read).unwrap_or_default());
        if raw.len() > MAX_RESPONSE {
            return Err(invalid("the emulator's answer is too large"));
        }
        if let Some(Message {
            status,
            body: Body::Complete(body),
        }) = parse(&raw)
        {
            return Ok(Response { status, body });
        }
    }
    match parse(&raw) {
        Some(Message {
            status,
            body: Body::Complete(body) | Body::UntilClose(body),
        }) => Ok(Response { status, body }),
        _ => Err(invalid(
            "the emulator's answer is not a complete HTTP/1.1 response",
        )),
    }
}

fn invalid(message: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message.to_owned())
}

/// A response read so far.
#[derive(Debug, PartialEq, Eq)]
struct Message {
    status: u16,
    body: Body,
}

#[derive(Debug, PartialEq, Eq)]
enum Body {
    /// The whole body, by its length or its last chunk.
    Complete(Vec<u8>),
    /// A body without a length: complete when the server closes the connection.
    UntilClose(Vec<u8>),
}

/// Parses what was read so far. `None` while the head, or a body with a length or chunks, is
/// still incomplete.
fn parse(raw: &[u8]) -> Option<Message> {
    let split = raw.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = std::str::from_utf8(raw.get(..split)?).ok()?;
    let rest = raw.get(split.checked_add(4)?..)?;
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let mut chunked = false;
    let mut length: Option<usize> = None;
    for (name, value) in lines.filter_map(|line| line.split_once(':')) {
        let name = name.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.to_ascii_lowercase().contains("chunked");
        } else if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().ok();
        }
    }
    let body = if chunked {
        Body::Complete(dechunk(rest)?)
    } else if let Some(length) = length {
        Body::Complete(rest.get(..length)?.to_vec())
    } else {
        Body::UntilClose(rest.to_vec())
    };
    Some(Message { status, body })
}

/// Decodes a chunked body (RFC 9112 section 7.1). Trailers are ignored.
fn dechunk(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let line_end = rest.windows(2).position(|window| window == b"\r\n")?;
        let size_line = std::str::from_utf8(rest.get(..line_end)?).ok()?;
        let size_text = size_line.split(';').next()?.trim();
        let size = usize::from_str_radix(size_text, 16).ok()?;
        let start = line_end.checked_add(2)?;
        if size == 0 {
            return Some(body);
        }
        let end = start.checked_add(size)?;
        body.extend_from_slice(rest.get(start..end)?);
        rest = rest.get(end.checked_add(2)?..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::{Body, Message, parse};

    #[test]
    fn reads_bodies_by_length_by_chunks_and_until_close() {
        crate::covers!("QA-050");
        let message = |status, body| Some(Message { status, body });
        assert_eq!(
            parse(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOk"),
            message(200, Body::Complete(b"Ok".to_vec()))
        );
        // Not all of the body has arrived yet.
        assert_eq!(
            parse(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nOk"),
            None
        );
        assert_eq!(
            parse(
                b"HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n4;x=y\r\nabcd\r\n2\r\nef\r\n0\r\n\r\n"
            ),
            message(404, Body::Complete(b"abcdef".to_vec()))
        );
        assert_eq!(
            parse(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nab"),
            None
        );
        assert_eq!(
            parse(b"HTTP/1.1 200 OK\r\n\r\nsome"),
            message(200, Body::UntilClose(b"some".to_vec()))
        );
        assert_eq!(parse(b"not http"), None);
    }
}
