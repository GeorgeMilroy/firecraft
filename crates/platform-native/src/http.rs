//! The desktop `HttpClient`: `reqwest` over `rustls`, with certificates validated against the
//! operating system's trust store (spec 002 section 3, SEC-020 to SEC-026).
//!
//! The policy is enforced in two places:
//!
//! 1. [`admit`] runs before `reqwest` sees the request, so a refused URL never reaches a name
//!    lookup or a socket (SEC-020).
//! 2. The adapter's own DNS resolver refuses to look up any name the policy does not list, and
//!    `localhost` is pinned to `127.0.0.1` and `::1` so that it is never looked up at all. This
//!    second line catches a bypass of the first should one ever be introduced.
//!
//! Decisions, each for a stated reason:
//!
//! - **TLS**: `rustls` with the `aws-lc-rs` provider, TLS 1.2 and 1.3 only (SEC-021), preferring
//!   the hybrid post-quantum key exchange X25519MLKEM768, so that recorded traffic stays private
//!   later. `ring`, the other provider, lacks it and its provider is deprecated since rustls
//!   0.23.48. `aws-lc-sys` needs a C compiler; it ships prebuilt NASM objects for Windows x86-64
//!   and generated bindings, so neither NASM nor CMake is needed on the shipped targets. The
//!   `ClientConfig` is built here and handed to `reqwest`, so no process-wide default provider is
//!   involved.
//! - **Certificates**: `rustls-platform-verifier`, which asks the operating system (CryptoAPI on
//!   Windows, the Security framework on macOS). No method that weakens validation is called, and
//!   `clippy.toml` bans them all; there is no setting, flag or environment variable that turns it
//!   off.
//! - **Redirects**: never followed here (`redirect::Policy::none()`): the caller applies
//!   `EgressPolicy::redirect`, which can refuse the target, and `HttpRequest::follow`, which
//!   decides what the next request carries (SEC-023).
//! - **Proxies**: none. `reqwest` would otherwise read `HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY`
//!   from the environment, so an environment variable could route all traffic, tokens included,
//!   through a host outside the allow list, and would also catch loopback traffic. Users behind a
//!   mandatory proxy cannot connect yet; spec 003 has no rule for proxies.
//! - **Retries**: none (`retry::never()`); `reqwest` 0.13 otherwise retries some failures by
//!   itself, while retries are the engine's, visible and bounded (ARC-052, ARC-053).
//! - **Identification**: `User-Agent: FireCraft/<version>`, set here, and no `Referer`
//!   (`referer(false)`). Callers cannot add either, nor `Origin`, `Cookie`, `Forwarded`, `Via` or
//!   an `X-Forwarded-*` header, nor repeat a header: `HttpRequest::with_header` refuses them
//!   before a request reaches any adapter (SEC-026). No cookies are stored (`reqwest` is built
//!   without cookie support).
//! - **Timeouts**: 10 s to connect, 30 s between reads of a response. No overall limit, so that a
//!   long streamed download is not cut off; cancellation is the engine's (ARC-037).
//! - **HTTP/1.1 only** for now: HTTP/2 would add the `h2` crate tree, and the per-service
//!   concurrency bound of ARC-044 (M2) is where its benefit can be measured.
//! - **Destination class**: [`admit`] also refuses a request whose host is of another class than
//!   the one the request carries (ARC-093, SEC-054), before any lookup.
//! - **Logging**: with a [`Logger`], every exchange is logged through
//!   [`firecraft_ports::request_log::record`], which holds the method, the host in its log form,
//!   a path template, the status, the duration and the sizes, and nothing else (SEC-042).
//! - **Test routing**: only with the test-only `testkit` feature (ARC-091, QA-057), the client
//!   can be given a routing table and keeps an egress record; see [`NativeHttpClient::routed`].
//!   Without the feature that code is not compiled at all.

