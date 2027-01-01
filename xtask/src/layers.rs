//! `cargo xtask layers`: the crate layering rules of ARC-010, ARC-011 and ARC-014, checked against
//! the dependency graph that `cargo metadata --all-features` reports, so that a dependency
//! reached only through a non-default feature is checked too.
//!
//! The rules, with the tables below as their only source:
//!
//! - A layered crate (L0 to L6) depends only on layered crates of a strictly lower layer.
//! - An adapter depends only on `model` and `ports`.
//! - Only apps depend on adapters, and each app only on the adapter of its platform. The CLI does
//!   not depend on `ui` or `ui-core`.
//! - `firecraft-testkit` may be a dev-dependency of any crate, and a normal dependency of none, so
//!   that no release build contains it (ARC-091). The test kit itself may depend on layered crates,
//!   and its own tests on the desktop adapter: the emulator harness is proven with the app's HTTP
//!   client (QA-058).
//! - Nothing depends on an app or on xtask.
//! - A crate may be a dev-dependency of itself: cargo accepts it, and it is the usual way for a
//!   crate's tests to turn on its own test-support feature.
//! - Interface libraries (ARC-011): `ui` may depend on them; so may the test kit, whose interface
//!   test harness needs the toolkit's test library, but only through an optional dependency,
//!   behind a feature that only tests turn on; the desktop and browser apps may depend directly
//!   on `eframe` alone, which starts the application frame, and, while the interface on GPUI is
//!   not released, each on its crates of [`UNRELEASED_FRAME`], behind its feature of
//!   [`UNRELEASED_FEATURES`]. No other crate may depend on one,
//!   directly or through another crate. The rule covers normal and build dependencies,
//!   transitively. A direct dev-dependency on an interface library is refused everywhere except
//!   in `ui`, the two interface apps and the test kit.
//! - `model` (ARC-014): every crate it reaches through normal and build dependencies is on an
//!   explicit allow list, so that nothing which performs I/O, reads the clock or generates
//!   randomness gets in unreviewed. Its dev-dependencies have an allow list of their own, so that
//!   a test-only crate does not become allowed in the build.
//! - Networking (ARC-021): only the platform adapters name a networking library as a normal or
//!   build dependency: the desktop one the native libraries of [`NATIVE_NETWORKING`], the browser
//!   one the bindings of [`BROWSER_BINDINGS`]. No other crate builds a library of
//!   [`NATIVE_NETWORKING`] through other crates either: the resolved graph is walked through
//!   normal and build dependencies, transitively, as for the interface libraries. The walk does
//!   not go below another workspace crate (which is checked on its own), below an interface
//!   library (ARC-011 governs those, and the toolkit reaches a D-Bus client and an event loop on
//!   Linux), or below `tokio`: `cargo metadata` unifies features across the workspace, so once the
//!   desktop adapter turns on `tokio`'s networking, every crate that uses `tokio` appears to reach
//!   `mio` and `socket2` through it. `tokio`'s networking is allowed only in the crates of
//!   [`TOKIO_NET_ALLOWED`], each with the features named there, and its socket constructors are
//!   banned in `clippy.toml`. The system crates of [`SYSTEM_SOCKETS`], which offer safe socket
//!   calls, may not be named outside the desktop adapter; they are not followed through other
//!   crates, which use them for files and
//!   processes. No crate's manifest, and nothing in the resolved graph, turns on a feature of the
//!   `windows` crate under `Networking` or `Web` ([`WINDOWS_NETWORKING`]), whose Windows Runtime
//!   socket and HTTP classes are safe to call. Dev-dependencies and the test kit are exempt from
//!   the rest.
//! - Test-only code (ARC-091): no normal or build dependency declared in a workspace manifest
//!   turns on a feature of [`TEST_ONLY_FEATURES`], and none of them is in the default feature set
//!   of its crate. The declarations are read from `cargo metadata`; the resolved features of each
//!   shipped app ([`RELEASE_BUILDS`]) are then read from `cargo tree`, which resolves features
//!   for one package and one target as its build does, to prove that none of those features and
//!   no `firecraft-testkit` reaches a release build. (`cargo metadata` cannot show this: its
//!   resolve unifies the features of every workspace member, dev-dependencies included.)
//! - A program that is not released yet (ARC-091): it needs a feature of [`UNRELEASED_FEATURES`],
//!   which is held to the same rules as the test-only ones, so that a build or a package without
//!   that feature does not hold it; every other program of a shipped app must be one of
//!   [`crate::package::PROGRAMS`] or the app itself. No release build holds the interface or the
//!   toolkit of such a program ([`UNRELEASED_PACKAGES`]). Trunk builds the browser app from a page
//!   and a configuration of its own, which could turn a feature on that `cargo tree` is not asked
//!   for: neither may name any.
//! - Every workspace crate inherits the workspace lints (`[lints] workspace = true`). Cargo only
//!   warns when it does not, and the lints then silently stop applying (ARC-002, ARC-004).
//!
//! The layering rules apply to dev-dependencies too, except where stated: a test that needs an
//! adapter belongs in an app.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use serde_json::Value;

use crate::{process, repo};

/// Which part of the architecture a workspace crate belongs to (spec 002, section 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A layered crate, L0 to L6.
    Layer(u8),
    /// A platform adapter.
    Adapter(Platform),
    /// The test kit.
    TestKit,
    /// A composition root.
    App {
        /// The only adapter it may depend on.
        platform: Platform,
        /// Whether it shows the interface, and so may depend on `ui` and start the frame.
        interface: bool,
    },
    /// Project automation.
    Tool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Native,
    Web,
}

/// The layer of the part of the interface that draws nothing (`ui-core`), and the lowest one the
/// CLI may not use.
const CORE: u8 = 5;
/// The layer of the interface drawn with a toolkit (`ui`): the only one that may use an interface
/// library.
const TOOLKIT: u8 = 6;

/// Every workspace crate and its place in the architecture. A crate missing here fails the check,
/// so that a new crate cannot appear without a decision about its layer.
pub const CRATES: &[(&str, Kind)] = &[
    ("firecraft-model", Kind::Layer(0)),
    ("firecraft-i18n", Kind::Layer(0)),
    ("firecraft-ports", Kind::Layer(1)),
    ("firecraft-auth", Kind::Layer(2)),
    ("firecraft-clients", Kind::Layer(2)),
    ("firecraft-store", Kind::Layer(3)),
    ("firecraft-engine", Kind::Layer(4)),
    ("firecraft-ui-core", Kind::Layer(CORE)),
    ("firecraft-ui", Kind::Layer(TOOLKIT)),
    // The GPUI interface that replaces `firecraft-ui` (ADR-0019). Both are at the top, so neither
    // can depend on the other.
    ("firecraft-gui", Kind::Layer(TOOLKIT)),
    ("firecraft-platform-native", Kind::Adapter(Platform::Native)),
    ("firecraft-platform-web", Kind::Adapter(Platform::Web)),
    ("firecraft-testkit", Kind::TestKit),
    (
        "firecraft",
        Kind::App {
            platform: Platform::Native,
            interface: true,
        },
    ),
    (
        "firecraft-web",
        Kind::App {
            platform: Platform::Web,
            interface: true,
        },
    ),
    (
        "firecraft-cli",
        Kind::App {
            platform: Platform::Native,
            interface: false,
        },
    ),
    ("xtask", Kind::Tool),
];

const TESTKIT: &str = "firecraft-testkit";
const MODEL: &str = "firecraft-model";

/// The one interface library the interface apps may name directly: it starts the frame.
const APP_FRAME: &str = "eframe";

/// The interface libraries that start the frame of the interface on GPUI (ADR-0019), which only the
/// app for each platform may name, as optional dependencies that nothing but its feature
/// of [`UNRELEASED_FEATURES`], or a feature that includes it, turns on. Not the toolkit's own
/// choice of platform (`gpui_platform`): it also names the browser's.
const UNRELEASED_FRAME: &[(Platform, &[&str])] = &[
    (
        Platform::Native,
        &["gpui", "gpui_platform_macos", "gpui_platform_windows"],
    ),
    // The page is handed its platform: the one for the browser cannot be locked beside egui.
    (Platform::Web, &["gpui"]),
];

/// Whether an app of `platform` may name `library` behind its feature of [`UNRELEASED_FEATURES`].
fn is_unreleased_frame(platform: Platform, library: &str) -> bool {
    UNRELEASED_FRAME
        .iter()
        .any(|(of, libraries)| *of == platform && libraries.contains(&library))
}

/// Interface libraries (ARC-011): crates that draw an interface, or embed a browser to draw one.
///
/// This is a deny list: a toolkit missing from it is not recognized, so the list names the other
/// Rust toolkits and webviews as well as egui's family, to keep the rule from being bypassed by
/// switching toolkit. It would become an allow list if every external dependency of the crates
/// below `ui` had to be reviewed and named, as `model`'s are (ARC-014); that review is the cost
/// such a list would carry for every new dependency of every layer.
pub const INTERFACE_LIBRARIES: &[&str] = &[
    // egui and its parts
    "egui",
    "eframe",
    "egui_tiles",
    "egui_extras",
    "egui_kittest",
    "egui-wgpu",
    "egui-winit",
    "egui_glow",
    "epaint",
    "winit",
    "wgpu",
    "glow",
    // GPUI and its parts (ADR-0019)
    "gpui",
    "gpui_platform",
    "gpui_platform_apple",
    "gpui_platform_ios",
    "gpui_platform_linux",
    "gpui_platform_macos",
    "gpui_platform_web",
    "gpui_platform_windows",
    "gpui_renderer_d3d11",
    "gpui_renderer_wgpu",
    // other toolkits
    "iced",
    "slint",
    "gtk",
    "gtk4",
    "druid",
    "fltk",
    "dioxus",
    "leptos",
    "yew",
    // webviews, which ARC-001 also forbids
    "tauri",
    "wry",
    "webview2-com",
    "web-view",
];

/// Crates that embed or bind a web-page renderer, which the app must never contain (ARC-001,
/// CON-080). A list cannot name every such crate: a renderer under another name passes it, so
/// every new dependency is also read when it is added. Besides the shells (`tauri`, `wry`,
/// `web-view`), the list names the bindings to each system's renderer: WebView2 on Windows,
/// WebKitGTK on Linux and `WKWebView` on macOS, with their `-sys` crates.
pub const WEBVIEWS: &[&str] = &[
    "tauri",
    "tauri-runtime-wry",
    "wry",
    "web-view",
    "webview2-com",
    "webview2-com-sys",
    "webkit2gtk",
    "webkit2gtk-sys",
    "objc2-web-kit",
];

/// External crates that `model` may reach through normal and build dependencies (ARC-014). Each
/// entry needs a review showing that the crate, with the features `model` enables, performs no
/// I/O, reads no clock and generates no randomness. Internal crates are governed by the layer
/// rules instead.
///
/// - `zeroize` 1.9.2 with `alloc` only (no `derive`, no `serde`): it writes zeros over memory
///   the caller owns, behind an optimization barrier or as volatile writes. With these features
///   it has no dependency; it opens nothing and reads neither a clock nor a random source.
pub const MODEL_ALLOWED: &[&str] = &["zeroize"];

/// External crates that `model` may name as dev-dependencies, for its tests only.
pub const MODEL_DEV_ALLOWED: &[&str] = &[];

/// Networking libraries that only the desktop adapter may build into a crate, directly or through
/// other crates (ARC-021): HTTP clients and servers, TLS stacks and their certificate stores,
/// sockets, name resolution, WebSockets, the event loops and runtimes that open sockets, local
/// sockets and pipes, and the crypto libraries that exist to serve TLS. Any other crate opens
/// connections through the `HttpClient` port. A deny list: a library missing here is not
/// recognized, so it names the common ones of each kind.
pub const NATIVE_NETWORKING: &[&str] = &[
    "reqwest",
    "hyper",
    "hyper-util",
    "hyper-rustls",
    "h2",
    "h3",
    "quinn",
    "rustls",
    "tokio-rustls",
    "rustls-platform-verifier",
    "rustls-native-certs",
    "webpki-roots",
    "native-tls",
    "tokio-native-tls",
    "socket2",
    "hickory-resolver",
    "ureq",
    "isahc",
    "curl",
    "surf",
    "attohttpc",
    "tungstenite",
    "tokio-tungstenite",
    "async-tungstenite",
    "mio",
    "aws-lc-rs",
    "aws-lc-sys",
    // Event loops and runtimes with sockets of their own.
    "async-io",
    "async-net",
    "async-std",
    "smol",
    "polling",
    "tokio-uring",
    "glommio",
    "monoio",
    "compio",
    // Servers and frameworks.
    "axum",
    "actix-web",
    "actix-server",
    "warp",
    "rocket",
    "tide",
    "poem",
    "salvo",
    "tonic",
    "tiny_http",
    // Local sockets, named pipes and the bus clients built on them.
    "interprocess",
    "parity-tokio-ipc",
    "zbus",
    "dbus",
];

/// System crates whose safe functions open sockets (`rustix::net`, `nix::sys::socket`): only the
/// desktop adapter may name one as a normal or build dependency. Other crates reach them for
/// files, processes and the window system (`tempfile`, the toolkit on Linux), and only a crate
/// that names one can call it, so they are not followed through other crates.
pub const SYSTEM_SOCKETS: &[&str] = &["rustix", "nix"];

/// The feature prefixes of the `windows` crate whose Windows Runtime classes open sockets or
/// send HTTP requests (`Networking_Sockets`, `Web_Http` and the rest), safely. No manifest and
/// nothing in the resolved graph may turn one on.
pub const WINDOWS_NETWORKING: &[&str] = &["Networking", "Web"];

/// The browser bindings, through which a WebAssembly crate reaches `fetch` and the rest of the
/// browser (ARC-021): only the web adapter may name them. Every `gloo-*` crate counts as well
/// ([`BROWSER_BINDING_FAMILY`]).
pub const BROWSER_BINDINGS: &[&str] = &[
    "web-sys",
    "js-sys",
    "wasm-bindgen",
    "wasm-bindgen-futures",
    "gloo-net",
];

/// The prefix of the `gloo` family of browser helpers, all of which count as browser bindings.
pub const BROWSER_BINDING_FAMILY: &str = "gloo-";

/// The adapter that may name the native networking libraries.
const NATIVE_ADAPTER: &str = "firecraft-platform-native";
/// The adapter that may name the browser bindings.
const WEB_ADAPTER: &str = "firecraft-platform-web";

