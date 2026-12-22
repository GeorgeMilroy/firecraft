//! PRD-005: FireCraft collects and sends no telemetry, analytics, usage statistics or crash
//! reports. Two things in the repository can show part of that:
//!
//! - **The crates.** `deny.toml` bans, under `[bans] deny`, every crate of
//!   [`TELEMETRY_CRATES`], each with a reason and without `wrappers` (which would let the crate in
//!   through the crates they name) or a version (which would ban only some releases). The table
//!   lists crates whose purpose is to send such data: error and crash reporters, analytics and
//!   product-metrics clients, and the exporters that ship traces, metrics or logs to a collector or
//!   a vendor. Crates that only record or format data locally and cannot send it are not on it:
//!   `tracing`, `log`, the OpenTelemetry API and SDK (`opentelemetry`, `opentelemetry_sdk`), the
//!   local minidump writers (`crash-handler`, `minidump-writer`, `minidumper`) and the Sentry
//!   protocol types (`sentry-types`). Their uploading counterparts are.
//! - **The egress allow list.** Every host name written in the non-test code of
//!   `crates/ports/src/egress.rs`, where the allow list is defined ([`EGRESS`]), is read from the
//!   source, and none may be an analytics, telemetry or crash-report endpoint of
//!   [`TELEMETRY_ENDPOINTS`]. The check fails if it finds no `FIXED_HOSTS` there, so that moving
//!   the list cannot make it pass by reading nothing.
//!
//! What it cannot prove: that no code sends usage data to a host that is on the allow list for a
//! legitimate reason, such as a hand-written request to a Google API host that carries
//! statistics. Such code needs no telemetry crate and no new host. SEC-020 limits where requests
//! may go; what they carry is for review, and for the R part of PRD-005. Hosts that the user adds
//! at run time (`ConditionalHosts`) are not in the source and are not checked here.

use std::collections::BTreeMap;
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use super::{Finding, finding, line_of};
use crate::markers::string_literal;
use crate::repo;

pub const DENY: &str = "deny.toml";
pub const EGRESS: &str = "crates/ports/src/egress.rs";
const ID: &str = "PRD-005";

/// A crate that `deny.toml` must ban, with the reason it gives.
pub struct Banned {
    pub name: &'static str,
    pub reason: &'static str,
}

const fn ban(name: &'static str, reason: &'static str) -> Banned {
    Banned { name, reason }
}

