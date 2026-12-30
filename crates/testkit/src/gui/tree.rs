//! The accessibility tree of a mounted view, and questions about it (UX-120, UX-081).

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Map, Value};

/// What a view tells assistive technology about one thing: its role, its name and its states.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    /// Identifies the node from one frame to the next.
    pub id: String,
    /// The role, as AccessKit names it (`Button`, `CheckBox`, `TextInput`).
    pub role: String,
    pub name: String,
    pub description: String,
    pub value: String,
    pub placeholder: String,
    pub shortcut: String,
    /// `True`, `False` or `Mixed`, for what can be on or off.
    pub toggled: Option<String>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub number: Option<f64>,
    pub range: Option<(f64, f64)>,
    pub level: Option<u64>,
    pub position: Option<u64>,
    pub set_size: Option<u64>,
    pub row: Option<u64>,
    pub column: Option<u64>,
    pub rows: Option<u64>,
    pub columns: Option<u64>,
    pub actions: Vec<String>,
    pub disabled: bool,
    pub invalid: bool,
    pub busy: bool,
    pub modal: bool,
    pub read_only: bool,
    pub multiselectable: bool,
    pub popup: bool,
    pub live: Option<String>,
    /// `Ascending` or `Descending`, for the header of a sorted column.
    pub sort: Option<String>,
    /// Left, top, right and bottom, in points.
    pub bounds: Option<[f32; 4]>,
    /// The nodes this one lies in, the nearest last.
    pub inside: Vec<String>,
}

impl Node {
    /// The middle of the node, where the pointer helpers aim.
    ///
    /// # Panics
    /// The node reports no bounds: its element does not go through `Describe::semantics`.
    #[must_use]
    pub fn middle(&self) -> (f32, f32) {
        let Some([left, top, right, bottom]) = self.bounds else {
            panic!("{self} reports no bounds");
        };
        (f32::midpoint(left, right), f32::midpoint(top, bottom))
    }

    #[must_use]
    pub fn width(&self) -> f32 {
        self.bounds.map_or(0.0, |[left, _, right, _]| right - left)
    }

    #[must_use]
    pub fn height(&self) -> f32 {
        self.bounds.map_or(0.0, |[_, top, _, bottom]| bottom - top)
    }

    #[must_use]
    pub fn takes_focus(&self) -> bool {
        self.actions.iter().any(|action| action == "Focus")
    }
}

impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {:?}", self.role, self.name)?;
        if let Some(bounds) = self.bounds {
            write!(f, " at {bounds:?}")?;
        }
        Ok(())
    }
}

/// The tree of one frame.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    /// Every node but the window itself, in reading order.
    pub nodes: Vec<Node>,
    /// The node with the keyboard focus.
    pub focus: Option<String>,
    /// The node inside the focused one that it reports as current.
    pub active: Option<String>,
}

impl Tree {
    /// Reads the toolkit's report of a window with `scale` physical pixels in a point.
    pub(super) fn read(json: &str, scale: f32) -> Result<Self, String> {
        let report: Value = serde_json::from_str(json).map_err(|error| error.to_string())?;
        let nodes = report
            .get("nodes")
            .and_then(Value::as_object)
            .ok_or("the report holds no nodes")?;
        // The report's own keys change from frame to frame; `accesskit_id` does not.
        let ids: BTreeMap<&str, String> = nodes
            .iter()
            .map(|(key, node)| (key.as_str(), text(node.as_object(), "accesskit_id")))
            .collect();
        let named = |field: &str| {
            let key = report.get(field).and_then(Value::as_str)?;
            ids.get(key).cloned()
        };
        let mut tree = Self {
            nodes: Vec::new(),
            focus: named("gpui_focus"),
            active: named("active_descendant_focus"),
        };
        let root = report.get("root").and_then(Value::as_str).unwrap_or("a");
        tree.collect(nodes, root, &[]);
        for bounds in tree
            .nodes
            .iter_mut()
            .filter_map(|node| node.bounds.as_mut())
        {
            *bounds = bounds.map(|edge| edge / scale);
        }
        Ok(tree)
    }