use std::error::Error as StdError;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use firecraft_model::{Category, Error, ErrorCode, error_code};
use firecraft_ports::http::admit;
use firecraft_ports::request_log::{self, Outcome};
use firecraft_ports::{
    BodyStream, BoxFuture, EgressPolicy, Header, HttpClient, HttpRequest, HttpResponse, Logger,
    Method, USER_AGENT,
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use rustls_platform_verifier::BuilderVerifierExt;

/// How long to wait for a TCP connection and TLS handshake.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait between two reads of a response.
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// How deep to look into an error's chain of causes.
const MAX_ERROR_DEPTH: usize = 16;

/// The desktop [`HttpClient`].
#[derive(Clone, Debug)]
pub struct NativeHttpClient {
    client: reqwest::Client,
    policy: EgressPolicy,
    lookups: Arc<AtomicU64>,
    logger: Option<Logger>,
    #[cfg(feature = "testkit")]
    pub(crate) routing: crate::routing::Routing,
}

impl NativeHttpClient {
    /// A client that enforces `policy`.
    ///
    /// Built with the test-only `testkit` feature, it also reads the test routing of
    /// [`firecraft_ports::routing::ROUTING_VARIABLE`] from the environment, so that a test can
    /// point a whole CLI or app process at stand-ins; a build without the feature never reads it.
    ///
    /// # Errors
    ///
    /// `Internal` with code `http.client_setup` if the TLS configuration or the platform verifier
    /// cannot be created; with the `testkit` feature, the errors of
    /// [`firecraft_ports::routing::TestRouting::from_json`] for a variable it cannot read.
    pub fn new(policy: EgressPolicy) -> Result<Self, Error> {
        let client = Self::build(policy)?;
        #[cfg(feature = "testkit")]
        let client = Self {
            routing: crate::routing::Routing::from_environment()?,
            ..client
        };
        Ok(client)
    }

    /// Logs every exchange through `logger`, in the form of SEC-042.
    #[must_use]
    pub fn with_logger(mut self, logger: Logger) -> Self {
        self.logger = Some(logger);
        self
    }

    pub(crate) fn build(policy: EgressPolicy) -> Result<Self, Error> {
        let lookups = Arc::new(AtomicU64::new(0));
        let resolver = PolicyResolver {
            policy: policy.clone(),
            lookups: Arc::clone(&lookups),
        };
        let loopback = [
            SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, 0)),
        ];
        // `clippy.toml` bans the next four calls everywhere else; each is allowed here alone, on a
        // statement of its own, so that no other call can hide under the exemption.
        #[expect(
            clippy::disallowed_methods,
            reason = "ARC-021: this adapter is the one place that builds an HTTP client"
        )]
        let builder = reqwest::Client::builder();
        #[expect(
            clippy::disallowed_methods,
            reason = "SEC-021: hands over the reviewed configuration of tls_config()"
        )]
        let builder = builder.tls_backend_preconfigured(tls_config()?);
        #[expect(
            clippy::disallowed_methods,
            reason = "SEC-020: installs the resolver that looks up only names the policy lists"
        )]
        let builder = builder.dns_resolver(Arc::new(resolver));
        #[expect(
            clippy::disallowed_methods,
            reason = "SEC-020: pins `localhost` to the loopback addresses, so it is never looked up"
        )]
        let builder = builder.resolve_to_addrs(firecraft_ports::egress::LOOPBACK_NAME, &loopback);
        let client = builder
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .referer(false)
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .http1_only()
            .build()
            .map_err(|_| setup_error())?;
        Ok(Self {
            client,
            policy,
            lookups,
            logger: None,
            #[cfg(feature = "testkit")]
            routing: crate::routing::Routing::default(),
        })
    }

    /// How many DNS lookups this client has started (refused ones included). A diagnostic for
    /// the network log of SEC-042, and how the egress tests prove that a refused request never
    /// reached a lookup.
    #[must_use]
    pub fn dns_lookups_started(&self) -> u64 {
        self.lookups.load(Ordering::SeqCst)
    }

    async fn execute(&self, request: HttpRequest) -> Result<HttpResponse, Error> {
        let started = Instant::now();
        let result = self.exchange(&request).await;
        if let Some(logger) = &self.logger {
            let outcome = match &result {
                Ok(response) => Outcome::of(response),
                Err(error) => Outcome::Failed(error),
            };
            logger.log(request_log::record(&request, outcome, started.elapsed()));
        }
        result
    }

    async fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, Error> {
        admit(&self.policy, request)?;
        // The checks above ran on the URL the caller named. A test build sends a request to a
        // routed host to its stand-in from here on, and records every request it sends.
        #[cfg(feature = "testkit")]
        let (url, host) = self.routing.route(request)?;
        #[cfg(not(feature = "testkit"))]
        let url = request.url().clone();
        let mut builder = self.client.request(method(request.method()), url);
        #[cfg(feature = "testkit")]
        if let Some(host) = host {
            builder = builder.header(reqwest::header::HOST, host);
        }
        // SEC-005: the request holds its header values and body in buffers that erase
        // themselves, and they are erased when `execute` drops it. The HTTP library needs copies
        // it owns: `HeaderValue::from_bytes` copies each value, and the body is copied once into
        // the buffer handed over (moved into the library's `Bytes`, not copied again). Those
        // copies, and the buffers the library writes them through, are freed by the library
        // without being erased; spec 003 names them among the risks that remain.
        for header in request.headers() {
            let mut value = reqwest::header::HeaderValue::from_bytes(header.value())
                .map_err(|_| invalid_request())?;
            value.set_sensitive(header.is_credential());
            builder = builder.header(header.name(), value);
        }
        let mut body = Vec::with_capacity(request.body().len());
        body.extend_from_slice(request.body());
        let response = builder
            .body(body)
            .send()
            .await
            .map_err(|error| map_error(&error))?;
        let mut headers = Vec::with_capacity(response.headers().len());
        for (name, value) in response.headers() {
            headers.push(Header::new(name.as_str(), value.as_bytes())?);
        }
        Ok(HttpResponse {
            status: response.status().as_u16(),
            headers,
            body: Box::new(NativeBody { response }),
        })
    }
}

