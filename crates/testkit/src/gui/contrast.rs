//! Whether what a view draws can be told from what lies under it (UX-064, UX-122).
//!
//! The renderer hands over every glyph, every icon, every closed outline and every small mark
//! with the color that is on the canvas where it is about to be drawn, so what is measured is
//! what is seen: a wash, a selection, a backdrop and a tint are all in it. The ratio is the one
//! of [`contrast_ratio`], of colors rounded as a screen is given them.
//!
//! Nothing is left out by its place or its color. What is too weak and yet allowed is so by one
//! of the [`Rule`]s, which [`Contrast::exempt`] counts:
//!
//! - an outline that is no control's and no focus ring, such as that of a card (UX-064 asks for
//!   the edges of controls);
//! - the fill of a control that has no line around it and that its words or its icon tell apart
//!   (WCAG 1.4.11 asks for what is needed to identify a control); a box to tick, a switch and a
//!   field are known by their shape alone, so this is not for them;
//! - a part of a control that cannot be used now (WCAG 1.4.3 and 1.4.11, "inactive");
//! - what a fade draws with a part of its strength, in a stage that moves. A fade is no longer than
//!   the motion of spec 006, which `tests/source_rules.rs` of `firecraft-gui` holds each to; what
//!   turns for longer, such as a spinner, lets nothing else be weaker.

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
}

impl Kind {
    fn minimum(self) -> f64 {
        match self {
            Self::Text => Use::Text,
            Self::Icon | Self::Edge => Use::Graphic,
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
    /// It was drawn with a part of its strength, as a fade does.
    pub is_partial: bool,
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
}

impl fmt::Display for Contrast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "contrast: measured {:?}, exempt {:?}, too weak {}",
            self.measured,
            self.exempt,
            self.faint.len()
        )
    }
}

/// The roles of what is operated by hand, whose edge has to be seen.
const CONTROLS: [&str; 14] = [
    "Button",
    "CheckBox",
    "ComboBox",
    "Link",
    "MenuItem",
    "MenuItemCheckBox",
    "MenuItemRadio",
    "MultilineTextInput",
    "PasswordInput",
    "RadioButton",
    "SearchInput",
    "Switch",
    "Tab",
    "TextInput",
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

/// How far a focus ring lies outside of what it is around, in points, at the most.
const AROUND: f32 = 6.0;

/// How far the frame of a field lies above and below of its text, in points, at the most.
const FRAME: f32 = 14.0;

/// What the renderer saw in the frame it drew last, in physical pixels.
#[derive(Debug, Default)]
pub(super) struct Seen {
    /// The font whose glyphs are icons.
    icons: Option<FontId>,
    measured: BTreeMap<Kind, usize>,
    ratios: HashMap<(Color, Color), f64>,
    faint: Vec<Drawn>,
    outlines: Vec<Outline>,
    /// Where texts and icons were drawn.
    marks: Vec<[f32; 4]>,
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
#[derive(Debug)]
struct Outline {
    /// On the ground that it is told from worst.
    drawn: Drawn,
    /// The left, the top, the right and the bottom side were there.
    sides: [bool; 4],
    sort: Sort,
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
        is_partial: bool,
        place: [f32; 4],
    ) {
        let count = self.measured.entry(kind).or_default();
        *count = count.saturating_add(1);
        self.marks.push(place);
        if ratio < kind.minimum() {
            self.faint.push(Drawn {
                kind,
                ink,
                ground,
                ratio,
                place,
                control: None,
                is_partial,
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
        is_partial: bool,
        place: [f32; 4],
    ) {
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
            is_partial,
        };
        // The sides come soon after one another, with others in between.
        let same = |known: &Outline| {
            known.sort == sort && known.drawn.place == place && known.drawn.ink == ink
        };
        let at = self.outlines.iter().rposition(same).unwrap_or_else(|| {
            self.outlines.push(Outline {
                drawn: drawn.clone(),
                sides: [false; 4],
                sort,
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

    /// Whether anything is weak, so that it matters what it belongs to.
    pub(super) fn is_any_faint(&self) -> bool {
        !self.faint.is_empty() || self.faint_edges().next().is_some()
    }

    /// Judges the frame by what the interface says of itself in `tree`.
    pub(super) fn judged(&self, tree: &Tree, scale: f32, is_moving: bool) -> Contrast {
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
            let mut drawn = drawn.clone();
            let is_named = is_fill && self.marks.iter().any(|at| lies_in(*at, drawn.place, 1.0));
            drawn.place = points(drawn.place);
            let owner = (drawn.kind == Kind::Edge)
                .then(|| owner(drawn.place, is_fill, tree, &all))
                .flatten();
            drawn.control = owner.map(|node| format!("{} {}", node.role, node.name));
            let rule = if is_moving && drawn.is_partial {
                Some(Rule::Moving)
            } else {
                allowed(&drawn, is_named, owner, tree)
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
        found
    }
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
    let is_in = |bounds| lies_in(drawn.place, bounds, 1.0);
    let mut inactive = tree.nodes.iter().filter(|node| node.disabled);
    inactive
        .any(|node| node.bounds.is_some_and(is_in))
        .then_some(Rule::Inactive)
}

#[cfg(test)]
mod tests {
    use firecraft_gui::text::{ICONS, SANS};
    use firecraft_gui::theme::{Mode, Theme};
    use gpui::{
        Context, Div, Hsla, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px,
        rgb, rgba,
    };

    use super::{Contrast, Kind, Rule};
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
        let black = rgb(0x0010_1116).into();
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
            // What stands still beside it is held to the rule all the time.
            let found = stage(gold(), turns).contrast();
            assert_eq!(found.faint.len(), 1, "{:?}", found.faint);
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
