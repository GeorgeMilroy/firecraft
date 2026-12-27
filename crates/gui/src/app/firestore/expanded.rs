//! **Expand value**: the whole of one value over the table or the tree it is in, for reading and
//! copying (UX-107, UX-111). What it shows is what the cell held when it was opened.

use std::ops::Range;
use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Value};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::workspace::model::{Place, TabId};
use firecraft_ui_core::data_views::glyphs::type_name;
use firecraft_ui_core::data_views::json_state::{JsonSource, JsonViewState, Prepared};
use firecraft_ui_core::data_views::value::{approximately_label, show_whole};
use firecraft_ui_core::tokens::data::LARGE_VALUE_BYTES;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Point, Role,
    Subscription, Window, anchored, deferred, div, px,
};

use super::super::AppView;
use super::super::offers::Offer;
use super::super::parts::{say, short, short_name};
use super::panes::{Held, Surface, input, wide};
use super::show::{LINE, Lines, copied};
use crate::clipboard;
use crate::components::button::{Button, Height, Kind};
use crate::components::details::approximately;
use crate::components::popup::{self, Opener, list_height, walk};
use crate::components::table::{Cell, Column, Event, Rows, Table};
use crate::icons::Icon;
use crate::keys::{FocusNext, FocusPrevious};
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::{OUTSIDE, Theme};

/// The room for the number of a line and the space around its text, in characters.
const BESIDE: usize = 10;

/// The value while it is shown.
pub(in crate::app) struct Open {
    tab: TabId,
    /// What the tab showed.
    shown: Place,
    place: FocusHandle,
    opener: Opener,
    title: String,
    kind: String,
    /// It is not shown exactly.
    approximate: bool,
    /// Too large to be colored and folded.
    large: bool,
    /// What a copy takes: the exact value (UX-066).
    copies: String,
    /// The text of a map or an array, whose parts fold.
    json: Option<(JsonViewState, Rc<Prepared>)>,
    /// Any other value, with the most characters a line of it has now.
    text: Option<(Rc<str>, usize)>,
    lines: Entity<Table>,
    /// Where the cell is.
    at: gpui::Bounds<gpui::Pixels>,
    _events: Subscription,
}

/// A text in lines short enough to be seen whole. Only those in view are drawn.
struct Wrapped {
    text: Rc<str>,
    /// The parts, each with the number of the line of the text it is of.
    parts: Vec<(Range<usize>, usize)>,
}

impl Wrapped {
    /// `text` in parts of at most `most` characters, broken after a space where there is one.
    fn new(text: Rc<str>, most: usize) -> Self {
        let most = most.max(1);
        let mut parts = Vec::new();
        let mut begin = 0_usize;
        for (at, line) in text.split('\n').enumerate() {
            let mut from = 0;
            let mut space = None;
            let mut count = 0_usize;
            for (offset, letter) in line.char_indices() {
                if count >= most {
                    let to = space.take().unwrap_or(offset);
                    parts.push((begin.saturating_add(from)..begin.saturating_add(to), at));
                    count = line.get(to..offset).map_or(0, |rest| rest.chars().count());
                    from = to;
                }
                count = count.saturating_add(1);
                if letter == ' ' {
                    space = Some(offset.saturating_add(1));
                }
            }
            parts.push((
                begin.saturating_add(from)..begin.saturating_add(line.len()),
                at,
            ));
            begin = begin.saturating_add(line.len()).saturating_add(1);
        }
        Self { text, parts }
    }
}

impl Rows for Wrapped {
    fn count(&self) -> usize {
        self.parts.len()
    }

    fn cell(&self, row: usize, _: &str) -> Cell {
        let part = self.parts.get(row);
        let text = part.and_then(|(range, _)| self.text.get(range.clone()));
        Cell::new(text.unwrap_or_default().to_owned())
    }

    fn number(&self, row: usize) -> usize {
        let part = self.parts.get(row);
        part.map_or(row, |(_, line)| *line).saturating_add(1)
    }
}

impl AppView {
    /// The value at `row` and `column` of the table or the tree of `tab`, with its field's name.
    pub(super) fn value_at(&self, tab: TabId, row: usize, column: &str) -> Option<(String, Value)> {
        match self.pane(tab)?.held(self.current_way(tab)?)? {
            Held::Documents(documents) => {
                Some((self.called(tab, column), documents.value(row, column)?))
            }
            held @ (Held::Nodes(_) | Held::Items(_)) => {
                Some((held.name_of(row), held.value_of(row)?.clone()))
            }
            Held::Lines(_) => None,
        }
    }

