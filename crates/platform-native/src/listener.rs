//! The desktop `LocalListener`: a TCP socket on `127.0.0.1`, on a port the system chooses
//! (SEC-127, ARC-021).
//!
//! The socket is made with `socket2`, the socket library `tokio` itself uses, so that the options
//! are set before the address is bound: on Windows the socket asks for exclusive use of its
//! address (`SO_EXCLUSIVEADDRUSE`), so no other socket can bind the same port, not even one that
//! asks to share it; no system gets `SO_REUSEADDR` (the standard library and `mio` set it on
//! macOS and Linux, which is why neither of their constructors is used). It is bound to the IPv4
//! loopback address only: nothing listens on `::1` or on another interface. The socket is not
//! inherited by programs FireCraft starts.
//!
//! The adapter holds the limits of SEC-127 that belong to a connection, which the caller cannot
//! enforce by itself:
//!
//! - at most [`MAX_CONNECTIONS`] connections are open at once; one accepted beyond them is closed
//!   at once, and the listener goes on waiting;
//! - at most [`MAX_READ`] bytes are read from a connection, all reads together;
//! - a connection lives at most [`CONNECTION_TIME_LIMIT`] from when it is accepted: a read or a
//!   write still waiting then fails, so a silent connection cannot hold a place.
//!
//! Dropping the listener closes its socket; dropping a connection closes it.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{BoxFuture, LocalListener, LoopbackListener, LoopbackStream};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;

/// The most connections open at once (SEC-127).
pub const MAX_CONNECTIONS: usize = 16;
/// The most bytes read from one connection (SEC-127).
pub const MAX_READ: usize = 8 * 1024;
/// The longest a connection lives (SEC-127).
pub const CONNECTION_TIME_LIMIT: Duration = Duration::from_secs(10);
/// The queue of connections the system keeps before they are accepted.
const BACKLOG: i32 = 16;

/// The desktop [`LocalListener`].
#[derive(Clone, Copy, Debug)]
pub struct NativeLocalListener {
    time_limit: Duration,
}

impl NativeLocalListener {
    /// A listener with the limits of SEC-127.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            time_limit: CONNECTION_TIME_LIMIT,
        }
    }

    /// A listener whose connections live `time_limit`, so that a test need not wait ten seconds.
    #[cfg(test)]
    pub(crate) const fn with_time_limit(time_limit: Duration) -> Self {
        Self { time_limit }
    }
}

impl Default for NativeLocalListener {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalListener for NativeLocalListener {
    fn bind(&self) -> BoxFuture<'_, Result<Box<dyn LoopbackListener>, Error>> {
        let time_limit = self.time_limit;
        Box::pin(async move {
            let socket = bind_loopback().map_err(|_| unavailable())?;
            let port = socket.local_addr().map_err(|_| unavailable())?.port();
            let listener = TcpListener::from_std(socket).map_err(|_| unavailable())?;
            Ok(Box::new(Bound {
                listener,
                port,
                open: Arc::new(AtomicUsize::new(0)),
                time_limit,
            }) as Box<dyn LoopbackListener>)
        })
    }
}

fn unavailable() -> Error {
    Error::new(Category::Network, error_code!("listener.unavailable"))
}

/// The socket of SEC-127: IPv4 loopback, a port the system chooses, never shared.
fn bind_loopback() -> io::Result<std::net::TcpListener> {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    #[cfg(windows)]
    socket.set_exclusive_address(true)?;
    socket.bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into())?;
    socket.listen(BACKLOG)?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

/// A bound listener.
struct Bound {
    listener: TcpListener,
    port: u16,
    open: Arc<AtomicUsize>,
    time_limit: Duration,
}

impl LoopbackListener for Bound {
    fn port(&self) -> u16 {
        self.port
    }

    fn accept(&mut self) -> BoxFuture<'_, Result<Box<dyn LoopbackStream>, Error>> {
        Box::pin(async move {
            loop {
                let stream = match self.listener.accept().await {
                    Ok((stream, _)) => stream,
                    // A connection its peer gave up before it was accepted ends only itself.
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::ConnectionReset
                                | io::ErrorKind::Interrupted
                        ) =>
                    {
                        continue;
                    }
                    Err(_) => return Err(unavailable()),
                };
                let Some(place) = Place::take(&self.open) else {
                    // The seventeenth: closed at once (SEC-127).
                    drop(stream);
                    continue;
                };
                let deadline = Instant::now()
                    .checked_add(self.time_limit)
                    .unwrap_or_else(Instant::now);
                return Ok(Box::new(Connection {
                    stream,
                    read: 0,
                    deadline,
                    _place: place,
                }) as Box<dyn LoopbackStream>);
            }
        })
    }
}

/// One of the [`MAX_CONNECTIONS`] places, given back when the connection is dropped.
struct Place(Arc<AtomicUsize>);

impl Place {
    fn take(open: &Arc<AtomicUsize>) -> Option<Self> {
        open.try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
            (count < MAX_CONNECTIONS).then(|| count.saturating_add(1))
        })
        .ok()
        .map(|_| Self(Arc::clone(open)))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = self
            .0
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                Some(count.saturating_sub(1))
            });
    }
}

/// An accepted connection, held to its limits.
struct Connection {
    stream: TcpStream,
    read: usize,
    deadline: Instant,
    _place: Place,
}

fn too_long() -> Error {
    Error::new(Category::Network, error_code!("listener.time_limit"))
}

fn failed() -> Error {
    Error::new(Category::Network, error_code!("listener.connection_failed"))
}

impl Connection {
    async fn read_some(&mut self, max: usize) -> Result<Option<Vec<u8>>, Error> {
        let room = MAX_READ.saturating_sub(self.read).min(max);
        if room == 0 {
            return Err(Error::new(
                Category::InvalidInput,
                error_code!("listener.read_limit"),
            ));
        }
        let mut buffer = vec![0_u8; room];
        loop {
            self.stream.readable().await.map_err(|_| failed())?;
            match self.stream.try_read(&mut buffer) {
                Ok(0) => return Ok(None),
                Ok(count) => {
                    self.read = self.read.saturating_add(count);
                    buffer.truncate(count);
                    return Ok(Some(buffer));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => return Err(failed()),
            }
        }
    }

    async fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let mut rest = bytes;
        while !rest.is_empty() {
            self.stream.writable().await.map_err(|_| failed())?;
            match self.stream.try_write(rest) {
                Ok(0) => return Err(failed()),
                Ok(count) => rest = rest.get(count..).unwrap_or_default(),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => return Err(failed()),
            }
        }
        Ok(())
    }
}

impl LoopbackStream for Connection {
    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async move {
            let deadline = self.deadline;
            tokio::time::timeout_at(deadline, self.read_some(max))
                .await
                .unwrap_or_else(|_| Err(too_long()))
        })
    }

    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let deadline = self.deadline;
            tokio::time::timeout_at(deadline, self.write_all(&bytes))
                .await
                .unwrap_or_else(|_| Err(too_long()))
        })
    }
}

#[cfg(test)]
mod tests;