/// The crates that may turn on `tokio`'s networking, directly or from a feature of their own, each
/// with those of [`TOKIO_NET_FEATURES`] it may name. The desktop adapter needs it for its
/// connections; the CLI needs `net`, and no more, because `tokio`'s signal handling on Unix, with
/// which the CLI stops cleanly on Ctrl-C, is built on the same driver and does not compile without
/// it.
pub const TOKIO_NET_ALLOWED: &[(&str, &[&str])] = &[
    (NATIVE_ADAPTER, TOKIO_NET_FEATURES),
    ("firecraft-cli", &["net"]),
];

/// The `tokio` features that include its networking.
const TOKIO_NET_FEATURES: &[&str] = &["net", "full"];

/// Features that exist for tests only and must never be in a release build (ARC-091): the fake
/// adapters of `ports`; the catalog checker of `i18n`, which brings a Rust parser, its
/// pseudo-language and its test catalogs; the CLI's deliberate crash, which a variable of the
/// environment would otherwise set off in a user's hands; and the test routing of QA-057, in
/// `ports` and in the desktop adapter, which would let a variable of the environment send a
/// Google host's requests to another address; and the test service names of the desktop vault's
/// keychain item (LOC-017), with which a build would not find the user's item, in the adapter
/// and in the two native programs, which also get the hidden argument of the keychain contract
/// test with it.
pub const TEST_ONLY_FEATURES: &[(&str, &str)] = &[
    ("firecraft-ports", "fakes"),
    ("firecraft-ports", "testkit"),
    ("firecraft-platform-native", "testkit"),
    ("firecraft-platform-native", "keychain-test"),
    ("firecraft", "keychain-test"),
    ("firecraft-cli", "keychain-test"),
    ("firecraft-i18n", "checker"),
    ("firecraft-i18n", "pseudo"),
    ("firecraft-i18n", "test-catalogs"),
    ("firecraft-cli", "crash-test"),
    ("firecraft-cli", "testkit"),
    ("firecraft", "testkit"),
    ("firecraft-engine", "testkit"),
    ("firecraft-gui", "probe"),
    ("firecraft-ui-core", "probe"),
    ("firecraft", "gpui-readback"),
];

/// Features that build a program which is not released yet (ARC-091): no release build turns one
/// on. An entry goes when its program ships.
pub const UNRELEASED_FEATURES: &[(&str, &str)] = &[
    ("firecraft", "gpui-interface"),
    ("firecraft-web", "gpui-interface"),
];

/// The start of the names of the packages that only a program which is not released contains: the
/// GPUI toolkit, its platforms and its renderers, and the interface drawn with it.
const UNRELEASED_PACKAGES: &[&str] = &["gpui", "firecraft-gui"];

/// The apps that ship, and the target whose build is proven for each (`all` for every target,
/// which covers the desktop and the CLI on Windows, macOS and Linux at once).
pub const RELEASE_BUILDS: &[(&str, &str)] = &[
    ("firecraft", "all"),
    ("firecraft-cli", "all"),
    ("firecraft-web", "wasm32-unknown-unknown"),
];

/// The crates that must compile for WebAssembly (ARC-012): layers L0 to L6, the web adapter and
/// the browser app.
pub fn wasm_packages() -> Vec<&'static str> {
    CRATES
        .iter()
        .filter(|(_, kind)| {
            matches!(
                kind,
                Kind::Layer(_)
                    | Kind::Adapter(Platform::Web)
                    | Kind::App {
                        platform: Platform::Web,
                        ..
                    }
            )
        })
        .map(|(name, _)| *name)
        .collect()
}

/// The resolved dependency graph of the whole workspace, with every feature on.
pub fn metadata() -> Result<Graph, String> {
    let output = process::cargo_output(&[
        "metadata",
        "--format-version",
        "1",
        "--all-features",
        "--locked",
    ])?;
    let json: Value = serde_json::from_slice(&output)
        .map_err(|error| format!("cannot parse the output of `cargo metadata`: {error}"))?;
    let mut graph = Graph::from_metadata(&json)?;
    for (name, manifest) in &graph.manifests {
        let text = std::fs::read_to_string(manifest)
            .map_err(|error| format!("cannot read {manifest}: {error}"))?;
        graph
            .workspace_lints
            .insert(name.clone(), has_workspace_lints(&text));
    }
    Ok(graph)
}

/// The violations of everything the check looks at: the workspace, what `cargo tree` prints for each
/// of [`RELEASE_BUILDS`] and its target, and the files that `read` gives of the web build.
fn every_violation(
    graph: &Graph,
    tree: impl Fn(&str, &str) -> Result<String, String>,
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<Vec<Violation>, String> {
    let mut violations = check(graph);
    for (app, target) in RELEASE_BUILDS {
        violations.extend(release_violations(app, &tree(app, target)?)?);
    }
    violations.extend(web_build_violations(
        &read(WEB_PAGE)?,
        &read(crate::web::TRUNK_CONFIG)?,
    )?);
    Ok(violations)
}

pub fn run() -> Result<(), String> {
    let graph = metadata()?;
    let tree = |app: &str, target: &str| {
        let output = process::cargo_output(&[
            "tree",
            "--locked",
            "--package",
            app,
            "--target",
            target,
            "--edges",
            "normal,build",
            "--prefix",
            "none",
            "--format",
            "{p}|{f}",
        ])?;
        Ok(String::from_utf8_lossy(&output).into_owned())
    };
    let violations = every_violation(&graph, tree, repo::read)?;
    if violations.is_empty() {
        println!(
            "layers: {} workspace crates follow ARC-010, ARC-011, ARC-014, ARC-021 and ARC-091 \
             and inherit the workspace lints; the release builds of {} contain no test-only \
             feature, no test kit and no program or interface that is not released",
            graph.members.len(),
            RELEASE_BUILDS
                .iter()
                .map(|(app, _)| *app)
                .collect::<Vec<_>>()
                .join(", ")
        );
        Ok(())
    } else {
        for violation in &violations {
            eprintln!("layers: {violation}");
        }
        Err(format!(
            "{} layering violation(s); see docs/specs/002-architecture.md, section 4",
            violations.len()
        ))
    }
}

/// The lines of a TOML manifest that hold keys and tables, numbered from 1, with comments removed
/// and the lines inside multi-line strings (`"""…"""`, `'''…'''`) left out, so that text in a
/// string cannot pass for a setting.
pub fn code_lines(manifest: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut open: Option<&str> = None;
    for (index, line) in manifest.lines().enumerate() {
        let number = index.saturating_add(1);
        if let Some(delimiter) = open {
            if line.contains(delimiter) {
                open = None;
            }
            continue;
        }
        let code = line.split('#').next().unwrap_or_default();
        let opening = ["\"\"\"", "'''"]
            .into_iter()
            .filter_map(|delimiter| code.find(delimiter).map(|at| (at, delimiter)))
            .min();
        match opening {
            Some((at, delimiter)) if code.matches(delimiter).count() % 2 == 1 => {
                open = Some(delimiter);
                out.push((number, code.get(..at).unwrap_or_default().trim()));
            }
            _ => out.push((number, code.trim())),
        }
    }
    out
}

/// Whether a manifest sets `[lints] workspace = true` (or the same as a dotted or inline key).
pub fn has_workspace_lints(manifest: &str) -> bool {
    let mut table = String::new();
    for (_, line) in code_lines(manifest) {
        if let Some(header) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            table = header.trim().to_owned();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key: String = key.chars().filter(|c| !c.is_whitespace()).collect();
        let value: String = value.chars().filter(|c| !c.is_whitespace()).collect();
        let found = match table.as_str() {
            "lints" => key == "workspace" && value == "true",
            "" => {
                (key == "lints.workspace" && value == "true")
                    || (key == "lints" && value == "{workspace=true}")
            }
            _ => false,
        };
        if found {
            return true;
        }
    }
    false
}

/// A dependency as a workspace crate declares it in its manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    /// The package name, even when the dependency is renamed.
    pub name: String,
    /// Whether it is declared only as a dev-dependency.
    pub dev: bool,
    /// Whether it is optional, so that only a feature turns it on.
    pub optional: bool,
    /// Whether the crate's default features turn it on, so that every build has it.
    pub default_on: bool,
    /// Whether it is optional and every feature that turns it on includes one of
    /// [`UNRELEASED_FEATURES`], so that only a program which is not released has it.
    pub unreleased: bool,
    /// The name the manifest uses for it: the package name, or the name it is renamed to.
    pub key: String,
    /// The features the declaration turns on.
    pub features: Vec<String>,
    /// Whether it is a build dependency.
    pub build: bool,
}

/// The dependencies (by the name the manifest uses for them) that a package's default features
/// turn on, following features through each other: `dep:x`, `x/feature` and a feature named
/// after an optional dependency all turn `x` on; `x?/feature` does not.
#[cfg(test)]
fn enabled_by_default(package: &Value) -> BTreeSet<String> {
    default_closure(package).dependencies
}

/// What the default features of a package turn on.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Defaults {
    /// Its own features, reached from `default`.
    pub own: BTreeSet<String>,
    /// The dependencies they turn on, by the name the manifest uses for them.
    pub dependencies: BTreeSet<String>,
    /// The features of dependencies they name (`x/feature` and `x?/feature`, as `(x, feature)`).
    pub forwarded: BTreeSet<(String, String)>,
}

/// What a package's default features turn on: its own features reached from `default`, the
/// dependencies they turn on (by manifest name), and the features of dependencies they name
/// (`x/feature` and `x?/feature`, as `(x, feature)`).
fn default_closure(package: &Value) -> Defaults {
    closure(package, "default")
}

/// Whether some feature of `package` turns on its dependency `key`, and each that does is, or
/// includes, a feature of [`UNRELEASED_FEATURES`].
fn only_unreleased(package: &Value, name: &str, key: &str) -> bool {
    let turning_on: Vec<BTreeSet<String>> = package
        .get("features")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|features| features.keys())
        .filter_map(|feature| {
            let mut turned_on = closure(package, feature);
            turned_on.own.insert(feature.clone());
            turned_on
                .dependencies
                .contains(key)
                .then_some(turned_on.own)
        })
        .collect();
    !turning_on.is_empty()
        && turning_on
            .iter()
            .all(|own| own.iter().any(|feature| is_unreleased(name, feature)))
}

/// What the feature `start` of a package turns on, as [`default_closure`] does for `default`.
fn closure(package: &Value, start: &str) -> Defaults {
    let features = package.get("features").and_then(Value::as_object);
    let mut enabled = BTreeSet::new();
    let mut forwarded: BTreeSet<(String, String)> = BTreeSet::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut queue: Vec<String> = vec![start.to_owned()];
    while let Some(feature) = queue.pop() {
        if !seen.insert(feature.clone()) {
            continue;
        }
        let Some(entries) = features.and_then(|features| features.get(&feature)) else {
            // A feature that is not declared is the implicit one of an optional dependency.
            enabled.insert(feature);
            continue;
        };
        for entry in entries
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some(dependency) = entry.strip_prefix("dep:") {
                enabled.insert(dependency.to_owned());
            } else if let Some((dependency, feature)) = entry.split_once('/') {
                if !dependency.ends_with('?') {
                    enabled.insert(dependency.to_owned());
                }
                forwarded.insert((
                    dependency.trim_end_matches('?').to_owned(),
                    feature.to_owned(),
                ));
            } else {
                queue.push(entry.to_owned());
            }
        }
    }
    // `default` itself is not a feature anyone asked for by name.
    seen.remove("default");
    Defaults {
        own: seen,
        dependencies: enabled,
        forwarded,
    }
}

/// The parts of `cargo metadata` the rules need.
#[derive(Debug, Default)]
pub struct Graph {
    /// Workspace crates by name, with their declared dependencies.
    pub members: BTreeMap<String, Vec<Declared>>,
    /// Package names by package ID, for every package in the resolved graph.
    pub names: BTreeMap<String, String>,
    /// Resolved edges by package ID that are not dev-only, so that they are built into the crate.
    pub edges: BTreeMap<String, Vec<String>>,
    /// Package IDs of the workspace crates, by name.
    pub member_ids: BTreeMap<String, String>,
    /// Manifest paths of the workspace crates, by name.
    pub manifests: BTreeMap<String, String>,
    /// Whether each workspace crate inherits the workspace lints. A crate missing here is not
    /// checked; [`metadata`] fills it for every member.
    pub workspace_lints: BTreeMap<String, bool>,
    /// What the default features of each workspace crate turn on: its own features, and the
    /// features of its dependencies (by manifest name), as [`default_closure`] reads them.
    pub defaults: BTreeMap<String, Defaults>,
    /// Every feature entry of each workspace crate that names a feature of a dependency
    /// (`x/feature` or `x?/feature`), with the feature it belongs to.
    pub forwards: BTreeMap<String, Vec<(String, String, String)>>,
    /// The features turned on in the resolved graph, by package ID.
    pub resolved_features: BTreeMap<String, Vec<String>>,
    /// The programs of each workspace crate, each with the features it is built only with.
    pub programs: BTreeMap<String, Vec<(String, Vec<String>)>>,
}

impl Graph {
    /// Reads the output of `cargo metadata --format-version 1`.
    pub fn from_metadata(json: &Value) -> Result<Self, String> {
        let mut graph = Self::default();
        let members: BTreeSet<&str> = array(json, "workspace_members")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for package in array(json, "packages")? {
            let id = string(package, "id")?;
            let name = string(package, "name")?;
            graph.names.insert(id.to_owned(), name.to_owned());
            if !members.contains(id) {
                continue;
            }
            let crate_name = name;
            let mut declared = Vec::new();
            let defaults = default_closure(package);
            let by_default = &defaults.dependencies;
            for dependency in array(package, "dependencies")? {
                let name = string(dependency, "name")?;
                let key = dependency
                    .get("rename")
                    .and_then(Value::as_str)
                    .unwrap_or(name);
                let optional = dependency.get("optional").and_then(Value::as_bool) == Some(true);
                let kind = dependency.get("kind").and_then(Value::as_str);
                declared.push(Declared {
                    name: name.to_owned(),
                    dev: kind == Some("dev"),
                    optional,
                    default_on: optional && by_default.contains(key),
                    unreleased: optional && only_unreleased(package, crate_name, key),
                    key: key.to_owned(),
                    features: dependency
                        .get("features")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                    build: kind == Some("build"),
                });
            }
            graph.defaults.insert(name.to_owned(), defaults);
            graph
                .forwards
                .insert(name.to_owned(), forwarded_features(package));
            graph.programs.insert(name.to_owned(), programs(package));
            graph.members.insert(name.to_owned(), declared);
            graph.member_ids.insert(name.to_owned(), id.to_owned());
            if let Some(manifest) = package.get("manifest_path").and_then(Value::as_str) {
                graph.manifests.insert(name.to_owned(), manifest.to_owned());
            }
        }
        let resolve = json
            .get("resolve")
            .filter(|resolve| !resolve.is_null())
            .ok_or("`cargo metadata` reported no resolved graph")?;
        for node in array(resolve, "nodes")? {
            let id = string(node, "id")?;
            let mut targets = Vec::new();
            for dep in array(node, "deps")? {
                let built = array(dep, "dep_kinds")?
                    .iter()
                    .any(|kind| kind.get("kind").and_then(Value::as_str) != Some("dev"));
                if built {
                    targets.push(string(dep, "pkg")?.to_owned());
                }
            }
            graph.edges.insert(id.to_owned(), targets);
            let features = node
                .get("features")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            graph.resolved_features.insert(id.to_owned(), features);
        }
        Ok(graph)
    }

