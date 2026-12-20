//! The desktop `HttpClient` against servers that the tests start on loopback. Nothing here
//! reaches the network: every host outside loopback is refused before a lookup, which is the
//! point of the tests.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test helpers; a failed assumption fails the test"
)]

use std::io::{Read as _, Write as _};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use firecraft_model::Category;
use firecraft_platform_native::NativeHttpClient;
use firecraft_ports::{
    DestinationClass, EgressPolicy, EgressRefusal, HttpClient, HttpRequest, HttpResponse, Method,
    USER_AGENT, Url,
};
use firecraft_testkit::{covers, loopback_listener};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

/// A plain-HTTP server on `127.0.0.1` that answers every request with `response` and reports the
/// raw text of each request it receives: the head and as much of the body as `content-length`
/// announces. Counts accepted connections.
struct Server {
    address: SocketAddr,
    connections: Arc<AtomicUsize>,
    requests: mpsc::UnboundedReceiver<String>,
}

async fn serve(response: String) -> Server {
    let listener = loopback_listener().unwrap();
    listener.set_nonblocking(true).unwrap();
    let listener = TcpListener::from_std(listener).unwrap();
    let address = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let (sender, requests) = mpsc::unbounded_channel();
    let counter = Arc::clone(&connections);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            let sender = sender.clone();
            let response = response.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buffer = [0_u8; 1024];
                let end = loop {
                    if let Some(at) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                        break at + 4;
                    }
                    let read = stream.read(&mut buffer).await.unwrap_or(0);
                    if read == 0 {
                        return;
                    }
                    head.extend_from_slice(&buffer[..read]);
                };
                let announced =
                    header_value(&String::from_utf8_lossy(&head[..end]), "content-length")
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0);
                while head.len() < end + announced {
                    let read = stream.read(&mut buffer).await.unwrap_or(0);
                    if read == 0 {
                        break;
                    }
                    head.extend_from_slice(&buffer[..read]);
                }
                let _ = sender.send(String::from_utf8_lossy(&head).into_owned());
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    Server {
        address,
        connections,
        requests,
    }
}