    pub(super) fn expand_offer(&self, tab: TabId, row: usize, column: &str) -> Offer {
        let absent = self.value_at(tab, row, column).is_none();
        let absent = absent.then(|| self.no_value(tab, column));
        let column = column.to_owned();
        let way = self.current_way(tab);
        let pointed = way.and_then(|way| self.pointed(tab, way, row));
        super::super::offers::Deed::does(
            tr!("Expand value"),
            Some(Icon::Eye),
            move |this, window, cx| {
                if let Some(pointed) = &pointed
                    && let Some(row) = this.found_with(pointed, &column, window, cx)
                {
                    this.expand(tab, row, &column, window, cx);
                }
            },
        )
        .unless(absent)
        .into()
    }

    /// Shows the whole value at `row` and `column` over its cell.
    pub(super) fn expand(
        &mut self,
        tab: TabId,
        row: usize,
        column: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some((name, value)), Some(this)) =
            (self.value_at(tab, row, column), self.this_of(tab))
        else {
            return;
        };
        let way = self.current_way(tab);
        let pane = self.pane(tab);
        let surface = pane.zip(way).and_then(|(pane, way)| pane.surface(way));
        let Some(Surface::Grid(table)) = surface.cloned() else {
            return;
        };
        let document = way.and_then(|way| self.document_at(tab, way, row));
        let Some(document) = document.or_else(|| self.front.spot_of(tab)) else {
            return;
        };
        self.expand_value(tab, (&name, &value), (&document, &this), &table, window, cx);
    }

    /// Shows the whole `value` of the field `name` over the active cell of `table`, in which `tab`
    /// has the `document` of the database `this`.
    pub(super) fn expand_value(
        &mut self,
        tab: TabId,
        (name, value): (&str, &Value),
        (document, this): (&Spot, &DatabaseName),
        table: &Entity<Table>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there = self.front.workspace.tab(tab);
        let Some(shown) = there.map(|it| it.visit().place.clone()) else {
            return;
        };
        if self.tab_in_front() != Some(tab) || self.is_covered() {
            return;
        }
        let theme = Theme::of(cx);
        let show = self.showing(this);
        let title = tr!(
            "{field} of {document}",
            field = short_name(name),
            document = short(document.id())
        );
        let holds = matches!(value, Value::Map(_) | Value::Array(_));
        let mut approximate = false;
        let mut json = None;
        let mut text = None;
        let (rows, width, large): (Rc<dyn Rows>, f32, bool) = if holds {
            let mut state = JsonViewState::default();
            state.prepare(&input(JsonSource::Value(value), 0, &show));
            let prepared = Rc::new(state.prepared.clone());
            let width = wide(prepared.widest.saturating_add(4), &theme) + theme.shell.indent;
            let large = prepared.large;
            let rows = Rc::new(Lines::new(&state, prepared.clone()));
            json = Some((state, prepared));
            (rows, width, large)
        } else {
            let shown = show_whole(value, &show.context());
            approximate = !shown.approximate.is_empty();
            let whole: Rc<str> = shown.text.into();
            let large = whole.len() > LARGE_VALUE_BYTES;
            let most = letters_across(&theme, window);
            let rows = Rc::new(Wrapped::new(whole.clone(), most));
            text = Some((whole, most));
            (rows, wide(1, &theme), large)
        };
        let columns = vec![Column::new(LINE, tr!("Value"), width).fills()];
        let bars = [tr!("Lines").into(), tr!("Lines, across").into()];
        let lines = cx.new(|cx| {
            let table = Table::new(title.clone(), bars, columns, rows, cx);
            table.lines().numbered().data()
        });
        let events = cx.subscribe_in(&lines, window, |this, _, event, _, cx| match event {
            Event::Fold(row) => this.fold_expanded(*row, cx),
            Event::Copy => this.copy_expanded(cx),
            _ => {}
        });
        let opener = Opener::remember(window, cx);
        let focus = lines.focus_handle(cx);
        window.focus(&focus, cx);
        self.expanded = Some(Open {
            tab,
            shown,
            place: cx.focus_handle(),
            opener,
            title,
            kind: type_name(value.kind()),
            approximate,
            large,
            copies: copied(Some(value), &show),
            json,
            text,
            lines,
            at: table.read(cx).active_bounds(),
            _events: events,
        });
        cx.notify();
    }

    fn fold_expanded(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(open) = &mut self.expanded else {
            return;
        };
        let Some((json, prepared)) = &mut open.json else {
            return;
        };
        if let Some(line) = json.visible.get(row).copied() {
            json.toggle_fold(line);
        }
        let rows = Rc::new(Lines::new(json, prepared.clone()));
        open.lines.update(cx, |lines, cx| lines.set_rows(rows, cx));
    }

    fn copy_expanded(&self, cx: &mut Context<Self>) {
        if let Some(open) = &self.expanded {
            clipboard::write(open.copies.clone(), cx).detach();
        }
    }

    fn close_expanded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut open) = self.expanded.take() {
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    /// Closes it when its tab is not in front any more, or shows something else.
    pub(in crate::app) fn sync_expanded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.expanded else {
            return;
        };
        let front = self.front.workspace.focused_tab();
        if front.is_none_or(|tab| tab.id() != open.tab || tab.visit().place != open.shown) {
            self.close_expanded(window, cx);
            return;
        }
        // The window can have another width now.
        let across = letters_across(&Theme::of(cx), window);
        if let Some(open) = &mut self.expanded
            && let Some((text, most)) = &mut open.text
            && *most != across
        {
            *most = across;
            let rows = Rc::new(Wrapped::new(text.clone(), across));
            open.lines.update(cx, |lines, cx| lines.set_rows(rows, cx));
        }
    }

    pub(in crate::app) fn expanded_panel(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.expanded.as_ref()?;
        let c = theme.colors;
        let copy = Button::new("copy-expanded", tr!("Copy value"))
            .icon(Icon::Copy)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, _, cx| this.copy_expanded(cx)));
        let close = Button::icon_only("close-expanded", Icon::X, tr!("Close"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.close_expanded(window, cx)));
        let warning = open.large.then(|| {
            tr!(
                "This value is larger than 1 MiB. It is shown without colors and cannot be \
                 folded."
            )
        });
        let (next, previous) = (open.place.clone(), open.place.clone());
        let body = popup::panel(theme)
            .id("expanded")
            .semantics(
                Role::Dialog,
                open.title.clone(),
                States {
                    modal: true,
                    ..States::default()
                },
            )
            .described(if open.approximate {
                format!("{}\n{}", open.kind, approximately_label())
            } else {
                open.kind.clone()
            })
            .track_focus(&open.place)
            .occlude()
            .w(panel_width(theme, window))
            .p(theme.space.s)
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .text_color(c.text)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(move |_: &FocusNext, window, cx| walk(&next, true, window, cx))
            .on_action(move |_: &FocusPrevious, window, cx| walk(&previous, false, window, cx))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close_expanded(window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.space.s)
                    .child(
                        say(&open.title, Type::Button, c.text, theme)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(say(&open.kind, Type::Caption, c.text_secondary, theme))
                    .child(copy)
                    .child(close),
            )
            .children(open.approximate.then(|| approximately(theme)))
            .children(warning.map(|text| say(&text, Type::Small, c.warning, theme)))
            .child(
                div()
                    .w_full()
                    .h(list_height(theme, window))
                    .border(theme.hairline)
                    .border_color(c.border)
                    .child(open.lines.clone()),
            );
        let outside = div()
            .id("outside-expanded")
            .size(OUTSIDE)
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_expanded(window, cx);
            }));
        Some(
            deferred(
                div()
                    .child(anchored().position(Point::default()).child(outside))
                    .child(
                        anchored()
                            .snap_to_window_with_margin(theme.space.s)
                            .position(open.at.origin)
                            .child(body),
                    ),
            )
            .with_priority(popup::CELL)
            .into_any_element(),
        )
    }
}

