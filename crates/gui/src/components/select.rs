//! The select: a field that shows the chosen option and opens a list of all of them.
//!
//! The list holds the focus while it is open. The arrow keys, Home, End and letters move in it,
//! Enter and Space choose, Escape closes it and leaves the choice as it was.

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    Pixels, Point, Role, ScrollHandle, SharedString, Subscription, Task, Window, anchored, canvas,
    deferred, div, point, px,
};

use super::field::{frame, message};
use super::form::Label;
use super::menu::TYPING;
use super::popup::{self, Opener, list_height, typeahead};
use super::spinner::spinner;
use super::tooltip::{self, Tip, attach};
use super::{Look, Use, entry_ring, is_plain, is_ringed, ring, step};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert, spoken};
use crate::theme::{OUTSIDE, Theme};

/// One of the options.
#[derive(Clone, Debug)]
pub struct Choice {
    label: SharedString,
    detail: Option<SharedString>,
    usable: Use,
}

impl Choice {
    #[must_use]
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            detail: None,
            usable: Use::default(),
        }
    }

    /// A second line that says more.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Cannot be chosen; `reason` is shown as its second line.
    #[must_use]
    pub fn disabled(mut self, reason: impl Into<SharedString>) -> Self {
        self.usable = Use::Disabled(reason.into());
        self
    }
}

/// The option at this place was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chosen(pub usize);

struct Open {
    focus: FocusHandle,
    opener: Opener,
    current: usize,
    scroll: ScrollHandle,
    typed: String,
    forget: Option<Task<()>>,
    _blur: Subscription,
}

/// See the module documentation.
pub struct Select {
    focus: FocusHandle,
    label: SharedString,
    label_at: Label,
    placeholder: SharedString,
    hint: SharedString,
    error: Option<SharedString>,
    usable: Use,
    look: Look,
    compact: bool,
    /// The options are data or symbols: drawn in the monospaced family.
    mono: bool,
    options: Vec<Choice>,
    chosen: Option<usize>,
    open: Option<Open>,
    bounds: Bounds<Pixels>,
}

impl EventEmitter<Chosen> for Select {}