impl HttpClient for NativeHttpClient {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(self.execute(request))
    }
}

/// TLS 1.2 and 1.3 with the `aws-lc-rs` provider and the operating system's verifier. The
/// configuration's public fields keep rustls's defaults except ALPN; the tests below pin each of
/// them, because a field write cannot be caught by the method bans of `clippy.toml`.
fn tls_config() -> Result<rustls::ClientConfig, Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| setup_error())?
        .with_platform_verifier()
        .map_err(|_| setup_error())?
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

fn setup_error() -> Error {
    Error::new(Category::Internal, error_code!("http.client_setup"))
}

fn invalid_request() -> Error {
    Error::new(Category::InvalidInput, error_code!("http.request_invalid"))
}

const fn method(method: Method) -> reqwest::Method {
    match method {
        Method::Get => reqwest::Method::GET,
        Method::Head => reqwest::Method::HEAD,
        Method::Post => reqwest::Method::POST,
        Method::Put => reqwest::Method::PUT,
        Method::Patch => reqwest::Method::PATCH,
        Method::Delete => reqwest::Method::DELETE,
    }
}

/// Maps a `reqwest` failure to a FireCraft error. Only the kind of failure is kept: `reqwest`'s
/// message can contain the URL, which may hold identifiers (SEC-041).
fn map_error(error: &reqwest::Error) -> Error {
    if let Some(ours) = find_cause::<Error>(error) {
        return ours.clone();
    }
    if let Some(tls) = find_tls_cause(error) {
        let code = match tls {
            rustls::Error::InvalidCertificate(_) => error_code!("network.tls_certificate"),
            _ => error_code!("network.tls"),
        };
        return network(code);
    }
    if error.is_builder() {
        return invalid_request();
    }
    let code: ErrorCode = if error.is_timeout() {
        error_code!("network.timeout")
    } else if error.is_connect() {
        error_code!("network.connect")
    } else if error.is_body() || error.is_decode() {
        error_code!("network.body")
    } else {
        error_code!("network.request")
    };
    network(code)
}

const fn network(code: ErrorCode) -> Error {
    Error::new(Category::Network, code)
}

