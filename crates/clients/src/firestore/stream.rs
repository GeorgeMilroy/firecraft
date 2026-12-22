//! A streamed answer over REST: one JSON array of messages (KC-033, KC-494), read one message at
//! a time, so that each is parsed and converted while the tree of the others is never built.
//!
//! [`MessageStream`] takes the answer in the chunks it arrives in and hands each message on as
//! soon as its last byte has arrived, each byte looked at once; [`for_each_message`] reads a
//! body already held whole the same way.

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
    let mut stream = MessageStream::new(limits);
    stream.feed(body, &mut each)?;
    stream.finish()
}

/// Why a streamed answer could not be read.
#[derive(Debug)]
pub(crate) enum StreamError<E> {
    /// The text: the message's index when the error is inside one.
    Read(Option<usize>, ReadError),
    /// What the caller's function returned.
    Each(E),
}

/// Where the reader stands in the array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Before the `[`.
    Start,
    /// After the `[`: a message or the `]`.
    First,
    /// Inside a message.
    Message,
    /// After a message: a `,` or the `]`.
    After,
    /// After a `,`: a message.
    Next,
    /// After the `]`: nothing but space.
    Done,
}

/// A streamed answer read as its chunks arrive: each message is handed on once its last byte
/// has arrived. The bytes of one message are held until then, never those of the others.
pub(crate) struct MessageStream {
    limits: Limits,
    phase: Phase,
    /// The message being read.
    message: Vec<u8>,
    /// Brackets open inside it, and whether a string is open and an escape pending.
    depth: usize,
    in_string: bool,
    escaped: bool,
    /// The index of the next message.
    index: usize,
    /// The place of the next byte in the whole answer.
    at: Location,
}

impl MessageStream {
    pub(crate) const fn new(limits: Limits) -> Self {
        Self {
            limits,
            phase: Phase::Start,
            message: Vec::new(),
            depth: 0,
            in_string: false,
            escaped: false,
            index: 0,
            at: Location { line: 1, column: 1 },
        }
    }

    /// Reads `chunk`, the next bytes of the answer, handing each message it completes to
    /// `each`.
    ///
    /// # Errors
    ///
    /// As [`for_each_message`]; after an error the stream is not read further.
    pub(crate) fn feed<E>(
        &mut self,
        chunk: &[u8],
        each: &mut impl FnMut(usize, json::Value) -> Result<(), E>,
    ) -> Result<(), StreamError<E>> {
        for &byte in chunk {
            self.byte(byte, each)?;
            self.advance(byte);
        }
        Ok(())
    }

    /// The end of the answer: what remains must close the array.
    ///
    /// # Errors
    ///
    /// [`StreamError::Read`] when the answer ended before its `]`, inside a message or not.
    pub(crate) fn finish<E>(&mut self) -> Result<(), StreamError<E>> {
        if self.phase == Phase::Message && self.depth == 0 && !self.in_string {
            // A bare token at the very end, with no `]` after it.
            return Err(StreamError::Read(None, ReadError::NotJson(self.at)));
        }
        match self.phase {
            Phase::Done => Ok(()),
            _ => Err(StreamError::Read(None, ReadError::NotJson(self.at))),
        }
    }

    fn not_json<E>(&self) -> StreamError<E> {
        StreamError::Read(None, ReadError::NotJson(self.at))
    }

    /// Moves the place past `byte`, as the JSON reader counts places.
    fn advance(&mut self, byte: u8) {
        if byte == b'\n' {
            self.at.line = self.at.line.saturating_add(1);
            self.at.column = 1;
        } else if byte & 0xc0 != 0x80 {
            self.at.column = self.at.column.saturating_add(1);
        }
    }

    fn byte<E>(
        &mut self,
        byte: u8,
        each: &mut impl FnMut(usize, json::Value) -> Result<(), E>,
    ) -> Result<(), StreamError<E>> {
        let space = matches!(byte, b' ' | b'\t' | b'\n' | b'\r');
        match self.phase {
            Phase::Start if space => Ok(()),
            Phase::Start if byte == b'[' => {
                self.phase = Phase::First;
                Ok(())
            }
            Phase::First | Phase::Next | Phase::After | Phase::Done if space => Ok(()),
            Phase::First if byte == b']' => {
                self.phase = Phase::Done;
                Ok(())
            }
            Phase::First | Phase::Next if !matches!(byte, b',' | b']' | b'}') => {
                self.phase = Phase::Message;
                self.message.clear();
                self.depth = 0;
                self.in_string = false;
                self.escaped = false;
                self.in_message(byte, each)
            }
            Phase::After if byte == b',' => {
                self.phase = Phase::Next;
                Ok(())
            }
            Phase::After if byte == b']' => {
                self.phase = Phase::Done;
                Ok(())
            }
            Phase::Message => self.in_message(byte, each),
            Phase::Start | Phase::First | Phase::Next | Phase::After | Phase::Done => {
                Err(self.not_json())
            }
        }
    }

    /// A byte of the message being read; the message ends after its closing bracket or quote,
    /// or before the `,`, `]` or space that follows a bare token. Only brackets and strings are
    /// followed here; the message's own reader checks everything else.
    fn in_message<E>(
        &mut self,
        byte: u8,
        each: &mut impl FnMut(usize, json::Value) -> Result<(), E>,
    ) -> Result<(), StreamError<E>> {
        if self.in_string {
            self.message.push(byte);
            if self.escaped {
                self.escaped = false;
            } else if byte == b'\\' {
                self.escaped = true;
            } else if byte == b'"' {
                self.in_string = false;
                if self.depth == 0 {
                    return self.complete(each);
                }
            }
            return Ok(());
        }
        match byte {
            b'"' => {
                self.in_string = true;
                self.message.push(byte);
            }
            b'{' | b'[' => {
                self.depth = self.depth.saturating_add(1);
                self.message.push(byte);
            }
            b'}' | b']' if self.depth > 0 => {
                self.depth = self.depth.saturating_sub(1);
                self.message.push(byte);
                if self.depth == 0 {
                    return self.complete(each);
                }
            }
            // The end of a bare token: the byte belongs to what follows the message.
            b',' | b']' | b' ' | b'\t' | b'\n' | b'\r' if self.depth == 0 => {
                self.complete(each)?;
                return self.byte(byte, each);
            }
            _ => self.message.push(byte),
        }
        Ok(())
    }

    /// Reads the message whose last byte has arrived and hands it on.
    fn complete<E>(
        &mut self,
        each: &mut impl FnMut(usize, json::Value) -> Result<(), E>,
    ) -> Result<(), StreamError<E>> {
        self.phase = Phase::After;
        let index = self.index;
        let message = json::read(&self.message, self.limits)
            .map_err(|read| StreamError::Read(Some(index), read))?;
        self.message.clear();
        self.index = self.index.saturating_add(1);
        each(index, message).map_err(StreamError::Each)
    }
}