impl Select {
    /// `label` is drawn above it and is its name.
    pub fn new(
        label: impl Into<SharedString>,
        options: Vec<Choice>,
        chosen: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            label: label.into(),
            label_at: Label::default(),
            placeholder: SharedString::default(),
            hint: SharedString::default(),
            error: None,
            usable: Use::default(),
            look: Look::default(),
            compact: false,
            mono: false,
            options,
            chosen,
            open: None,
            bounds: Bounds::default(),
        }
    }

    /// Does not draw the label. It stays the name.
    #[must_use]
    pub fn label_hidden(mut self) -> Self {
        self.label_at = Label::Hidden;
        self
    }

    /// As low as a compact button, for a row of many controls.
    #[must_use]
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Draws the options in the monospaced family.
    #[must_use]
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Draws the label beside it, as a row of a form.
    #[must_use]
    pub fn beside(mut self) -> Self {
        self.label_at = Label::Beside;
        self
    }

    /// Shown while nothing is chosen.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    #[must_use]
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = hint.into();
        self
    }

    /// Draws a state for the gallery.
    #[must_use]
    pub fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }

    /// Lets go of what was chosen, for a list from which something is done.
    pub fn choose_none(&mut self, cx: &mut Context<Self>) {
        self.chosen = None;
        cx.notify();
    }

    #[must_use]
    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    /// Replaces the options. An open list closes, because it shows the old ones. Emits nothing.
    pub fn set(
        &mut self,
        options: Vec<Choice>,
        chosen: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close(window, cx);
        self.options = options;
        self.chosen = chosen;
        cx.notify();
    }

    /// Names it anew, where what it is of was renamed.
    pub fn set_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.label = label.into();
        cx.notify();
    }

    pub fn set_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    /// An open list closes when nothing can be chosen any more.
    pub fn set_usable(&mut self, usable: Use, window: &mut Window, cx: &mut Context<Self>) {
        self.usable = usable;
        if !self.usable.is_ready() {
            self.close(window, cx);
        }
        cx.notify();
    }

    /// Opens the list and moves the focus into it.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() || self.options.is_empty() || !self.usable.is_ready() {
            return;
        }
        window.focus(&self.focus, cx);
        let opener = Opener::remember(window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        popup::opens(&focus, cx);
        let current = self.chosen.unwrap_or(0);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(current);
        let blur = cx.on_blur(&focus, window, |this, _, cx| {
            this.open = None;
            cx.notify();
        });
        self.open = Some(Open {
            focus,
            opener,
            current,
            scroll,
            typed: String::new(),
            forget: None,
            _blur: blur,
        });
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut open) = self.open.take() {
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ready = |option: &Choice| option.usable.is_ready();
        if !self.usable.is_ready() || !self.options.get(at).is_some_and(ready) {
            return;
        }
        self.close(window, cx);
        if self.chosen != Some(at) {
            self.chosen = Some(at);
            cx.emit(Chosen(at));
        }
        cx.notify();
    }

    fn closed_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.usable.is_ready() {
            return;
        }
        let opens = matches!(
            event.keystroke.key.as_str(),
            "down" | "up" | "enter" | "space"
        );
        // A letter opens the list at what it begins, so that nothing is chosen unseen.
        let typed = event
            .keystroke
            .key_char
            .clone()
            .filter(|typed| is_plain(event) && !typed.trim().is_empty());
        if opens || typed.is_some() {
            cx.stop_propagation();
            // The press that chose an option does not open the list again.
            if event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                return;
            }
            self.open(window, cx);
            if let Some(typed) = typed.filter(|_| !opens) {
                self.type_in(&typed, cx);
            }
        }
    }

    fn type_in(&mut self, typed: &str, cx: &mut Context<Self>) {
        let names = self.options.iter().map(|option| option.label.as_ref());
        let Some(open) = &mut self.open else { return };
        open.typed.push_str(typed);
        if let Some(found) = typeahead(names, &open.typed, Some(open.current)) {
            open.current = found;
            open.scroll.scroll_to_item(found);
        }
        open.forget = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING).await;
            // The select may be gone in the meantime.
            let _ = this.update(cx, |this, _| {
                if let Some(open) = &mut this.open {
                    open.typed.clear();
                }
            });
        }));
        cx.notify();
    }

    fn open_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let count = self.options.len();
        let Some(open) = &mut self.open else { return };
        let key = event.keystroke.key.as_str();
        // A key that is held was pressed for something else, such as opening the list.
        if event.is_held && (key == "enter" || (key == "space" && open.typed.is_empty())) {
            return;
        }
        let last = count.saturating_sub(1);
        let to = match key {
            "escape" => return self.close(window, cx),
            "enter" => {
                let at = open.current;
                return self.choose(at, window, cx);
            }
            "space" if open.typed.is_empty() => {
                let at = open.current;
                return self.choose(at, window, cx);
            }
            // A list does not go round, so that its ends can be felt.
            "up" if open.current == 0 => return,
            "down" if open.current >= last => return,
            "up" | "down" | "home" | "end" => step(key, open.current, count, Some(false)),
            "pageup" => Some(open.current.saturating_sub(PAGE)),
            "pagedown" => Some(open.current.saturating_add(PAGE).min(last)),
            _ => {
                if let Some(typed) = event.keystroke.key_char.clone().filter(|_| is_plain(event)) {
                    self.type_in(&typed, cx);
                }
                return;
            }
        };
        if let Some(to) = to {
            open.current = to;
            open.scroll.scroll_to_item(to);
            cx.notify();
        }
    }

    fn list(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let c = theme.colors;
        let open = self.open.as_ref()?;
        let count = self.options.len();
        let rows = self.options.iter().enumerate().map(|(at, option)| {
            let current = open.current == at;
            let chosen = self.chosen == Some(at);
            let ready = option.usable.is_ready();
            let second = option.usable.reason().or_else(|| option.detail.clone());
            div()
                .id(("option", at))
                .semantics(
                    Role::ListBoxOption,
                    spoken(&option.label),
                    option.usable.states(),
                )
                .aria_selected(chosen)
                .aria_position_in_set(at.saturating_add(1))
                .aria_size_of_set(count)
                .when_some(second.clone(), |el, text| el.described(text))
                .when(current, |el| el.aria_active_descendant())
                .flex_none()
                .flex()
                .items_center()
                .gap(theme.space.s)
                .min_h(theme.row)
                .px(theme.space.s)
                .py(theme.space.xs)
                .rounded(theme.radius_row)
                .typeset(
                    if self.mono {
                        Type::MonoSmall
                    } else {
                        Type::Small
                    },
                    theme,
                )
                .text_color(if ready { c.text } else { c.text_muted })
                .relative()
                .when(current, |el| {
                    el.bg(c.hover)
                        .children(entry_ring(theme, theme.radius_row, window))
                })
                .when(ready, |el| el.cursor_pointer())
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(open) = &mut this.open
                        && open.current != at
                    {
                        open.current = at;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.choose(at, window, cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(inert(&option.label)))
                        .children(second.map(|text| {
                            div()
                                .typeset(Type::Caption, theme)
                                .text_color(c.text_muted)
                                .child(inert(&text))
                        })),
                )
                .child(div().flex_none().size(theme.icon_s).when(chosen, |el| {
                    el.child(Icon::Check.draw(theme.icon_s, c.accent))
                }))
        });
        // A sentence under an option needs more room than a narrow control has.
        let explains = self
            .options
            .iter()
            .any(|option| option.usable.reason().is_some() || option.detail.is_some());
        let width = if explains {
            self.bounds.size.width.max(px(theme.widths.menu))
        } else {
            self.bounds.size.width
        };
        let panel = popup::panel(theme)
            .id("list")
            .semantics(Role::ListBox, spoken(&self.label), States::default())
            .track_focus(&open.focus)
            .on_key_down(cx.listener(Self::open_key))
            .on_action(cx.listener(|this, _: &crate::keys::FocusNext, window, cx| {
                this.close(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &crate::keys::FocusPrevious, window, cx| {
                    this.close(window, cx);
                }),
            )
            .occlude()
            .w(width)
            .child(
                div()
                    .id("options")
                    .flex()
                    .flex_col()
                    .p(theme.space.xs)
                    .max_h(list_height(theme, window))
                    .overflow_y_scroll()
                    .track_scroll(&open.scroll)
                    .children(rows),
            );
        Some(
            deferred(
                div()
                    .child(
                        anchored().position(Point::default()).child(
                            div()
                                .id("outside")
                                .size(OUTSIDE)
                                .occlude()
                                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close(window, cx);
                                })),
                        ),
                    )
                    .child(
                        anchored()
                            .attach(self.bounds, Anchor::BottomLeft)
                            .offset(point(px(0.0), theme.space.xs))
                            .snap_to_window_with_margin(theme.space.s)
                            .child(panel),
                    ),
            )
            .with_priority(popup::MENU)
            .into_any_element(),
        )
    }
}

