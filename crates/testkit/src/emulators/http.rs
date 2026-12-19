//! A minimal HTTP/1.1 client for the harness's own calls to the emulators: the hub's list of
//! running emulators and the reset endpoints.
//!
//! The test kit may not depend on the app's HTTP adapter (`firecraft-platform-native` is an
//! adapter, and only apps and tests depend on adapters, ARC-010), and these calls go only to
//! `127.0.0.1` on ports the harness chose, so a blocking request over a standard-library socket is
//! enough. It sends `Connection: close`, but not every emulator closes the connection after its
//! answer (the Firestore emulator keeps it open), so it reads until the body is complete by its
//! `Content-Length` or its last chunk, or until the server closes the connection.
//!
//! A whole request, from connecting to the last byte, has one deadline, so a slow or stuck
//! emulator cannot hold the harness past it. Interim `1xx` answers are skipped. What has been read
//! is parsed once, as it arrives.

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// How long one harness request may take altogether.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The largest response the harness reads: far above the hub's list or a reset's answer.
const MAX_RESPONSE: usize = 4 * 1024 * 1024;

/// A response: the status code and the body, de-chunked.
#[derive(Debug, PartialEq, Eq)]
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
    let deadline = Deadline::new(TIMEOUT);
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    #[expect(
        clippy::disallowed_methods,
        reason = "the harness talks to emulators it started, on 127.0.0.1 only; the test kit may \
                  not use the HttpClient adapter (ARC-010) and never reaches a release build"
    )]
    let mut stream = TcpStream::connect_timeout(&address, deadline.left()?)?;
    stream.set_write_timeout(Some(deadline.left()?))?;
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
    let mut parser = Parser::default();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        stream.set_read_timeout(Some(deadline.left()?))?;
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            return parser.finish();
        }
        if let Some(response) = parser.push(buffer.get(..read).unwrap_or_default())? {
            return Ok(response);
        }
    }
}

/// The end of a request's time.
struct Deadline(Instant, Duration);

impl Deadline {
    fn new(limit: Duration) -> Self {
        Self(Instant::now(), limit)
    }

    /// The time left, never zero (a zero timeout means "none" to the socket); an error once the
    /// deadline has passed.
    fn left(&self) -> std::io::Result<Duration> {
        let left = self.1.saturating_sub(self.0.elapsed());
        if left.is_zero() {
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("the emulator did not answer within {} s", self.1.as_secs()),
            ))
        } else {
            Ok(left)
        }
    }
}

fn invalid(message: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message.to_owned())
}

/// How the body's end is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Framing {
    Length(usize),
    Chunked,
    UntilClose,
}

/// A response being read. Each byte is looked at a bounded number of times: the head is searched
/// from where the last search stopped, and chunks are decoded as they complete.
#[derive(Debug, Default)]
struct Parser {
    raw: Vec<u8>,
    /// Where the search for the end of the head resumes.
    searched: usize,
    /// The status and framing, once the head is complete, and where the body starts in `raw`.
    head: Option<(u16, Framing, usize)>,
    /// Chunked bodies: where the next chunk starts in `raw`, and the body decoded so far.
    next_chunk: usize,
    body: Vec<u8>,
}

impl Parser {
    /// Adds `bytes`; returns the response once it is complete.
    fn push(&mut self, bytes: &[u8]) -> std::io::Result<Option<Response>> {
        self.raw.extend_from_slice(bytes);
        if self.raw.len() > MAX_RESPONSE {
            return Err(invalid("the emulator's answer is too large"));
        }
        loop {
            if self.head.is_none() && !self.read_head()? {
                return Ok(None);
            }
            let Some((status, framing, start)) = self.head else {
                return Ok(None);
            };
            if (100..200).contains(&status) {
                if status == 101 {
                    return Err(invalid("the emulator switched protocols"));
                }
                // An interim answer: the real one follows.
                self.raw.drain(..start);
                self.searched = 0;
                self.head = None;
                continue;
            }
            return Ok(match framing {
                Framing::Length(length) => {
                    let end = start.checked_add(length).ok_or_else(|| invalid("length"))?;
                    self.raw.get(start..end).map(|body| Response {
                        status,
                        body: body.to_vec(),
                    })
                }
                Framing::Chunked => self.read_chunks(status)?,
                Framing::UntilClose => None,
            });
        }
    }

    /// The server closed the connection: a body without a length ends here; anything else
    /// incomplete is an error.
    fn finish(self) -> std::io::Result<Response> {
        match self.head {
            Some((status, Framing::UntilClose, start)) if status >= 200 => Ok(Response {
                status,
                body: self.raw.get(start..).unwrap_or_default().to_vec(),
            }),
            _ => Err(invalid(
                "the emulator's answer is not a complete HTTP/1.1 response",
            )),
        }
    }