    /// The names of every package in the resolved graph.
    pub fn package_names(&self) -> BTreeSet<&str> {
        self.names.values().map(String::as_str).collect()
    }
}

/// The names under `key`, a list of texts that may be absent.
fn texts(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// The binary targets of a package, with the features each requires.
fn programs(package: &Value) -> Vec<(String, Vec<String>)> {
    package
        .get("targets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|target| texts(target, "kind").iter().any(|kind| kind == "bin"))
        .filter_map(|target| {
            let name = target.get("name").and_then(Value::as_str)?;
            Some((name.to_owned(), texts(target, "required-features")))
        })
        .collect()
}

/// Every entry `x/feature` or `x?/feature` of a package's features, as (feature, x, feature of x).
fn forwarded_features(package: &Value) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (feature, entries) in package
        .get("features")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        for entry in entries
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some((dependency, forwarded)) = entry.split_once('/') {
                out.push((
                    feature.clone(),
                    dependency.trim_end_matches('?').to_owned(),
                    forwarded.to_owned(),
                ));
            }
        }
    }
    out
}

fn array<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("`cargo metadata` output lacks the array `{key}`"))
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("`cargo metadata` output lacks the string `{key}`"))
}

/// A broken rule, naming the offending edge.
#[derive(Debug, PartialEq, Eq)]
pub struct Violation {
    pub from: String,
    /// The dependency path from `from` to the offending crate, `from` excluded.
    pub path: Vec<String>,
    pub dev: bool,
    pub rule: &'static str,
    pub reason: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.from)?;
        for step in &self.path {
            write!(f, " -> {step}")?;
        }
        if self.dev {
            f.write_str(" (dev-dependency)")?;
        }
        write!(f, ": {} [{}]", self.reason, self.rule)
    }
}

fn kind_of(name: &str) -> Option<Kind> {
    CRATES
        .iter()
        .find(|(crate_name, _)| *crate_name == name)
        .map(|(_, kind)| *kind)
}

/// Whether a crate may reach interface libraries through its normal and build dependencies.
fn may_reach_interface(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Layer(TOOLKIT)
            | Kind::TestKit
            | Kind::App {
                interface: true,
                ..
            }
    )
}

/// Checks every rule and returns every violation, in a stable order.
pub fn check(graph: &Graph) -> Vec<Violation> {
    let mut violations = Vec::new();
    for (from, declared) in &graph.members {
        if graph.workspace_lints.get(from) == Some(&false) {
            violations.push(Violation {
                from: from.clone(),
                path: Vec::new(),
                dev: false,
                rule: "ARC-004",
                reason: String::from(
                    "its manifest lacks `[lints] workspace = true`, so the workspace lints do \
                     not apply to it",
                ),
            });
        }
        let Some(from_kind) = kind_of(from) else {
            violations.push(Violation {
                from: from.clone(),
                path: Vec::new(),
                dev: false,
                rule: "ARC-010",
                reason: String::from(
                    "this workspace crate is not in the layer table in xtask/src/layers.rs",
                ),
            });
            continue;
        };
        for dependency in declared {
            if let Some((rule, reason)) = direct_violation(from, from_kind, dependency, graph) {
                violations.push(Violation {
                    from: from.clone(),
                    path: vec![dependency.name.clone()],
                    dev: dependency.dev,
                    rule,
                    reason,
                });
            }
        }
        if !may_reach_interface(from_kind) {
            violations.extend(indirect_interface_violations(from, graph));
        } else if from_kind == Kind::TestKit {
            // The test kit's exception covers only the optional dependency that a test feature
            // turns on, not interface libraries reached through its other dependencies.
            let behind_feature = |name: &str| {
                declared
                    .iter()
                    .any(|d| d.name == name && d.optional && !d.default_on && !d.dev)
            };
            violations.extend(
                indirect_interface_violations(from, graph)
                    .into_iter()
                    .filter(|violation| {
                        !violation
                            .path
                            .first()
                            .is_some_and(|first| behind_feature(first))
                    }),
            );
        }
        if from == MODEL {
            violations.extend(model_violations(graph));
        }
        violations.extend(network_violations(from, declared, graph));
        violations.extend(indirect_network_violations(from, graph));
        violations.extend(windows_feature_violations(from, declared, graph));
        violations.extend(test_feature_violations(from, declared, graph));
        violations.extend(program_violations(from, graph));
    }
    violations.extend(resolved_windows_violations(graph));
    violations
}

fn violation(from: &str, to: &str, rule: &'static str, reason: String) -> Violation {
    Violation {
        from: from.to_owned(),
        path: if to.is_empty() {
            Vec::new()
        } else {
            vec![to.to_owned()]
        },
        dev: false,
        rule,
        reason,
    }
}

fn is_browser_binding(name: &str) -> bool {
    BROWSER_BINDINGS.contains(&name) || name.starts_with(BROWSER_BINDING_FAMILY)
}

/// ARC-021: networking libraries named outside the adapters, and `tokio`'s networking outside
/// the crates that need it.
fn network_violations(from: &str, declared: &[Declared], graph: &Graph) -> Vec<Violation> {
    if from == TESTKIT {
        return Vec::new();
    }
    let mut out = Vec::new();
    let allowed = TOKIO_NET_ALLOWED
        .iter()
        .find(|(name, _)| *name == from)
        .map_or::<&[&str], _>(&[], |(_, features)| features);
    let turns_on_networking =
        |feature: &str| TOKIO_NET_FEATURES.contains(&feature) && !allowed.contains(&feature);
    for dependency in declared.iter().filter(|dependency| !dependency.dev) {
        let to = dependency.name.as_str();
        if NATIVE_NETWORKING.contains(&to) && from != NATIVE_ADAPTER {
            out.push(violation(
                from,
                to,
                "ARC-021",
                format!(
                    "only `{NATIVE_ADAPTER}` may depend on a networking library \
                     (NATIVE_NETWORKING in xtask/src/layers.rs); other crates connect through \
                     the `HttpClient` port"
                ),
            ));
        }
        if SYSTEM_SOCKETS.contains(&to) && from != NATIVE_ADAPTER {
            out.push(violation(
                from,
                to,
                "ARC-021",
                format!(
                    "only `{NATIVE_ADAPTER}` may depend on a system crate that opens sockets \
                     (SYSTEM_SOCKETS in xtask/src/layers.rs); other crates connect through the \
                     `HttpClient` port"
                ),
            ));
        }
        if is_browser_binding(to) && from != WEB_ADAPTER {
            out.push(violation(
                from,
                to,
                "ARC-021",
                format!(
                    "only `{WEB_ADAPTER}` may depend on the browser bindings (BROWSER_BINDINGS in \
                     xtask/src/layers.rs); other crates reach the browser through a port"
                ),
            ));
        }
        if to == "tokio"
            && dependency
                .features
                .iter()
                .any(|feature| turns_on_networking(feature.as_str()))
        {
            out.push(tokio_net_violation(from));
        }
    }
    // A feature of the crate's own that turns on `tokio`'s networking.
    let tokio_keys: BTreeSet<&str> = declared
        .iter()
        .filter(|dependency| !dependency.dev && dependency.name == "tokio")
        .map(|dependency| dependency.key.as_str())
        .collect();
    let forwards = graph
        .forwards
        .get(from)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if forwards.iter().any(|(_, dependency, feature)| {
        tokio_keys.contains(dependency.as_str()) && turns_on_networking(feature.as_str())
    }) {
        out.push(tokio_net_violation(from));
    }
    out
}

/// ARC-021: networking libraries that a crate other than the desktop adapter and the test kit
/// builds through other crates. Direct dependencies are reported by [`network_violations`]; see
/// the module documentation for where the walk stops, and why.
fn indirect_network_violations(from: &str, graph: &Graph) -> Vec<Violation> {
    if from == TESTKIT || from == NATIVE_ADAPTER {
        return Vec::new();
    }
    let is_networking = |name: &str| NATIVE_NETWORKING.contains(&name);
    let stop = |name: &str| {
        is_networking(name)
            || graph.members.contains_key(name)
            || INTERFACE_LIBRARIES.contains(&name)
            || name == "tokio"
    };
    reachable(from, graph, &stop)
        .into_iter()
        .filter(|(name, path)| is_networking(name) && path.len() > 1)
        .map(|(_, path)| Violation {
            from: from.to_owned(),
            path,
            dev: false,
            rule: "ARC-021",
            reason: format!(
                "only `{NATIVE_ADAPTER}` may build a networking library (NATIVE_NETWORKING in \
                 xtask/src/layers.rs), even through another crate; other crates connect through \
                 the `HttpClient` port"
            ),
        })
        .collect()
}

/// Whether a feature of the `windows` crate gives its Windows Runtime networking classes.
fn is_windows_networking(feature: &str) -> bool {
    WINDOWS_NETWORKING.iter().any(|prefix| {
        feature == *prefix
            || feature
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('_'))
    })
}

fn windows_networking_reason(feature: &str) -> String {
    format!(
        "turns on the `windows` feature `{feature}`, whose Windows Runtime classes open sockets or \
         send HTTP requests (WINDOWS_NETWORKING in xtask/src/layers.rs); connections go through \
         the `HttpClient` port"
    )
}

/// ARC-021: a feature of the `windows` crate under `Networking` or `Web`, turned on by a
/// declaration of the crate's manifest (dev-dependencies included) or by one of its own features.
fn windows_feature_violations(from: &str, declared: &[Declared], graph: &Graph) -> Vec<Violation> {
    let mut out = Vec::new();
    let windows: Vec<&Declared> = declared
        .iter()
        .filter(|dependency| dependency.name == "windows")
        .collect();
    for dependency in &windows {
        for feature in dependency
            .features
            .iter()
            .filter(|feature| is_windows_networking(feature))
        {
            out.push(Violation {
                from: from.to_owned(),
                path: vec![String::from("windows")],
                dev: dependency.dev,
                rule: "ARC-021",
                reason: windows_networking_reason(feature),
            });
        }
    }
    let keys: BTreeSet<&str> = windows
        .iter()
        .map(|dependency| dependency.key.as_str())
        .collect();
    for (_, dependency, feature) in graph.forwards.get(from).into_iter().flatten() {
        if keys.contains(dependency.as_str()) && is_windows_networking(feature) {
            out.push(violation(
                from,
                "windows",
                "ARC-021",
                windows_networking_reason(feature),
            ));
        }
    }
    out
}

/// ARC-021: a feature of the `windows` crate under `Networking` or `Web` turned on anywhere in
/// the resolved graph, by a crate outside the workspace as well.
fn resolved_windows_violations(graph: &Graph) -> Vec<Violation> {
    let mut out = Vec::new();
    for (id, features) in &graph.resolved_features {
        if graph.names.get(id).map(String::as_str) != Some("windows") {
            continue;
        }
        for feature in features
            .iter()
            .filter(|feature| is_windows_networking(feature))
        {
            out.push(violation(
                "windows",
                "",
                "ARC-021",
                format!(
                    "the resolved graph turns on the feature `{feature}`, whose Windows Runtime \
                     classes open sockets or send HTTP requests (WINDOWS_NETWORKING in \
                     xtask/src/layers.rs); `cargo tree --invert windows --edges features` shows \
                     which crate"
                ),
            ));
        }
    }
    out
}

fn tokio_net_violation(from: &str) -> Violation {
    violation(
        from,
        "tokio",
        "ARC-021",
        String::from(
            "turns on `tokio`'s networking (`net` or `full`), which only the crates of \
             TOKIO_NET_ALLOWED in xtask/src/layers.rs may, each with the features named there",
        ),
    )
}

fn is_unreleased(package: &str, feature: &str) -> bool {
    UNRELEASED_FEATURES.contains(&(package, feature))
}

/// Whether no release build may have the feature: it is for tests only, or its program is not
/// released.
fn is_test_only(package: &str, feature: &str) -> bool {
    TEST_ONLY_FEATURES.contains(&(package, feature)) || is_unreleased(package, feature)
}

/// ARC-091: a program of a shipped app that a release build or a package would hold beside the
/// app's own. `cargo build --package` builds every program whose required features are on, so one
/// that is not released has to require a feature of [`UNRELEASED_FEATURES`].
fn program_violations(from: &str, graph: &Graph) -> Vec<Violation> {
    if !RELEASE_BUILDS.iter().any(|(app, _)| *app == from) {
        return Vec::new();
    }
    graph
        .programs
        .get(from)
        .into_iter()
        .flatten()
        .filter(|(program, needs)| {
            program != from && !needs.iter().any(|feature| is_unreleased(from, feature))
        })
        .map(|(program, _)| {
            violation(
                from,
                "",
                "ARC-091",
                format!(
                    "its program `{program}` would be in every release build; a program that is \
                     not released must require a feature of UNRELEASED_FEATURES"
                ),
            )
        })
        .collect()
}

