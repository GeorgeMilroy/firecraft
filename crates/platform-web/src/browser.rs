//! The browser adapters. Compiled for `wasm32` only.
//!
//! **What `fetch` cannot do that the desktop adapter does, and how the policy still holds:**
//!
//! - *Read a redirect's target.* With `redirect: "manual"` the browser does not follow a redirect
//!   but returns an opaque response whose status and `Location` script cannot read. The adapter
//!   turns it into an `Unsupported` error (`http.redirect_hidden_by_browser`): no redirect is
//!   followed on the web, so none can leave the allow list (SEC-023). Google's REST APIs do not
//!   redirect in normal use; the capability report lists this operation as unsupported.
//! - *Set `User-Agent`.* The browser sends its own `User-Agent`, plus an `Origin` header that CORS
//!   requires. The adapter adds no identifier of its own, sends no cookies
//!   (`credentials: "omit"`) and no `Referer` (`referrerPolicy: "no-referrer"`), and uses no HTTP
//!   cache (`cache: "no-store"`), which is the most SEC-026 allows on the web. The request's own
//!   headers have passed the same rules as on desktop (`HttpRequest::with_header`: no reserved
//!   or identifying name, no repeated name, nothing outside the HTTP grammar), so the two
//!   adapters send the same caller headers.
//! - *Choose the trust store, the TLS version or the proxy.* The browser decides all three, as
//!   it does for every page; certificate validation cannot be turned off from a page.
//! - *Stop a request before DNS.* The adapter still runs `admit` before calling `fetch`, and the
//!   page's content security policy (SEC-070), which the build generates from the same allow list,
//!   is a second line that the browser enforces.
//! - *Fail on a response header the port refuses.* The desktop stack fails the whole response
//!   on a control character in a header value; `fetch` hands such a value over. The adapter
//!   drops that header, keeps the response, and logs how many it dropped (see
//!   [`crate::headers`]).
//! - *Time out.* Without an `AbortController` the browser's own limits apply; per-request
//!   timeouts and cancellation arrive with ARC-037 (M1).
//!
//! **Loopback.** A request to this machine's loopback address (an emulator, CON-030) carries the
//! `fetch` option `targetAddressSpace: "loopback"`, which Chrome's Local Network Access asks a
//! page to give so that an `http://` request from an HTTPS page is exempted from mixed-content
//! blocking once the user grants the permission (KC-303). It is given to `fetch` beside the
//! request, and only for loopback. A `RequestInit` is a Web IDL dictionary, and a browser reads
//! only the members it declares (KC-416), so the option is sent to every browser rather than
//! guessed per browser; whether Firefox acts on it is open (KC-306).

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use crate::headers::response_headers;
use firecraft_model::{
    Category, Error, ErrorCode, Level, MonotonicTime, Record, UtcTime, error_code, text,
};
use firecraft_ports::egress::targets_loopback;
use firecraft_ports::http::admit;
use firecraft_ports::{
    BodyStream, BoxFuture, Clock, ClockHours, EgressPolicy, HttpClient, HttpRequest, HttpResponse,
    LocalTimeFormat, Logger, Random, Spawner, offset_of_timezone_offset,
};
use js_sys::futures::JsFuture;
use js_sys::{Promise, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    ReadableStreamDefaultReader, ReadableStreamReadResult, ReferrerPolicy, Request, RequestCache,
    RequestCredentials, RequestInit, RequestMode, RequestRedirect, Response, ResponseType,
};

/// The `fetch` option that names the address space of a request (KC-303).
pub const TARGET_ADDRESS_SPACE: &str = "targetAddressSpace";
/// Its value for a request to this machine's loopback address (KC-303).
pub const LOOPBACK_SPACE: &str = "loopback";

/// The most bytes `crypto.getRandomValues` fills in one call.
const MAX_RANDOM_CHUNK: usize = 65_536;

fn browser_error(code: ErrorCode) -> Error {
    Error::new(Category::Internal, code)
}

fn no_window() -> Error {
    browser_error(error_code!("browser.no_window"))
}

fn window() -> Result<web_sys::Window, Error> {
    web_sys::window().ok_or_else(no_window)
}

/// The browser's `fetch`, behind the egress policy.
#[derive(Clone, Debug, Default)]
pub struct WebHttpClient {
    policy: EgressPolicy,
    logger: Option<Logger>,
}