    fn collect(&mut self, nodes: &Map<String, Value>, key: &str, inside: &[String]) {
        let Some(node) = nodes.get(key).and_then(Value::as_object) else {
            return;
        };
        let mut below = inside.to_vec();
        // Assistive technology is not told what is hidden, nor anything in it.
        let Some(read) = read(node, inside) else {
            return;
        };
        if read.role != "Window" {
            below.push(read.id.clone());
            self.nodes.push(read);
        }
        for child in node
            .get("children")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            self.collect(nodes, child, &below);
        }
    }

    /// Every node of `role`, in reading order.
    pub fn all<'a>(&'a self, role: &'a str) -> impl Iterator<Item = &'a Node> {
        self.nodes.iter().filter(move |node| node.role == role)
    }

    /// The node of `role` with exactly this name, if there is one.
    #[must_use]
    pub fn find(&self, role: &str, name: &str) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|node| node.role == role && node.name == name)
    }

    /// The one node of `role` with exactly this name.
    ///
    /// # Panics
    /// There is no such node, or more than one.
    #[must_use]
    pub fn get(&self, role: &str, name: &str) -> &Node {
        let mut found = self
            .nodes
            .iter()
            .filter(|node| node.role == role && node.name == name);
        let first = found.next().unwrap_or_else(|| {
            let there: Vec<String> = self.nodes.iter().map(ToString::to_string).collect();
            panic!("no {role} named {name:?} among:\n{}", there.join("\n"))
        });
        assert!(
            found.next().is_none(),
            "more than one {role} named {name:?}"
        );
        first
    }

    /// The first node of `role` whose name starts with `start`: for a name that goes on with
    /// what a test does not repeat.
    ///
    /// # Panics
    /// There is none.
    #[must_use]
    pub fn starting(&self, role: &str, start: &str) -> Node {
        self.nodes
            .iter()
            .find(|node| node.role == role && node.name.starts_with(start))
            .cloned()
            .unwrap_or_else(|| panic!("no {role} starts with {start:?}"))
    }

    /// The node with the keyboard focus, or the one it reports as current.
    #[must_use]
    pub fn focused(&self) -> Option<&Node> {
        let id = self.active.as_ref().or(self.focus.as_ref())?;
        self.nodes.iter().find(|node| node.id == *id)
    }

    /// The control that has the keyboard focus itself.
    #[must_use]
    pub fn focus_owner(&self) -> Option<&Node> {
        let id = self.focus.as_ref()?;
        self.nodes.iter().find(|node| node.id == *id)
    }

    /// Whether `node` lies inside `outer`.
    #[must_use]
    pub fn is_inside(&self, node: &Node, outer: &Node) -> bool {
        node.inside.contains(&outer.id)
    }

    /// What a person using assistive technology could not make sense of (UX-120): a node with no
    /// role, a node with no name, a text with an icon's glyph or the mark that leads a drawn line in
    /// it, a description that repeats the name, and a node whose element does not state its bounds.
    #[must_use]
    pub fn problems(&self) -> Vec<String> {
        let mut found = Vec::new();
        for node in &self.nodes {
            if matches!(node.role.as_str(), "Unknown" | "GenericContainer") {
                found.push(format!("{node} has no role"));
            }
            if node.name.trim().is_empty() && node.placeholder.trim().is_empty() {
                found.push(format!("{node} has no name"));
            }
            for text in [&node.name, &node.value, &node.description, &node.shortcut] {
                if text.chars().any(|c| matches!(c, '\u{e000}'..='\u{f8ff}')) {
                    found.push(format!("{node} speaks an icon's glyph"));
                }
                if text.contains('\u{200e}') {
                    found.push(format!("{node} speaks the mark that leads a line"));
                }
            }
            if !node.name.is_empty() && node.description == node.name {
                found.push(format!("{node} repeats its name as its description"));
            }
            if node.bounds.is_none() {
                found.push(format!("{node} states no bounds"));
            }
        }
        found
    }

    /// Everything that lies over something else, or reaches out of what holds it or of the window
    /// (UX-124). The window, `width` by `height`, has to be so high that no page of it scrolls.
    /// What a table, a tree or a bar of tabs scrolls is in part out of view by design, and a menu
    /// or a dialog lies over the rest.
    ///
    /// It does not see all that is cut off: nothing is looked for in a table, a tree, a bar of
    /// tabs, a document or a panel at the side, whose content scrolls, and a text that is
    /// shortened within its own label is not told, since the label itself is whole. The pictures
    /// show those.
    #[must_use]
    pub fn misplaced(&self, width: f32, height: f32) -> Vec<String> {
        let nodes: BTreeMap<&str, &Node> = self
            .nodes
            .iter()
            .map(|node| (node.id.as_str(), node))
            .collect();
        let mut found = Vec::new();
        // Where there is too little room beside the page, the navigator lies over it and has a
        // button that closes it.
        let drawer = (self.find("Button", "Close navigator"))
            .and_then(|close| {
                let mut outer = close.inside.iter();
                outer.find(|id| {
                    nodes
                        .get(id.as_str())
                        .is_some_and(|it| it.role == "Navigation")
                })
            })
            .map(String::as_str);
        let lies_over = |node: &Node| {
            matches!(node.role.as_str(), "Menu" | "Dialog" | "AlertDialog")
                || drawer == Some(node.id.as_str())
        };
        // Each thing, with what is seen of it and with the menu or the dialog it is in.
        let mut seen: Vec<(&Node, Edges, Option<&str>)> = Vec::new();
        for node in &self.nodes {
            let Some(bounds) = node.bounds else {
                continue;
            };
            let mut shown = shared(bounds, [0.0, 0.0, width, height]);
            let mut scrolls = false;
            let mut over = lies_over(node).then_some(node.id.as_str());
            for outer in node.inside.iter().filter_map(|id| nodes.get(id.as_str())) {
                shown = shared(shown, outer.bounds.unwrap_or(shown));
                let role = outer.role.as_str();
                scrolls |= matches!(
                    role,
                    "Grid" | "TabList" | "Tree" | "Document" | "Complementary"
                );
                over = over.or(lies_over(outer).then_some(outer.id.as_str()));
            }
            let is_cut = shown
                .iter()
                .zip(bounds)
                .any(|(shown, whole)| (shown - whole).abs() > SLACK);
            if is_cut && !scrolls {
                found.push(format!("{node} is cut to {shown:?}"));
            }
            // A bar lies on the edge of what it moves.
            let is_thing = match node.role.as_str() {
                "ScrollBar" | "Splitter" => false,
                "Label" | "Heading" => true,
                _ => node.takes_focus(),
            };
            if is_thing && is_area(shown, 0.0) {
                seen.push((node, shown, over));
            }
        }
        for (at, (one, its, over)) in seen.iter().enumerate() {
            for (other, others, _) in seen.iter().take(at).filter(|(.., it)| it == over) {
                let nested = self.is_inside(one, other) || self.is_inside(other, one);
                if !nested && is_area(shared(*its, *others), SLACK) {
                    found.push(format!("{one} lies over {other}"));
                }
            }
        }
        found
    }
}

