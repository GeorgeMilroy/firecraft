//! `cargo xtask layers`: the crate layering rules of ARC-010, ARC-011 and ARC-014, checked against
//! the dependency graph that `cargo metadata` reports.
//!
//! The rules, with the table below as their only source:
//!
//! - A layered crate (L0 to L5) depends only on layered crates of a strictly lower layer.
//! - An adapter depends only on `model` and `ports`.
//! - Only apps depend on adapters, and each app only on the adapter of its platform. The CLI does
//!   not depend on `ui`.
//! - `firecraft-testkit` may be a dev-dependency of any crate, and a normal dependency of none, so
//!   that no release build contains it (ARC-091). The test kit itself may depend on layered crates.
//! - Nothing depends on an app or on xtask.
//! - Only `ui` and the two interface apps depend on an interface library, directly or through
//!   another crate (ARC-011).
//! - Every dependency of `model` is on an explicit allow list, so that nothing which performs I/O,
//!   reads the clock or generates randomness gets in unreviewed (ARC-014).
//!
//! These rules apply to dev-dependencies too, except where stated: a test that needs an adapter
//! belongs in an app.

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
        /// Whether it shows the interface, and so may depend on `ui` and interface libraries.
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

/// Interface libraries (ARC-011): only `ui` and the interface apps may depend on these.
pub const INTERFACE_LIBRARIES: &[&str] = &[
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
];

/// External crates that `model` may depend on (ARC-014). Each entry needs a review showing that
/// the crate, with the features `model` enables, performs no I/O, reads no clock and generates no
/// randomness. Internal crates are governed by the layer rules instead.
pub const MODEL_ALLOWED: &[&str] = &[];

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

pub fn run() -> Result<(), String> {
    let output = process::cargo_output(&["metadata", "--format-version", "1", "--locked"])?;
    let json: Value = serde_json::from_slice(&output)
        .map_err(|error| format!("cannot parse the output of `cargo metadata`: {error}"))?;
    let graph = Graph::from_metadata(&json)?;
    let violations = check(&graph);
    if violations.is_empty() {
        println!(
            "layers: {} workspace crates follow ARC-010, ARC-011 and ARC-014",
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

/// A dependency as a workspace crate declares it in its manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    /// The package name, even when the dependency is renamed.
    pub name: String,
    /// Whether it is declared only as a dev-dependency.
    pub dev: bool,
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
            for dependency in array(package, "dependencies")? {
                declared.push(Declared {
                    name: string(dependency, "name")?.to_owned(),
                    dev: dependency.get("kind").and_then(Value::as_str) == Some("dev"),
                });
            }
            graph.members.insert(name.to_owned(), declared);
            graph.member_ids.insert(name.to_owned(), id.to_owned());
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

fn may_use_interface(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Layer(5)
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
            if let Some(reason) = direct_violation(from, from_kind, dependency, graph) {
                let (rule, reason) = reason;
                violations.push(Violation {
                    from: from.clone(),
                    path: vec![dependency.name.clone()],
                    dev: dependency.dev,
                    rule,
                    reason,
                });
            }
        }
        if !may_use_interface(from_kind) {
            violations.extend(indirect_interface_violations(from, graph));
        }
    }
    violations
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
        if INTERFACE_LIBRARIES.contains(&to) && !may_use_interface(from_kind) {
            return Some((
                "ARC-011",
                String::from(
                    "only `firecraft-ui` and the interface apps may use an interface library",
                ),
            ));
        }
        if from == MODEL && !MODEL_ALLOWED.contains(&to) {
            return Some((
                "ARC-014",
                String::from(
                    "not on the allow list for `firecraft-model` (MODEL_ALLOWED in xtask/src/layers.rs); \
                     model may not depend on anything that performs I/O, reads the clock or \
                     generates randomness",
                ),
            ));
        }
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

/// Interface libraries that `from` would build through another crate (ARC-011). Direct
/// dependencies are reported by [`direct_violation`].
fn indirect_interface_violations(from: &str, graph: &Graph) -> Vec<Violation> {
    let Some(start) = graph.member_ids.get(from) else {
        return Vec::new();
    };
    // Breadth-first search, remembering how each package was reached, so that the report shows
    // the whole path to the interface library.
    let mut reached_from: BTreeMap<&str, &str> = BTreeMap::new();
    let mut queue: VecDeque<&str> = VecDeque::from([start.as_str()]);
    let mut found: Vec<&str> = Vec::new();
    while let Some(id) = queue.pop_front() {
        for next in graph.edges.get(id).into_iter().flatten() {
            let next = next.as_str();
            if next == start || reached_from.contains_key(next) {
                continue;
            }
            reached_from.insert(next, id);
            let is_interface = graph
                .names
                .get(next)
                .is_some_and(|name| INTERFACE_LIBRARIES.contains(&name.as_str()));
            if is_interface {
                // Stop here: everything below an interface library is its own business.
                if id != start {
                    found.push(next);
                }
            } else {
                queue.push_back(next);
            }
        }
    }
    found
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
            Violation {
                from: from.to_owned(),
                path,
                dev: false,
                rule: "ARC-011",
                reason: String::from(
                    "only `firecraft-ui` and the interface apps may use an interface library, \
                     even indirectly",
                ),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Graph, INTERFACE_LIBRARIES, check, wasm_packages};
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
            "firecraft-engine -> charting -> egui: only `firecraft-ui` and the interface apps may \
             use an interface library, even indirectly [ARC-011]"
        )));
        assert!(
            found
                .iter()
                .any(|message| message.starts_with("firecraft-cli -> "))
        );
        assert!(
            found
                .iter()
                .any(|message| message.starts_with("firecraft-testkit -> "))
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
}
