//! Whether what a view draws can be told from what lies under it (UX-064, UX-122).
//!
//! The renderer hands over every glyph, every icon, every closed outline and every fill of more
//! than 8 pixels with the color that is on the canvas where it is about to be drawn, so what is
//! measured is what is seen: a wash, a selection, a backdrop and a tint are all in it. The ratio is
//! the one of [`contrast_ratio`], of colors rounded as a screen is given them.
//!
//! What it draws and cannot measure is a [`Blind`]: a smaller mark, a line that does not go all
//! around, a letter on many colors, and a field without anything around it. Those that are known,
//! by [`KNOWN`], are counted in [`Contrast::known`]; a picture with another one is refused.
//!
//! Nothing is left out by its place or its color. What is too weak and yet allowed is so by one
//! of the [`Rule`]s, which [`Contrast::exempt`] counts:
//!
//! - an outline that is no control's and no focus ring, such as that of a card (UX-064 asks for
//!   the edges of controls);
//! - the fill of a control that has no line around it and that its words or its icon tell apart
//!   (WCAG 1.4.11 asks for what is needed to identify a control); a box to tick, a switch and a
//!   field are known by their shape alone, so this is not for them;
//! - the line around a card, a row, a cell or an item that the words in it identify, but not the
//!   ring around the one that has the focus;
//! - a part of a control that itself cannot be used now (WCAG 1.4.3 and 1.4.11, "inactive"),
//!   whatever lies near or over it;
//! - what is fading: it is drawn with a part of its strength, and with another part a moment later.
//!   A fade is no longer than the motion of spec 006, which `tests/source_rules.rs` of
//!   `firecraft-gui` holds each to. What stands still beside something that moves is held to the
//!   rule.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use firecraft_ui_core::tokens::color::Color;
use firecraft_ui_core::tokens::contrast::{Use, contrast_ratio};

use gpui::FontId;

use super::tree::{Node, Tree};

/// What a shape is to the person who looks at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Text,
    Icon,
    /// A line all around something: the edge of a control, or a focus ring.
    Edge,
    /// A line under a text, such as under what is wrong in it.
    Underline,
}

impl Kind {
    fn minimum(self) -> f64 {
        match self {
            Self::Text => Use::Text,
            Self::Icon | Self::Edge | Self::Underline => Use::Graphic,
        }
        .minimum()
    }
}

/// Why something may be weaker than the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    /// UX-064 asks for the edges of controls, and this outline is none.
    NoControl,
    /// No line is drawn around the control, and its words or its icon identify it (WCAG 1.4.11).
    Named,
    /// It is drawn in part while it fades in or out.
    Moving,
    /// The control cannot be used now, which WCAG 1.4.3 and 1.4.11 leave out.
    Inactive,
    /// The line around a card, a row, a cell or an item, which the words in it identify. The ring
    /// around the one that has the focus is held to the rule.
    Content,
}

/// What is drawn and not measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Blind {
    /// A filled mark of up to 8 pixels each way, such as a dot or a small box to tick.
    Mark,
    /// A filled bar of up to 8 pixels, such as the handle of a scroll bar.
    Bar,
    /// A bar no thicker than [`THIN`], such as a line between two parts or the caret.
    Line,
    /// A line along some of the sides of something, and not all around it.
    Side,
    /// A letter or an icon over so many colors that none lies under a quarter of its ink.
    Grounds,
    /// A field, a box to tick, a switch or a list to choose from, around which nothing was found
    /// that shows where it is.
    Shape,
    /// The same, of which a part is scrolled out of the area that it lies in, with its frame.
    Cut,
    /// The same, with nothing drawn in it either: it is scrolled away, or covered, or empty.
    Unseen,
    /// The same, where only something else is known to be drawn: one of the two is scrolled away
    /// or covered.
    Shared,
    /// A soft shadow, which nothing depends on: what casts one has a line around it as well.
    Shadow,
    /// A picture in colors of its own.
    Picture,
}

/// Something that is drawn and not measured.
#[derive(Clone, Debug, PartialEq)]
pub struct Unmeasured {
    pub blind: Blind,
    /// Left, top, right and bottom, in points.
    pub place: [f32; 4],
    /// The role and the name of the control it is a part of.
    pub control: Option<(String, String)>,
}

impl fmt::Display for Unmeasured {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [left, top, right, bottom] = self.place;
        let blind = self.blind;
        write!(
            f,
            "{blind:?} is not measured, at {left:.0}, {top:.0} to {right:.0}, {bottom:.0}"
        )?;
        match &self.control {
            Some((role, name)) => write!(f, ", of {role} {name}"),
            None => Ok(()),
        }
    }
}

/// Something drawn with one color over another.
#[derive(Clone, Debug)]
pub struct Drawn {
    pub kind: Kind,
    pub ink: Color,
    pub ground: Color,
    pub ratio: f64,
    /// Left, top, right and bottom, in points.
    pub place: [f32; 4],
    /// The role and the name of the control whose edge it is.
    pub control: Option<String>,
    /// The part of its strength that it was drawn with: less than 1 in a fade.
    pub alpha: f32,
}

impl Drawn {
    fn is_faint(&self) -> bool {
        self.ratio < self.kind.minimum()
    }
}

impl fmt::Display for Drawn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hex = |c: Color| format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
        let [left, top, right, bottom] = self.place;
        write!(
            f,
            "{:?} {} on {} is {:.2}:1, below {}:1, at {left:.0}, {top:.0} to {right:.0}, {bottom:.0}",
            self.kind,
            hex(self.ink),
            hex(self.ground),
            self.ratio,
            self.kind.minimum(),
        )?;
        match &self.control {
            Some(control) => write!(f, ", around {control}"),
            None => Ok(()),
        }
    }
}

/// What the check found in one picture.
#[derive(Clone, Debug, Default)]
pub struct Contrast {
    /// How many shapes were measured.
    pub measured: BTreeMap<Kind, usize>,
    /// How many are too weak and allowed, by the rule that allows it.
    pub exempt: BTreeMap<Rule, usize>,
    /// What is too weak, once for each pair of colors.
    pub faint: Vec<Drawn>,
    /// How many are not measured and known to be so.
    pub known: BTreeMap<Blind, usize>,
    /// What is not measured and not known, once for each kind and role.
    pub unmeasured: Vec<Unmeasured>,
}

impl fmt::Display for Contrast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "contrast: measured {:?}, exempt {:?}, not measured {:?}, too weak {}, unknown {}",
            self.measured,
            self.exempt,
            self.known,
            self.faint.len(),
            self.unmeasured.len()
        )
    }
}

/// The roles of what is operated by hand, whose edge has to be seen.
const CONTROLS: [&str; 22] = [
    "Button",
    "CheckBox",
    "ColumnHeader",
    "ComboBox",
    "GridCell",
    "Link",
    "ListBoxOption",
    "ListItem",
    "MenuItem",
    "MenuItemCheckBox",
    "MenuItemRadio",
    "MultilineTextInput",
    "PasswordInput",
    "RadioButton",
    "Row",
    "ScrollBar",
    "SearchInput",
    "Splitter",
    "Switch",
    "Tab",
    "TextInput",
    "TreeItem",
];

/// Those of them that hold content, and are known by it: see [`Rule::Content`].
const CONTENT: [&str; 6] = [
    "ColumnHeader",
    "GridCell",
    "ListBoxOption",
    "ListItem",
    "Row",
    "TreeItem",
];

/// What may have the focus as a whole while it opens, and shows that by being there.
const SURFACES: [&str; 5] = ["AlertDialog", "Dialog", "ListBox", "Menu", "Tree"];

/// Those of them that are known by their shape, whatever words lie beside it.
const SHAPES: [&str; 8] = [
    "CheckBox",
    "ComboBox",
    "MultilineTextInput",
    "PasswordInput",
    "RadioButton",
    "SearchInput",
    "Switch",
    "TextInput",
];