/// Rounding to whole pixels moves an edge by less than this many points.
const SLACK: f32 = 1.5;

/// Left, top, right and bottom.
type Edges = [f32; 4];

fn shared(a: Edges, b: Edges) -> Edges {
    let ([left, top, right, bottom], [x, y, end, foot]) = (a, b);
    [left.max(x), top.max(y), right.min(end), bottom.min(foot)]
}

fn is_area([left, top, right, bottom]: Edges, least: f32) -> bool {
    right - left > least && bottom - top > least
}

fn text(map: Option<&Map<String, Value>>, key: &str) -> String {
    map.and_then(|map| map.get(key))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The node, unless it is hidden.
fn read(node: &Map<String, Value>, inside: &[String]) -> Option<Node> {
    let aria = node.get("aria").and_then(Value::as_object);
    let field = |key: &str| aria.and_then(|aria| aria.get(key));
    let string = |key: &str| text(aria, key);
    let whole = |key: &str| field(key).and_then(Value::as_u64);
    let number = |key: &str| field(key).and_then(Value::as_f64);
    let yes = |key: &str| field(key).and_then(Value::as_bool);
    let probe = string(firecraft_gui::semantics::PROBE);
    let fact = |key: &str| {
        probe.split(';').find_map(|pair| {
            let (name, value) = pair.split_once('=')?;
            (name == key).then_some(value)
        })
    };
    let holds = |key: &str| fact(key) == Some("true");
    if holds("hidden") {
        return None;
    }
    Some(Node {
        id: text(Some(node), "accesskit_id"),
        role: string("role"),
        name: string("label"),
        description: string("description"),
        value: string("value"),
        placeholder: string("placeholder"),
        shortcut: string("keyboard_shortcut"),
        toggled: field("toggled").and_then(Value::as_str).map(str::to_owned),
        selected: yes("selected"),
        expanded: yes("expanded"),
        number: number("numeric_value"),
        range: number("min_numeric_value").zip(number("max_numeric_value")),
        level: whole("level"),
        position: whole("position_in_set"),
        set_size: whole("size_of_set"),
        row: whole("row_index"),
        column: whole("column_index"),
        rows: whole("row_count"),
        columns: whole("column_count"),
        actions: field("on_action")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        disabled: holds("disabled"),
        invalid: holds("invalid"),
        busy: holds("busy"),
        modal: holds("modal"),
        read_only: holds("read_only"),
        multiselectable: holds("multiselectable"),
        popup: holds("popup"),
        live: fact("live").map(str::to_owned),
        sort: fact("sort").map(str::to_owned),
        bounds: fact("bounds").and_then(|bounds| {
            let edges: Vec<f32> = bounds
                .split(',')
                .filter_map(|edge| edge.parse().ok())
                .collect();
            <[f32; 4]>::try_from(edges).ok()
        }),
        inside: inside.to_vec(),
    })
}