/// ARC-091: a test-only feature turned on by a normal or build dependency, or by a default
/// feature.
fn test_feature_violations(from: &str, declared: &[Declared], graph: &Graph) -> Vec<Violation> {
    let mut out = Vec::new();
    let built: Vec<&Declared> = declared
        .iter()
        .filter(|dependency| !dependency.dev)
        .collect();
    for dependency in &built {
        for feature in &dependency.features {
            if is_test_only(&dependency.name, feature) {
                out.push(violation(
                    from,
                    &dependency.name,
                    "ARC-091",
                    format!(
                        "turns on the test-only feature `{feature}` in a {} dependency, so a \
                         release build would contain it; only a dev-dependency may",
                        if dependency.build { "build" } else { "normal" }
                    ),
                ));
            }
        }
    }
    let Some(defaults) = graph.defaults.get(from) else {
        return out;
    };
    for feature in &defaults.own {
        if is_test_only(from, feature) {
            out.push(violation(
                from,
                "",
                "ARC-091",
                format!(
                    "its default features include the test-only feature `{feature}`, so every \
                     build would contain it"
                ),
            ));
        }
    }
    for (key, feature) in &defaults.forwarded {
        for dependency in built.iter().filter(|dependency| dependency.key == *key) {
            if is_test_only(&dependency.name, feature) {
                out.push(violation(
                    from,
                    &dependency.name,
                    "ARC-091",
                    format!(
                        "its default features turn on the test-only feature `{feature}`, so \
                         every build would contain it"
                    ),
                ));
            }
        }
    }
    out
}

/// ARC-091, proven on one shipped app: the output of `cargo tree --edges normal,build --prefix
/// none --format "{p}|{f}"` for it shows no test-only feature turned on and no test kit.
pub fn release_violations(app: &str, tree: &str) -> Result<Vec<Violation>, String> {
    let mut out = Vec::new();
    let mut packages = 0_usize;
    // A package appears once for every crate that depends on it; it is reported once.
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for line in tree.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let Some((package, features)) = line.rsplit_once('|') else {
            return Err(format!(
                "cannot read the `cargo tree` output for {app}: the line {line:?} has no `|`"
            ));
        };
        let name = package.split_whitespace().next().unwrap_or_default();
        let features = features.trim().trim_end_matches("(*)").trim();
        packages = packages.saturating_add(1);
        if !seen.insert(format!("{name}|{features}")) {
            continue;
        }
        if name == TESTKIT {
            out.push(violation(
                app,
                TESTKIT,
                "ARC-091",
                String::from("the release build contains the test kit"),
            ));
        }
        if UNRELEASED_PACKAGES
            .iter()
            .any(|start| name.starts_with(start))
        {
            out.push(violation(
                app,
                name,
                "ARC-091",
                String::from(
                    "the release build contains a part of an interface that is not released",
                ),
            ));
        }
        for feature in features.split(',').map(str::trim) {
            if is_test_only(name, feature) {
                out.push(violation(
                    app,
                    name,
                    "ARC-091",
                    format!(
                        "the release build has the test-only feature `{feature}` turned on \
                         (`cargo tree --edges normal,build`)"
                    ),
                ));
            }
        }
    }
    if packages == 0 {
        return Err(format!("`cargo tree` reported no packages for {app}"));
    }
    Ok(out)
}

/// The page that Trunk builds the browser app from.
const WEB_PAGE: &str = "apps/firecraft-web/index.html";

/// ARC-091: a feature that the page or the configuration of Trunk turns on in the release build of
/// the browser app, which the resolved features of [`RELEASE_BUILDS`] would not show; or another
/// page than [`WEB_PAGE`], which nobody would look at.
fn web_build_violations(page: &str, config: &str) -> Result<Vec<Violation>, String> {
    let config: toml::Table = toml::from_str(config)
        .map_err(|error| format!("{} does not parse: {error}", crate::web::TRUNK_CONFIG))?;
    let set = config.get("build").and_then(toml::Value::as_table);
    let keys = set
        .into_iter()
        .flat_map(toml::Table::keys)
        .filter(|key| key.contains("features"))
        .map(|key| format!("{} sets `{key}`", crate::web::TRUNK_CONFIG));
    let page_built = set
        .and_then(|set| set.get("target"))
        .and_then(toml::Value::as_str);
    let other = (page_built != Some("index.html")).then(|| {
        format!(
            "{} does not build `index.html`, but {}",
            crate::web::TRUNK_CONFIG,
            page_built.unwrap_or("names no page")
        )
    });
    let attributes = page
        .to_ascii_lowercase()
        .match_indices("data-cargo-")
        .map(|(at, _)| {
            let named = page.get(at..).unwrap_or_default();
            let end = named.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'));
            named.get(..end.unwrap_or(named.len())).unwrap_or_default()
        })
        .filter(|name| name.contains("features"))
        .map(|name| format!("{WEB_PAGE} has `{name}`"))
        .collect::<Vec<_>>();
    Ok(keys
        .chain(other)
        .chain(attributes)
        .map(|what| {
            violation(
                "firecraft-web",
                "",
                "ARC-091",
                format!("{what}; the release build of the browser app turns no feature on"),
            )
        })
        .collect())
}

/// The rule a declared dependency on a crate outside the workspace breaks, if any.
fn external_violation(
    from: &str,
    from_kind: Kind,
    dependency: &Declared,
) -> Option<(&'static str, String)> {
    let to = dependency.name.as_str();
    if INTERFACE_LIBRARIES.contains(&to) {
        let reason = match from_kind {
            Kind::Layer(TOOLKIT) => None,
            Kind::TestKit if dependency.dev || (dependency.optional && !dependency.default_on) => {
                None
            }
            Kind::TestKit => Some(
                "the test kit may use an interface library only through an optional dependency, \
                 behind a feature that only tests turn on (not a default feature)",
            ),
            Kind::App {
                interface: true,
                platform,
            } if dependency.dev
                || to == APP_FRAME
                || (is_unreleased_frame(platform, to)
                    && dependency.unreleased
                    && !dependency.default_on) =>
            {
                None
            }
            Kind::App {
                interface: true, ..
            } => Some(
                "an interface app may depend directly only on `eframe`, to start the frame, and on \
                 `gpui`, the desktop app also on its desktop platforms, where only a feature of \
                 UNRELEASED_FEATURES turns them on; the interface itself belongs in `firecraft-ui` or `firecraft-gui`",
            ),
            _ => Some(
                "only `firecraft-ui`, the test kit and the interface apps may use an interface \
                 library",
            ),
        };
        return reason.map(|reason| ("ARC-011", String::from(reason)));
    }
    // Normal and build dependencies of `model` are checked transitively in `model_violations`.
    if from == MODEL && dependency.dev && !MODEL_DEV_ALLOWED.contains(&to) {
        return Some((
            "ARC-014",
            String::from(
                "not on the dev-dependency allow list for `firecraft-model` (MODEL_DEV_ALLOWED in \
                 xtask/src/layers.rs)",
            ),
        ));
    }
    None
}

/// The rule a declared dependency breaks, if any.
fn direct_violation(
    from: &str,
    from_kind: Kind,
    dependency: &Declared,
    graph: &Graph,
) -> Option<(&'static str, String)> {
    let to = dependency.name.as_str();
    if !graph.members.contains_key(to) {
        return external_violation(from, from_kind, dependency);
    }
    if to == from && dependency.dev {
        return None;
    }
    if to == TESTKIT {
        return if dependency.dev {
            None
        } else {
            Some((
                "ARC-010",
                String::from(
                    "the test kit may only be a dev-dependency, so that no release build contains it",
                ),
            ))
        };
    }
    // A workspace crate missing from the table is reported once, for itself.
    let to_kind = kind_of(to)?;
    let allowed = match (from_kind, to_kind) {
        (Kind::Layer(from_layer), Kind::Layer(to_layer)) => to_layer < from_layer,
        (Kind::Adapter(_), Kind::Layer(to_layer)) => to_layer <= 1,
        (Kind::TestKit, Kind::Layer(_)) => true,
        // The test kit's own end-to-end tests (QA-058) send their requests through the desktop
        // HTTP adapter, as the app will. A dev-dependency is never built into the kit itself.
        (Kind::TestKit, Kind::Adapter(Platform::Native)) => dependency.dev,
        (Kind::App { interface, .. }, Kind::Layer(to_layer)) => interface || to_layer < CORE,
        (Kind::App { platform, .. }, Kind::Adapter(adapter)) => platform == adapter,
        _ => false,
    };
    if allowed {
        return None;
    }
    let reason = match (from_kind, to_kind) {
        (Kind::Layer(from_layer), Kind::Layer(to_layer)) => {
            format!("layer L{from_layer} may depend only on lower layers, not on L{to_layer}")
        }
        (Kind::Adapter(_), _) => {
            String::from("an adapter may depend only on `firecraft-model` and `firecraft-ports`")
        }
        (Kind::App { .. }, Kind::Adapter(_)) => {
            String::from("an app may depend only on the adapter of its own platform")
        }
        (Kind::App { .. }, Kind::Layer(_)) => String::from(
            "an app without an interface may not depend on `firecraft-ui` or `firecraft-ui-core`",
        ),
        (_, Kind::Adapter(_)) => String::from("only apps may depend on an adapter"),
        (_, Kind::App { .. }) => String::from("nothing may depend on an app"),
        (_, Kind::Tool) => String::from("nothing may depend on xtask"),
        (Kind::Tool, _) => {
            String::from("xtask may depend on no FireCraft crate except the test kit")
        }
        (Kind::TestKit, _) => {
            String::from("the test kit may depend only on layered crates (L0 to L6)")
        }
        _ => format!("{from_kind:?} may not depend on {to_kind:?}"),
    };
    Some(("ARC-010", reason))
}

/// Every package reachable from `from` through normal and build dependencies, with the path that
/// first reached it, breadth first. Stops below packages for which `stop` holds.
fn reachable<'a>(
    from: &str,
    graph: &'a Graph,
    stop: &dyn Fn(&str) -> bool,
) -> Vec<(&'a str, Vec<String>)> {
    let Some(start) = graph.member_ids.get(from) else {
        return Vec::new();
    };
    let mut reached_from: BTreeMap<&str, &str> = BTreeMap::new();
    let mut queue: VecDeque<&str> = VecDeque::from([start.as_str()]);
    let mut order: Vec<&str> = Vec::new();
    while let Some(id) = queue.pop_front() {
        for next in graph.edges.get(id).into_iter().flatten() {
            let next = next.as_str();
            if next == start || reached_from.contains_key(next) {
                continue;
            }
            reached_from.insert(next, id);
            order.push(next);
            let name = graph.names.get(next).map_or(next, String::as_str);
            if !stop(name) {
                queue.push_back(next);
            }
        }
    }
    order
        .into_iter()
        .map(|target| {
            let mut path = Vec::new();
            let mut current = target;
            while current != start {
                path.push(
                    graph
                        .names
                        .get(current)
                        .cloned()
                        .unwrap_or_else(|| current.to_owned()),
                );
                match reached_from.get(current) {
                    Some(previous) => current = previous,
                    None => break,
                }
            }
            path.reverse();
            (graph.names.get(target).map_or(target, String::as_str), path)
        })
        .collect()
}

/// Interface libraries that `from` would build through another crate (ARC-011). Direct
/// dependencies are reported by [`direct_violation`].
fn indirect_interface_violations(from: &str, graph: &Graph) -> Vec<Violation> {
    let is_interface = |name: &str| INTERFACE_LIBRARIES.contains(&name);
    // Everything below an interface library is its own business.
    reachable(from, graph, &is_interface)
        .into_iter()
        .filter(|(name, path)| is_interface(name) && path.len() > 1)
        .map(|(_, path)| Violation {
            from: from.to_owned(),
            path,
            dev: false,
            rule: "ARC-011",
            reason: String::from(
                "only `firecraft-ui`, the test kit and the interface apps may use an interface \
                 library, even indirectly",
            ),
        })
        .collect()
}