fn panel_width(theme: &Theme, window: &Window) -> gpui::Pixels {
    let room = f32::from(window.viewport_size().width) - 2.0 * f32::from(theme.space.s);
    px(theme.widths.form.min(room))
}

/// How many characters a line of the panel has room for.
fn letters_across(theme: &Theme, window: &Window) -> usize {
    let inner = f32::from(panel_width(theme, window)) - 2.0 * f32::from(theme.space.s);
    // The number of the line, its indent and the scroll bar stand beside the text.
    let beside = wide(BESIDE, theme) + theme.shell.indent + theme.widths.scroll_bar[0];
    whole((inner - beside) / wide(1, theme))
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a small count of characters, and the cast saturates"
)]
fn whole(number: f32) -> usize {
    number.floor() as usize
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::Wrapped;

    fn parts(text: &str, most: usize) -> Vec<(String, usize)> {
        let wrapped = Wrapped::new(text.into(), most);
        let part = |(range, line): &(std::ops::Range<usize>, usize)| {
            (wrapped.text.get(range.clone()).unwrap().to_owned(), *line)
        };
        wrapped.parts.iter().map(part).collect()
    }

    #[test]
    fn a_text_is_shown_whole_in_short_lines() {
        covers!(UI: "UX-107");
        let owned = |all: &[(&str, usize)]| -> Vec<(String, usize)> {
            all.iter()
                .map(|(text, at)| ((*text).to_owned(), *at))
                .collect()
        };
        assert_eq!(parts("", 4), owned(&[("", 0)]));
        assert_eq!(
            parts("abcdefghi", 4),
            owned(&[("abcd", 0), ("efgh", 0), ("i", 0)])
        );
        assert_eq!(parts("ab cdef", 4), owned(&[("ab ", 0), ("cdef", 0)]));
        assert_eq!(
            parts("éé\n\näöüß!", 4),
            owned(&[("éé", 0), ("", 1), ("äöüß", 2), ("!", 2)])
        );
        for text in ["one two three four", "a  b    c d", "éàü ñ ø"] {
            let joined: String = parts(text, 3).into_iter().map(|(part, _)| part).collect();
            assert_eq!(joined, text);
        }
    }
}