/// The crates that send telemetry, analytics or crash reports, from crates.io. Each must be in
/// `[bans] deny` of `deny.toml`, with a reason. A family is listed member by member, because
/// `cargo deny` matches crate names exactly.
pub const TELEMETRY_CRATES: &[Banned] = &[
    // Sentry: the client and its integrations, which capture events and send them to Sentry.
    ban("sentry", "sends error and crash reports to Sentry"),
    ban(
        "sentry-core",
        "the Sentry client hub that captures and sends events",
    ),
    ban(
        "sentry-rs",
        "an older Sentry client that sends error reports",
    ),
    ban("sentry-panic", "reports panics to Sentry"),
    ban("sentry-backtrace", "attaches backtraces to Sentry reports"),
    ban(
        "sentry-contexts",
        "adds device and operating system details to Sentry reports",
    ),
    ban(
        "sentry-debug-images",
        "adds the loaded libraries to Sentry reports",
    ),
    ban("sentry-tracing", "forwards tracing events to Sentry"),
    ban("sentry-log", "forwards log records to Sentry"),
    ban("sentry-slog", "forwards slog records to Sentry"),
    ban("sentry-anyhow", "reports anyhow errors to Sentry"),
    ban("sentry-failure", "reports failure errors to Sentry"),
    ban("sentry-error-chain", "reports error-chain errors to Sentry"),
    ban("sentry-tower", "reports HTTP service errors to Sentry"),
    ban("sentry-actix", "reports actix-web errors to Sentry"),
    ban(
        "sentry-opentelemetry",
        "forwards OpenTelemetry spans to Sentry",
    ),
    ban(
        "sentry-minidump",
        "uploads native crash minidumps to Sentry",
    ),
    ban(
        "sentry-rust-minidump",
        "uploads native crash minidumps to Sentry",
    ),
    ban(
        "sentry-contrib-breakpad",
        "collects crashes for upload to Sentry",
    ),
    ban(
        "sentry-contrib-native",
        "binds the Sentry Native SDK, which uploads crash reports",
    ),
    ban(
        "sentry-contrib-native-sys",
        "binds the Sentry Native SDK, which uploads crash reports",
    ),
    ban("sentry-tauri", "reports Tauri application errors to Sentry"),
    ban(
        "tauri-plugin-sentry",
        "reports Tauri application errors to Sentry",
    ),
    ban(
        "rocket-sentry",
        "reports Rocket application errors to Sentry",
    ),
    // OpenTelemetry exporters, which ship traces, metrics and logs off the machine.
    ban(
        "opentelemetry-otlp",
        "exports telemetry to an OpenTelemetry collector",
    ),
    ban("opentelemetry-jaeger", "exports traces to Jaeger"),
    ban("opentelemetry-zipkin", "exports traces to Zipkin"),
    ban("opentelemetry-datadog", "exports traces to Datadog"),
    ban(
        "opentelemetry-application-insights",
        "exports telemetry to Azure Application Insights",
    ),
    ban("opentelemetry-aws", "exports traces to AWS X-Ray"),
    ban(
        "opentelemetry-stackdriver",
        "exports traces to Google Cloud Trace",
    ),
    ban(
        "opentelemetry-gcloud-trace",
        "exports traces to Google Cloud Trace",
    ),
    ban(
        "gcloud-observability",
        "exports traces to Google Cloud Trace",
    ),
    ban("opentelemetry-honeycomb", "exports telemetry to Honeycomb"),
    ban("opentelemetry-dynatrace", "exports telemetry to Dynatrace"),
    ban(
        "easy_init_newrelic_opentelemetry",
        "exports telemetry to New Relic",
    ),
    // Error and crash reporting services.
    ban("bugsnag", "sends error reports to Bugsnag"),
    ban(
        "lemon_bugsnag_rs",
        "sends error reports and sessions to Bugsnag",
    ),
    ban("rollbar", "sends error reports to Rollbar"),
    ban("honeybadger", "sends error reports to Honeybadger"),
    ban("crashreport", "turns a crash into a report filed on GitHub"),
    ban(
        "re_crash_handler",
        "may send panic and crash details to an analytics service",
    ),
    ban(
        "whisker-firebase-crashlytics",
        "sends crash reports to Firebase Crashlytics",
    ),
    ban(
        "nsh-firebase-crashlytics",
        "sends crash reports to Firebase Crashlytics",
    ),
    // Product analytics.
    ban("posthog", "sends product analytics to PostHog"),
    ban("posthog-rs", "sends product analytics to PostHog"),
    ban("posthog-unofficial", "sends product analytics to PostHog"),
    ban("posthog514client-rs", "sends product analytics to PostHog"),
    ban("better-posthog", "sends product analytics to PostHog"),
    ban("tauri-plugin-posthog", "sends product analytics to PostHog"),
    ban(
        "tauri-plugin-better-posthog",
        "sends product analytics to PostHog",
    ),
    ban("segment", "sends analytics events to Segment"),
    ban("analytics", "sends analytics events to Segment"),
    ban("segment-analytics", "sends analytics events to Segment"),
    ban("amplitude", "sends analytics events to Amplitude"),
    ban("amplitude-rs", "sends analytics events to Amplitude"),
    ban("mixpanel", "sends analytics events to Mixpanel"),
    ban("mixpanel-rs", "sends analytics events to Mixpanel"),
    ban(
        "tauri-plugin-mixpanel",
        "sends analytics events to Mixpanel",
    ),
    ban("tauri-plugin-aptabase", "sends usage analytics to Aptabase"),
    ban(
        "whisker-firebase-analytics",
        "sends events to Google Analytics for Firebase",
    ),
    ban(
        "nsh-firebase-analytics",
        "sends events to Google Analytics for Firebase",
    ),
    // Google Analytics clients: FireCraft has no reason to talk to Analytics at all.
    ban("google-analytics3", "a Google Analytics client"),
    ban("google-analyticsdata1_beta", "a Google Analytics client"),
    ban("google-analyticsreporting4", "a Google Analytics client"),
    ban("google-analyticsadmin1_alpha", "a Google Analytics client"),
    ban("google-analytics-api-ga4", "a Google Analytics client"),
    // Datadog.
    ban("datadog-opentelemetry", "exports telemetry to Datadog"),
    ban(
        "datadog-api-client",
        "submits metrics, logs and events to Datadog",
    ),
    ban("datadog-tracing", "sends traces to Datadog"),
    ban("datadog-logs", "sends logs to Datadog"),
    ban("datadog-statsd", "sends metrics to Datadog"),
    ban("datadog-apm", "sends traces to Datadog"),
    ban("datadog-apm-sync", "sends traces to Datadog"),
    ban("dogstatsd", "sends metrics to Datadog"),
    ban("libdd-telemetry", "sends telemetry to Datadog"),
    ban("prima_datadog", "sends metrics to Datadog"),
    // Honeycomb.
    ban("libhoney-rust", "sends events to Honeycomb"),
    ban("tracing-honeycomb", "sends traces to Honeycomb"),
    ban("eaze-tracing-honeycomb", "sends traces to Honeycomb"),
    ban("honeycomb-tracing", "sends traces to Honeycomb"),
    // New Relic.
    ban("newrelic", "an agent that sends telemetry to New Relic"),
    ban("newrelic-sys", "an agent that sends telemetry to New Relic"),
    ban("newrelic-sdk", "an agent that sends telemetry to New Relic"),
    ban(
        "newrelic-unofficial",
        "an agent that sends telemetry to New Relic",
    ),
    ban("tracing-newrelic", "sends traces to New Relic"),
    ban("metrics-exporter-newrelic", "sends metrics to New Relic"),
    ban("rocket_newrelic", "sends request telemetry to New Relic"),
    ban(
        "tokio-newrelic",
        "an agent that sends telemetry to New Relic",
    ),
    // Generic metrics senders.
    ban(
        "cadence",
        "sends metrics to a StatsD server over the network",
    ),
];