/// How far Page Up and Page Down go.
const PAGE: usize = 8;

impl Focusable for Select {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Select {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let is_open = self.open.is_some();
        let focused = is_open || self.focus.is_focused(window);
        let ringed = is_ringed(&self.focus, self.look, window);
        let invalid = self.error.is_some();
        let disabled = matches!(self.usable, Use::Disabled(_));
        let below = self
            .error
            .clone()
            .or_else(|| (!self.hint.is_empty()).then(|| self.hint.clone()));
        let description = self.usable.reason().or_else(|| below.clone());
        let chosen = self.chosen.and_then(|at| self.options.get(at));
        let shown = chosen.map_or(&self.placeholder, |option| &option.label);
        let ink = if disabled || chosen.is_none() {
            c.text_muted
        } else {
            c.text
        };
        let measured = cx.entity();
        let step = if self.mono {
            Type::MonoSmall
        } else {
            Type::Small
        };
        let control = frame(div(), &self.usable, invalid, focused, self.look, &theme)
            .when(self.compact, |el| el.h(theme.control_compact))
            .id("select")
            .semantics(
                Role::ComboBox,
                spoken(&self.label),
                States {
                    invalid,
                    popup: Some(gpui::accesskit::HasPopup::Listbox),
                    ..self.usable.states()
                },
            )
            .aria_expanded(is_open)
            .when_some(chosen, |el, option| el.valued(option.label.clone()))
            .when(!self.placeholder.is_empty(), |el| {
                el.with_placeholder(self.placeholder.clone())
            })
            .when_some(description, |el, text| el.described(text))
            .track_focus(&self.focus)
            .gap(theme.space.s)
            .px(if self.compact {
                theme.space.s
            } else {
                theme.space.m
            })
            .typeset(step, &theme)
            .text_color(ink)
            .when(self.look == Look::Pressed, |el| el.bg(c.pressed))
            .when(self.usable.is_ready(), |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                        // Enter and Space open it as keys, before they count as a click.
                        if !event.is_keyboard() {
                            this.open(window, cx);
                        }
                    }))
                    .on_key_down(cx.listener(Self::closed_key))
            })
            .child(div().flex_1().min_w_0().truncate().child(inert(shown)))
            .child(if self.usable == Use::Busy {
                spinner("busy", theme.icon_s, c.text_muted.into(), &theme)
            } else {
                Icon::ChevronDown.draw(
                    theme.icon_s,
                    if disabled {
                        c.text_muted
                    } else {
                        c.text_secondary
                    },
                )
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), _, cx| {
                        let moved = measured.update(cx, |select, _| {
                            let before = std::mem::replace(&mut select.bounds, bounds);
                            select.open.is_some() && before != bounds
                        });
                        if moved {
                            popup::follows(measured.downgrade(), cx);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .when(ringed, |el| el.child(ring(&theme, theme.radius_control)));
        let tip = self.usable.reason().map(Tip::new);
        let tipped =
            ringed && self.look == Look::Live && tip.is_some() && tooltip::on_focus(window, cx);
        let control = attach(control, tip, tipped, &theme);
        let list = self.list(&theme, window, cx);
        self.label_at.within(&theme, window).place(
            div().id(("select", cx.entity_id())),
            &self.label,
            div()
                .child(control)
                .children(list)
                .children(below.map(|text| message(&text, invalid, &theme))),
            &theme,
        )
    }
}