impl WebHttpClient {
    /// A client that enforces `policy`.
    #[must_use]
    pub const fn new(policy: EgressPolicy) -> Self {
        Self {
            policy,
            logger: None,
        }
    }

    /// The same client, logging through `logger` how many response headers it dropped.
    #[must_use]
    pub fn with_logger(mut self, logger: Logger) -> Self {
        self.logger = Some(logger);
        self
    }

    async fn execute(&self, request: HttpRequest) -> Result<HttpResponse, Error> {
        admit(&self.policy, &request)?;
        let init = RequestInit::new();
        init.set_method(request.method().as_str());
        init.set_redirect(RequestRedirect::Manual);
        init.set_credentials(RequestCredentials::Omit);
        init.set_mode(RequestMode::Cors);
        init.set_cache(RequestCache::NoStore);
        init.set_referrer_policy(ReferrerPolicy::NoReferrer);
        let headers = web_sys::Headers::new().map_err(|_| invalid_request())?;
        for header in request.headers() {
            let value = std::str::from_utf8(header.value()).map_err(|_| invalid_request())?;
            headers
                .append(header.name(), value)
                .map_err(|_| invalid_request())?;
        }
        init.set_headers(&headers);
        if !request.body().is_empty() {
            init.set_body(&Uint8Array::new_from_slice(request.body()));
        }
        let fetch_request = Request::new_with_str_and_init(request.url().as_str(), &init)
            .map_err(|_| invalid_request())?;
        let promise = if targets_loopback(request.url()) {
            // KC-303: a loopback request names its address space (see the module documentation).
            let space = RequestInit::new();
            js_sys::Reflect::set(
                &space,
                &JsValue::from_str(TARGET_ADDRESS_SPACE),
                &JsValue::from_str(LOOPBACK_SPACE),
            )
            .map_err(|_| invalid_request())?;
            window()?.fetch_with_request_and_init(&fetch_request, &space)
        } else {
            window()?.fetch_with_request(&fetch_request)
        };
        // A rejected `fetch` is a network failure, a CORS refusal or a policy refusal by the
        // browser; script cannot tell them apart, and its message is not kept (SEC-040).
        let response: Response = JsFuture::from(promise)
            .await
            .map_err(|_| network(error_code!("network.fetch_failed")))?
            .dyn_into()
            .map_err(|_| browser_error(error_code!("browser.unexpected_value")))?;
        if response.type_() == ResponseType::Opaqueredirect {
            return Err(Error::new(
                Category::Unsupported,
                error_code!("http.redirect_hidden_by_browser"),
            ));
        }
        let read = response_headers(header_pairs(&response.headers())?);
        if read.dropped > 0
            && let Some(logger) = &self.logger
        {
            // How many, never which: a name or a value may carry data (SEC-040).
            logger.log(
                Record::new(Level::Warn, text!("response header dropped"))
                    .with_fact(text!("count"), read.dropped),
            );
        }
        let headers = read.headers;
        let reader = match response.body() {
            Some(stream) => Some(
                ReadableStreamDefaultReader::new(&stream)
                    .map_err(|_| browser_error(error_code!("browser.stream_locked")))?,
            ),
            None => None,
        };
        Ok(HttpResponse {
            status: response.status(),
            headers,
            body: Box::new(WebBody { reader }),
        })
    }
}

impl HttpClient for WebHttpClient {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(self.execute(request))
    }
}

fn invalid_request() -> Error {
    Error::new(Category::InvalidInput, error_code!("http.request_invalid"))
}

const fn network(code: ErrorCode) -> Error {
    Error::new(Category::Network, code)
}

/// The response headers that CORS lets script read, as name and value pairs; what the port
/// refuses is dropped by [`crate::headers::response_headers`].
fn header_pairs(headers: &web_sys::Headers) -> Result<Vec<(String, String)>, Error> {
    let unexpected = || browser_error(error_code!("browser.unexpected_value"));
    let mut out = Vec::new();
    let Some(entries) = js_sys::try_iter(headers).map_err(|_| unexpected())? else {
        return Ok(out);
    };
    for entry in entries {
        let pair: js_sys::Array = entry
            .map_err(|_| unexpected())?
            .dyn_into()
            .map_err(|_| unexpected())?;
        let name = pair.get(0).as_string().ok_or_else(unexpected)?;
        let value = pair.get(1).as_string().ok_or_else(unexpected)?;
        out.push((name, value));
    }
    Ok(out)
}

