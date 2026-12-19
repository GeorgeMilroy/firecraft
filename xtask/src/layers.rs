//! `cargo xtask layers`: the crate layering rules of ARC-010, ARC-011 and ARC-014, checked against
//! the dependency graph that `cargo metadata --all-features` reports, so that a dependency
//! reached only through a non-default feature is checked too.
//!
//! The rules, with the tables below as their only source:
//!
//! - A layered crate (L0 to L5) depends only on layered crates of a strictly lower layer.
//! - An adapter depends only on `model` and `ports`.
//! - Only apps depend on adapters, and each app only on the adapter of its platform. The CLI does
//!   not depend on `ui`.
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
//!   on `eframe` alone, which starts the application frame. No other crate may depend on one,
//!   directly or through another crate. The rule covers normal and build dependencies,
//!   transitively. A direct dev-dependency on an interface library is refused everywhere except
//!   in `ui`, the two interface apps and the test kit.
//! - `model` (ARC-014): every crate it reaches through normal and build dependencies is on an
//!   explicit allow list, so that nothing which performs I/O, reads the clock or generates
//!   randomness gets in unreviewed. Its dev-dependencies have an allow list of their own, so that
//!   a test-only crate does not become allowed in the build.
//! - Every workspace crate inherits the workspace lints (`[lints] workspace = true`). Cargo only
//!   warns when it does not, and the lints then silently stop applying (ARC-002, ARC-004).
//!
//! The layering rules apply to dev-dependencies too, except where stated: a test that needs an
//! adapter belongs in an app.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use serde_json::Value;

use crate::process;

/// Which part of the architecture a workspace crate belongs to (spec 002, section 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A layered crate, L0 to L5.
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
    ("firecraft-ui", Kind::Layer(5)),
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

/// Crates that embed a webview, which the app must never contain (ARC-001).
pub const WEBVIEWS: &[&str] = &["tauri", "wry", "webview2-com", "web-view", "webkit2gtk"];

/// External crates that `model` may reach through normal and build dependencies (ARC-014). Each
/// entry needs a review showing that the crate, with the features `model` enables, performs no
/// I/O, reads no clock and generates no randomness. Internal crates are governed by the layer
/// rules instead.
pub const MODEL_ALLOWED: &[&str] = &[];

/// External crates that `model` may name as dev-dependencies, for its tests only.
pub const MODEL_DEV_ALLOWED: &[&str] = &[];

/// The crates that must compile for WebAssembly (ARC-012): layers L0 to L5, the web adapter and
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

pub fn run() -> Result<(), String> {
    let graph = metadata()?;
    let violations = check(&graph);
    if violations.is_empty() {
        println!(
            "layers: {} workspace crates follow ARC-010, ARC-011 and ARC-014 and inherit the \
             workspace lints",
            graph.members.len()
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
}

/// The dependencies (by the name the manifest uses for them) that a package's default features
/// turn on, following features through each other: `dep:x`, `x/feature` and a feature named
/// after an optional dependency all turn `x` on; `x?/feature` does not.
fn enabled_by_default(package: &Value) -> BTreeSet<String> {
    let features = package.get("features").and_then(Value::as_object);
    let mut enabled = BTreeSet::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut queue: Vec<String> = vec![String::from("default")];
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
            } else if let Some((dependency, _)) = entry.split_once('/') {
                if !dependency.ends_with('?') {
                    enabled.insert(dependency.to_owned());
                }
            } else {
                queue.push(entry.to_owned());
            }
        }
    }
    enabled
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
            let mut declared = Vec::new();
            let by_default = enabled_by_default(package);
            for dependency in array(package, "dependencies")? {
                let name = string(dependency, "name")?;
                let key = dependency
                    .get("rename")
                    .and_then(Value::as_str)
                    .unwrap_or(name);
                let optional = dependency.get("optional").and_then(Value::as_bool) == Some(true);
                declared.push(Declared {
                    name: name.to_owned(),
                    dev: dependency.get("kind").and_then(Value::as_str) == Some("dev"),
                    optional,
                    default_on: optional && by_default.contains(key),
                });
            }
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
        }
        Ok(graph)
    }

    /// The names of every package in the resolved graph.
    pub fn package_names(&self) -> BTreeSet<&str> {
        self.names.values().map(String::as_str).collect()
    }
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
        Kind::Layer(5)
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
    }
    violations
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
            Kind::Layer(5) => None,
            Kind::TestKit if dependency.dev || (dependency.optional && !dependency.default_on) => {
                None
            }
            Kind::TestKit => Some(
                "the test kit may use an interface library only through an optional dependency, \
                 behind a feature that only tests turn on (not a default feature)",
            ),
            Kind::App {
                interface: true, ..
            } if dependency.dev || to == APP_FRAME => None,
            Kind::App {
                interface: true, ..
            } => Some(
                "an interface app may depend directly only on `eframe`, to start the frame; the \
                 interface itself belongs in `firecraft-ui`",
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
        (Kind::App { interface, .. }, Kind::Layer(to_layer)) => interface || to_layer < 5,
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
        (Kind::App { .. }, Kind::Layer(_)) => {
            String::from("an app without an interface may not depend on `firecraft-ui`")
        }
        (_, Kind::Adapter(_)) => String::from("only apps may depend on an adapter"),
        (_, Kind::App { .. }) => String::from("nothing may depend on an app"),
        (_, Kind::Tool) => String::from("nothing may depend on xtask"),
        (Kind::Tool, _) => {
            String::from("xtask may depend on no FireCraft crate except the test kit")
        }
        (Kind::TestKit, _) => {
            String::from("the test kit may depend only on layered crates (L0 to L5)")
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
    use super::{Graph, INTERFACE_LIBRARIES, check, has_workspace_lints, wasm_packages};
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
                "firecraft-ui",
                vec!["firecraft-engine", "egui", "egui_tiles"],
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
                "firecraft-ui",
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
}