    /// Looks for the end of the head; parses it when found.
    fn read_head(&mut self) -> std::io::Result<bool> {
        let from = self.searched.saturating_sub(3);
        let Some(offset) = self
            .raw
            .get(from..)
            .and_then(|rest| rest.windows(4).position(|window| window == b"\r\n\r\n"))
        else {
            self.searched = self.raw.len();
            return Ok(false);
        };
        let split = from.checked_add(offset).ok_or_else(|| invalid("head"))?;
        let head = self
            .raw
            .get(..split)
            .and_then(|head| std::str::from_utf8(head).ok())
            .ok_or_else(|| invalid("the emulator's answer has an unreadable head"))?;
        let mut lines = head.split("\r\n");
        let status: u16 = lines
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .ok_or_else(|| invalid("the emulator's answer has no status"))?;
        let mut framing = Framing::UntilClose;
        for (name, value) in lines.filter_map(|line| line.split_once(':')) {
            let name = name.trim();
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                framing = Framing::Chunked;
            } else if name.eq_ignore_ascii_case("content-length") && framing != Framing::Chunked {
                framing = Framing::Length(
                    value
                        .trim()
                        .parse()
                        .map_err(|_| invalid("the emulator's answer has a bad length"))?,
                );
            }
        }
        let start = split.checked_add(4).ok_or_else(|| invalid("head"))?;
        self.head = Some((status, framing, start));
        self.next_chunk = start;
        self.body.clear();
        Ok(true)
    }

    /// Decodes the chunks that are complete (RFC 9112 section 7.1); returns the response after
    /// the last one. Trailers are ignored.
    fn read_chunks(&mut self, status: u16) -> std::io::Result<Option<Response>> {
        loop {
            let rest = self.raw.get(self.next_chunk..).unwrap_or_default();
            let Some(line_end) = rest.windows(2).position(|window| window == b"\r\n") else {
                return Ok(None);
            };
            let size = rest
                .get(..line_end)
                .and_then(|line| std::str::from_utf8(line).ok())
                .and_then(|line| line.split(';').next())
                .and_then(|size| usize::from_str_radix(size.trim(), 16).ok())
                .ok_or_else(|| invalid("the emulator's answer has a bad chunk size"))?;
            let data = line_end.checked_add(2).ok_or_else(|| invalid("chunk"))?;
            if size == 0 {
                return Ok(Some(Response {
                    status,
                    body: std::mem::take(&mut self.body),
                }));
            }
            let end = data.checked_add(size).ok_or_else(|| invalid("chunk"))?;
            let next = end.checked_add(2).ok_or_else(|| invalid("chunk"))?;
            let (Some(chunk), Some(terminator)) = (rest.get(data..end), rest.get(end..next)) else {
                return Ok(None);
            };
            if terminator != b"\r\n" {
                return Err(invalid("the emulator's answer has a bad chunk end"));
            }
            self.body.extend_from_slice(chunk);
            self.next_chunk = self
                .next_chunk
                .checked_add(next)
                .ok_or_else(|| invalid("chunk"))?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Parser, Response};

    /// Feeds `raw` one byte at a time, as the slowest server would send it.
    fn bytewise(raw: &[u8]) -> std::io::Result<Option<Response>> {
        let mut parser = Parser::default();
        for byte in raw {
            if let Some(response) = parser.push(&[*byte])? {
                return Ok(Some(response));
            }
        }
        Ok(None)
    }

    fn once(raw: &[u8]) -> std::io::Result<Option<Response>> {
        Parser::default().push(raw)
    }

    fn response(status: u16, body: &[u8]) -> Option<Response> {
        Some(Response {
            status,
            body: body.to_vec(),
        })
    }

    #[test]
    fn reads_bodies_by_length_by_chunks_and_until_close() {
        crate::covers!("QA-050");
        for read in [once, bytewise] {
            assert_eq!(
                read(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOk").unwrap(),
                response(200, b"Ok")
            );
            // Not all of the body has arrived yet.
            assert_eq!(
                read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nOk").unwrap(),
                None
            );
            assert_eq!(
                read(
                    b"HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n4;x=y\r\nabcd\r\n2\r\nef\r\n0\r\n\r\n"
                )
                .unwrap(),
                response(404, b"abcdef")
            );
            assert_eq!(
                read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nab").unwrap(),
                None
            );
            // Interim answers are skipped.
            assert_eq!(
                read(
                    b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\nHTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n"
                )
                .unwrap(),
                response(204, b"")
            );
        }
        let mut parser = Parser::default();
        assert_eq!(parser.push(b"HTTP/1.1 200 OK\r\n\r\nsome").unwrap(), None);
        assert_eq!(
            parser.finish().unwrap(),
            Response {
                status: 200,
                body: b"some".to_vec()
            }
        );
        assert!(Parser::default().finish().is_err());
        let mut parser = Parser::default();
        assert_eq!(parser.push(b"not http").unwrap(), None);
        assert!(parser.finish().is_err());
    }

    #[test]
    fn malformed_answers_are_errors() {
        crate::covers!("QA-050");
        // A chunk not followed by CRLF.
        assert!(
            once(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabXY0\r\n\r\n")
                .is_err()
        );
        assert!(once(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n").is_err());
        assert!(once(b"HTTP/1.1 200 OK\r\nContent-Length: x\r\n\r\n").is_err());
        assert!(once(b"HTTP/1.1 101 Switching Protocols\r\n\r\n").is_err());
        assert!(once(b"HTTP/1.1 OK\r\n\r\n").is_err());
    }
}