/// A response body read from the stream's reader.
struct WebBody {
    reader: Option<ReadableStreamDefaultReader>,
}

impl BodyStream for WebBody {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async move {
            let Some(reader) = &self.reader else {
                return Ok(None);
            };
            loop {
                let result: ReadableStreamReadResult = JsFuture::from(reader.read())
                    .await
                    .map_err(|_| network(error_code!("network.body")))?
                    .unchecked_into();
                if result.get_done().unwrap_or(true) {
                    self.reader = None;
                    return Ok(None);
                }
                let chunk: Uint8Array = result
                    .get_value()
                    .dyn_into()
                    .map_err(|_| browser_error(error_code!("browser.unexpected_value")))?;
                if chunk.length() > 0 {
                    return Ok(Some(chunk.to_vec()));
                }
            }
        })
    }
}

/// The browser's time zone and clock (ARC-072): `Date.prototype.getTimezoneOffset` at the
/// instant, which follows the system's time zone and its daylight saving time, and the hour cycle
/// `Intl.DateTimeFormat` resolves for an hour in the browser's locale (`hourCycle`, or `hour12`
/// where a browser gives only that).
#[derive(Clone, Copy, Debug, Default)]
pub struct BrowserTimeFormat;

impl LocalTimeFormat for BrowserTimeFormat {
    fn offset_minutes(&self, at: UtcTime) -> Option<i32> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "milliseconds since the epoch are exact in a double for 285 000 years"
        )]
        let millis = at.millis_since_epoch() as f64;
        let date = js_sys::Date::new(&JsValue::from_f64(millis));
        offset_of_timezone_offset(date.get_timezone_offset())
    }

    fn clock_hours(&self) -> Option<ClockHours> {
        let options = js_sys::Object::new();
        js_sys::Reflect::set(
            &options,
            &JsValue::from_str("hour"),
            &JsValue::from_str("numeric"),
        )
        .ok()?;
        let resolved =
            js_sys::Intl::DateTimeFormat::new(&js_sys::Array::new(), &options).resolved_options();
        let member = |name: &str| js_sys::Reflect::get(&resolved, &JsValue::from_str(name)).ok();
        if let Some(cycle) = member("hourCycle").and_then(|value| value.as_string()) {
            return ClockHours::of_hour_cycle(&cycle);
        }
        member("hour12")
            .and_then(|value| value.as_bool())
            .map(|twelve| {
                if twelve {
                    ClockHours::Twelve
                } else {
                    ClockHours::TwentyFour
                }
            })
    }
}

/// `Date.now()` for wall-clock time and `performance.now()` for monotonic time.
#[derive(Clone, Copy, Debug, Default)]
pub struct BrowserClock;

impl Clock for BrowserClock {
    fn now_utc(&self) -> UtcTime {
        UtcTime::from_millis_since_epoch(float_to_i64(js_sys::Date::now()))
    }

    fn monotonic(&self) -> MonotonicTime {
        // Milliseconds with a fractional part; a page without `performance` falls back to the
        // wall clock, which every supported browser makes unnecessary.
        let millis = web_sys::window()
            .and_then(|window| window.performance())
            .map_or_else(js_sys::Date::now, |performance| performance.now());
        let nanos = float_to_i64(millis * 1_000_000.0);
        MonotonicTime::from_nanos(u64::try_from(nanos).unwrap_or(0))
    }

    /// Sleeps through `setTimeout`, in whole milliseconds rounded up. The deadline is taken on
    /// this clock's own reading when `sleep` is called, and the future completes only once
    /// [`Clock::monotonic`] has reached it, checked again after every timeout, so a timeout that
    /// fires a little early sleeps again for the rest. A browser may fire it much later: it slows
    /// the timers of a hidden tab. Dropping the future clears the timeout. A page without a
    /// window, where no timeout can be set, waits on later browser tasks instead.
    fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()> {
        let clock = *self;
        let deadline = clock.monotonic().saturating_add(duration);
        Box::pin(async move {
            if deadline <= clock.monotonic() {
                // Due already: complete on a later turn, not in this poll (the port's rule for
                // zero). The wake-up is given now, inside this poll, so that a sleep dropped
                // afterwards leaves none behind.
                PendOnce(false).await;
            }
            loop {
                let left = deadline.saturating_duration_since(clock.monotonic());
                if left.is_zero() {
                    return;
                }
                timeout(left).await;
            }
        })
    }
}