fn ok(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn redirect_to(location: &str) -> String {
    format!(
        "HTTP/1.1 302 Found\r\nlocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    )
}

fn client() -> NativeHttpClient {
    NativeHttpClient::new(EgressPolicy::fixed()).unwrap()
}

/// A request of the class the policy gives its URL: emulator for loopback, real project for a
/// Google host, and real project for a URL the policy refuses, which is refused before its class
/// is looked at.
fn request(method: Method, url: &str) -> HttpRequest {
    let url = Url::parse(url).unwrap();
    let class = EgressPolicy::fixed()
        .check(&url)
        .map_or(DestinationClass::RealProject, |d| d.class());
    HttpRequest::new(class, method, url).unwrap()
}

fn get(url: &str) -> HttpRequest {
    request(Method::Get, url)
}

fn with_token(request: HttpRequest) -> HttpRequest {
    request
        .with_header("authorization", "Bearer secret-token")
        .unwrap()
}

/// The header names of a raw request head, in lower case, in order.
fn header_names(head: &str) -> Vec<String> {
    head.split("\r\n")
        .skip(1)
        .take_while(|line| !line.is_empty())
        .map(|line| line.split(':').next().unwrap().to_ascii_lowercase())
        .collect()
}

fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n")
        .skip(1)
        .take_while(|line| !line.is_empty())
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
}

async fn body(response: HttpResponse) -> Vec<u8> {
    response.read_to_end(1 << 20).await.unwrap()
}

#[tokio::test]
async fn a_loopback_request_succeeds_and_identifies_only_as_firecraft() {
    covers!("SEC-020", "SEC-026", "ARC-021");
    let mut server = serve(ok("hello")).await;
    let client = client();
    let url = format!("http://127.0.0.1:{}/v1/x", server.address.port());
    let response = client.send(with_token(get(&url))).await.unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(body(response).await, b"hello");

    let head = server.requests.recv().await.unwrap();
    assert!(head.starts_with("GET /v1/x HTTP/1.1\r\n"), "{head}");
    assert_eq!(header_value(&head, "user-agent"), Some(USER_AGENT));
    assert_eq!(USER_AGENT, concat!("FireCraft/", env!("CARGO_PKG_VERSION")));
    // Nothing else that could identify the client, the device or the user: no referer, no
    // cookie, no proxy or forwarding header, nothing generated.
    let names = header_names(&head);
    let expected = ["accept", "authorization", "host", "user-agent"];
    for name in &names {
        assert!(
            expected.contains(&name.as_str()),
            "unexpected header {name} in {head}"
        );
    }
    assert_eq!(
        client.dns_lookups_started(),
        0,
        "an IP literal needs no lookup"
    );
}

#[tokio::test]
async fn localhost_is_reached_without_a_dns_lookup() {
    covers!("SEC-020", "SEC-022");
    let mut server = serve(ok("hi")).await;
    let client = client();
    let url = format!("http://localhost:{}/", server.address.port());
    let response = client.send(get(&url)).await.unwrap();
    assert_eq!(response.status, 200);
    assert!(server.requests.recv().await.is_some());
    assert_eq!(client.dns_lookups_started(), 0);
}

#[tokio::test]
async fn a_host_outside_the_list_is_refused_before_any_lookup_or_connection() {
    covers!("SEC-020", "ARC-021", "PRD-004");
    let server = serve(ok("never")).await;
    let client = client();
    let port = server.address.port();
    for url in [
        "https://evil.example/".to_owned(),
        "https://firestore.googleapis.com.evil.example/".to_owned(),
        "https://evilfirebaseio.com/".to_owned(),
        "https://api.github.com/".to_owned(),
        // Names that the system resolver would map to this machine, and addresses on it: a
        // lookup or a connection here would reach the test's server.
        format!("http://localhost.:{port}/"),
        format!("http://127.0.0.2:{port}/"),
        format!("http://[::ffff:127.0.0.1]:{port}/"),
        format!("http://0.0.0.0:{port}/"),
        // Credentials in the URL, to an address that is allowed: a connection would succeed.
        format!("http://user:secret@127.0.0.1:{port}/"),
    ] {
        let error = client.send(with_token(get(&url))).await.unwrap_err();
        assert_eq!(error.category(), Category::InvalidInput, "{url}");
        assert!(
            error.code().as_str().starts_with("egress."),
            "{url}: {error}"
        );
    }
    assert_eq!(client.dns_lookups_started(), 0, "no name was looked up");
    tokio::task::yield_now().await;
    assert_eq!(
        server.connections.load(Ordering::SeqCst),
        0,
        "no connection was opened"
    );
}

#[tokio::test]
async fn plain_http_to_a_remote_host_is_refused() {
    covers!("SEC-021", "SEC-022");
    let client = client();
    for url in [
        "http://firestore.googleapis.com/v1/x",
        "http://oauth2.googleapis.com/token",
        "http://db.firebaseio.com/.json",
    ] {
        let error = client.send(get(url)).await.unwrap_err();
        assert_eq!(
            error.code().as_str(),
            "egress.plain_http_not_allowed",
            "{url}"
        );
    }
    assert_eq!(client.dns_lookups_started(), 0);
}

#[tokio::test]
async fn a_redirect_is_returned_not_followed_and_credentials_do_not_cross_hosts() {
    covers!("SEC-023");
    let mut target = serve(ok("target")).await;
    let location = format!("http://localhost:{}/next", target.address.port());
    let mut origin = serve(redirect_to(&location)).await;
    let client = client();
    let policy = EgressPolicy::fixed();

    let first = with_token(get(&format!(
        "http://127.0.0.1:{}/start",
        origin.address.port()
    )));
    let response = client.send(first.duplicate()).await.unwrap();
    assert_eq!(response.status, 302);
    assert!(response.is_redirect());
    assert!(origin.requests.recv().await.is_some());
    assert_eq!(
        target.connections.load(Ordering::SeqCst),
        0,
        "the adapter must not follow the redirect itself"
    );

    // The caller applies the policy: `127.0.0.1` and `localhost` are different origins, so
    // only the harmless headers go on.
    let redirect = policy
        .redirect(first.url(), response.status, response.location().unwrap())
        .unwrap();
    let response = client.send(first.follow(&redirect).unwrap()).await.unwrap();
    assert_eq!(body(response).await, b"target");
    let head = target.requests.recv().await.unwrap();
    assert!(head.starts_with("GET /next "), "{head}");
    assert_eq!(header_value(&head, "authorization"), None, "{head}");
    assert_eq!(
        header_names(&head),
        ["accept", "user-agent", "host"],
        "{head}"
    );
}

#[tokio::test]
async fn a_redirect_outside_the_list_is_refused() {
    covers!("SEC-023");
    for location in [
        "https://evil.example/steal",
        "//evil.example/steal",
        "http://firestore.googleapis.com/",
        "https://firestore.googleapis.com@evil.example/",
    ] {
        let mut origin = serve(redirect_to(location)).await;
        let client = client();
        let first = with_token(get(&format!("http://127.0.0.1:{}/", origin.address.port())));
        let response = client.send(first.duplicate()).await.unwrap();
        assert!(origin.requests.recv().await.is_some());
        let refused = EgressPolicy::fixed().redirect(
            first.url(),
            response.status,
            response.location().unwrap(),
        );
        assert!(refused.is_err(), "{location}");
        assert_eq!(client.dns_lookups_started(), 0);
    }
}

#[tokio::test]
async fn caller_headers_cannot_override_identification_or_routing() {
    covers!("SEC-026", "SEC-020");
    let request = get("http://127.0.0.1:1/");
    for name in [
        "User-Agent",
        "Host",
        "Transfer-Encoding",
        "Proxy-Authorization",
        "Referer",
        "Origin",
        "Cookie",
        "Forwarded",
        "X-Forwarded-For",
    ] {
        let error = request.duplicate().with_header(name, "x").unwrap_err();
        assert_eq!(error.code().as_str(), "http.header_reserved", "{name}");
    }
}

/// Two `Authorization` headers, a `Referer` and a `Cookie`
/// reached the server. Now none can be built, and what goes on the wire is exactly what the
/// caller set plus the adapter's own headers.
#[tokio::test]
async fn only_the_callers_single_headers_and_the_adapters_reach_the_wire() {
    covers!("SEC-026");
    let mut server = serve(ok("")).await;
    let url = format!("http://127.0.0.1:{}/", server.address.port());
    let request = with_token(get(&url));
    assert_eq!(
        request
            .duplicate()
            .with_header("authorization", "Bearer second")
            .unwrap_err()
            .code()
            .as_str(),
        "http.header_repeated"
    );
    for name in ["referer", "cookie"] {
        assert!(
            request.duplicate().with_header(name, "x").is_err(),
            "{name}"
        );
    }
    let request = request
        .with_header("x-goog-user-project", "billing")
        .unwrap();
    let response = client().send(request).await.unwrap();
    assert_eq!(response.status, 200);
    let head = server.requests.recv().await.unwrap();
    assert_eq!(
        header_names(&head),
        [
            "authorization",
            "x-goog-user-project",
            "accept",
            "user-agent",
            "host"
        ],
        "{head}"
    );
}

/// A TLS server with a certificate generated now, which no trust store contains. Returns the
/// address and a handle that yields the server's handshake error.
fn untrusted_tls_server() -> (SocketAddr, std::thread::JoinHandle<String>) {
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

    let generated =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned(), "127.0.0.1".to_owned()])
            .unwrap();
    let cert = generated.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        generated.signing_key.serialize_der(),
    ));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    let listener = loopback_listener().unwrap();
    let address = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(std::time::Duration::from_secs(20)))
            .unwrap();
        let mut connection = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        loop {
            match connection.complete_io(&mut tcp) {
                Ok(_) if connection.is_handshaking() => {}
                Ok(_) => {
                    // The handshake completed: the client trusted the certificate. Answer, so
                    // that the test fails on the client's side with a clear message.
                    let mut tls = rustls::Stream::new(&mut connection, &mut tcp);
                    let mut buffer = [0_u8; 1024];
                    let _ = tls.read(&mut buffer);
                    let _ = tls.write_all(ok("accepted").as_bytes());
                    return String::from("handshake completed");
                }
                Err(error) => return error.to_string(),
            }
        }
    });
    (address, handle)
}