/// What is known not to be measured, by the role of the control it is a part of. Each of them says
/// what something else says as well, or parts what space parts already:
///
/// - lines: the guides of a tree, what parts two regions or two rows, the edge to drag, the caret,
///   and the dash of a box that is ticked in part, whose own edge is measured;
/// - bars: the handle of a scroll bar, the bar beside a row that is selected, whose ground says so
///   too, and the ground of selected text;
/// - marks: a dot beside its word, the dot in the circle of a choice, whose own edge is measured,
///   the dot of a tab, and those of a spinner;
/// - sides: the line below or beside a row, a cell or a bar.
///
/// A segment of a choice is known as well, see [`is_segment`]. [`Blind::Unseen`],
/// [`Blind::Shared`] and [`Blind::Shadow`] are counted and never refused: of the first two nothing
/// is known to be drawn, and the last is only around what is open over the rest.
const KNOWN: [(Blind, &[Option<&str>]); 4] = [
    (
        Blind::Line,
        &[
            None,
            Some("CheckBox"),
            Some("GridCell"),
            Some("ListItem"),
            Some("MultilineTextInput"),
            Some("PasswordInput"),
            Some("Row"),
            Some("SearchInput"),
            Some("Splitter"),
            Some("TextInput"),
            Some("TreeItem"),
        ],
    ),
    (
        Blind::Bar,
        &[
            None,
            Some("GridCell"),
            Some("ListItem"),
            Some("MultilineTextInput"),
            Some("Row"),
            Some("ScrollBar"),
            Some("TextInput"),
        ],
    ),
    (
        Blind::Mark,
        &[
            None,
            Some("Button"),
            Some("ColumnHeader"),
            Some("ComboBox"),
            Some("RadioButton"),
            Some("Tab"),
            Some("TextInput"),
        ],
    ),
    (
        Blind::Side,
        &[
            None,
            Some("ColumnHeader"),
            Some("GridCell"),
            Some("ListItem"),
            Some("Row"),
        ],
    ),
];

/// Whether a part of `control` is known not to be measured.
fn is_known(blind: Blind, control: Option<&Node>) -> bool {
    let role = control.map(|node| node.role.as_str());
    let mut known = KNOWN.iter();
    matches!(blind, Blind::Unseen | Blind::Shared | Blind::Shadow)
        || known.any(|(kind, roles)| *kind == blind && roles.contains(&role))
}

/// The most that a line is thick, in points.
const THIN: f32 = 2.0;

/// How far a focus ring lies outside of what it is around, in points, at the most.
const AROUND: f32 = 6.0;

/// How far the frame of a field lies above and below of its text, in points, at the most.
const FRAME: f32 = 14.0;

/// What the renderer saw in the frame it drew last, in physical pixels.
#[derive(Clone, Debug, Default)]
pub(super) struct Seen {
    /// The font whose glyphs are icons.
    icons: Option<FontId>,
    measured: BTreeMap<Kind, usize>,
    ratios: HashMap<(Color, Color), f64>,
    faint: Vec<Drawn>,
    outlines: Vec<Outline>,
    /// Where texts and icons were drawn.
    marks: Vec<Mark>,
    /// What was drawn in part, with the part.
    partial: Vec<(Kind, [f32; 4], f32)>,
    /// What was not measured, with its turn.
    skipped: Vec<(Blind, [f32; 4], usize)>,
    /// Where the whole window was filled, with its turn. There is nothing outside of that to
    /// measure it against.
    sheets: Vec<([f32; 4], usize)>,
    /// How many outlines and unmeasured things were drawn before.
    turn: usize,
}

/// Where a text or an icon was drawn, and the part of the window that it could be drawn in.
#[derive(Clone, Copy, Debug)]
struct Mark {
    place: [f32; 4],
    clip: [f32; 4],
    /// The turn of the last outline before it. What covers it has a later one.
    turn: usize,
}

/// What the renderer has of an outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sort {
    /// One side of a line, which may be all there is.
    Sides,
    /// A line that is known to go all around, though a side may be scrolled away.
    Whole,
    /// No line: what fills the place.
    Fill,
}

/// An outline, of which the renderer sees one side after the other.
#[derive(Clone, Debug)]
struct Outline {
    /// On the ground that it is told from worst.
    drawn: Drawn,
    /// The left, the top, the right and the bottom side were there.
    sides: [bool; 4],
    sort: Sort,
    /// Its turn among what is drawn: what covers something has a later one.
    turn: usize,
}

impl Seen {
    pub(super) fn has_icons_in(&mut self, font: FontId) {
        self.icons = Some(font);
    }

    /// What a glyph of `font` is. What comes from no font is a vector picture.
    pub(super) fn kind_of(&self, font: Option<FontId>) -> Kind {
        if font.is_none() || font == self.icons {
            Kind::Icon
        } else {
            Kind::Text
        }
    }

    /// Forgets the frame before.
    pub(super) fn begin(&mut self) {
        self.measured.clear();
        self.faint.clear();
        self.outlines.clear();
        self.marks.clear();
        self.partial.clear();
        self.skipped.clear();
        self.sheets.clear();
        self.turn = 0;
    }

    fn next_turn(&mut self) -> usize {
        self.turn = self.turn.saturating_add(1);
        self.turn
    }

    /// Notes something that is drawn and cannot be measured.
    pub(super) fn skip(&mut self, blind: Blind, place: [f32; 4]) {
        let turn = self.next_turn();
        self.skipped.push((blind, place, turn));
    }

    /// Notes that all of the window was filled, such as by a dialog in a narrow one.
    pub(super) fn sheet(&mut self, place: [f32; 4]) {
        let turn = self.next_turn();
        self.sheets.push((place, turn));
    }

    #[cfg(test)]
    pub(super) fn blinds(&self) -> Vec<Blind> {
        self.skipped.iter().map(|(blind, _, _)| *blind).collect()
    }

    /// The ratio of two colors, computed once for each pair.
    pub(super) fn ratio(&mut self, ink: Color, ground: Color) -> f64 {
        *self
            .ratios
            .entry((ink, ground))
            .or_insert_with(|| contrast_ratio(ink, ground))
    }

    /// Notes what was drawn. `ratio` is that of `ink` on `ground`, or a better one that tells
    /// the shape apart as well.
    pub(super) fn note(
        &mut self,
        kind: Kind,
        (ink, ground): (Color, Color),
        ratio: f64,
        alpha: f32,
        (place, clip): ([f32; 4], [f32; 4]),
    ) {
        if alpha < 1.0 {
            self.partial.push((kind, place, alpha));
        }
        let count = self.measured.entry(kind).or_default();
        *count = count.saturating_add(1);
        if alpha > 0.0 && kind != Kind::Underline {
            let turn = self.turn;
            self.marks.push(Mark { place, clip, turn });
        }
        if ratio < kind.minimum() {
            self.faint.push(Drawn {
                kind,
                ink,
                ground,
                ratio,
                place,
                control: None,
                alpha,
            });
        }
    }

    /// Notes one `side` of an outline that lies at `place`.
    pub(super) fn outline(
        &mut self,
        side: usize,
        sort: Sort,
        (ink, ground): (Color, Color),
        ratio: f64,
        alpha: f32,
        place: [f32; 4],
    ) {
        if alpha < 1.0 {
            self.partial.push((Kind::Edge, place, alpha));
        }
        // Its fill was drawn before the focus ring that may lie close to it by now.
        let filled = self.outlines.iter().rev().find(|known| {
            sort != Sort::Fill && known.sort == Sort::Fill && known.drawn.place == place
        });
        let before = filled.map(|known| known.drawn.ground);
        let ratio = before.map_or(ratio, |ground| ratio.max(self.ratio(ink, ground)));
        let drawn = Drawn {
            kind: Kind::Edge,
            ink,
            ground,
            ratio,
            place,
            control: None,
            alpha,
        };
        // The sides come soon after one another, with others in between.
        let same = |known: &Outline| {
            known.sort == sort && known.drawn.place == place && known.drawn.ink == ink
        };
        let at = self.outlines.iter().rposition(same).unwrap_or_else(|| {
            let turn = self.next_turn();
            self.outlines.push(Outline {
                drawn: drawn.clone(),
                sides: [false; 4],
                sort,
                turn,
            });
            self.outlines.len().saturating_sub(1)
        });
        let Some(known) = self.outlines.get_mut(at) else {
            return;
        };
        if ratio < known.drawn.ratio {
            known.drawn = drawn;
        }
        if let Some(there) = known.sides.get_mut(side) {
            *there = true;
        }
    }

    /// The outlines that go all around: a line along one side is a divider. A fill counts where
    /// no line is drawn around it, since the line was measured with what it encloses.
    fn edges(&self) -> impl Iterator<Item = &Outline> {
        let is_closed = |it: &Outline| it.sort != Sort::Sides || it.sides == [true; 4];
        self.outlines.iter().filter(move |it| {
            is_closed(it)
                && (it.sort != Sort::Fill
                    || !self.outlines.iter().any(|other| {
                        other.sort != Sort::Fill
                            && other.drawn.place == it.drawn.place
                            && is_closed(other)
                    }))
        })
    }

    /// The outlines that are too weak. What fills one tells it apart as well as its line does, and
    /// was drawn before the focus ring that the line may lie close to.
    fn faint_edges(&self) -> impl Iterator<Item = &Outline> {
        self.edges().filter(|it| {
            it.drawn.is_faint()
                && !self.outlines.iter().any(|other| {
                    other.sort == Sort::Fill
                        && other.drawn.place == it.drawn.place
                        && !other.drawn.is_faint()
                })
        })
    }