/// How an endpoint of [`TELEMETRY_ENDPOINTS`] matches a host.
#[derive(Clone, Copy, Debug)]
pub enum Pattern {
    /// The domain itself or any name under it.
    Domain(&'static str),
    /// Any host with this text in one of its labels.
    Word(&'static str),
}

/// An analytics, telemetry or crash-report endpoint, with what it is.
pub struct Endpoint {
    pub pattern: Pattern,
    pub what: &'static str,
}

const fn domain(name: &'static str, what: &'static str) -> Endpoint {
    Endpoint {
        pattern: Pattern::Domain(name),
        what,
    }
}

const fn word(text: &'static str, what: &'static str) -> Endpoint {
    Endpoint {
        pattern: Pattern::Word(text),
        what,
    }
}

/// Hosts that receive analytics, telemetry or crash reports. Words catch the many regional and
/// per-product names of one service; domains catch services whose names carry no such word.
pub const TELEMETRY_ENDPOINTS: &[Endpoint] = &[
    word("analytics", "an analytics endpoint"),
    word("telemetry", "a telemetry endpoint"),
    word("crashlytics", "Firebase Crashlytics"),
    word(
        "firebaselogging",
        "Firebase's event logging for Analytics and Performance",
    ),
    word("app-measurement", "Google Analytics for Firebase"),
    word("sentry", "Sentry error reporting"),
    word("bugsnag", "Bugsnag error reporting"),
    domain("google-analytics.com", "Google Analytics"),
    domain("analytics.google.com", "Google Analytics"),
    domain("googletagmanager.com", "Google Tag Manager"),
    domain("app-measurement.com", "Google Analytics for Firebase"),
    domain("doubleclick.net", "Google's advertising and measurement"),
    domain("firebaselogging.googleapis.com", "Firebase's event logging"),
    domain(
        "firebaselogging-pa.googleapis.com",
        "Firebase's event logging",
    ),
    domain(
        "crashlyticsreports-pa.googleapis.com",
        "Firebase Crashlytics reports",
    ),
    domain(
        "firebasecrashlyticssymbols.googleapis.com",
        "Firebase Crashlytics symbols",
    ),
    domain("play.googleapis.com", "Google's client logging (Clearcut)"),
    domain("sentry.io", "Sentry"),
    domain("rollbar.com", "Rollbar"),
    domain("honeybadger.io", "Honeybadger"),
    domain("raygun.io", "Raygun"),
    domain("posthog.com", "PostHog"),
    domain("segment.io", "Segment"),
    domain("segment.com", "Segment"),
    domain("amplitude.com", "Amplitude"),
    domain("mixpanel.com", "Mixpanel"),
    domain("aptabase.com", "Aptabase"),
    domain("datadoghq.com", "Datadog"),
    domain("datadoghq.eu", "Datadog"),
    domain("honeycomb.io", "Honeycomb"),
    domain("newrelic.com", "New Relic"),
    domain("nr-data.net", "New Relic"),
    domain("appcenter.ms", "Visual Studio App Center diagnostics"),
];

/// The endpoint that `host` (a name, or a wildcard entry `*.suffix`) belongs to, if any.
pub fn telemetry_endpoint(host: &str) -> Option<&'static Endpoint> {
    let host = host.trim_start_matches("*.").to_ascii_lowercase();
    TELEMETRY_ENDPOINTS
        .iter()
        .find(|endpoint| match endpoint.pattern {
            Pattern::Domain(name) => {
                host == name
                    || host
                        .strip_suffix(name)
                        .is_some_and(|rest| rest.ends_with('.'))
            }
            Pattern::Word(text) => host.split('.').any(|label| label.contains(text)),
        })
}

/// The only `wrappers` a ban may name: the banned crate, and the one crate that may name it.
///
/// Both belong to one exception, which the project's owner accepted with ADR-0019 on 2026-12-22:
/// `macro_rules_attribute` and `pastey` through `wgpu-types`, which the GPUI interface brings.
/// cargo-deny looks at the crate that names a banned one directly: `wgpu-types` names
/// `macro_rules_attribute`, and that one names `pastey`. Another pair is another decision of the
/// owner, and no telemetry crate may ever be here.
const ACCEPTED_WRAPPERS: &[(&str, &str)] = &[
    ("macro_rules_attribute", "wgpu-types"),
    ("pastey", "macro_rules_attribute"),
];

/// Whether the ban of `name` lets the crate in through `wrappers` in a way nobody accepted.
fn wrapped_beyond_the_decision(name: &str, wrappers: &[toml::Value]) -> bool {
    !wrappers.iter().all(|wrapper| {
        wrapper
            .as_str()
            .is_some_and(|wrapper| ACCEPTED_WRAPPERS.contains(&(name, wrapper)))
    })
}

/// A crate in `[bans] deny`, as far as this check reads it.
struct Entry {
    reason: String,
    /// Wrappers or a version requirement: the ban does not cover every use or every release.
    narrowed: Option<&'static str>,
}

/// The entries of `[bans] deny`, by crate name.
fn deny_entries(table: &toml::Table) -> BTreeMap<String, Entry> {
    let mut entries = BTreeMap::new();
    let list = table
        .get("bans")
        .and_then(|bans| bans.get("deny"))
        .and_then(toml::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for item in list {
        let (spec, reason, wrappers) = match item {
            toml::Value::String(spec) => (spec.as_str(), "", [].as_slice()),
            toml::Value::Table(entry) => (
                entry
                    .get("crate")
                    .or_else(|| entry.get("name"))
                    .and_then(toml::Value::as_str)
                    .unwrap_or_default(),
                entry
                    .get("reason")
                    .and_then(toml::Value::as_str)
                    .unwrap_or_default(),
                entry
                    .get("wrappers")
                    .and_then(toml::Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            ),
            _ => continue,
        };
        let (name, version) = match spec.split_once('@') {
            Some((name, version)) => (name, Some(version)),
            None => (spec, None),
        };
        let narrowed = if wrapped_beyond_the_decision(name, wrappers) {
            Some("names `wrappers`, which let the crate in through them")
        } else if version.is_some() {
            Some("names a version, so other releases are not banned")
        } else {
            None
        };
        entries.insert(
            name.to_owned(),
            Entry {
                reason: reason.trim().to_owned(),
                narrowed,
            },
        );
    }
    entries
}

/// Checks that `deny.toml` bans every crate of `required`, completely and with a reason.
pub fn check_bans(deny: &str, required: &[Banned]) -> Vec<Finding> {
    check_bans_for(deny, required, ID)
}

/// [`check_bans`] for the crates another requirement bans, its findings under `requirement`.
pub fn check_bans_for(deny: &str, required: &[Banned], requirement: &'static str) -> Vec<Finding> {
    let mut out = Vec::new();
    let table: toml::Table = match deny.parse() {
        Ok(table) => table,
        Err(error) => {
            out.push(finding(
                DENY,
                1,
                requirement,
                format!("not valid TOML: {error}"),
            ));
            return out;
        }
    };
    let entries = deny_entries(&table);
    let bans_line = line_of(deny, "[bans]");
    for banned in required {
        let quoted = format!("\"{}\"", banned.name);
        match entries.get(banned.name) {
            None => out.push(finding(
                DENY,
                bans_line,
                requirement,
                format!(
                    "`[bans] deny` does not ban `{}`, which {}; add `{{ crate = \"{}\", reason = \
                     \"…\" }}`",
                    banned.name, banned.reason, banned.name
                ),
            )),
            Some(entry) if entry.reason.is_empty() => out.push(finding(
                DENY,
                line_of(deny, &quoted),
                requirement,
                format!("the ban of `{}` gives no reason", banned.name),
            )),
            Some(Entry {
                narrowed: Some(how),
                ..
            }) => out.push(finding(
                DENY,
                line_of(deny, &quoted),
                requirement,
                format!("the ban of `{}` {how}", banned.name),
            )),
            Some(_) => {}
        }
    }
    out
}

/// Whether a string is written like a host name: dot-separated labels of lower-case letters,
/// digits and hyphens, the first possibly `*`, ending in a label with a letter.
fn looks_like_host(text: &str) -> bool {
    let labels: Vec<&str> = text.split('.').collect();
    labels.len() >= 2
        && labels.iter().enumerate().all(|(index, label)| {
            (index == 0 && *label == "*")
                || (!label.is_empty()
                    && label.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                    }))
        })
        && labels
            .last()
            .is_some_and(|last| last.bytes().any(|byte| byte.is_ascii_lowercase()))
}

/// Whether an attribute's tokens are exactly `cfg(test)`.
fn is_cfg_test(attribute: &TokenStream) -> bool {
    attribute.to_string().replace(' ', "") == "cfg(test)"
}

/// Collects the host-like string literals of `tokens`, skipping attributes (doc comments
/// included) and every item marked `#[cfg(test)]`.
fn collect_hosts(tokens: TokenStream, out: &mut Vec<(String, usize)>) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut index = 0_usize;
    let mut skip_item = false;
    while let Some(token) = tokens.get(index) {
        index = index.saturating_add(1);
        match token {
            TokenTree::Punct(punct) if punct.as_char() == '#' => {
                // An outer attribute (`#[…]`) or an inner one (`#![…]`): never a host, and
                // `#[cfg(test)]` marks the next item as test code.
                if let Some(TokenTree::Punct(bang)) = tokens.get(index)
                    && bang.as_char() == '!'
                {
                    index = index.saturating_add(1);
                }
                if let Some(TokenTree::Group(group)) = tokens.get(index)
                    && group.delimiter() == Delimiter::Bracket
                {
                    if is_cfg_test(&group.stream()) {
                        skip_item = true;
                    }
                    index = index.saturating_add(1);
                }
            }
            // A test item ends with its body or with `;`.
            TokenTree::Group(group) if skip_item && group.delimiter() == Delimiter::Brace => {
                skip_item = false;
            }
            TokenTree::Punct(punct) if skip_item && punct.as_char() == ';' => skip_item = false,
            _ if skip_item => {}
            TokenTree::Group(group) => collect_hosts(group.stream(), out),
            TokenTree::Literal(literal) => {
                if let Some(text) = string_literal(&literal.to_string())
                    && looks_like_host(&text)
                {
                    out.push((text, literal.span().start().line));
                }
            }
            _ => {}
        }
    }
}