/// External crates that `model` reaches through normal and build dependencies without being on
/// its allow list (ARC-014).
fn model_violations(graph: &Graph) -> Vec<Violation> {
    let is_member = |name: &str| graph.members.contains_key(name);
    // A workspace crate under `model` is a layering violation, reported on its own; what lies
    // below it is reported for that crate.
    reachable(MODEL, graph, &is_member)
        .into_iter()
        .filter(|(name, _)| !is_member(name) && !MODEL_ALLOWED.contains(name))
        .map(|(_, path)| Violation {
            from: MODEL.to_owned(),
            path,
            dev: false,
            rule: "ARC-014",
            reason: String::from(
                "not on the allow list for `firecraft-model` (MODEL_ALLOWED in \
                 xtask/src/layers.rs); model may not depend on anything that performs I/O, reads \
                 the clock or generates randomness, even indirectly",
            ),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        BROWSER_BINDINGS, Graph, INTERFACE_LIBRARIES, NATIVE_NETWORKING, SYSTEM_SOCKETS, check,
        has_workspace_lints, release_violations, wasm_packages,
    };
    use firecraft_testkit::covers;
    use serde_json::{Value, json};

    /// A package of the synthetic graph: name, normal dependencies, dev-dependencies.
    type Spec<'a> = (&'a str, Vec<&'a str>, Vec<&'a str>);

    fn id(name: &str) -> String {
        format!("path+file:///work#{name}@0.0.1")
    }

    /// Builds `cargo metadata` output in which `xtask` and every package named `firecraft*` is a
    /// workspace member and every other package is external. Resolved edges mirror the declared
    /// ones, so the indirect check sees the same graph.
    fn metadata(specs: &[Spec<'_>]) -> Value {
        let workspace: Vec<&str> = specs
            .iter()
            .map(|(name, _, _)| *name)
            .filter(|name| name.starts_with("firecraft") || *name == "xtask")
            .collect();
        let packages: Vec<Value> = specs
            .iter()
            .map(|(name, normal, dev)| {
                let mut dependencies: Vec<Value> = normal
                    .iter()
                    .map(|dep| json!({ "name": dep, "kind": null }))
                    .collect();
                dependencies.extend(dev.iter().map(|dep| json!({ "name": dep, "kind": "dev" })));
                json!({ "id": id(name), "name": name, "dependencies": dependencies })
            })
            .collect();
        let nodes: Vec<Value> = specs
            .iter()
            .map(|(name, normal, dev)| {
                let mut deps: Vec<Value> = normal
                    .iter()
                    .map(|dep| json!({ "pkg": id(dep), "dep_kinds": [{ "kind": null }] }))
                    .collect();
                deps.extend(
                    dev.iter()
                        .map(|dep| json!({ "pkg": id(dep), "dep_kinds": [{ "kind": "dev" }] })),
                );
                json!({ "id": id(name), "deps": deps })
            })
            .collect();
        json!({
            "packages": packages,
            "workspace_members": workspace.iter().map(|name| id(name)).collect::<Vec<_>>(),
            "resolve": { "nodes": nodes },
        })
    }

    /// The intended graph of spec 002, section 4, with an interface library under `ui`.
    fn legal() -> Vec<Spec<'static>> {
        vec![
            ("firecraft-model", vec![], vec!["firecraft-testkit"]),
            (
                "firecraft-ports",
                vec!["firecraft-model"],
                vec!["firecraft-testkit"],
            ),
            (
                "firecraft-auth",
                vec!["firecraft-ports", "firecraft-model"],
                vec![],
            ),
            (
                "firecraft-clients",
                vec!["firecraft-ports", "firecraft-model"],
                vec![],
            ),
            (
                "firecraft-store",
                vec!["firecraft-ports", "firecraft-auth"],
                vec![],
            ),
            (
                "firecraft-engine",
                vec![
                    "firecraft-store",
                    "firecraft-auth",
                    "firecraft-clients",
                    "serde_json",
                ],
                vec!["firecraft-testkit"],
            ),
            (
                "firecraft-ui-core",
                vec!["firecraft-engine", "firecraft-ports"],
                vec!["firecraft-testkit"],
            ),
            (
                "firecraft-ui",
                vec![
                    "firecraft-ui-core",
                    "firecraft-engine",
                    "egui",
                    "egui_tiles",
                ],
                vec![],
            ),
            (
                "firecraft-platform-native",
                vec!["firecraft-ports", "firecraft-model"],
                vec![],
            ),
            ("firecraft-platform-web", vec!["firecraft-ports"], vec![]),
            ("firecraft-testkit", vec!["firecraft-engine"], vec![]),
            (
                "firecraft",
                vec!["firecraft-ui", "firecraft-platform-native", "eframe"],
                vec![],
            ),
            (
                "firecraft-web",
                vec!["firecraft-ui", "firecraft-platform-web", "eframe"],
                vec![],
            ),
            (
                "firecraft-cli",
                vec!["firecraft-engine", "firecraft-platform-native"],
                vec![],
            ),
            ("xtask", vec!["serde_json"], vec!["firecraft-testkit"]),
            ("egui", vec!["epaint"], vec![]),
            ("egui_tiles", vec!["egui"], vec![]),
            ("eframe", vec!["egui", "winit"], vec![]),
            ("epaint", vec![], vec![]),
            ("winit", vec![], vec![]),
            ("serde_json", vec![], vec![]),
        ]
    }

    /// Adds `dependency` to `crate_name` in the legal graph and returns the messages of the
    /// violations found.
    fn with_edge(crate_name: &str, dependency: &'static str, dev: bool) -> Vec<String> {
        let mut specs = legal();
        let spec = specs
            .iter_mut()
            .find(|(name, _, _)| *name == crate_name)
            .expect("the crate is in the legal graph");
        if dev {
            spec.2.push(dependency);
        } else {
            spec.1.push(dependency);
        }
        if !specs.iter().any(|(name, _, _)| *name == dependency) {
            specs.push((dependency, vec![], vec![]));
        }
        violations(&specs)
    }

    fn violations(specs: &[Spec<'_>]) -> Vec<String> {
        let graph = Graph::from_metadata(&metadata(specs)).expect("synthetic metadata parses");
        check(&graph).iter().map(ToString::to_string).collect()
    }

    fn assert_single(found: &[String], expected_edge: &str, rule: &str) {
        assert_eq!(found.len(), 1, "expected one violation, found {found:#?}");
        let message = &found[0];
        assert!(
            message.starts_with(expected_edge),
            "{message:?} should name {expected_edge:?}"
        );
        assert!(
            message.ends_with(&format!("[{rule}]")),
            "{message:?} should cite {rule}"
        );
    }

    #[test]
    fn the_intended_graph_passes() {
        covers!("ARC-010", "ARC-011", "ARC-014");
        assert_eq!(violations(&legal()), Vec::<String>::new());
    }

    #[test]
    fn a_crate_may_not_depend_on_a_higher_layer() {
        covers!("ARC-010");
        let found = with_edge("firecraft-model", "firecraft-ports", false);
        assert_single(&found, "firecraft-model -> firecraft-ports:", "ARC-010");
        assert!(found[0].contains("layer L0 may depend only on lower layers, not on L1"));
    }

    #[test]
    fn a_crate_may_not_depend_on_its_own_layer() {
        covers!("ARC-010");
        let found = with_edge("firecraft-auth", "firecraft-clients", false);
        assert_single(&found, "firecraft-auth -> firecraft-clients:", "ARC-010");
    }

    #[test]
    fn layering_applies_to_dev_dependencies() {
        covers!("ARC-010");
        let found = with_edge("firecraft-store", "firecraft-engine", true);
        assert_single(
            &found,
            "firecraft-store -> firecraft-engine (dev-dependency):",
            "ARC-010",
        );
    }

    #[test]
    fn only_apps_may_depend_on_adapters() {
        covers!("ARC-010");
        let found = with_edge("firecraft-engine", "firecraft-platform-native", false);
        assert_single(
            &found,
            "firecraft-engine -> firecraft-platform-native:",
            "ARC-010",
        );
        let found = with_edge("firecraft-engine", "firecraft-platform-native", true);
        assert_single(
            &found,
            "firecraft-engine -> firecraft-platform-native",
            "ARC-010",
        );
        let found = with_edge("firecraft-testkit", "firecraft-platform-web", false);
        assert_single(
            &found,
            "firecraft-testkit -> firecraft-platform-web:",
            "ARC-010",
        );
        let found = with_edge("firecraft-testkit", "firecraft-platform-native", false);
        assert_single(
            &found,
            "firecraft-testkit -> firecraft-platform-native:",
            "ARC-010",
        );
        // Its tests may use the desktop adapter; the web adapter stays out.
        assert_eq!(
            with_edge("firecraft-testkit", "firecraft-platform-native", true),
            Vec::<String>::new()
        );
        let found = with_edge("firecraft-testkit", "firecraft-platform-web", true);
        assert_single(
            &found,
            "firecraft-testkit -> firecraft-platform-web (dev-dependency):",
            "ARC-010",
        );
    }

    #[test]
    fn an_adapter_may_depend_only_on_model_and_ports() {
        covers!("ARC-010");
        let found = with_edge("firecraft-platform-web", "firecraft-engine", false);
        assert_single(
            &found,
            "firecraft-platform-web -> firecraft-engine:",
            "ARC-010",
        );
        let found = with_edge("firecraft-platform-native", "firecraft-platform-web", false);
        assert_single(
            &found,
            "firecraft-platform-native -> firecraft-platform-web:",
            "ARC-010",
        );
    }

    #[test]
    fn an_app_may_use_only_the_adapter_of_its_platform() {
        covers!("ARC-010");
        let found = with_edge("firecraft-web", "firecraft-platform-native", false);
        assert_single(
            &found,
            "firecraft-web -> firecraft-platform-native:",
            "ARC-010",
        );
        let found = with_edge("firecraft-cli", "firecraft-platform-web", false);
        assert_single(
            &found,
            "firecraft-cli -> firecraft-platform-web:",
            "ARC-010",
        );
    }

    #[test]
    fn the_cli_may_not_depend_on_the_interface() {
        covers!("ARC-010");
        let found = with_edge("firecraft-cli", "firecraft-ui", false);
        // The interface library under `ui` is reported as well (ARC-011).
        assert!(found.iter().any(
            |message| message.starts_with("firecraft-cli -> firecraft-ui:")
                && message.ends_with("[ARC-010]")
        ));
        assert!(found.iter().any(|message| {
            message.starts_with("firecraft-cli -> firecraft-ui -> egui")
                && message.ends_with("[ARC-011]")
        }));
    }

    #[test]
    fn the_interfaces_core_uses_no_interface_library_and_not_the_interface() {
        covers!("ARC-010", "ARC-011");
        for library in ["egui", "eframe"] {
            for dev in [false, true] {
                let found = with_edge("firecraft-ui-core", library, dev);
                assert!(
                    found.iter().any(|message| message
                        .starts_with(&format!("firecraft-ui-core -> {library}"))
                        && message.ends_with("[ARC-011]")),
                    "{library}, dev {dev}: {found:#?}"
                );
            }
        }
        let found = with_edge("firecraft-ui-core", "firecraft-ui", false);
        assert!(
            found.iter().any(
                |message| message.starts_with("firecraft-ui-core -> firecraft-ui:")
                    && message.ends_with("[ARC-010]")
            ),
            "{found:#?}"
        );
        // Nor may the CLI use it: what it holds is the interface's.
        let found = with_edge("firecraft-cli", "firecraft-ui-core", false);
        assert_single(&found, "firecraft-cli -> firecraft-ui-core:", "ARC-010");
    }

    #[test]
    fn nothing_may_depend_on_an_app_or_on_xtask() {
        covers!("ARC-010");
        let found = with_edge("firecraft-ui", "firecraft-cli", false);
        assert_single(&found, "firecraft-ui -> firecraft-cli:", "ARC-010");
        let found = with_edge("firecraft", "xtask", false);
        assert_single(&found, "firecraft -> xtask:", "ARC-010");
        let found = with_edge("xtask", "firecraft-model", false);
        assert_single(&found, "xtask -> firecraft-model:", "ARC-010");
    }

    #[test]
    fn the_test_kit_is_only_a_dev_dependency() {
        covers!("ARC-010");
        let found = with_edge("firecraft-store", "firecraft-testkit", false);
        assert_single(&found, "firecraft-store -> firecraft-testkit:", "ARC-010");
        assert_eq!(
            with_edge("firecraft-store", "firecraft-testkit", true),
            Vec::<String>::new()
        );
        let found = with_edge("firecraft", "firecraft-testkit", false);
        assert_single(&found, "firecraft -> firecraft-testkit:", "ARC-010");
    }

    #[test]
    fn a_crate_missing_from_the_layer_table_fails() {
        covers!("ARC-010");
        let mut specs = legal();
        specs.push(("firecraft-xyz", vec!["firecraft-model"], vec![]));
        let found = violations(&specs);
        assert_single(&found, "firecraft-xyz:", "ARC-010");
        assert!(found[0].contains("not in the layer table"));
    }

    #[test]
    fn only_the_interface_may_use_interface_libraries() {
        covers!("ARC-011");
        for library in INTERFACE_LIBRARIES {
            let found = with_edge("firecraft-engine", library, false);
            // The crates above the engine that may not use the interface are reported as well.
            let direct = format!("firecraft-engine -> {library}:");
            assert!(
                found.iter().any(|message| message.starts_with(&direct)),
                "{found:#?}"
            );
            assert!(
                found.iter().all(|message| message.ends_with("[ARC-011]")),
                "{found:#?}"
            );
        }
        let found = with_edge("firecraft-cli", "eframe", false);
        assert_single(&found, "firecraft-cli -> eframe:", "ARC-011");
        let found = with_edge("firecraft-model", "egui", true);
        assert_single(
            &found,
            "firecraft-model -> egui (dev-dependency):",
            "ARC-011",
        );
    }

    #[test]
    fn an_interface_library_reached_indirectly_fails() {
        covers!("ARC-011");
        let mut specs = legal();
        specs.push(("charting", vec!["egui"], vec![]));
        if let Some(engine) = specs
            .iter_mut()
            .find(|(name, _, _)| *name == "firecraft-engine")
        {
            engine.1.push("charting");
        }
        let found = violations(&specs);
        // The engine and everything above it that may not use the interface.
        assert!(found.contains(&String::from(
            "firecraft-engine -> charting -> egui: only `firecraft-ui`, the test kit and the \
             interface apps may use an interface library, even indirectly [ARC-011]"
        )));
        assert!(
            found
                .iter()
                .any(|message| message.starts_with("firecraft-cli -> "))
        );
        // The test kit's exception of ARC-011 covers only an optional dependency behind a test
        // feature, not an interface library reached through the engine.
        assert!(
            found
                .iter()
                .any(|message| message.starts_with("firecraft-testkit -> firecraft-engine -> "))
        );
        assert!(
            !found
                .iter()
                .any(|message| message.starts_with("firecraft-ui "))
        );
        assert!(
            !found
                .iter()
                .any(|message| message.starts_with("firecraft "))
        );
    }

    #[test]
    fn model_depends_only_on_allowed_crates() {
        covers!("ARC-014");
        for (dependency, dev) in [("chrono", false), ("rand", false), ("tokio", true)] {
            let found = with_edge("firecraft-model", dependency, dev);
            assert_eq!(found.len(), 1, "{found:#?}");
            assert!(found[0].starts_with(&format!("firecraft-model -> {dependency}")));
            assert!(found[0].ends_with("[ARC-014]"));
        }
        // The same crate elsewhere is not model's business.
        assert_eq!(
            with_edge("firecraft-engine", "chrono", false),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_wasm_check_covers_layers_and_web_crates_only() {
        covers!("ARC-012");
        assert_eq!(
            wasm_packages(),
            [
                "firecraft-model",
                "firecraft-i18n",
                "firecraft-ports",
                "firecraft-auth",
                "firecraft-clients",
                "firecraft-store",
                "firecraft-engine",
                "firecraft-ui-core",
                "firecraft-ui",
                "firecraft-gui",
                "firecraft-platform-web",
                "firecraft-web",
            ]
        );
    }

    #[test]
    fn malformed_metadata_is_an_error() {
        covers!("ARC-010");
        assert!(Graph::from_metadata(&json!({})).is_err());
        assert!(Graph::from_metadata(&json!({ "packages": [], "workspace_members": [] })).is_err());
    }

    fn graph(specs: &[Spec<'_>]) -> Graph {
        Graph::from_metadata(&metadata(specs)).expect("synthetic metadata parses")
    }

    fn messages(graph: &Graph) -> Vec<String> {
        check(graph).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn the_test_kit_may_use_an_interface_library_behind_a_feature() {
        covers!("ARC-011");
        // A normal dependency of the test kit must be optional.
        let found = with_edge("firecraft-testkit", "egui_kittest", false);
        assert_single(&found, "firecraft-testkit -> egui_kittest:", "ARC-011");
        assert!(found[0].contains("only through an optional dependency"));
        let mut specs = legal();
        specs.push(("egui_kittest", vec!["egui"], vec![]));
        if let Some(testkit) = specs
            .iter_mut()
            .find(|(name, _, _)| *name == "firecraft-testkit")
        {
            testkit.1.push("egui_kittest");
        }
        let mut graph = graph(&specs);
        for declared in graph
            .members
            .get_mut("firecraft-testkit")
            .into_iter()
            .flatten()
        {
            declared.optional = true;
        }
        // Crates that use the test kit only as a dev-dependency do not reach its interface
        // library in their builds.
        assert_eq!(messages(&graph), Vec::<String>::new());
        // A default feature that turns it on puts it in every build of the test kit.
        for declared in graph
            .members
            .get_mut("firecraft-testkit")
            .into_iter()
            .flatten()
        {
            declared.default_on = true;
        }
        let found = messages(&graph);
        assert_single(&found, "firecraft-testkit -> egui_kittest:", "ARC-011");
        assert!(found[0].contains("not a default feature"));
    }

    #[test]
    fn reads_which_optional_dependencies_the_default_features_turn_on() {
        covers!("ARC-011");
        let package = json!({ "features": {
            "default": ["harness", "serde?/std"],
            "harness": ["dep:egui_kittest", "fixtures"],
            "fixtures": ["tokio/rt"],
            "extra": ["dep:egui"],
        }});
        let enabled = super::enabled_by_default(&package);
        for name in ["egui_kittest", "tokio"] {
            assert!(enabled.contains(name), "{name}");
        }
        for name in ["serde", "egui"] {
            assert!(!enabled.contains(name), "{name}");
        }
        let implicit = json!({ "features": { "default": ["egui_kittest"] } });
        assert!(super::enabled_by_default(&implicit).contains("egui_kittest"));
    }

    #[test]
    fn the_interface_apps_may_name_only_eframe_directly() {
        covers!("ARC-011");
        let found = with_edge("firecraft", "egui", false);
        assert_single(&found, "firecraft -> egui:", "ARC-011");
        assert!(found[0].contains("only on `eframe`"));
        assert_eq!(
            with_edge("firecraft-web", "eframe", false),
            Vec::<String>::new()
        );
        // The frame of the program that is not released, only where no default build holds it.
        for library in super::UNRELEASED_FRAME[0].1 {
            let found = with_edge("firecraft", library, false);
            assert_single(&found, &format!("firecraft -> {library}:"), "ARC-011");
            let optional = json!({ "name": library, "kind": null, "optional": true });
            let off = json!({ "default": [], "gpui-interface": [format!("dep:{library}")] });
            assert_eq!(
                with_declaration("firecraft", optional.clone(), off.clone()),
                Vec::<String>::new()
            );
            let on = json!({ "default": [format!("dep:{library}")] });
            let found = with_declaration("firecraft", optional.clone(), on);
            assert_single(&found, &format!("firecraft -> {library}:"), "ARC-011");
            // A feature that includes the one of the program may turn it on too; another feature,
            // alone or beside it, may not.
            let table = |own: Value| json!({ "default": [], "gpui-interface": [format!("dep:{library}")], "own": own });
            let test_only = table(json!(["gpui-interface", format!("{library}/test-support")]));
            assert_eq!(
                with_declaration("firecraft", optional.clone(), test_only),
                Vec::<String>::new()
            );
            for own in [format!("dep:{library}"), format!("{library}/test-support")] {
                let found = with_declaration("firecraft", optional.clone(), table(json!([own])));
                assert_single(&found, &format!("firecraft -> {library}:"), "ARC-011");
            }
            // The browser app may name the toolkit in the same way, but no desktop platform; and
            // neither behind a feature that a release may turn on, nor any layer below the
            // interface.
            let found = with_declaration("firecraft-web", optional.clone(), off.clone());
            if *library == "gpui" {
                assert_eq!(found, Vec::<String>::new());
            } else {
                assert_single(&found, &format!("firecraft-web -> {library}:"), "ARC-011");
            }
            for features in [
                json!({ "default": [], "new": [format!("dep:{library}")] }),
                json!({ "default": [format!("dep:{library}")] }),
            ] {
                let found = with_declaration("firecraft-web", optional.clone(), features);
                assert_single(&found, &format!("firecraft-web -> {library}:"), "ARC-011");
            }
            assert!(!with_declaration("firecraft-engine", optional, off).is_empty());
        }
        // The platform for the browser is handed over, and named by neither app.
        for app in ["firecraft", "firecraft-web"] {
            let optional = json!({ "name": "gpui_platform_web", "kind": null, "optional": true });
            let off = json!({ "default": [], "gpui-interface": ["dep:gpui_platform_web"] });
            let found = with_declaration(app, optional, off);
            assert_single(&found, &format!("{app} -> gpui_platform_web:"), "ARC-011");
        }
        // Their tests may drive the interface.
        assert_eq!(
            with_edge("firecraft", "egui_kittest", true),
            Vec::<String>::new()
        );
        // A dev-dependency on an interface library is refused elsewhere.
        let found = with_edge("firecraft-engine", "egui_kittest", true);
        assert_single(
            &found,
            "firecraft-engine -> egui_kittest (dev-dependency):",
            "ARC-011",
        );
    }

    #[test]
    fn other_toolkits_and_webviews_count_as_interface_libraries() {
        covers!("ARC-011", "ARC-001");
        for library in [
            "iced",
            "slint",
            "gtk4",
            "dioxus",
            "tauri",
            "wry",
            "webview2-com",
        ] {
            let found = with_edge("firecraft-store", library, false);
            assert!(
                found.iter().any(|message| message
                    .starts_with(&format!("firecraft-store -> {library}:"))
                    && message.ends_with("[ARC-011]")),
                "{found:#?}"
            );
        }
    }

    #[test]
    fn a_crate_may_be_a_dev_dependency_of_itself() {
        covers!("ARC-010");
        assert_eq!(
            with_edge("firecraft-store", "firecraft-store", true),
            Vec::<String>::new()
        );
        let found = with_edge("firecraft-store", "firecraft-store", false);
        assert_single(&found, "firecraft-store -> firecraft-store:", "ARC-010");
    }

    #[test]
    fn model_dependencies_are_checked_transitively() {
        covers!("ARC-014");
        let mut specs = legal();
        specs.push(("serde", vec!["serde_derive"], vec![]));
        specs.push(("serde_derive", vec![], vec![]));
        if let Some(model) = specs
            .iter_mut()
            .find(|(name, _, _)| *name == "firecraft-model")
        {
            model.1.push("serde");
        }
        let found = violations(&specs);
        assert_eq!(found.len(), 2, "{found:#?}");
        assert!(found[0].starts_with("firecraft-model -> serde: not on the allow list"));
        assert!(
            found[1].starts_with("firecraft-model -> serde -> serde_derive: not on the allow list")
        );
        assert!(found.iter().all(|message| message.ends_with("[ARC-014]")));
        // A dev-dependency has its own list, and the normal list does not cover it.
        let found = with_edge("firecraft-model", "proptest", true);
        assert_single(
            &found,
            "firecraft-model -> proptest (dev-dependency):",
            "ARC-014",
        );
        assert!(found[0].contains("MODEL_DEV_ALLOWED"));
    }

    #[test]
    fn every_crate_inherits_the_workspace_lints() {
        covers!("ARC-004", "ARC-002");
        let mut graph = graph(&legal());
        graph
            .workspace_lints
            .insert("firecraft-store".to_owned(), false);
        graph
            .workspace_lints
            .insert("firecraft-model".to_owned(), true);
        assert_eq!(
            messages(&graph),
            [
                "firecraft-store: its manifest lacks `[lints] workspace = true`, so the workspace \
              lints do not apply to it [ARC-004]"
            ]
        );
        assert!(has_workspace_lints(
            "[package]\nname = \"x\"\n\n[lints]\nworkspace = true\n"
        ));
        assert!(has_workspace_lints("lints.workspace = true\n[package]\n"));
        assert!(has_workspace_lints("lints = { workspace = true }\n"));
        assert!(!has_workspace_lints("[lints]\n# workspace = true\n"));
        assert!(!has_workspace_lints(
            "[package]\nworkspace = true\n[lints.rust]\nunsafe_code = \"forbid\"\n"
        ));
        // The reviewer's probe: the two lines inside a multi-line string are not a setting.
        assert!(!has_workspace_lints(
            "[package]\nreadme = \"\"\"\n[lints]\nworkspace = true\n\"\"\"\n"
        ));
        assert!(!has_workspace_lints(
            "[package]\nreadme = '''x\n[lints]\nworkspace = true\n'''\n"
        ));
        assert!(has_workspace_lints(
            "[package]\nreadme = \"\"\"x\"\"\"\n[lints]\nworkspace = true\n"
        ));
    }

    /// The legal graph, with `declaration` (as `cargo metadata` writes a dependency) added to
    /// `crate_name`, and with `features` as that crate's feature table.
    fn with_declaration(crate_name: &str, declaration: Value, features: Value) -> Vec<String> {
        let dependency = declaration["name"].as_str().unwrap().to_owned();
        let mut specs: Vec<Spec<'_>> = legal();
        if !specs.iter().any(|(name, _, _)| *name == dependency) {
            specs.push((dependency.as_str(), vec![], vec![]));
        }
        let mut json = metadata(&specs);
        let package = json["packages"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|package| package["name"] == crate_name)
            .unwrap();
        package["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(declaration);
        package["features"] = features;
        let graph = Graph::from_metadata(&json).unwrap();
        check(&graph).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn only_the_desktop_adapter_names_a_networking_library() {
        covers!("ARC-021");
        for library in NATIVE_NETWORKING {
            let found = with_edge("firecraft-engine", library, false);
            assert_single(
                &found,
                &format!("firecraft-engine -> {library}:"),
                "ARC-021",
            );
            assert!(found[0].contains("only `firecraft-platform-native`"));
            assert_eq!(
                with_edge("firecraft-platform-native", library, false),
                Vec::<String>::new()
            );
        }
        // An app, the web adapter and xtask are refused as well; tests and the test kit are not.
        for crate_name in ["firecraft-cli", "firecraft-platform-web", "xtask"] {
            let found = with_edge(crate_name, "reqwest", false);
            assert_single(&found, &format!("{crate_name} -> reqwest:"), "ARC-021");
        }
        assert_eq!(
            with_edge("firecraft-engine", "hyper", true),
            Vec::<String>::new()
        );
        assert_eq!(
            with_edge("firecraft-testkit", "hyper", false),
            Vec::<String>::new()
        );
        // A build dependency counts.
        let found = with_declaration(
            "firecraft-store",
            json!({ "name": "rustls", "kind": "build" }),
            json!({}),
        );
        assert_single(&found, "firecraft-store -> rustls:", "ARC-021");
    }

    /// The legal graph with `extra` packages added, and `dependency` added to the normal
    /// dependencies of `crate_name`.
    fn with_packages(
        crate_name: &str,
        dependency: &'static str,
        extra: &[Spec<'static>],
    ) -> Vec<String> {
        let mut specs = legal();
        specs.extend(extra.iter().cloned());
        if let Some(spec) = specs.iter_mut().find(|(name, _, _)| *name == crate_name) {
            spec.1.push(dependency);
        }
        violations(&specs)
    }

    #[test]
    fn a_networking_library_reached_through_another_crate_fails() {
        covers!("ARC-021");
        // A crate that is not on the list, which builds one that is: the engine would open a
        // socket through it unseen if only direct dependencies were read.
        let wrapper: &[Spec<'static>] = &[
            ("socket-wrapper", vec!["async-io"], vec![]),
            ("async-io", vec!["polling"], vec![]),
            ("polling", vec![], vec![]),
        ];
        let found = with_packages("firecraft-engine", "socket-wrapper", wrapper);
        assert_eq!(
            found,
            [
                "firecraft-engine -> socket-wrapper -> async-io: only `firecraft-platform-native` \
                 may build a networking library (NATIVE_NETWORKING in xtask/src/layers.rs), even \
                 through another crate; other crates connect through the `HttpClient` port \
                 [ARC-021]"
            ],
            "reported once, for the crate that names the wrapper, and not below the library"
        );
        // The same wrapper under the desktop adapter is its business, and an app that uses the
        // adapter does not reach it through the adapter.
        assert_eq!(
            with_packages("firecraft-platform-native", "socket-wrapper", wrapper),
            Vec::<String>::new()
        );
        // A dev-dependency builds nothing into the crate.
        let mut specs = legal();
        specs.extend(wrapper.iter().cloned());
        if let Some(engine) = specs
            .iter_mut()
            .find(|(name, _, _)| *name == "firecraft-engine")
        {
            engine.2.push("socket-wrapper");
        }
        assert_eq!(violations(&specs), Vec::<String>::new());
    }

    #[test]
    fn the_walk_stops_below_tokio_and_below_the_interface_libraries() {
        covers!("ARC-021");
        // Feature unification: once the adapter turns on `tokio`'s networking, `tokio` reaches
        // `mio` and `socket2` for every crate that uses it. Its networking is held by the `net`
        // rule and the lint bans instead.
        let tokio: &[Spec<'static>] = &[
            ("tokio", vec!["mio", "socket2"], vec![]),
            ("mio", vec![], vec![]),
            ("socket2", vec![], vec![]),
        ];
        assert_eq!(
            with_packages("firecraft-cli", "tokio", tokio),
            Vec::<String>::new()
        );
        // The toolkit's own stack (a D-Bus client for accessibility on Linux) is ARC-011's
        // business.
        let mut specs = legal();
        specs.push(("zbus", vec!["async-io"], vec![]));
        specs.push(("async-io", vec![], vec![]));
        if let Some(winit) = specs.iter_mut().find(|(name, _, _)| *name == "winit") {
            winit.1.push("zbus");
        }
        assert_eq!(violations(&specs), Vec::<String>::new());
        // A networking library beside `tokio`, not below it, is reported.
        let found = with_packages(
            "firecraft-store",
            "runtime",
            &[
                ("runtime", vec!["tokio", "smol"], vec![]),
                ("tokio", vec![], vec![]),
                ("smol", vec![], vec![]),
            ],
        );
        assert_single(&found, "firecraft-store -> runtime -> smol:", "ARC-021");
    }

    #[test]
    fn only_the_desktop_adapter_names_a_system_crate_that_opens_sockets() {
        covers!("ARC-021");
        for library in SYSTEM_SOCKETS {
            let found = with_edge("firecraft-engine", library, false);
            assert_single(
                &found,
                &format!("firecraft-engine -> {library}:"),
                "ARC-021",
            );
            assert!(found[0].contains("SYSTEM_SOCKETS"));
            assert_eq!(
                with_edge("firecraft-platform-native", library, false),
                Vec::<String>::new()
            );
            assert_eq!(
                with_edge("firecraft-engine", library, true),
                Vec::<String>::new()
            );
        }
        // Reached through a crate that uses it for files, it is not followed.
        assert_eq!(
            with_packages(
                "xtask",
                "tempfile",
                &[
                    ("tempfile", vec!["rustix"], vec![]),
                    ("rustix", vec![], vec![])
                ],
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn no_manifest_and_no_resolved_graph_turns_on_the_windows_networking_classes() {
        covers!("ARC-021");
        let windows = |kind: Value, features: Value| json!({ "name": "windows", "kind": kind, "features": features });
        for feature in ["Networking_Sockets", "Web_Http", "Networking", "Web"] {
            let found = with_declaration(
                "firecraft-ui",
                windows(Value::Null, json!(["UI_ViewManagement", feature])),
                json!({}),
            );
            assert_single(&found, "firecraft-ui -> windows:", "ARC-021");
            assert!(found[0].contains(&format!("`{feature}`")), "{found:#?}");
        }
        // In the desktop adapter, in a test, in the test kit, and from a feature of the crate.
        for crate_name in ["firecraft-platform-native", "firecraft-testkit"] {
            let found = with_declaration(
                crate_name,
                windows(Value::Null, json!(["Networking_Sockets"])),
                json!({}),
            );
            assert_single(&found, &format!("{crate_name} -> windows:"), "ARC-021");
        }
        let found = with_declaration(
            "firecraft-engine",
            windows(json!("dev"), json!(["Web_Http"])),
            json!({}),
        );
        assert_single(
            &found,
            "firecraft-engine -> windows (dev-dependency):",
            "ARC-021",
        );
        let renamed = json!({ "name": "windows", "rename": "win", "kind": null, "optional": true });
        let found = with_declaration(
            "firecraft-store",
            renamed,
            json!({ "sockets": ["win?/Networking_Sockets"] }),
        );
        assert_single(&found, "firecraft-store -> windows:", "ARC-021");
        // Other features, and names that only begin alike, are the crate's business.
        assert_eq!(
            with_declaration(
                "firecraft-ui",
                windows(
                    Value::Null,
                    json!(["UI_ViewManagement", "WebUI", "Win32_Networking"])
                ),
                json!({}),
            ),
            Vec::<String>::new()
        );
        // Turned on by a crate outside the workspace: seen in the resolved graph.
        let mut specs = legal();
        specs.push(("windows", vec![], vec![]));
        let mut json = metadata(&specs);
        for node in json["resolve"]["nodes"].as_array_mut().unwrap() {
            if node["id"] == id("windows").as_str() {
                node["features"] = json!(["Foundation", "Networking_Sockets"]);
            }
        }
        let found: Vec<String> = check(&Graph::from_metadata(&json).unwrap())
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_single(&found, "windows:", "ARC-021");
        assert!(found[0].contains("`Networking_Sockets`"), "{found:#?}");
    }

    #[test]
    fn only_the_web_adapter_names_the_browser_bindings() {
        covers!("ARC-021");
        for binding in BROWSER_BINDINGS
            .iter()
            .chain(&["gloo-timers", "gloo-utils"])
        {
            let found = with_edge("firecraft-web", binding, false);
            assert_single(&found, &format!("firecraft-web -> {binding}:"), "ARC-021");
            assert!(found[0].contains("only `firecraft-platform-web`"));
            assert_eq!(
                with_edge("firecraft-platform-web", binding, false),
                Vec::<String>::new()
            );
        }
        let found = with_edge("firecraft-platform-native", "web-sys", false);
        assert_single(&found, "firecraft-platform-native -> web-sys:", "ARC-021");
    }

    #[test]
    fn only_the_desktop_adapter_and_the_cli_turn_on_tokio_networking() {
        covers!("ARC-021");
        let tokio =
            |features: Value| json!({ "name": "tokio", "kind": null, "features": features });
        for crate_name in ["firecraft-platform-native", "firecraft-cli"] {
            assert_eq!(
                with_declaration(crate_name, tokio(json!(["rt", "net"])), json!({})),
                Vec::<String>::new()
            );
        }
        for features in [json!(["rt", "net"]), json!(["full"])] {
            let found = with_declaration("firecraft-engine", tokio(features), json!({}));
            assert_single(&found, "firecraft-engine -> tokio:", "ARC-021");
            assert!(found[0].contains("TOKIO_NET_ALLOWED"));
        }
        assert_eq!(
            with_declaration("firecraft-engine", tokio(json!(["rt", "sync"])), json!({})),
            Vec::<String>::new()
        );
        // The CLI needs the driver of `net` for its signals, and nothing else of `full`.
        let found = with_declaration("firecraft-cli", tokio(json!(["full"])), json!({}));
        assert_single(&found, "firecraft-cli -> tokio:", "ARC-021");
        let plain = || tokio(json!(["rt", "net"]));
        let found = with_declaration("firecraft-cli", plain(), json!({ "all": ["tokio/full"] }));
        assert_single(&found, "firecraft-cli -> tokio:", "ARC-021");
        assert_eq!(
            with_declaration("firecraft-cli", plain(), json!({ "io": ["tokio/net"] })),
            Vec::<String>::new()
        );
        // A feature of the crate's own that turns it on, even when renamed and optional.
        let renamed = json!({ "name": "tokio", "rename": "rt", "kind": null, "optional": true });
        let found = with_declaration("firecraft-store", renamed, json!({ "io": ["rt?/net"] }));
        assert_single(&found, "firecraft-store -> tokio:", "ARC-021");
        // As a dev-dependency it is a test's business.
        let dev = json!({ "name": "tokio", "kind": "dev", "features": ["net"] });
        assert_eq!(
            with_declaration("firecraft-engine", dev, json!({})),
            Vec::<String>::new()
        );
    }

    #[test]
    fn no_release_dependency_turns_on_a_test_only_feature() {
        covers!("ARC-091");
        let ports = |kind: Value, features: Value| json!({ "name": "firecraft-ports", "kind": kind, "features": features });
        let found = with_declaration(
            "firecraft-engine",
            ports(Value::Null, json!(["fakes"])),
            json!({}),
        );
        assert_single(&found, "firecraft-engine -> firecraft-ports:", "ARC-091");
        assert!(found[0].contains("test-only feature `fakes` in a normal dependency"));
        let found = with_declaration(
            "firecraft-engine",
            ports(json!("build"), json!(["fakes"])),
            json!({}),
        );
        assert!(found[0].contains("in a build dependency"), "{found:#?}");
        assert_eq!(
            with_declaration(
                "firecraft-engine",
                ports(json!("dev"), json!(["fakes"])),
                json!({})
            ),
            Vec::<String>::new()
        );
        for feature in ["checker", "pseudo", "test-catalogs"] {
            let i18n = json!({ "name": "firecraft-i18n", "kind": null, "features": [feature] });
            let found = with_declaration("firecraft-cli", i18n, json!({}));
            assert_single(&found, "firecraft-cli -> firecraft-i18n:", "ARC-091");
        }
        // What lets a test lose the connections, in the interface and in what it is drawn from.
        for interface in ["firecraft-gui", "firecraft-ui-core"] {
            let probed = json!({ "name": interface, "kind": null, "features": ["probe"] });
            let found = with_declaration("firecraft", probed, json!({}));
            let edge = format!("firecraft -> {interface}:");
            let found = found.iter().filter(|it| it.contains("feature `probe`"));
            assert!(
                found.into_iter().any(|it| it.starts_with(&edge)),
                "{interface}"
            );
        }
        // The test routing of QA-057, in the adapter an app depends on and in the ports.
        let native =
            json!({ "name": "firecraft-platform-native", "kind": null, "features": ["testkit"] });
        let found = with_declaration("firecraft", native, json!({}));
        assert_single(&found, "firecraft -> firecraft-platform-native:", "ARC-091");
        let found = with_declaration(
            "firecraft-engine",
            ports(Value::Null, json!(["testkit"])),
            json!({}),
        );
        assert_single(&found, "firecraft-engine -> firecraft-ports:", "ARC-091");
        // A feature that is not test-only is the crate's business.
        let other = json!({ "name": "firecraft-i18n", "kind": null, "features": ["plurals"] });
        assert_eq!(
            with_declaration("firecraft-cli", other, json!({})),
            Vec::<String>::new()
        );
        // The test kit is refused as a normal dependency by the layering rule.
        let found = with_edge("firecraft-cli", "firecraft-testkit", false);
        assert_single(&found, "firecraft-cli -> firecraft-testkit:", "ARC-010");
    }

    #[test]
    fn no_test_only_feature_is_on_by_default() {
        covers!("ARC-091");
        let plain = json!({ "name": "url", "kind": null });
        // The crate's own test-only feature, reached through another default feature.
        let found = with_declaration(
            "firecraft-ports",
            plain.clone(),
            json!({ "default": ["testing"], "testing": ["fakes"], "fakes": [] }),
        );
        assert_single(&found, "firecraft-ports:", "ARC-091");
        assert!(found[0].contains("default features include the test-only feature `fakes`"));
        // An app's own test-only feature: no dependency turns it on, so only its defaults can.
        let found = with_declaration(
            "firecraft-cli",
            plain.clone(),
            json!({ "default": ["crash-test"], "crash-test": [] }),
        );
        assert_single(&found, "firecraft-cli:", "ARC-091");
        assert!(found[0].contains("the test-only feature `crash-test`"));
        assert_eq!(
            with_declaration(
                "firecraft-ports",
                plain,
                json!({ "default": [], "fakes": [] })
            ),
            Vec::<String>::new()
        );
        // A default feature of another crate that forwards to one.
        let i18n = json!({ "name": "firecraft-i18n", "kind": null, "rename": "text" });
        let found = with_declaration(
            "firecraft-engine",
            i18n.clone(),
            json!({ "default": ["text/pseudo"] }),
        );
        assert_single(&found, "firecraft-engine -> firecraft-i18n:", "ARC-091");
        // The same forward behind a feature that is off by default is not in a release build.
        assert_eq!(
            with_declaration(
                "firecraft-engine",
                i18n,
                json!({ "default": [], "pseudo": ["text/pseudo"] })
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_release_build_of_each_app_has_no_test_only_feature() {
        covers!("ARC-091");
        let clean = "firecraft-cli v0.0.1 (/work/apps/firecraft-cli)|\n\
                     firecraft-ports v0.0.1 (/work/crates/ports)|\n\
                     firecraft-i18n v0.0.1 (/work/crates/i18n)|plurals (*)\n\
                     tokio v1.54.2|default,net,rt\n";
        assert_eq!(release_violations("firecraft-cli", clean), Ok(Vec::new()));
        let fakes = clean.replace("crates/ports)|", "crates/ports)|default,fakes");
        let found: Vec<String> = release_violations("firecraft-cli", &fakes)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_single(&found, "firecraft-cli -> firecraft-ports:", "ARC-091");
        assert!(found[0].contains("test-only feature `fakes` turned on"));
        let pseudo = clean.replace("|plurals (*)", "|checker,pseudo,test-catalogs (*)");
        assert_eq!(
            release_violations("firecraft-cli", &pseudo).unwrap().len(),
            3
        );
        // The app's own feature shows on its own line of the tree.
        let crash = clean.replace("apps/firecraft-cli)|", "apps/firecraft-cli)|crash-test");
        assert_eq!(
            release_violations("firecraft-cli", &crash).unwrap().len(),
            1
        );
        // What lets a test lose the connections.
        let probed = format!("{clean}firecraft-ui-core v0.0.1 (/work/crates/ui-core)|probe\n");
        assert_eq!(release_violations("firecraft", &probed).unwrap().len(), 1);
        // The test routing of QA-057.
        let routed = format!(
            "{}firecraft-platform-native v0.0.1 (/work/crates/platform-native)|testkit\n",
            clean.replace("crates/ports)|", "crates/ports)|testkit")
        );
        assert_eq!(release_violations("firecraft", &routed).unwrap().len(), 2);
        let kit = format!("{clean}firecraft-testkit v0.0.1 (/work/crates/testkit)|\n");
        let found: Vec<String> = release_violations("firecraft", &kit)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_single(&found, "firecraft -> firecraft-testkit:", "ARC-091");
        // Output that cannot be read is an error, not a pass.
        assert!(release_violations("firecraft", "").is_err());
        assert!(release_violations("firecraft", "firecraft v0.0.1\n").is_err());
    }

    #[test]
    fn no_release_build_holds_the_program_that_is_not_released_or_its_interface() {
        covers!("ARC-091", "ARC-011");
        let tree = "firecraft v0.0.1 (/work/apps/firecraft)|\n\
                    firecraft-ui v0.0.1 (/work/crates/ui)|\n\
                    eframe v0.38.1|wgpu\n";
        assert_eq!(release_violations("firecraft", tree), Ok(Vec::new()));
        let on = tree.replace("apps/firecraft)|", "apps/firecraft)|gpui-interface");
        let found = release_violations("firecraft", &on).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        for package in [
            "gpui v0.3.0|default",
            "gpui_platform_windows v0.3.0|d3d11",
            "gpui_renderer_d3d11 v0.3.0|",
            "firecraft-gui v0.0.1 (/work/crates/gui)|",
        ] {
            let found = release_violations("firecraft", &format!("{tree}{package}\n")).unwrap();
            assert_eq!(found.len(), 1, "{package}: {found:?}");
            assert!(found[0].to_string().contains("not released"));
        }

        // The browser app, whose feature is on, and what comes with it.
        let web = "firecraft-web v0.0.1 (/work/apps/firecraft-web)|\n\
                   firecraft-ui v0.0.1 (/work/crates/ui)|\n";
        assert_eq!(release_violations("firecraft-web", web), Ok(Vec::new()));
        let on = web.replace("firecraft-web)|", "firecraft-web)|gpui-interface")
            + "firecraft-gui v0.0.1 (/work/crates/gui)|\ngpui v0.3.0|\n";
        let found = release_violations("firecraft-web", &on).unwrap();
        assert_eq!(found.len(), 3, "{found:?}");

        // The programs of a shipped app: its own, and another only behind such a feature.
        let checked = |target: Value| {
            let mut json = metadata(&legal());
            let package = json["packages"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|package| package["name"] == "firecraft")
                .unwrap();
            package["targets"] = json!([{ "name": "firecraft", "kind": ["bin"] }, target]);
            messages(&Graph::from_metadata(&json).unwrap())
        };
        let needs = |features: Value| {
            json!({
                "name": "firecraft-gpui", "kind": ["bin"], "required-features": features
            })
        };
        assert_eq!(
            checked(needs(json!(["gpui-interface"]))),
            Vec::<String>::new()
        );
        let library = json!({ "name": "firecraft_host", "kind": ["lib"] });
        assert_eq!(checked(library), Vec::<String>::new());
        for features in [json!([]), json!(["accent"])] {
            let found = checked(needs(features));
            assert_single(&found, "firecraft:", "ARC-091");
            assert!(found[0].contains("`firecraft-gpui`"), "{found:?}");
        }

        // What a release builds and packages is named program by program, and that is none.
        assert_eq!(crate::package::PROGRAMS, ["firecraft", "firecraft-cli"]);
        let args = crate::paths::release_build_args(None);
        assert!(!args.iter().any(|arg| arg.contains("feature")), "{args:?}");
    }

    /// The check itself, with a violation in one of the things it looks at.
    #[test]
    fn the_check_looks_at_the_workspace_every_release_build_and_the_web_build() {
        covers!("ARC-010", "ARC-091");
        let config = "[build]\ntarget = \"index.html\"\n";
        let found = |specs: &[Spec<'_>], bad_tree: &str, page: &str, config: &str| {
            let tree = |app: &str, _: &str| {
                let more = if app == bad_tree {
                    "\ngpui v0.3.0|"
                } else {
                    ""
                };
                Ok(format!("{app} v0.0.1 (/work/apps/{app})|{more}\n"))
            };
            let read = |path: &str| match path {
                super::WEB_PAGE => Ok(page.to_owned()),
                crate::web::TRUNK_CONFIG => Ok(config.to_owned()),
                _ => Err(format!("{path} is not looked at")),
            };
            let found = super::every_violation(&graph(specs), tree, read).unwrap();
            found.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        assert_eq!(found(&legal(), "", "", config), Vec::<String>::new());
        for (app, _) in super::RELEASE_BUILDS {
            assert_single(&found(&legal(), app, "", config), app, "ARC-091");
        }
        let page = "<link data-cargo-features=\"gpui-interface\">";
        assert_single(
            &found(&legal(), "", page, config),
            "firecraft-web:",
            "ARC-091",
        );
        let on = format!("{config}all_features = true\n");
        assert_single(&found(&legal(), "", "", &on), "firecraft-web:", "ARC-091");
        let mut specs = legal();
        let model = specs
            .iter_mut()
            .find(|(name, ..)| *name == "firecraft-model");
        model.unwrap().1.push("firecraft-engine");
        assert!(!found(&specs, "", "", config).is_empty());
    }

    /// `cargo tree` is asked for the build without features, so nothing else may add one.
    #[test]
    fn the_page_and_the_configuration_of_the_web_build_turn_no_feature_on() {
        covers!("ARC-091");
        let page = r#"<link data-trunk rel="rust" data-cargo-profile="release-web">"#;
        let config = "[build]\ntarget = \"index.html\"\n";
        let found = |page: &str, config: &str| {
            let found = super::web_build_violations(page, config).unwrap();
            found.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        assert_eq!(found(page, config), Vec::<String>::new());
        for attribute in [
            "data-cargo-features=\"gpui-interface\"",
            "DATA-cargo-all-features",
        ] {
            let on = page.replace("data-trunk", &format!("data-trunk {attribute}"));
            assert_single(&found(&on, config), "firecraft-web:", "ARC-091");
        }
        for key in ["features = [\"gpui-interface\"]", "all_features = true"] {
            let on = format!("{config}{key}\n");
            assert_single(&found(page, &on), "firecraft-web:", "ARC-091");
        }
        // Another page would not be looked at.
        for other in [
            "",
            "[build]\n",
            "[build]\ntarget = \"other.html\"\n",
            "[build]\ntarget = 1\n",
        ] {
            let found = found(page, other);
            assert_single(&found, "firecraft-web:", "ARC-091");
            assert!(
                found[0].contains("does not build `index.html`"),
                "{found:?}"
            );
        }
        assert!(super::web_build_violations(page, "[build").is_err());
        // Those of the repository, which Trunk is started with alone.
        let read = |path: &str| crate::repo::read(path).unwrap();
        let (page, config) = (read(super::WEB_PAGE), read(crate::web::TRUNK_CONFIG));
        assert!(page.contains("data-cargo-profile"));
        assert_eq!(found(&page, &config), Vec::<String>::new());
    }

    /// The names a release build must not hold, each with the test-only feature an item that
    /// names it must be declared for: the stand-in browser and the hurried clock of a test
    /// build's program (QA-057), with the variables that drive them; the CLI's trigger file of
    /// an interrupt (QA-032); and the hidden argument with which the keychain contract test
    /// drives the two programs (LOC-017).
    const STAND_INS: &[(&str, &str)] = &[
        ("test_browser", "testkit"),
        ("TestBrowser", "testkit"),
        ("FIRECRAFT_TEST_SIGN_IN", "testkit"),
        ("test_clock", "testkit"),
        ("HurriedClock", "testkit"),
        ("FIRECRAFT_TEST_WAIT_LIMIT_MS", "testkit"),
        ("FIRECRAFT_TEST_INTERRUPT_FILE", "testkit"),
        ("--keychain-test-item", "keychain-test"),
        ("test_item", "keychain-test"),
    ];

    /// The modules that hold them, each declared only for the adapter's test-only feature.
    const STAND_IN_MODULES: &[&str] = &["test_browser", "test_clock"];

    /// Where a release build's code comes from: the `src/` folder of every workspace crate that a
    /// shipped program ([`super::RELEASE_BUILDS`]) builds in, through its normal and build
    /// dependencies that are not optional or that its default features turn on, read from the
    /// same `cargo metadata` graph as the rest of `cargo xtask layers`.
    fn release_sources(graph: &super::Graph) -> Vec<String> {
        let mut seen = std::collections::BTreeSet::new();
        let mut pending: Vec<String> = super::RELEASE_BUILDS
            .iter()
            .map(|(app, _)| (*app).to_owned())
            .collect();
        while let Some(name) = pending.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            for dependency in graph.members.get(&name).into_iter().flatten() {
                let built = !dependency.dev && (!dependency.optional || dependency.default_on);
                if built && graph.members.contains_key(&dependency.name) {
                    pending.push(dependency.name.clone());
                }
            }
        }
        seen.iter()
            .filter_map(|name| graph.manifests.get(name))
            .filter_map(|manifest| {
                let folder = std::path::Path::new(manifest).parent()?;
                Some(format!("{}/src/", crate::repo::relative(folder)?))
            })
            .collect()
    }

    /// The attribute that keeps an item out of every build without the feature `feature`.
    fn gated(attribute: &str, feature: &str) -> bool {
        let attribute = attribute.trim();
        let named = format!("feature = \"{feature}\"");
        attribute.starts_with("#[cfg(")
            && attribute.contains(&named)
            && !attribute.contains(&format!("not({named})"))
    }

    /// Each line of `sources` (repository path, text) that names a stand-in and is not inside a
    /// module or a function declared only for the stand-in's feature, as `path:line`. The
    /// stand-in modules' own files, which the adapter's `lib.rs` declares that way, are not read
    /// here: [`undeclared_modules`] holds them to it.
    fn ungated_mentions(sources: &[(String, String)], roots: &[String]) -> Vec<String> {
        let mut found = Vec::new();
        for (path, text) in sources {
            let own = STAND_IN_MODULES.iter().any(|module| {
                path.ends_with(&format!("/{module}.rs")) || path.contains(&format!("/{module}/"))
            });
            if own || !roots.iter().any(|root| path.starts_with(root.as_str())) {
                continue;
            }
            let lines: Vec<&str> = text.lines().collect();
            for (index, line) in lines.iter().enumerate() {
                if line.trim_start().starts_with("//") || line.trim_start().starts_with("#[") {
                    continue;
                }
                let features: Vec<&str> = STAND_INS
                    .iter()
                    .filter(|(name, _)| line.contains(name))
                    .map(|(_, feature)| *feature)
                    .collect();
                if features.is_empty() {
                    continue;
                }
                // The item the line belongs to: the nearest line above, or the line itself, that
                // starts at the left margin and is not an attribute, a comment or a closing brace.
                let item = (0..=index).rev().find(|at| {
                    let above = lines[*at];
                    !above.starts_with(' ')
                        && !above.starts_with('}')
                        && !above.starts_with("#[")
                        && !above.starts_with("//")
                        && !above.trim().is_empty()
                });
                let attributes = item.map_or(Vec::new(), |at| {
                    lines[..at]
                        .iter()
                        .rev()
                        .take_while(|above| above.starts_with("#[") || above.starts_with("//"))
                        .copied()
                        .collect()
                });
                let declared = features
                    .iter()
                    .all(|feature| attributes.iter().any(|attribute| gated(attribute, feature)));
                if !declared {
                    found.push(format!("{path}:{}", index.saturating_add(1)));
                }
            }
        }
        found
    }

    /// The stand-in modules that the adapter's `lib.rs` does not declare, or declares without
    /// the `testkit` feature.
    fn undeclared_modules(lib: &str) -> Vec<&'static str> {
        let lines: Vec<&str> = lib.lines().collect();
        STAND_IN_MODULES
            .iter()
            .copied()
            .filter(|module| {
                let declaration = format!("pub mod {module};");
                let at = lines.iter().position(|line| line.trim() == declaration);
                !at.is_some_and(|at| {
                    lines[..at]
                        .iter()
                        .rev()
                        .take_while(|above| above.starts_with("#[") || above.starts_with("///"))
                        .any(|attribute| gated(attribute, "testkit"))
                })
            })
            .collect()
    }

    /// No release build holds the stand-in browser, the hurried clock or the names of their
    /// variables (ARC-091, QA-057): their modules exist only with the desktop adapter's
    /// `testkit` feature, every line of the adapter and the native apps that names them sits in
    /// an item declared only for that feature, and the release check refuses a build with the
    /// feature turned on.
    #[test]
    fn no_release_build_holds_the_stand_in_browser_or_its_variables() {
        covers!("ARC-091", "QA-057");
        let lib = crate::repo::read("crates/platform-native/src/lib.rs").unwrap();
        assert_eq!(undeclared_modules(&lib), Vec::<&str>::new());
        let roots = release_sources(&super::metadata().unwrap());
        // Every crate of a shipped program is read, not only the adapter and the apps.
        for expected in [
            "apps/firecraft/src/",
            "apps/firecraft-cli/src/",
            "apps/firecraft-web/src/",
            "crates/platform-native/src/",
            "crates/platform-web/src/",
            "crates/engine/src/",
            "crates/ui/src/",
            "crates/ui-core/src/",
            "crates/auth/src/",
            "crates/clients/src/",
            "crates/store/src/",
            "crates/ports/src/",
            "crates/model/src/",
        ] {
            assert!(
                roots.iter().any(|root| root == expected),
                "{expected}: {roots:?}"
            );
        }
        assert!(
            !roots.iter().any(|root| root.contains("testkit")),
            "{roots:?}"
        );
        let sources: Vec<(String, String)> = crate::repo::files()
            .unwrap()
            .into_iter()
            .filter(|path| path.ends_with(".rs"))
            .filter(|path| roots.iter().any(|root| path.starts_with(root.as_str())))
            .map(|path| {
                let text = crate::repo::read(&path).unwrap();
                (path, text)
            })
            .collect();
        assert!(
            sources
                .iter()
                .any(|(path, text)| path == "apps/firecraft-cli/src/store.rs"
                    && text.contains("TestBrowser")),
            "the CLI's test build uses the stand-in browser"
        );
        assert_eq!(ungated_mentions(&sources, &roots), Vec::<String>::new());
        for (package, feature) in [
            ("firecraft-platform-native", "testkit"),
            ("firecraft-cli", "testkit"),
        ] {
            assert!(super::TEST_ONLY_FEATURES.contains(&(package, feature)));
        }
        let routed = "firecraft-cli v0.0.1 (/work/apps/firecraft-cli)|\n\
                      firecraft-platform-native v0.0.1 (/work/crates/platform-native)|testkit\n";
        assert_eq!(
            release_violations("firecraft-cli", routed).unwrap().len(),
            1
        );
    }

    /// The check itself: a mention outside a gated item, and a module declared without the
    /// feature, are each found.
    #[test]
    fn a_stand_in_named_outside_the_test_build_is_found() {
        covers!("ARC-091");
        let gated_use = "#[cfg(feature = \"testkit\")]\nfn opener() -> Arc<dyn Opener> {\n    \
                         Arc::new(test_browser::TestBrowser::from_environment())\n}\n";
        let plain_use = "fn opener() -> Arc<dyn Opener> {\n    \
                         Arc::new(test_browser::TestBrowser::from_environment())\n}\n";
        let negated = "#[cfg(not(feature = \"testkit\"))]\nconst NAME: &str = \
                       \"FIRECRAFT_TEST_SIGN_IN\";\n";
        // A name of the keychain contract test must be declared for its own feature.
        let keychain_gated = "#[cfg(feature = \"keychain-test\")]\nfn hidden() -> Option<u8> {\n    \
                              vault::test_item::run(&args)\n}\n";
        let keychain_wrong = "#[cfg(feature = \"testkit\")]\nfn hidden() -> Option<u8> {\n    \
                              vault::test_item::run(&args)\n}\n";
        let sources = vec![
            (
                String::from("apps/firecraft-cli/src/a.rs"),
                String::from(gated_use),
            ),
            (
                String::from("apps/firecraft-cli/src/b.rs"),
                String::from(plain_use),
            ),
            (
                String::from("apps/firecraft/src/c.rs"),
                String::from(negated),
            ),
            // A test of the CLI is not part of a release build.
            (
                String::from("apps/firecraft-cli/tests/d.rs"),
                String::from(plain_use),
            ),
            (
                String::from("apps/firecraft/src/e.rs"),
                String::from(keychain_gated),
            ),
            (
                String::from("apps/firecraft/src/f.rs"),
                String::from(keychain_wrong),
            ),
        ];
        let roots = [
            String::from("apps/firecraft-cli/src/"),
            String::from("apps/firecraft/src/"),
        ];
        assert_eq!(
            ungated_mentions(&sources, &roots),
            [
                "apps/firecraft-cli/src/b.rs:2",
                "apps/firecraft/src/c.rs:2",
                "apps/firecraft/src/f.rs:3"
            ]
        );
        let gated_lib = "#[cfg(all(feature = \"testkit\", not(target_arch = \"wasm32\")))]\n\
                         pub mod test_browser;\n\
                         #[cfg(all(feature = \"testkit\", not(target_arch = \"wasm32\")))]\n\
                         pub mod test_clock;\n";
        assert_eq!(undeclared_modules(gated_lib), Vec::<&str>::new());
        let open_lib = "pub mod test_browser;\n\
                        #[cfg(not(target_arch = \"wasm32\"))]\npub mod test_clock;\n";
        assert_eq!(undeclared_modules(open_lib), ["test_browser", "test_clock"]);
    }
}