    /// Whether anything weak is drawn in part, so that it matters whether it is fading.
    pub(super) fn is_any_faint_in_part(&self) -> bool {
        let mut faint = self.faint.iter();
        faint.any(|drawn| drawn.alpha < 1.0) || self.faint_edges().any(|it| it.drawn.alpha < 1.0)
    }

    /// Whether `drawn` is fading: it is drawn in part, and a moment later in another part of its
    /// strength or not at all.
    fn is_fading(drawn: &Drawn, later: Option<&Self>) -> bool {
        let now = (drawn.kind, drawn.place, drawn.alpha);
        drawn.alpha < 1.0 && later.is_some_and(|later| !later.partial.contains(&now))
    }

    /// Judges the frame by what the interface says of itself in `tree`, and by what is seen `later`
    /// when something moves. `rings` are the focus rings that can be seen whole, in points, which
    /// are needed where [`focused_in_lower_list`] finds a list.
    pub(super) fn judged(
        &self,
        tree: &Tree,
        scale: f32,
        later: Option<&Self>,
        rings: &[[f32; 4]],
    ) -> Contrast {
        let mut found = Contrast {
            measured: self.measured.clone(),
            ..Contrast::default()
        };
        let points = |place: [f32; 4]| place.map(|edge| edge / scale);
        let all: Vec<[f32; 4]> = self.edges().map(|it| points(it.drawn.place)).collect();
        let mut count = all.len();
        let texts = self.faint.iter().map(|drawn| (drawn, false));
        let edges = self
            .faint_edges()
            .map(|it| (&it.drawn, it.sort == Sort::Fill));
        for (drawn, is_fill) in texts.chain(edges) {
            let is_fading = Self::is_fading(drawn, later);
            let mut drawn = drawn.clone();
            let has_words = self
                .marks
                .iter()
                .any(|at| lies_in(at.place, drawn.place, 1.0));
            drawn.place = points(drawn.place);
            let owner = (drawn.kind == Kind::Edge)
                .then(|| owner(drawn.place, is_fill, tree, &all))
                .flatten();
            drawn.control = owner.map(|node| format!("{} {}", node.role, node.name));
            let is_content = || {
                let is_ringed = |node: &Node| {
                    self.edges().any(|it| {
                        !it.drawn.is_faint() && outlines(points(it.drawn.place), false, node, &all)
                    })
                };
                // A line that is always around it is none, however strong.
                let is_focus_ringed = |list: &Node| {
                    self.edges().any(|it| {
                        let place = points(it.drawn.place);
                        let is_ring = |ring: &[f32; 4]| {
                            lies_in(*ring, place, 0.5) && lies_in(place, *ring, THIN + 1.0)
                        };
                        !it.drawn.is_faint()
                            && outlines(place, false, list, &all)
                            && rings.iter().any(is_ring)
                    })
                };
                owner.is_some_and(|node| {
                    let is_focused = tree.focused().is_some_and(|it| it.id == node.id);
                    CONTENT.contains(&node.role.as_str())
                        && (!is_focused
                            || is_ringed(node)
                            || list_of_higher(node, tree).is_some_and(is_focus_ringed))
                })
            };
            let rule = if is_fading {
                Some(Rule::Moving)
            } else if has_words && !is_fill && is_content() {
                Some(Rule::Content)
            } else {
                allowed(&drawn, is_fill && has_words, owner, tree)
            };
            if is_fill && rule == Some(Rule::NoControl) {
                // The ground of something, such as of a bar: there is no edge to it.
                count = count.saturating_sub(1);
            } else if let Some(rule) = rule {
                let count = found.exempt.entry(rule).or_default();
                *count = count.saturating_add(1);
            } else if !found.faint.iter().any(|other| {
                (other.kind, other.ink, other.ground) == (drawn.kind, drawn.ink, drawn.ground)
            }) {
                found.faint.push(drawn);
            }
        }
        if count > 0 {
            found.measured.insert(Kind::Edge, count);
        }
        let open = |it: &&Outline| it.sort == Sort::Sides && it.sides != [true; 4];
        let sides = self.outlines.iter().filter(open);
        let sides = sides.map(|it| (Blind::Side, it.drawn.place, it.turn));
        let covers = self.covers(tree, scale);
        for (blind, place, turn) in self.skipped.iter().copied().chain(sides) {
            let place = points(place);
            let [across, down] = [place[2] - place[0], place[3] - place[1]];
            let is_long = (across - down).abs() > THIN;
            let blind = match blind {
                Blind::Mark | Blind::Side if is_long && across.min(down) <= THIN => Blind::Line,
                Blind::Mark if is_long => Blind::Bar,
                other => other,
            };
            // What was drawn before the ground of a menu lies under it, and is no part of it.
            let above: Vec<&Node> = covers
                .iter()
                .filter(|(_, ground)| turn < *ground)
                .map(|(node, _)| *node)
                .collect();
            let control = holder(place, tree, &above).and_then(|node| control_of(node, tree));
            found.skip(blind, place, control, is_known(blind, control));
        }
        let marks: Vec<Mark> = self
            .marks
            .iter()
            .map(|at| Mark {
                place: points(at.place),
                clip: points(at.clip),
                turn: at.turn,
            })
            .collect();
        let shapes: Vec<([f32; 4], bool)> = self
            .edges()
            .map(|it| (points(it.drawn.place), it.sort == Sort::Fill))
            .collect();
        for (node, blind) in shapeless(tree, &all, &shapes, &marks, &covers) {
            if node.disabled && blind == Blind::Shape {
                let count = found.exempt.entry(Rule::Inactive).or_default();
                *count = count.saturating_add(1);
                continue;
            }
            let place = node.bounds.unwrap_or_default();
            let is_known = is_known(blind, Some(node))
                || (blind == Blind::Shape && is_segment(node, tree, &shapes));
            found.skip(blind, place, Some(node), is_known);
        }
        found
    }

    /// What is open over the rest, with the turn in which its ground was drawn.
    fn covers<'a>(&self, tree: &'a Tree, scale: f32) -> Vec<(&'a Node, usize)> {
        let fills = self.outlines.iter().filter(|it| it.sort == Sort::Fill);
        let fills = fills.map(|it| (it.drawn.place, it.turn));
        let fills: Vec<([f32; 4], usize)> = fills
            .chain(self.sheets.iter().copied())
            .map(|(place, turn)| (place.map(|edge| edge / scale), turn))
            .collect();
        let ground = |node: &'a Node| {
            let bounds = node.bounds?;
            let is_ground =
                |place: [f32; 4]| lies_in(bounds, place, 2.0) && lies_in(place, bounds, AROUND);
            let turns = fills.iter().filter(|(place, _)| is_ground(*place));
            Some((node, turns.map(|(_, turn)| *turn).max()?))
        };
        let over = tree.nodes.iter().filter(|node| is_over(node));
        over.filter_map(ground).collect()
    }
}

impl Contrast {
    /// Counts something that is not measured, a part of `control`.
    fn skip(&mut self, blind: Blind, place: [f32; 4], control: Option<&Node>, is_known: bool) {
        let role = control.map(|node| node.role.as_str());
        if is_known {
            let count = self.known.entry(blind).or_default();
            *count = count.saturating_add(1);
            return;
        }
        let known = |it: &Unmeasured| {
            it.blind == blind && it.control.as_ref().map(|(role, _)| role.as_str()) == role
        };
        if !self.unmeasured.iter().any(known) {
            self.unmeasured.push(Unmeasured {
                blind,
                place,
                control: control.map(|node| (node.role.clone(), node.name.clone())),
            });
        }
    }
}

/// The nodes that `node` lies in, the nearest first, after itself.
fn around<'a>(node: &'a Node, tree: &'a Tree) -> impl Iterator<Item = &'a Node> {
    let outer = node.inside.iter().rev();
    let outer = outer.filter_map(|id| tree.nodes.iter().find(|other| other.id == *id));
    std::iter::once(node).chain(outer)
}

/// The control that `node` is or is a part of.
fn control_of<'a>(node: &'a Node, tree: &'a Tree) -> Option<&'a Node> {
    around(node, tree).find(|node| CONTROLS.contains(&node.role.as_str()))
}

/// The nodes that what lies at `place` is in, without those that another of them lies in.
fn holders(place: [f32; 4], tree: &Tree) -> impl Iterator<Item = &Node> {
    let holds = move |node: &&Node| {
        node.bounds
            .is_some_and(|bounds| lies_in(place, bounds, 1.0))
    };
    let all: Vec<&Node> = tree.nodes.iter().filter(holds).collect();
    let is_inner = {
        let all = all.clone();
        move |node: &&Node| !all.iter().any(|other| other.inside.contains(&node.id))
    };
    all.into_iter().filter(is_inner)
}