/// The host names written in the non-test code of the egress policy, with their lines. Fails
/// when the source does not define `FIXED_HOSTS`, so that the list cannot move away unnoticed.
pub fn allow_list_hosts(source: &str) -> Result<Vec<(String, usize)>, String> {
    let tokens = TokenStream::from_str(source)
        .map_err(|error| format!("{EGRESS}: cannot tokenize as Rust: {error}"))?;
    if !defines(tokens.clone(), "FIXED_HOSTS") {
        return Err(format!(
            "{EGRESS} defines no `FIXED_HOSTS`: the rules of PRD-005 read the egress allow list \
             from there; update EGRESS in xtask/src/rules/telemetry.rs if it moved"
        ));
    }
    let mut hosts = Vec::new();
    collect_hosts(tokens, &mut hosts);
    Ok(hosts)
}

/// Whether the top level of `tokens` has `const <name>`.
fn defines(tokens: TokenStream, name: &str) -> bool {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    tokens.windows(2).any(|pair| {
        matches!(pair, [TokenTree::Ident(keyword), TokenTree::Ident(ident)]
            if keyword == "const" && ident == name)
    })
}

/// Checks the hosts of the allow list against [`TELEMETRY_ENDPOINTS`].
pub fn check_hosts(path: &str, hosts: &[(String, usize)]) -> Vec<Finding> {
    hosts
        .iter()
        .filter_map(|(host, line)| {
            telemetry_endpoint(host).map(|endpoint| {
                finding(
                    path,
                    *line,
                    ID,
                    format!(
                        "`{host}` is {}; FireCraft sends no telemetry, analytics or crash \
                         reports, so it never belongs on the egress allow list",
                        endpoint.what
                    ),
                )
            })
        })
        .collect()
}