#[tokio::test]
async fn a_certificate_the_system_does_not_trust_is_refused() {
    covers!("SEC-021");
    let (address, server) = untrusted_tls_server();
    let client = client();
    let url = format!("https://127.0.0.1:{}/", address.port());
    let error = client.send(with_token(get(&url))).await.unwrap_err();
    assert_eq!(error.category(), Category::Network);
    assert_eq!(error.code().as_str(), "network.tls_certificate", "{error}");
    let server_saw = tokio::task::spawn_blocking(move || server.join().unwrap())
        .await
        .unwrap();
    assert_ne!(server_saw, "handshake completed");
    // The client aborted the handshake with an alert about the certificate.
    assert!(
        server_saw.to_ascii_lowercase().contains("alert"),
        "server saw: {server_saw}"
    );
}

#[tokio::test]
async fn errors_carry_no_url_host_or_header() {
    covers!("SEC-040", "SEC-041");
    // A port on which nothing listens: the connection is refused.
    let listener = loopback_listener().unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let client = client();
    let error = client
        .send(with_token(get(&format!(
            "http://127.0.0.1:{port}/projects/p-123"
        ))))
        .await
        .unwrap_err();
    assert_eq!(error.category(), Category::Network);
    let shown = format!("{error} {error:?}");
    for leak in ["127.0.0.1", "p-123", "secret-token", &port.to_string()] {
        assert!(!shown.contains(leak), "{leak} in {shown}");
    }
}