/// Whether `node` is open over the rest: a menu, a list or a dialog.
fn is_over(node: &Node) -> bool {
    let role = node.role.as_str();
    node.modal || matches!(role, "AlertDialog" | "Dialog" | "ListBox" | "Menu")
}

/// The topmost menu, list or dialog that `node` lies in. One that comes later in the tree is over
/// those before it, and any is over what lies in none.
fn cover_of<'a>(node: &'a Node, tree: &'a Tree) -> Option<&'a Node> {
    around(node, tree).find(|it| is_over(it))
}

/// The smallest node that what lies at `place` is in. What is open over the rest covers it: only
/// what is in the topmost menu, list or dialog there counts, without those `above` it.
fn holder<'a>(place: [f32; 4], tree: &'a Tree, above: &[&Node]) -> Option<&'a Node> {
    let holds = |node: &&Node| {
        node.bounds
            .is_some_and(|bounds| lies_in(place, bounds, 1.0))
    };
    let is_under = |node: &Node| {
        !above
            .iter()
            .any(|over| over.id == node.id || node.inside.contains(&over.id))
    };
    let covers = tree.nodes.iter().filter(|node| is_over(node));
    let cover = covers.filter(|node| is_under(node)).rfind(holds);
    let size = |node: &Node| node.width() * node.height();
    // What only begins on the edge to drag, such as the bar beside a row, is no part of that.
    let is_along = |node: &Node| {
        let length = |[left, top, right, bottom]: [f32; 4]| (right - left).max(bottom - top);
        node.role != "Splitter" || 2.0 * length(place) >= node.width().max(node.height())
    };
    let inner = holders(place, tree).filter(|node| {
        is_under(node)
            && is_along(node)
            && cover.is_none_or(|cover| cover.id == node.id || node.inside.contains(&cover.id))
    });
    let inner = inner.min_by(|a, b| size(a).total_cmp(&size(b)));
    inner.or(cover)
}

/// Whether `node` is a segment of a choice, which its words name: the group that it is in has a
/// ground, no higher than one line of segments. The circles of a choice stand on no ground of
/// their own.
fn is_segment(node: &Node, tree: &Tree, shapes: &[([f32; 4], bool)]) -> bool {
    let group = around(node, tree).find(|it| it.role == "RadioGroup");
    let Some(bounds) = group.and_then(|group| group.bounds) else {
        return false;
    };
    node.role == "RadioButton"
        && shapes.iter().any(|(place, is_fill)| {
            *is_fill
                && lies_in(*place, bounds, 2.0)
                && lies_in(bounds, *place, 2.0)
                && place[3] - place[1] <= node.height() + AROUND
        })
}

/// Whether a part of `bounds` is scrolled out of the area of `bar`, a scroll bar beside it. What
/// lies in that area is drawn nowhere else, as the `clip` of its words says: a field above or
/// below a list has another.
fn is_cut(bounds: [f32; 4], clip: [f32; 4], bar: [f32; 4]) -> bool {
    // An area that goes across as well ends below its bar, by the height of the other one.
    let is_in = clip[1] >= bar[1] - 1.0
        && clip[1] < bar[3]
        && clip[3] <= bar[3] + (bar[2] - bar[0]) + 1.0
        && clip[2] <= bar[2] + 1.0;
    is_in && (bounds[1] < bar[1] - 1.0 || bounds[3] > bar[3] + 1.0)
}

/// The fields, boxes and switches that nothing shows the place of, though they are known by their
/// shape alone, and why.
fn shapeless<'a>(
    tree: &'a Tree,
    all: &'a [[f32; 4]],
    shapes: &'a [([f32; 4], bool)],
    marks: &'a [Mark],
    covers: &'a [(&'a Node, usize)],
) -> impl Iterator<Item = (&'a Node, Blind)> {
    let bars = tree.nodes.iter().enumerate();
    let bars = bars.filter(|(_, node)| node.role == "ScrollBar" && node.height() > node.width());
    let bars: Vec<(usize, &Node, [f32; 4])> = bars
        .filter_map(|(at, bar)| Some((at, bar, bar.bounds?)))
        .collect();
    tree.nodes.iter().enumerate().filter_map(move |(at, node)| {
        let bounds = node.bounds?;
        let is_shown = |(place, is_fill): &([f32; 4], bool)| outlines(*place, *is_fill, node, all);
        if !SHAPES.contains(&node.role.as_str()) || shapes.iter().any(is_shown) {
            return None;
        }
        let cover = cover_of(node, tree);
        // What was drawn before the ground of the dialog that it is in lies under that.
        let ground = covers.iter().find(|(over, _)| Some(*over) == cover);
        let is_over = |mark: &&Mark| ground.is_none_or(|(_, turn)| mark.turn >= *turn);
        let words = marks.iter().filter(|it| lies_in(it.place, bounds, 1.0));
        let words: Vec<&Mark> = words.filter(is_over).collect();
        // What is scrolled away is still in the tree, where something else may be drawn by now.
        let is_related = |other: &Node| {
            other.id == node.id
                || other.inside.contains(&node.id)
                || node.inside.contains(&other.id)
        };
        let turn = |cover: Option<&Node>| tree.nodes.iter().position(|it| Some(it) == cover);
        let is_beneath = |other: &Node| turn(cover_of(other, tree)) < turn(cover);
        let is_own = |mark: &&&Mark| {
            holders(mark.place, tree).all(|other| is_related(other) || is_beneath(other))
        };
        let own: Vec<&Mark> = words.iter().filter(is_own).copied().collect();
        let is_away = |mark: &&Mark| {
            let mut bars = bars.iter();
            bars.any(|(.., bar)| is_cut(bounds, mark.clip, *bar))
        };
        // A bar comes after all that lies in its area, and before what stands below that.
        let is_below = bars.iter().any(|(bar_at, bar, place)| {
            at < *bar_at
                && node.inside.starts_with(&bar.inside)
                && bounds[1] >= place[3]
                && bounds[2] <= place[2] + 1.0
        });
        let blind = if is_segment(node, tree, shapes) {
            Blind::Shape
        } else if words.is_empty() {
            Blind::Unseen
        } else if own.is_empty() || is_below {
            Blind::Shared
        } else if own.iter().any(is_away) {
            Blind::Cut
        } else {
            Blind::Shape
        };
        Some((node, blind))
    })
}

/// Whether `inner` lies in `outer`, which is `more` points wider on each side.
fn lies_in(inner: [f32; 4], outer: [f32; 4], more: f32) -> bool {
    let [left, top, right, bottom] = inner;
    left >= outer[0] - more
        && top >= outer[1] - more
        && right <= outer[2] + more
        && bottom <= outer[3] + more
}

/// Whether the outline at `place`, one of `all`, is that of `node`: its own edge, a ring around
/// it, the box or the track that shows its state, or the frame of a field, which is the smallest
/// one that the field lies in. A tag or a key that is shown inside of a control is a part of its
/// content.
fn outlines(place: [f32; 4], is_fill: bool, node: &Node, all: &[[f32; 4]]) -> bool {
    node.bounds.is_some_and(|bounds| {
        let is_around = |place: &[f32; 4]| lies_in(bounds, *place, 2.0);
        // Its own frame may be scrolled away; what lies around that, such as a bar, is none.
        let is_close = !is_fill && place[3] - place[1] <= bounds[3] - bounds[1] + 2.0 * FRAME;
        let is_smallest = || {
            let mut others = all.iter().filter(|other| is_around(other));
            others.all(|other| lies_in(place, *other, 0.0) || !lies_in(*other, place, 0.0))
        };
        match node.role.as_str() {
            "CheckBox" | "RadioButton" | "Switch" if lies_in(place, bounds, 2.0) => true,
            role if role.ends_with("Input") && is_close && is_around(&place) && is_smallest() => {
                true
            }
            _ => is_around(&place) && lies_in(place, bounds, AROUND),
        }
    })
}

/// The list that `item` is higher than. No ring around such an item could be seen whole, so the
/// ring is around its list. The tree tells the height of the list with the space inside of its
/// edge: an item that is higher than the part that scrolls and no higher than the list is not
/// taken for one, and its ring then counts as missing.
fn list_of_higher<'a>(item: &Node, tree: &'a Tree) -> Option<&'a Node> {
    let mut nodes = tree.nodes.iter();
    let list = nodes.rfind(|node| node.role == "List" && tree.is_inside(item, node))?;
    (item.role == "ListItem" && item.height() > list.height()).then_some(list)
}

/// The list whose ring stands for that of the item in it that has the focus.
pub(super) fn focused_in_lower_list(tree: &Tree) -> Option<&Node> {
    tree.focused().and_then(|item| list_of_higher(item, tree))
}