pub fn run() -> Result<Vec<Finding>, String> {
    let mut out = check_bans(&repo::read(DENY)?, TELEMETRY_CRATES);
    let hosts = allow_list_hosts(&repo::read(EGRESS)?)?;
    out.extend(check_hosts(EGRESS, &hosts));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        Banned, TELEMETRY_CRATES, TELEMETRY_ENDPOINTS, allow_list_hosts, check_bans, check_hosts,
        run, telemetry_endpoint,
    };
    use crate::repo;
    use firecraft_testkit::covers;

    fn strings(found: &[super::Finding]) -> Vec<String> {
        found.iter().map(ToString::to_string).collect()
    }

    const REQUIRED: &[Banned] = &[
        Banned {
            name: "sentry",
            reason: "sends reports",
        },
        Banned {
            name: "posthog",
            reason: "sends analytics",
        },
    ];

    const DENY: &str = "[bans]\nwildcards = \"deny\"\ndeny = [\n\
        { crate = \"sentry\", reason = \"sends error reports\" },\n\
        { crate = \"posthog\", reason = \"sends analytics\" },\n]\n";

    #[test]
    fn every_listed_crate_is_banned_with_a_reason() {
        covers!("PRD-005");
        assert_eq!(strings(&check_bans(DENY, REQUIRED)), Vec::<String>::new());
        let lost = DENY.replace(
            "{ crate = \"posthog\", reason = \"sends analytics\" },\n",
            "",
        );
        assert_eq!(
            strings(&check_bans(&lost, REQUIRED)),
            [
                "deny.toml:1: `[bans] deny` does not ban `posthog`, which sends analytics; add `{ \
                 crate = \"posthog\", reason = \"…\" }` [PRD-005]"
            ]
        );
        let bare = DENY.replace(", reason = \"sends analytics\"", "");
        assert_eq!(
            strings(&check_bans(&bare, REQUIRED)),
            ["deny.toml:5: the ban of `posthog` gives no reason [PRD-005]"]
        );
        let as_string = DENY.replace(
            "{ crate = \"posthog\", reason = \"sends analytics\" }",
            "\"posthog\"",
        );
        assert_eq!(check_bans(&as_string, REQUIRED).len(), 1);
        let wrapped = DENY.replace(
            "reason = \"sends analytics\"",
            "reason = \"x\", wrappers = [\"y\"]",
        );
        assert_eq!(
            strings(&check_bans(&wrapped, REQUIRED)),
            [
                "deny.toml:5: the ban of `posthog` names `wrappers`, which let the crate in \
                 through them [PRD-005]"
            ]
        );
        let versioned = DENY.replace("\"posthog\"", "\"posthog@0.2\"");
        assert_eq!(check_bans(&versioned, REQUIRED).len(), 1);
    }

    #[test]
    fn only_the_two_accepted_wrappers_pass() {
        covers!("PRD-005");
        let required = &[Banned {
            name: "pastey",
            reason: "is a fork of paste",
        }];
        let deny = |name: &str, wrappers: &str| {
            format!(
                "[bans]\ndeny = [\n{{ crate = \"{name}\", reason = \"x\", wrappers = {wrappers} }},\n]\n"
            )
        };
        let accepted = deny("pastey", "[\"macro_rules_attribute\"]");
        assert_eq!(
            strings(&check_bans(&accepted, required)),
            Vec::<String>::new()
        );
        for wrappers in [
            "[\"wgpu-types\"]",
            "[\"macro_rules_attribute\", \"serde\"]",
            "[1]",
        ] {
            let found = check_bans(&deny("pastey", wrappers), required);
            assert_eq!(found.len(), 1, "{wrappers}");
        }
        // The pair is accepted for its own crate only.
        let other = deny("posthog", "[\"macro_rules_attribute\"]");
        assert_eq!(check_bans(&other, &REQUIRED[1..]).len(), 1);
        for (name, wrapper) in super::ACCEPTED_WRAPPERS {
            for telemetry in TELEMETRY_CRATES {
                assert!(telemetry.name != *name && telemetry.name != *wrapper);
            }
        }
    }

    #[test]
    fn the_ban_list_has_no_duplicates_and_spares_local_crates() {
        covers!("PRD-005");
        let mut names: Vec<&str> = TELEMETRY_CRATES.iter().map(|banned| banned.name).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "a crate is listed twice");
        for local in [
            "tracing",
            "log",
            "opentelemetry",
            "opentelemetry_sdk",
            "crash-handler",
            "minidump-writer",
            "sentry-types",
        ] {
            assert!(!names.contains(&local), "{local} only records locally");
        }
        assert!(
            TELEMETRY_CRATES
                .iter()
                .all(|banned| !banned.reason.is_empty())
        );
    }

    #[test]
    fn the_real_deny_toml_loses_no_ban() {
        covers!("PRD-005");
        // Each entry the check names, removed in turn from the real file, is reported.
        let deny = repo::read("deny.toml").unwrap();
        for banned in TELEMETRY_CRATES {
            let line = deny
                .lines()
                .find(|line| line.contains(&format!("crate = \"{}\"", banned.name)))
                .unwrap_or_else(|| panic!("{} is not banned in deny.toml", banned.name));
            let without = deny.replacen(&format!("{line}\n"), "", 1);
            let found = strings(&check_bans(&without, TELEMETRY_CRATES));
            assert_eq!(found.len(), 1, "{}: {found:?}", banned.name);
            assert!(
                found[0].contains(&format!("does not ban `{}`", banned.name)),
                "{found:?}"
            );
        }
    }

    #[test]
    fn telemetry_hosts_are_recognized_and_api_hosts_are_not() {
        covers!("PRD-005");
        for host in [
            "www.google-analytics.com",
            "google-analytics.com",
            "analytics.google.com",
            "region1.analytics.google.com",
            "www.googletagmanager.com",
            "firebaselogging-pa.googleapis.com",
            "firebaselogging.googleapis.com",
            "app-measurement.com",
            "crashlyticsreports-pa.googleapis.com",
            "firebasecrashlyticssymbols.googleapis.com",
            "settings.crashlytics.com",
            "o1.ingest.sentry.io",
            "*.sentry.io",
            "api.segment.io",
            "eu.posthog.com",
            "http-intake.logs.datadoghq.com",
            "telemetry.example.org",
        ] {
            assert!(telemetry_endpoint(host).is_some(), "{host}");
        }
        for host in [
            "firestore.googleapis.com",
            "oauth2.googleapis.com",
            "firebaseio.com",
            "*.firebasedatabase.app",
            "storage.googleapis.com",
            "api.github.com",
            "mysegment.com",
        ] {
            assert!(telemetry_endpoint(host).is_none(), "{host}");
        }
        assert!(!TELEMETRY_ENDPOINTS.is_empty());
    }

    const EGRESS: &str = r##"