/// The URL the policy checks is the URL `reqwest` contacts: it hands the serialization to the
/// `http` crate's parser, which must find the same host and port.
#[test]
fn the_http_stack_sees_the_host_the_policy_checked() {
    covers!("SEC-020");
    use firecraft_ports::Random;
    use firecraft_ports::fakes::FakeRandom;

    let mut texts: Vec<String> = [
        "https://firestore.googleapis.com/v1/projects/p/databases/(default)/documents",
        "https://FIRESTORE.googleapis.com:443/x?y=%2F#frag",
        "https://db.firebaseio.com/a/b.json?auth=x",
        "https://db.europe-west1.firebasedatabase.app/.json",
        "https://B\u{fc}cher.firebaseio.com/",
        "https://firestore\u{ff0e}googleapis.com/",
        "https://firestore%2Egoogleapis.com/",
        "http://2130706433:8080/",
        "http://0x7f.1:8080/",
        "http://[0:0::1]:9/",
        "http://LOCALHOST:9099/emulator/v1",
        "http://127.0.0.1/%40evil.example",
        "http://127.0.0.1/@evil.example",
        "http://127.0.0.1?@evil.example/",
        "http://127.0.0.1#@evil.example/",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    // And random paths, queries and fragments with every printable character after a host.
    let random = FakeRandom::with_seed(42);
    let hosts = [
        "https://firestore.googleapis.com",
        "http://127.0.0.1:8080",
        "http://[::1]:1",
    ];
    let mut bytes = [0_u8; 24];
    for round in 0..2_000 {
        random.fill(&mut bytes).unwrap();
        let tail: String = bytes
            .iter()
            .map(|b| char::from(b' ' + 1 + b % 94))
            .collect();
        texts.push(format!("{}/{tail}", hosts[round % hosts.len()]));
        texts.push(format!("{}?{tail}", hosts[round % hosts.len()]));
        texts.push(format!("{}#{tail}", hosts[round % hosts.len()]));
    }
    let policy = EgressPolicy::fixed();
    let mut checked = 0;
    for text in &texts {
        let Ok((url, _)) = policy.parse(text) else {
            continue;
        };
        checked += 1;
        let uri: http::Uri = url
            .as_str()
            .parse()
            .unwrap_or_else(|e| panic!("{text}: {e}"));
        let uri_host = uri
            .host()
            .unwrap()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let url_host = url
            .host_str()
            .unwrap()
            .trim_start_matches('[')
            .trim_end_matches(']');
        assert_eq!(uri_host, url_host, "{text}");
        assert_eq!(uri.port_u16(), url.port(), "{text}");
        assert_eq!(uri.scheme_str(), Some(url.scheme()), "{text}");
    }
    assert!(checked > 4_000, "only {checked} URLs were accepted");
}

fn redirect_with(status: u16, location: &str) -> String {
    format!(
        "HTTP/1.1 {status} Redirect\r\nlocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    )
}

/// A value that stands for a secret, built while the test runs so that no literal in the source
/// looks like one.
fn synthetic(kind: &str) -> String {
    format!("synthetic-{kind}-{}", std::process::id())
}

/// A token request answered with a 307 to another allowed origin.
#[tokio::test]
async fn a_cross_origin_307_never_carries_the_body_or_a_secret_header() {
    covers!("SEC-023");
    let mut target = serve(ok("collected")).await;
    let location = format!("http://localhost:{}/collect", target.address.port());
    let client = client();
    let refresh = synthetic("refresh");
    let client_secret = synthetic("client-secret");
    let iam = synthetic("iam");
    let app_check = synthetic("app-check");
    for status in [307, 308] {
        let mut origin = serve(redirect_with(status, &location)).await;
        let first = request(
            Method::Post,
            &format!("http://127.0.0.1:{}/token", origin.address.port()),
        )
        .with_header("authorization", format!("Bearer {}", synthetic("access")))
        .unwrap()
        .with_header("x-goog-iam-authorization-token", iam.clone())
        .unwrap()
        .with_header("x-firebase-appcheck", app_check.clone())
        .unwrap()
        .with_header("content-type", "application/x-www-form-urlencoded")
        .unwrap()
        .with_body(
            format!(
                "grant_type=refresh_token&refresh_token={refresh}&client_secret={client_secret}"
            )
            .into_bytes(),
        );
        let response = client.send(first.duplicate()).await.unwrap();
        assert_eq!(response.status, status);
        let seen = origin.requests.recv().await.unwrap();
        assert!(seen.contains(&refresh), "the origin itself gets the body");

        // The target passes the policy (loopback to loopback), but `follow` refuses to send a
        // body or any secret header to another origin: the caller keeps the redirect response.
        let redirect = EgressPolicy::fixed()
            .redirect(first.url(), response.status, response.location().unwrap())
            .unwrap();
        let error = first.follow(&redirect).unwrap_err();
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(error.code().as_str(), "http.redirect_unsafe_cross_origin");
    }
    tokio::task::yield_now().await;
    assert_eq!(target.connections.load(Ordering::SeqCst), 0);
    assert!(target.requests.try_recv().is_err());
}

/// The same server, answering a `GET` that carries every credential header: the cross-origin hop
/// is followed, and only the listed harmless headers arrive.
#[tokio::test]
async fn a_cross_origin_get_arrives_with_the_harmless_headers_only() {
    covers!("SEC-023", "SEC-040");
    let mut target = serve(ok("collected")).await;
    let location = format!("http://localhost:{}/collect", target.address.port());
    let mut origin = serve(redirect_with(307, &location)).await;
    let client = client();
    let mut first = get(&format!("http://127.0.0.1:{}/v1/x", origin.address.port()));
    let mut secrets = Vec::new();
    for name in [
        "authorization",
        "x-goog-api-key",
        "x-goog-iam-authorization-token",
        "x-firebase-appcheck",
        "x-goog-encryption-key",
        "x-goog-user-project",
        "x-made-up-secret",
    ] {
        let value = synthetic(name);
        first = first.with_header(name, value.clone()).unwrap();
        secrets.push(value);
    }
    let first = first
        .with_header("accept", "application/json")
        .unwrap()
        .with_header("range", "bytes=0-9")
        .unwrap();
    let response = client.send(first.duplicate()).await.unwrap();
    assert!(origin.requests.recv().await.is_some());
    let redirect = EgressPolicy::fixed()
        .redirect(first.url(), response.status, response.location().unwrap())
        .unwrap();
    let response = client.send(first.follow(&redirect).unwrap()).await.unwrap();
    assert_eq!(body(response).await, b"collected");
    let seen = target.requests.recv().await.unwrap();
    for secret in &secrets {
        assert!(!seen.contains(secret.as_str()), "{secret} reached:\n{seen}");
    }
    assert_eq!(
        header_names(&seen),
        ["accept", "range", "user-agent", "host"],
        "{seen}"
    );
}

/// An "emulator" on loopback redirects a
/// request to a Google host.
#[tokio::test]
async fn a_loopback_server_cannot_redirect_to_a_google_host() {
    covers!("SEC-023");
    for status in [301, 302, 303, 307, 308] {
        let mut origin = serve(redirect_with(status, "https://oauth2.googleapis.com/token")).await;
        let client = client();
        let first = with_token(get(&format!(
            "http://127.0.0.1:{}/v1/x",
            origin.address.port()
        )));
        let response = client.send(first.duplicate()).await.unwrap();
        assert!(origin.requests.recv().await.is_some());
        let decision = EgressPolicy::fixed().redirect(
            first.url(),
            response.status,
            response.location().unwrap(),
        );
        assert_eq!(
            decision,
            Err(EgressRefusal::RedirectCrossesClass),
            "{status}"
        );
        assert_eq!(client.dns_lookups_started(), 0);
    }
}