/// The control that the outline at `place` belongs to, or what has the focus.
fn owner<'a>(place: [f32; 4], is_fill: bool, tree: &'a Tree, all: &[[f32; 4]]) -> Option<&'a Node> {
    // What has the focus may be no control, such as a cell; its ring has to be seen.
    let focused = tree.focused().map(|node| &node.id);
    let mut found: Option<&Node> = None;
    for node in &tree.nodes {
        let role = node.role.as_str();
        let has_ring = Some(&node.id) == focused && !SURFACES.contains(&role);
        // The smallest one is what the outline belongs to; the others lie around it.
        let is_smaller =
            |least: &Node| node.width() * node.height() < least.width() * least.height();
        if (CONTROLS.contains(&role) || has_ring)
            && found.is_none_or(is_smaller)
            && outlines(place, is_fill, node, all)
        {
            found = Some(node);
        }
    }
    found
}

/// The rule that allows `drawn`, the edge of `owner` if it is an edge, to be weak, if one does.
fn allowed(drawn: &Drawn, is_named: bool, owner: Option<&Node>, tree: &Tree) -> Option<Rule> {
    if drawn.kind == Kind::Edge {
        return match owner {
            None => Some(Rule::NoControl),
            Some(node) if node.disabled => Some(Rule::Inactive),
            Some(node) => {
                // The words of a box to tick lie beside it, those of a segment in it.
                let holds_all = !node.role.ends_with("Input")
                    && node
                        .bounds
                        .is_some_and(|bounds| lies_in(bounds, drawn.place, 2.0));
                (is_named && (holds_all || !SHAPES.contains(&node.role.as_str())))
                    .then_some(Rule::Named)
            }
        };
    }
    // Words may lie in a node of their own in the control that they are the words of.
    let node = holder(drawn.place, tree, &[])?;
    let is_off = node.disabled || control_of(node, tree).is_some_and(|control| control.disabled);
    is_off.then_some(Rule::Inactive)
}

#[cfg(test)]
mod tests {
    use firecraft_gui::components::drawn;
    use firecraft_gui::text::{ICONS, SANS};
    use firecraft_gui::theme::{Mode, Theme};
    use gpui::{
        Context, Div, Hsla, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px,
        rgb, rgba,
    };

    use super::{Blind, Contrast, Kind, Rule};
    use crate::gui::Setup;

    /// Draws one thing on the canvas of the theme.
    struct Sample(fn(&Theme) -> Div);