//! Hosts: `analytics.google.com` in a comment is not a host.
/// The fixed hosts.
pub const FIXED_HOSTS: &[&str] = &["firestore.googleapis.com", "oauth2.googleapis.com"];
const WILDCARD_PATTERNS: &[&str] = &["*.firebaseio.com"];
const LOG_OTHER: &str = "other";
fn release() -> &'static str { r#"api.github.com"# }
#[cfg(test)]
mod tests {
    const SAMPLE: &str = "www.google-analytics.com";
}
#[cfg(test)]
const ALSO_TEST: &str = "sentry.io";
"##;

    #[test]
    fn the_allow_list_is_read_from_the_non_test_code() {
        covers!("PRD-005");
        let hosts = allow_list_hosts(EGRESS).unwrap();
        let names: Vec<&str> = hosts.iter().map(|(host, _)| host.as_str()).collect();
        assert_eq!(
            names,
            [
                "firestore.googleapis.com",
                "oauth2.googleapis.com",
                "*.firebaseio.com",
                "api.github.com"
            ]
        );
        assert_eq!(strings(&check_hosts("e.rs", &hosts)), Vec::<String>::new());
        let added = EGRESS.replace(
            "\"oauth2.googleapis.com\"]",
            "\"oauth2.googleapis.com\",\n    \"firebaselogging-pa.googleapis.com\"]",
        );
        let hosts = allow_list_hosts(&added).unwrap();
        assert_eq!(
            strings(&check_hosts("e.rs", &hosts)),
            [
                "e.rs:5: `firebaselogging-pa.googleapis.com` is Firebase's event logging for \
                 Analytics and Performance; FireCraft sends no telemetry, analytics or crash \
                 reports, so it never belongs on the egress allow list [PRD-005]"
            ]
        );
        let moved = EGRESS.replace("FIXED_HOSTS", "HOSTS");
        assert!(allow_list_hosts(&moved).is_err());
    }

    #[test]
    fn the_repository_bans_telemetry_crates_and_allows_no_telemetry_host() {
        covers!("PRD-005");
        let hosts = allow_list_hosts(&repo::read(super::EGRESS).unwrap()).unwrap();
        assert!(
            hosts
                .iter()
                .any(|(host, _)| host == "firestore.googleapis.com"),
            "{hosts:?}"
        );
        let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(found, Vec::<String>::new());
    }
}