/// Pending once, waking its task at once, then ready.
struct PendOnce(bool);

impl Future for PendOnce {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            context.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

/// The longest delay `setTimeout` takes as it is: a longer one fires at once (a signed 32-bit
/// count of milliseconds). A longer sleep waits this long and looks again.
const MAX_TIMEOUT_MS: i32 = i32::MAX;

/// The whole milliseconds of `left`, rounded up, at most [`MAX_TIMEOUT_MS`].
fn timeout_millis(left: Duration) -> i32 {
    i32::try_from(left.as_nanos().div_ceil(1_000_000)).unwrap_or(MAX_TIMEOUT_MS)
}

/// A timeout set with `setTimeout`, cleared when this is dropped, whether it fired or not.
struct SetTimeout {
    window: web_sys::Window,
    handle: i32,
}

impl Drop for SetTimeout {
    fn drop(&mut self) {
        self.window.clear_timeout_with_handle(self.handle);
    }
}

/// Completes after a `setTimeout` of about `left`, or on a later browser task where none can be
/// set. Dropping it before it completes clears the timeout.
async fn timeout(left: Duration) {
    let Ok(window) = window() else {
        next_task().await;
        return;
    };
    let mut set: Option<SetTimeout> = None;
    let promise = Promise::new(&mut |resolve, _reject| {
        if let Ok(handle) = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, timeout_millis(left))
        {
            set = Some(SetTimeout {
                window: window.clone(),
                handle,
            });
        }
    });
    if set.is_none() {
        next_task().await;
        return;
    }
    // `set` lives until the promise settles or this future is dropped; either way it is cleared.
    let _ = JsFuture::from(promise).await;
    drop(set);
}

/// Converts a float to an integer. `as` from float to integer saturates at the bounds and maps
/// `NaN` to zero, which is the wanted behavior for a clock reading.
fn float_to_i64(value: f64) -> i64 {
    value as i64
}

/// `crypto.getRandomValues`.
#[derive(Clone, Copy, Debug, Default)]
pub struct BrowserRandom;

impl Random for BrowserRandom {
    fn fill(&self, buffer: &mut [u8]) -> Result<(), Error> {
        let unavailable = || browser_error(error_code!("random.unavailable"));
        let crypto = window()?.crypto().map_err(|_| unavailable())?;
        for chunk in buffer.chunks_mut(MAX_RANDOM_CHUNK) {
            crypto
                .get_random_values_with_u8_array(chunk)
                .map_err(|_| unavailable())?;
        }
        Ok(())
    }
}

/// Runs tasks on the browser's event loop. A task starts, and [`Spawner::yield_now`] resumes, in
/// a new browser *task* posted through a `MessageChannel`, not in a microtask: microtasks run
/// before the page renders, so yielding through them would never let a frame through (ARC-042).
/// A `MessageChannel` message is used rather than `setTimeout(0)`, which browsers clamp to at
/// least 4 ms once timeouts nest.
#[derive(Clone, Copy, Debug, Default)]
pub struct BrowserSpawner;

impl Spawner for BrowserSpawner {
    fn spawn(&self, task: BoxFuture<'static, ()>) -> Result<(), Error> {
        js_sys::futures::spawn_local(async move {
            next_task().await;
            task.await;
        });
        Ok(())
    }

    fn yield_now(&self) -> BoxFuture<'static, ()> {
        Box::pin(next_task())
    }
}

/// Completes in a later browser task.
async fn next_task() {
    let Ok(channel) = web_sys::MessageChannel::new() else {
        return;
    };
    let receiver = channel.port1();
    let sender = channel.port2();
    let promise = Promise::new(&mut |resolve, _reject| {
        receiver.set_onmessage(Some(&resolve));
    });
    if sender.post_message(&JsValue::UNDEFINED).is_ok() {
        // The channel stays alive until the message has arrived, because `channel` is held by
        // this future until then.
        let _ = JsFuture::from(promise).await;
    }
    receiver.set_onmessage(None);
    drop(channel);
}