    impl Render for Sample {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = Theme::of(cx);
            div()
                .size_full()
                .p(px(20.0))
                .bg(theme.colors.canvas)
                .font_family(SANS)
                .child((self.0)(&theme))
        }
    }

    fn seen(mode: Mode, draw: fn(&Theme) -> Div) -> Contrast {
        let setup = Setup::new(200.0, 100.0).mode(mode);
        let mut stage = setup.mount(|_, _| Sample(draw));
        stage.contrast()
    }

    /// `draw` is too weak as a `kind` in `weak` and in the other theme all of it is well.
    fn fails_in(weak: Mode, kind: Kind, draw: fn(&Theme) -> Div) {
        for mode in [Mode::Dark, Mode::Light] {
            let found = seen(mode, draw);
            assert!(found.measured.contains_key(&kind), "{mode:?}: {found}");
            assert!(found.exempt.is_empty(), "{mode:?}: {found}");
            let kinds: Vec<Kind> = found.faint.iter().map(|drawn| drawn.kind).collect();
            let wanted: &[Kind] = if mode == weak { &[kind] } else { &[] };
            assert_eq!(kinds, wanted, "{mode:?}: {:?}", found.faint);
        }
    }

    /// Gold, which can be read on the dark canvas and not on the white one.
    fn gold() -> Hsla {
        rgb(0xFF_D3_4D).into()
    }

    #[test]
    fn a_text_that_is_weak_in_one_theme_is_found_there() {
        covers!(UI: "UX-064", "UX-122");
        fails_in(Mode::Light, Kind::Text, |_| {
            div().text_color(gold()).child("Projects")
        });
        fails_in(Mode::Dark, Kind::Text, |_| {
            div().text_color(rgb(0x52_59_68)).child("Projects")
        });
    }

    #[test]
    fn an_icon_that_is_weak_in_one_theme_is_found_there() {
        covers!(UI: "UX-064", "UX-122");
        fails_in(Mode::Light, Kind::Icon, |_| {
            div()
                .font_family(ICONS)
                .text_color(gold())
                .child(firecraft_ui_core::icons::Icon::Check.glyph().to_string())
        });
        // An icon needs less than a text: this ink is 3.4:1 on white.
        let grey = |_: &Theme| {
            div()
                .font_family(ICONS)
                .text_color(rgb(0x8B_8B_8B))
                .child(firecraft_ui_core::icons::Icon::Check.glyph().to_string())
        };
        assert!(seen(Mode::Light, grey).faint.is_empty());
    }

    #[test]
    fn the_edge_of_a_control_that_is_weak_in_one_theme_is_found_there() {
        covers!(UI: "UX-064", "UX-122");
        fails_in(Mode::Light, Kind::Edge, |theme| {
            control(gold(), theme.colors.canvas.into(), false)
        });
        // What the edge does not tell apart, the fill does.
        fails_in(Mode::Dark, Kind::Edge, |theme| {
            let fill = if theme.mode == Mode::Dark {
                theme.colors.canvas
            } else {
                theme.colors.text
            };
            control(theme.colors.border.into(), fill.into(), false)
        });
    }

    /// Something that says that it is a button, with this edge and this fill.
    fn control(edge: Hsla, fill: Hsla, disabled: bool) -> Div {
        use firecraft_gui::semantics::{Describe as _, States};
        use gpui::{InteractiveElement as _, Role};
        div().child(
            div()
                .id("control")
                .semantics(Role::Button, "Do it", States::disabled(disabled))
                .size(px(40.0))
                .border(px(1.0))
                .border_color(edge)
                .bg(fill),
        )
    }

    /// The toolkit draws the two in different ways.
    #[test]
    fn a_round_edge_is_measured_as_a_square_one_and_a_divider_is_no_edge() {
        covers!(UI: "UX-064", "UX-122");
        for draw in [
            |theme: &Theme| {
                div()
                    .size(px(40.0))
                    .border(px(1.0))
                    .border_color(theme.colors.text)
            },
            |theme: &Theme| {
                let line = div().size(px(40.0)).border(px(1.0));
                line.rounded(px(6.0)).border_color(theme.colors.text)
            },
            |theme: &Theme| {
                let line = div().size(px(16.0)).border(px(1.0));
                line.rounded_full().border_color(theme.colors.text)
            },
        ] {
            let found = seen(Mode::Dark, draw);
            assert_eq!(found.measured.get(&Kind::Edge), Some(&1), "{found}");
        }
        let line = |theme: &Theme| {
            let line = div().size(px(40.0)).border_b(px(1.0));
            line.border_color(theme.colors.text)
        };
        assert_eq!(seen(Mode::Dark, line).measured.get(&Kind::Edge), None);
    }

    #[test]
    fn a_text_is_measured_on_what_is_seen_under_it() {
        covers!(UI: "UX-064", "UX-122");
        // Each of these inks is well on the canvas itself in both themes.
        fails_in(Mode::Dark, Kind::Text, |theme| {
            div()
                .bg(rgba(0xFF_FF_FF_A0))
                .text_color(theme.colors.text)
                .child("Over a translucent ground")
        });
        fails_in(Mode::Dark, Kind::Text, |theme| {
            let ink = if theme.mode == Mode::Dark {
                rgb(0x7E_84_90)
            } else {
                theme.colors.text
            };
            let words = || div().text_color(ink).child("Berlin");
            div()
                .child(words())
                .child(words().bg(theme.colors.selected))
        });
        fails_in(Mode::Light, Kind::Text, |theme| {
            // The wash of selected text, in the gold of the brand.
            let ink = if theme.mode == Mode::Light {
                theme.colors.success
            } else {
                theme.colors.text
            };
            let words = || div().text_color(ink).child("Berlin");
            div().child(words()).child(words().bg(theme.colors.wash))
        });
    }

    #[test]
    fn what_is_weak_by_a_rule_is_counted_and_not_a_fault() {
        covers!(UI: "UX-064", "UX-122");
        let quiet = |theme: &Theme| {
            div()
                .size(px(40.0))
                .border(px(1.0))
                .border_color(theme.colors.border)
        };
        let inactive =
            |theme: &Theme| control(theme.colors.border.into(), theme.colors.canvas.into(), true);
        let active = |theme: &Theme| {
            control(
                theme.colors.border.into(),
                theme.colors.canvas.into(),
                false,
            )
        };
        for mode in [Mode::Dark, Mode::Light] {
            for (draw, rule) in [
                (quiet as fn(&Theme) -> Div, Rule::NoControl),
                (inactive, Rule::Inactive),
            ] {
                let found = seen(mode, draw);
                assert_eq!(found.exempt.get(&rule), Some(&1), "{found}");
                assert!(found.faint.is_empty(), "{:?}", found.faint);
            }
            assert_eq!(seen(mode, active).faint.len(), 1);
        }
    }

    /// A text that fades in beside one that stands still, and something that turns without end.
    struct Fading {
        still: Hsla,
        turns: bool,
    }

    impl Render for Fading {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            use gpui::{Animation, AnimationExt as _};
            let theme = Theme::of(cx);
            let ink = theme.colors.text;
            let fades = Animation::new(theme.motion_panel);
            let turns = Animation::new(theme.spinner_turn).repeat();
            let fading = div().text_color(ink).child("Fades");
            let turning = div().size(px(4.0)).bg(ink);
            div()
                .size_full()
                .bg(theme.colors.canvas)
                .font_family(SANS)
                .child(div().text_color(self.still).child("Stands"))
                .child(fading.with_animation("fades", fades, |el, shown| el.opacity(shown)))
                .children(
                    self.turns
                        .then(|| turning.with_animation("turns", turns, |el, _| el)),
                )
        }
    }

    #[test]
    fn a_fade_may_be_weaker_until_it_ends_and_nothing_beside_it() {
        covers!(UI: "UX-064", "UX-125");
        let stage = |still: Hsla, turns: bool| {
            let setup = Setup::new(200.0, 100.0).mode(Mode::Light).moving();
            setup.mount(move |_, _| Fading { still, turns })
        };
        let black: Hsla = rgb(0x0010_1116).into();
        for turns in [false, true] {
            let mut well = stage(black, turns);
            let found = well.contrast();
            // Its letters.
            let letters = [(Rule::Moving, 5)].into_iter().collect();
            assert_eq!(found.exempt, letters, "{found}");
            assert!(found.faint.is_empty(), "{:?}", found.faint);
            well.advance(firecraft_ui_core::tokens::motion::PANEL);
            let found = well.contrast();
            assert!(found.exempt.is_empty() && found.faint.is_empty(), "{found}");
            // What stands still beside it is held to the rule all the time, also when it is drawn
            // in part itself.
            for still in [gold(), black.opacity(0.4)] {
                let found = stage(still, turns).contrast();
                assert_eq!(found.faint.len(), 1, "{:?}", found.faint);
            }
        }
    }

    /// Something of this role and size, filled and without a line, with `words` in it.
    fn filled(role: gpui::Role, fill: Hsla, words: &'static str) -> Div {
        use firecraft_gui::semantics::{Describe as _, States};
        use gpui::InteractiveElement as _;
        let ink = rgb(0x0010_1116);
        div().child(
            div()
                .id("control")
                .semantics(role, "Do it", States::default())
                .size(px(60.0))
                .bg(fill)
                .text_color(ink)
                .child(words),
        )
    }

    /// Something of this role whose words lie beside `shape`.
    fn boxed(role: gpui::Role, shape: Div) -> Div {
        use firecraft_gui::semantics::{Describe as _, States};
        use gpui::InteractiveElement as _;
        div().child(
            div()
                .id("control")
                .semantics(role, "Read-only", States::default())
                .flex()
                .w(px(120.0))
                .child(shape),
        )
    }

    #[test]
    fn a_fill_without_a_line_is_for_a_control_that_its_words_identify() {
        covers!(UI: "UX-064", "UX-122");
        use gpui::Role;
        let button = |_: &Theme| filled(Role::Button, gold(), "Save");
        let found = seen(Mode::Light, button);
        assert_eq!(found.exempt.get(&Rule::Named), Some(&1), "{found}");
        assert!(found.faint.is_empty(), "{:?}", found.faint);
        // Nothing in it says what it is.
        fails_in(Mode::Light, Kind::Edge, |_| {
            filled(Role::Button, gold(), "")
        });
        // The words of a box to tick lie beside it, so it is known by its shape.
        fails_in(Mode::Light, Kind::Edge, |_| {
            let ticked = div()
                .size(px(24.0))
                .bg(gold())
                .text_color(rgb(0x0010_1116))
                .child("x");
            boxed(Role::CheckBox, ticked)
        });
    }

    /// A line around `size` points at the middle of the control, or around all of it.
    #[test]
    fn a_line_inside_of_a_control_is_not_its_edge() {
        covers!(UI: "UX-064", "UX-122");
        let inside = |theme: &Theme| {
            let tag = div().size(px(10.0)).border(px(1.0));
            let ink = theme.colors.text;
            control(ink.into(), theme.colors.canvas.into(), false)
                .relative()
                .child(
                    tag.absolute()
                        .top(px(12.0))
                        .left(px(12.0))
                        .border_color(theme.colors.border),
                )
        };
        let found = seen(Mode::Dark, inside);
        assert_eq!(found.exempt.get(&Rule::NoControl), Some(&1), "{found}");
        assert!(found.faint.is_empty(), "{:?}", found.faint);
    }

    /// A letter over two grounds is as hard to read as on the worse one.
    #[test]
    fn a_text_over_two_grounds_counts_on_the_worse() {
        covers!(UI: "UX-064", "UX-122");
        fails_in(Mode::Dark, Kind::Text, |theme| {
            let half = div().absolute().top_0().left(px(18.0)).size(px(60.0));
            div()
                .relative()
                .text_size(px(40.0))
                .text_color(theme.colors.text)
                .child(half.bg(rgb(0x00FF_FFFF)))
                .child("W")
        });
    }

    fn blinds(found: &Contrast) -> Vec<Blind> {
        found.unmeasured.iter().map(|it| it.blind).collect()
    }

    /// Something that is not measured does not pass for something that is well.
    #[test]
    fn what_cannot_be_measured_is_told() {
        covers!(UI: "UX-064", "UX-122");
        use gpui::Role;
        let stripes = |theme: &Theme| {
            let stripe = |at: u8| {
                let grey = u32::from(at).saturating_mul(0x0011_1111);
                let left = f32::from(at) * 5.0;
                let stripe = div().absolute().top_0().left(px(left));
                stripe.w(px(5.0)).h(px(60.0)).bg(rgb(grey))
            };
            div()
                .relative()
                .text_size(px(40.0))
                .text_color(theme.colors.text)
                .children((0..9).map(stripe))
                .child("W")
        };
        let small = |_: &Theme| {
            let mark = div().size(px(8.0)).rounded_full().bg(gold());
            boxed(Role::CheckBox, div().flex().child(mark).child(words()))
        };
        let far = |_: &Theme| {
            let field = boxed(Role::TextInput, words());
            div().p(px(8.0)).bg(gold()).child(field)
        };
        let underlined = |theme: &Theme| {
            let line = div().w(px(120.0)).h(px(20.0)).border_b(px(1.0));
            let line = line.border_color(theme.colors.text);
            boxed(
                Role::TextInput,
                line.text_color(theme.colors.text).child("Ada"),
            )
        };
        for mode in [Mode::Dark, Mode::Light] {
            for (draw, wanted) in [
                (stripes as fn(&Theme) -> Div, vec![Blind::Grounds]),
                (small, vec![Blind::Mark, Blind::Shape]),
                (far, vec![Blind::Shape]),
                (underlined, vec![Blind::Side, Blind::Shape]),
            ] {
                let found = seen(mode, draw);
                assert_eq!(blinds(&found), wanted, "{mode:?}: {:?}", found.unmeasured);
            }
        }
    }

    #[test]
    #[should_panic(expected = "Mark is not measured, at 20, 20 to 28, 28, of CheckBox Read-only")]
    fn a_picture_of_what_is_not_measured_is_refused() {
        covers!(UI: "UX-064", "QA-066");
        let draw = |_: &Theme| {
            let mark = div().size(px(8.0)).rounded_full().bg(gold());
            boxed(gpui::Role::CheckBox, mark)
        };
        let setup = Setup::new(200.0, 100.0).mode(Mode::Light);
        setup.mount(|_, _| Sample(draw)).picture();
    }

    /// Only the words of the control that cannot be used may be weak, not what lies near or over
    /// it.
    #[test]
    fn a_weak_text_is_inactive_by_its_own_control() {
        covers!(UI: "UX-064", "UX-122");
        use gpui::Role;
        let off = |_: &Theme| div().child(named(Role::Button, true).child(words()));
        let on = |_: &Theme| div().child(named(Role::Button, false).child(words()));
        let inside = |_: &Theme| {
            let button = named(Role::Button, false).child(words());
            div().child(named(Role::Group, true).child(button))
        };
        // An item of a menu that is open over a button that cannot be used.
        let over = |_: &Theme| {
            let item = named(Role::MenuItem, false).p(px(10.0)).child(words());
            let menu = named(Role::Menu, false).absolute().top_0().left_0();
            let under = named(Role::Button, true).size(px(60.0));
            div().relative().child(under).child(menu.child(item))
        };
        for (draw, is_off) in [
            (off as fn(&Theme) -> Div, true),
            (on, false),
            (inside, false),
            (over, false),
        ] {
            let found = seen(Mode::Light, draw);
            let inactive = found.exempt.get(&Rule::Inactive);
            assert_eq!(inactive.is_some(), is_off, "{found}");
            assert_eq!(found.faint.is_empty(), is_off, "{:?}", found.faint);
        }
    }

    /// Something that says that it has this role.
    fn named(role: gpui::Role, disabled: bool) -> gpui::Stateful<Div> {
        use firecraft_gui::semantics::{Describe as _, States};
        use gpui::InteractiveElement as _;
        let id = gpui::SharedString::from(format!("{role:?}"));
        div()
            .id(id)
            .semantics(role, "Do it", States::disabled(disabled))
    }

    fn words() -> Div {
        div().text_color(gold()).child("Save")
    }

    /// The words in a card identify it, and its line may be as quiet as that of any other box. One
    /// without words has only its line.
    #[test]
    fn the_line_around_content_may_be_weak_when_words_identify_it() {
        covers!(UI: "UX-064", "UX-122");
        fn card(theme: &Theme, words: &'static str) -> Div {
            let card = named(gpui::Role::ListItem, false).size(px(60.0));
            let card = card.border(px(1.0)).border_color(theme.colors.border);
            div().child(card.text_color(theme.colors.text).child(words))
        }
        for mode in [Mode::Dark, Mode::Light] {
            let found = seen(mode, |theme| card(theme, "ada"));
            assert_eq!(found.exempt.get(&Rule::Content), Some(&1), "{found}");
            assert!(found.faint.is_empty(), "{:?}", found.faint);
            assert_eq!(seen(mode, |theme| card(theme, "")).faint.len(), 1);
        }
    }

    /// The words of a segment name it, on the ground that it shares with its neighbours. The words
    /// of a choice lie beside its circle, and without that nothing shows where it is.
    #[test]
    fn a_choice_that_lost_its_circle_is_no_segment() {
        covers!(UI: "UX-064", "UX-122");
        use gpui::InteractiveElement as _;
        fn group(theme: &Theme, circle: bool) -> gpui::Stateful<Div> {
            let ink = theme.colors.text;
            let item = move |name: &'static str| {
                let round = div().size(px(16.0)).border(px(1.0)).rounded_full();
                let item = named(gpui::Role::RadioButton, false).flex();
                let item = item.h(px(20.0)).text_color(ink);
                let item = item.children(circle.then(|| round.border_color(ink)));
                div().id(name).child(item.child(name))
            };
            let group = named(gpui::Role::RadioGroup, false).flex().w(px(120.0));
            group.children(["Table", "Tree"].map(item))
        }
        let shapes = |draw: fn(&Theme) -> Div| {
            let found = seen(Mode::Dark, draw);
            let known = found.known.get(&Blind::Shape).copied();
            (known.unwrap_or_default(), blinds(&found))
        };
        let refused = vec![Blind::Shape];
        assert_eq!(shapes(|theme| div().child(group(theme, true))), (0, vec![]));
        assert_eq!(
            shapes(|theme| div().child(group(theme, false))),
            (0, refused.clone())
        );
        let segments = |theme: &Theme| div().child(group(theme, false).bg(theme.colors.hover));
        assert_eq!(shapes(segments), (2, vec![]));
        // A line around the choices is no ground that they share.
        let framed = |theme: &Theme| {
            let line = group(theme, false).border(px(1.0));
            div().child(line.border_color(theme.colors.text))
        };
        assert_eq!(shapes(framed), (0, refused.clone()));
        // Choices below one another on a ground, such as in a card.
        let card =
            |theme: &Theme| div().child(group(theme, false).flex_col().bg(theme.colors.hover));
        assert_eq!(shapes(card), (0, refused));
    }

    /// A field that has words and no frame, at `top` points of a list of 40 points with a scroll
    /// bar, which begins 30 points below the top.
    fn listed(theme: &Theme, top: f32, inside: bool) -> Div {
        let field = named(gpui::Role::TextInput, false).absolute().top(px(top));
        let field = field.left_0().h(px(20.0)).w(px(60.0));
        let field = field.text_color(theme.colors.text).child("Ada");
        let area = div().absolute().top(px(30.0)).left_0();
        let area = area.w(px(100.0)).h(px(40.0)).overflow_hidden();
        let bar = named(gpui::Role::ScrollBar, false).absolute();
        let bar = bar.top(px(30.0)).left(px(90.0)).w(px(10.0)).h(px(40.0));
        let whole = div().relative().size_full();
        if inside {
            whole.child(area.child(field)).child(bar)
        } else {
            whole.child(area).child(bar).child(field)
        }
    }

    #[test]
    fn only_what_is_scrolled_out_of_its_own_list_is_let_be() {
        covers!(UI: "UX-064", "UX-122");
        let kinds = |draw: fn(&Theme) -> Div| {
            let found = seen(Mode::Dark, draw);
            let known: Vec<Blind> = found.known.keys().copied().collect();
            (known, blinds(&found))
        };
        let refused = (vec![], vec![Blind::Shape]);
        // Above the list and in the middle of it.
        assert_eq!(kinds(|theme| listed(theme, 0.0, false)), refused);
        assert_eq!(kinds(|theme| listed(theme, 10.0, true)), refused);
        // Its end is below the end of the list.
        let cut = kinds(|theme| listed(theme, 28.0, true));
        assert_eq!(cut, (vec![], vec![Blind::Cut]));
        // Above its top nothing of it is drawn.
        let away = kinds(|theme| listed(theme, -30.0, true));
        assert_eq!(away, (vec![Blind::Unseen], vec![]));
        // Nor by it, where something else is drawn in its place.
        let shared = kinds(|theme| {
            let head = named(gpui::Role::Status, false).absolute().top_0();
            let head = head.left_0().text_color(theme.colors.text).child("7");
            listed(theme, -30.0, true).child(head)
        });
        assert_eq!(shared, (vec![Blind::Shared], vec![]));
    }

    /// The words that stand below a list and are named to no one may be drawn where a box of the list
    /// is that is scrolled away. A field that itself stands below the list is no such box.
    #[test]
    fn a_box_below_the_end_of_its_list_is_let_be_for_the_words_that_stand_there() {
        covers!(UI: "UX-064", "UX-122");
        fn listed(theme: &Theme, below: bool) -> Div {
            let field = named(gpui::Role::TextInput, false).absolute().left_0();
            let field = field.top(px(40.0)).h(px(20.0)).w(px(60.0));
            let words = || div().absolute().top(px(40.0)).left_0().child("Ada");
            let area = div().absolute().top_0().left_0().overflow_hidden();
            let area = area.w(px(100.0)).h(px(40.0));
            let bar = named(gpui::Role::ScrollBar, false).absolute().top_0();
            let bar = bar.left(px(90.0)).w(px(10.0)).h(px(40.0));
            let whole = div().relative().size_full();
            let whole = whole.text_color(theme.colors.text);
            if below {
                whole.child(area).child(bar).child(field).child(words())
            } else {
                whole.child(area.child(field)).child(bar).child(words())
            }
        }
        let away = seen(Mode::Dark, |theme| listed(theme, false));
        assert_eq!(away.known.get(&Blind::Shared), Some(&1), "{away}");
        assert!(away.unmeasured.is_empty(), "{:?}", away.unmeasured);
        let there = seen(Mode::Dark, |theme| listed(theme, true));
        assert_eq!(blinds(&there), [Blind::Shape], "{there}");
    }

    /// What is in a dialog is drawn over the page, so words in it are not a part of what lies there,
    /// and words of the page are none of it. A menu that is open over the dialog may draw them.
    #[test]
    fn a_field_in_a_dialog_is_not_let_be_for_what_lies_under_that() {
        covers!(UI: "UX-064", "UX-122");
        /// The words of the page, of the field in the dialog, and of the menu over both.
        fn over(theme: &Theme, words: [Option<&'static str>; 3], sheet: bool) -> Div {
            let ink = theme.colors.text;
            let at = |role, size: f32| {
                let it = named(role, false).absolute().top_0().left_0();
                it.size(px(size)).text_color(ink)
            };
            let [page, field, menu] = words;
            let page = at(gpui::Role::ListItem, 60.0).children(page);
            let field = at(gpui::Role::TextInput, 60.0).children(field);
            let dialog = at(gpui::Role::Dialog, 90.0).bg(theme.colors.raised);
            // As in a narrow window, of which nothing is left outside.
            let dialog = if sheet {
                dialog
                    .top(px(-20.0))
                    .left(px(-20.0))
                    .w(px(200.0))
                    .h(px(100.0))
            } else {
                dialog
            };
            let menu = menu.map(|words| {
                let item = at(gpui::Role::MenuItem, 60.0).child(words);
                let menu = at(gpui::Role::Menu, 90.0).bg(theme.colors.raised);
                menu.child(item)
            });
            let whole = div().relative().size_full().child(page);
            whole.child(dialog.child(field)).children(menu)
        }
        let kinds = |draw: fn(&Theme) -> Div| {
            let found = seen(Mode::Dark, draw);
            let known: Vec<Blind> = found.known.keys().copied().collect();
            (known, blinds(&found))
        };
        let own = kinds(|theme| over(theme, [Some("Berlin"), Some("Ada"), None], false));
        assert_eq!(own, (vec![], vec![Blind::Shape]));
        let let_be = (vec![Blind::Unseen], vec![]);
        let of_the_page = kinds(|theme| over(theme, [Some("Berlin"), None, None], false));
        assert_eq!(of_the_page, let_be);
        let of_the_page = kinds(|theme| over(theme, [Some("Berlin"), None, None], true));
        assert_eq!(of_the_page, let_be);
        let of_a_menu = kinds(|theme| over(theme, [None, None, Some("Cut")], false));
        assert_eq!(of_a_menu, (vec![Blind::Shared], vec![]));
    }

    #[test]
    fn a_field_that_cannot_be_used_needs_no_frame_and_is_counted() {
        covers!(UI: "UX-064", "UX-122");
        let off = |theme: &Theme| {
            let field = named(gpui::Role::TextInput, true).text_color(theme.colors.text);
            div().child(field.child("Ada"))
        };
        let found = seen(Mode::Dark, off);
        assert_eq!(found.exempt.get(&Rule::Inactive), Some(&1), "{found}");
        assert!(found.unmeasured.is_empty(), "{:?}", found.unmeasured);
    }

    /// What lies under a menu is a part of what it lies in there, and no mark in the menu passes
    /// for it.
    #[test]
    fn a_mark_belongs_to_what_it_is_drawn_in() {
        covers!(UI: "UX-064", "UX-122");
        fn over(theme: &Theme, marks: [bool; 2]) -> Div {
            let ink = theme.colors.text;
            let dot = move |there: bool| {
                let dot = div().absolute().top(px(8.0)).left(px(8.0)).size(px(6.0));
                there.then(|| dot.rounded_full().bg(ink))
            };
            let button = named(gpui::Role::Button, false).absolute().top_0();
            let button = button.left_0().size(px(40.0)).children(dot(marks[0]));
            let item = named(gpui::Role::MenuItem, false).size_full();
            let menu = named(gpui::Role::Menu, false).absolute().top_0().left_0();
            let menu = menu.size(px(60.0)).bg(theme.colors.raised);
            let menu = menu.child(item.children(dot(marks[1])));
            div().relative().child(button).child(menu)
        }
        let under = seen(Mode::Dark, |theme| over(theme, [true, false]));
        assert!(under.known.contains_key(&Blind::Mark), "{under}");
        assert!(under.unmeasured.is_empty(), "{:?}", under.unmeasured);
        let inside = seen(Mode::Dark, |theme| over(theme, [false, true]));
        assert_eq!(blinds(&inside), [Blind::Mark], "{inside}");
    }

    #[test]
    fn a_line_under_a_text_is_measured_and_a_shadow_and_a_picture_are_counted() {
        covers!(UI: "UX-064", "UX-122");
        fails_in(Mode::Light, Kind::Underline, |theme| {
            let words = div().text_color(theme.colors.text).child("wrong");
            words.underline().text_decoration_color(gold())
        });
        let soft = |theme: &Theme| div().size(px(40.0)).shadow(theme.dialog_shadow());
        let found = seen(Mode::Dark, soft);
        assert_eq!(found.known.get(&Blind::Shadow), Some(&2), "{found}");
        let colored = |_: &Theme| {
            let pixels = image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 9, 9, 255]));
            let picture = gpui::RenderImage::new(vec![image::Frame::new(pixels)]);
            div().child(gpui::img(std::sync::Arc::new(picture)).size(px(20.0)))
        };
        assert_eq!(blinds(&seen(Mode::Dark, colored)), [Blind::Picture]);
    }

    /// A row that has the focus, with a line that is too weak, and perhaps a ring around it.
    struct Row {
        focus: gpui::FocusHandle,
        ringed: bool,
    }

    impl Render for Row {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            use gpui::InteractiveElement as _;
            let c = Theme::of(cx).colors;
            let ring = div().absolute().top(px(-4.0)).left(px(-4.0)).size(px(66.0));
            let ring = ring.border(px(2.0)).rounded(px(4.0)).border_color(c.accent);
            let row = named(gpui::Role::Row, false).track_focus(&self.focus);
            let row = row.relative().size(px(60.0)).border(px(1.0));
            let row = row.rounded(px(2.0)).border_color(c.border).child("ada");
            let row = row.children(self.ringed.then_some(ring));
            let page = div().size_full().p(px(20.0)).bg(c.canvas);
            page.font_family(SANS).text_color(c.text).child(row)
        }
    }

    #[test]
    fn a_row_with_the_focus_needs_a_ring_that_is_seen() {
        covers!(UI: "UX-064", "UX-121");
        for ringed in [true, false] {
            let setup = Setup::new(200.0, 100.0).mode(Mode::Light);
            let mut stage = setup.mount(|window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                Row { focus, ringed }
            });
            assert!(stage.tree().focused().is_some());
            let found = stage.contrast();
            assert_eq!(found.faint.is_empty(), ringed, "{found}");
        }
    }

    /// A list of one item that has the focus, `height` points high, and where a ring is.
    struct Items {
        focus: gpui::FocusHandle,
        height: f32,
        rings: [bool; 2],
        /// Whether they are drawn as the ring of the focus is, and not as a line that stays.
        of_focus: bool,
    }

    impl Render for Items {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            use gpui::InteractiveElement as _;
            let c = Theme::of(cx).colors;
            let of_focus = self.of_focus;
            let ring = || {
                let ring = div().children(of_focus.then(drawn::note));
                let ring = ring.absolute().inset_0().border(px(2.0));
                ring.rounded(px(4.0)).border_color(c.accent)
            };
            let [around_list, around_other] = self.rings;
            let item = named(gpui::Role::ListItem, false).track_focus(&self.focus);
            let item = item.w_full().h(px(self.height)).border(px(1.0));
            let item = item.rounded(px(2.0)).border_color(c.border).child("ada");
            let list = named(gpui::Role::List, false).relative().w(px(80.0));
            let list = list
                .h(px(40.0))
                .child(div().size_full().overflow_hidden().child(item));
            let list = list.children(around_list.then(ring));
            let list = div().relative().size_full().child(list);
            let page = div()
                .size_full()
                .bg(c.canvas)
                .font_family(SANS)
                .text_color(c.text);
            // It is around more than the list.
            page.child(list.children(around_other.then(ring)))
        }
    }

    /// The ring around the list is that of its item only where the item is higher than it.
    #[test]
    fn the_ring_of_a_list_stands_only_for_an_item_that_is_higher_than_it() {
        covers!(UI: "UX-064", "UX-121");
        let of_list = [true, false];
        for (height, rings, of_focus, passes) in [
            (60.0, of_list, true, true),
            (60.0, of_list, false, false),
            (60.0, [false, false], true, false),
            (60.0, [false, true], true, false),
            (30.0, of_list, true, false),
        ] {
            let setup = Setup::new(200.0, 100.0).mode(Mode::Light);
            let mut stage = setup.mount(|window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                Items {
                    focus,
                    height,
                    rings,
                    of_focus,
                }
            });
            let found = stage.contrast();
            assert_eq!(
                found.faint.is_empty(),
                passes,
                "{height}, {rings:?}: {found}"
            );
        }
    }

    /// The line of a frame that a letter touches is not what the letter lies on.
    #[test]
    fn a_text_is_measured_where_its_ink_is() {
        covers!(UI: "UX-064", "UX-122");
        let beside = |theme: &Theme| {
            let line = div().absolute().left_0().top_0().h(px(20.0)).w(px(2.0));
            div()
                .relative()
                .text_color(theme.colors.text)
                .child(line.bg(theme.colors.text))
                .child("W")
        };
        let found = seen(Mode::Dark, beside);
        assert!(found.faint.is_empty(), "{:?}", found.faint);
    }

    #[test]
    #[should_panic(expected = "Text #FFD34D on #FFFFFF is 1.4")]
    fn a_picture_of_what_cannot_be_seen_is_refused() {
        covers!(UI: "UX-064", "QA-066");
        let draw = |_: &Theme| div().text_color(gold()).child("Projects");
        let setup = Setup::new(200.0, 100.0).mode(Mode::Light);
        setup.mount(|_, _| Sample(draw)).picture();
    }
}
