#![expect(
    clippy::disallowed_methods,
    reason = "a test plays the browser, so it connects to the listener it bound"
)]

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

use firecraft_ports::{LocalListener, LoopbackListener};
use firecraft_testkit::covers;
use socket2::{Domain, Protocol, Socket, Type};

use super::{CONNECTION_TIME_LIMIT, MAX_CONNECTIONS, MAX_READ, NativeLocalListener};

async fn bound() -> Box<dyn LoopbackListener> {
    NativeLocalListener::new().bind().await.unwrap()
}

fn connect(port: u16) -> TcpStream {
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
}

#[tokio::test]
async fn it_listens_on_ipv4_loopback_only_on_a_port_no_other_socket_can_share() {
    covers!("SEC-127");
    let listener = bound().await;
    let port = listener.port();
    assert_ne!(port, 0);
    // Not even a socket that asks to share the address may bind it.
    let other = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).unwrap();
    other.set_reuse_address(true).unwrap();
    assert!(
        other
            .bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)).into())
            .is_err()
    );
    // Nothing answers on the IPv6 loopback address.
    assert!(
        TcpStream::connect_timeout(
            &SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
            Duration::from_secs(2)
        )
        .is_err()
    );
    // Two listeners get two ports.
    let second = bound().await;
    assert_ne!(second.port(), port);
}

#[tokio::test]
async fn a_connection_reads_and_writes_and_dropping_the_listener_closes_it() {
    covers!("SEC-127");
    let mut listener = bound().await;
    let port = listener.port();
    let mut client = connect(port);
    client.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    let mut stream = listener.accept().await.unwrap();
    let read = stream.read(1024).await.unwrap().unwrap();
    assert_eq!(read, b"GET / HTTP/1.1\r\n\r\n");
    stream
        .write(b"HTTP/1.1 404 Not Found\r\n\r\n".to_vec())
        .await
        .unwrap();
    drop(stream);
    let mut answer = Vec::new();
    client.read_to_end(&mut answer).unwrap();
    assert_eq!(answer, b"HTTP/1.1 404 Not Found\r\n\r\n");
    drop(listener);
    assert!(
        TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            Duration::from_secs(2)
        )
        .is_err()
    );
}

#[tokio::test]
async fn at_most_sixteen_connections_are_open_and_the_next_is_closed_at_once() {
    covers!("SEC-127");
    let mut listener = bound().await;
    let port = listener.port();
    let mut clients = Vec::new();
    let mut held = Vec::new();
    for _ in 0..MAX_CONNECTIONS {
        clients.push(connect(port));
        held.push(listener.accept().await.unwrap());
    }
    // The seventeenth is accepted and closed while the listener waits for a place.
    let mut seventeenth = connect(port);
    let waiting = tokio::time::timeout(Duration::from_millis(300), listener.accept()).await;
    assert!(waiting.is_err(), "a seventeenth connection was handed over");
    let mut buffer = [0_u8; 1];
    assert!(matches!(seventeenth.read(&mut buffer), Ok(0) | Err(_)));
    // Once one closes, the next connection gets its place.
    drop(held.pop());
    let mut next = connect(port);
    let mut stream = listener.accept().await.unwrap();
    next.write_all(b"x").unwrap();
    assert_eq!(stream.read(1).await.unwrap().unwrap(), b"x");
}

#[tokio::test]
async fn no_more_than_eight_kibibytes_are_read_from_a_connection() {
    covers!("SEC-127", "SEC-061");
    let mut listener = bound().await;
    let mut client = connect(listener.port());
    client.write_all(&vec![b'a'; MAX_READ + 100]).unwrap();
    let mut stream = listener.accept().await.unwrap();
    let mut total = 0_usize;
    let refusal = loop {
        match stream.read(MAX_READ).await {
            Ok(Some(bytes)) => total = total.saturating_add(bytes.len()),
            Ok(None) => panic!("the connection ended first"),
            Err(error) => break error,
        }
    };
    assert_eq!(total, MAX_READ);
    assert_eq!(refusal.code().as_str(), "listener.read_limit");
}

/// The limits as SEC-127 gives them, written out: the other tests take them from the constants.
#[test]
fn the_limits_are_those_of_the_specification() {
    covers!("SEC-127");
    assert_eq!(MAX_CONNECTIONS, 16);
    assert_eq!(MAX_READ, 8192);
    assert_eq!(CONNECTION_TIME_LIMIT, Duration::from_secs(10));
    assert_eq!(NativeLocalListener::new().time_limit, CONNECTION_TIME_LIMIT);
}

#[tokio::test]
async fn a_silent_connection_fails_when_its_time_is_up() {
    covers!("SEC-127");
    let limit = Duration::from_millis(200);
    let mut listener = NativeLocalListener::with_time_limit(limit)
        .bind()
        .await
        .unwrap();
    let _client = connect(listener.port());
    let mut stream = listener.accept().await.unwrap();
    let started = std::time::Instant::now();
    let error = stream.read(10).await.unwrap_err();
    assert_eq!(error.code().as_str(), "listener.time_limit");
    assert!(started.elapsed() >= Duration::from_millis(150));
}