/// The first cause of type `T` in `error`'s chain. An `io::Error` that wraps another error is
/// stepped into explicitly: its `source()` skips the wrapped error and returns that error's own
/// source, and the TLS stack wraps `rustls::Error` in two such layers.
fn find_cause<'a, T: StdError + 'static>(error: &'a (dyn StdError + 'static)) -> Option<&'a T> {
    let mut current: Option<&(dyn StdError + 'static)> = Some(error);
    for _ in 0..MAX_ERROR_DEPTH {
        let cause = current?;
        if let Some(found) = cause.downcast_ref::<T>() {
            return Some(found);
        }
        current = match cause
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
        {
            Some(inner) => Some(inner),
            None => cause.source(),
        };
    }
    None
}

fn find_tls_cause(error: &reqwest::Error) -> Option<&rustls::Error> {
    find_cause::<rustls::Error>(error)
}

/// The response body, read with `reqwest::Response::chunk`. Each chunk becomes a `Vec` without a
/// copy when the library's buffer is no longer shared, and with one otherwise; a caller that reads
/// a secret answer erases each chunk once it has copied it (`HttpResponse::read_secret`).
struct NativeBody {
    response: reqwest::Response,
}

impl BodyStream for NativeBody {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async move {
            loop {
                match self.response.chunk().await {
                    Ok(Some(chunk)) if chunk.is_empty() => {}
                    Ok(Some(chunk)) => return Ok(Some(chunk.into())),
                    Ok(None) => return Ok(None),
                    Err(error) => return Err(map_error(&error)),
                }
            }
        })
    }
}

/// Looks up only the names the policy lists, and counts every lookup it starts.
struct PolicyResolver {
    policy: EgressPolicy,
    lookups: Arc<AtomicU64>,
}

impl Resolve for PolicyResolver {
    fn resolve(&self, name: Name) -> Resolving {
        self.lookups.fetch_add(1, Ordering::SeqCst);
        let host = name.as_str().to_owned();
        if !self.policy.may_resolve(&host) {
            let refused = Error::from(firecraft_ports::EgressRefusal::HostNotAllowed);
            return Box::pin(async move { Err(refused.into()) });
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "SEC-020: the policy resolver's own lookup, reached only for a listed name"
        )]
        let lookup = tokio::net::lookup_host((host, 0));
        Box::pin(async move {
            let addresses: Vec<SocketAddr> = lookup.await?.collect();
            let addresses: Addrs = Box::new(addresses.into_iter());
            Ok(addresses)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::tls_config;
    use firecraft_testkit::covers;
    use rustls::NamedGroup;

    /// The TLS configuration as the adapter hands it to `reqwest`. Every security-relevant public
    /// field is pinned here: a later write to one of them would weaken the connection without
    /// calling any method that `clippy.toml` bans.
    #[test]
    fn the_tls_configuration_is_the_reviewed_one() {
        covers!("SEC-021", "SEC-040");
        let config = tls_config().unwrap();
        let shown = format!("{config:?}");
        // TLS 1.2 and 1.3, nothing older (the `versions` field is private; its `Debug` shows it).
        assert!(shown.contains("versions: [TLSv1_2, TLSv1_3]"), "{shown}");
        // The operating system's verifier, with no extra trust anchor.
        assert!(shown.contains("verifier: Verifier"), "{shown}");
        assert!(!shown.contains("extra_roots: Some"), "{shown}");
        // No session keys are written anywhere.
        assert!(format!("{:?}", config.key_log).contains("NoKeyLog"));
        assert!(!config.enable_secret_extraction);
        // SNI on, no 0-RTT data (it can be replayed), HTTP/1.1 only, as negotiated by ALPN.
        assert!(config.enable_sni);
        assert!(!config.enable_early_data);
        assert_eq!(config.alpn_protocols, [b"http/1.1".to_vec()]);
        assert!(config.check_selected_alpn);
        // No client certificate is ever offered.
        assert!(!config.client_auth_cert_resolver.has_certs());
        // The aws-lc-rs provider, preferring the hybrid post-quantum key exchange.
        let provider = config.crypto_provider();
        assert_eq!(
            provider.kx_groups.first().map(|group| group.name()),
            Some(NamedGroup::X25519MLKEM768)
        );
    }
}
