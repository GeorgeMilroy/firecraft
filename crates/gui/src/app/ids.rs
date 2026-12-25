//! The dialog that generates an ID or a number (UX-317): to the clipboard, or into the text field
//! that had the focus when it was asked for.

use firecraft_engine::commands::utilities::Kind;
use firecraft_i18n::tr;
use firecraft_ui_core::app::front::ids::name_of;
use firecraft_ui_core::app::layout::LayoutClass;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Focusable as _, Role, Subscription, Window, div};

use super::AppView;
use super::firestore::pressing::is_typing;
use super::offers::{Deed, Offer};
use super::parts::say;
use crate::clipboard;
use crate::components::button::{Button, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::components::dialog::{self, Dialog, Dismissed};
use crate::components::field::{self, Breaks, Insert, TextField};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// The dialog while it is open.
pub(super) struct Open {
    dialog: Entity<Dialog>,
    /// The lowest and the highest integer.
    range: [Entity<TextField>; 2],
    /// A text field had the focus, which gets it back.
    typing: bool,
    _events: Vec<Subscription>,
}

impl AppView {
    /// An entry for each kind that can be generated.
    pub(super) fn id_offers() -> Vec<Offer> {
        let kinds = [
            (tr!("Generate a UUID"), Kind::UuidV4),
            (tr!("Generate a short ID"), Kind::ShortId),
            (tr!("Generate a document ID"), Kind::DocumentId),
            (tr!("Generate an integer in a range"), Kind::Integer),
        ];
        let deeds = kinds.map(|(label, kind)| {
            Deed::does(label, Some(Icon::Plus), move |this, window, cx| {
                this.open_ids(kind, window, cx);
            })
            .into()
        });
        deeds.into()
    }

    fn open_ids(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_covered() {
            return;
        }
        let typing = is_typing(window);
        self.front.generate_id(kind);
        let title = tr!("Generate an ID");
        let text = tr!("It is made on this device, and nothing is sent or kept.");
        let dialog = cx.new(|cx| Dialog::open(title, text, window, cx));
        let dismissed = cx.subscribe_in(&dialog, window, |this, _, _: &Dismissed, window, cx| {
            this.close_ids(window, cx);
        });
        let mut events = vec![dismissed];
        let typed = self.front.ids().map(|ids| ids.range().clone());
        let typed = typed.unwrap_or_default();
        let labels = [tr!("Lowest"), tr!("Highest")];
        let mut at = 0;
        let range = labels.map(|label| {
            let end = at;
            at = 1;
            let text = typed.get(end).cloned().unwrap_or_default();
            let field = cx.new(|cx| {
                TextField::new(label, Breaks::AtEnd, window, cx)
                    .text(text)
                    .mono()
                    .compact()
            });
            events.push(cx.subscribe_in(
                &field,
                window,
                move |this, field, event: &field::Event, _, cx| {
                    match event {
                        field::Event::Changed => {
                            let text = field.read(cx).value().to_owned();
                            this.front.set_id_range(end, text);
                        }
                        field::Event::Submitted => this.front.generate_another_id(),
                        _ => return,
                    }
                    cx.notify();
                },
            ));
            field
        });
        if kind == Kind::Integer
            && let Some(first) = range.first()
        {
            window.focus(&first.focus_handle(cx), cx);
        }
        self.ids = Some(Open {
            dialog,
            range,
            typing,
            _events: events,
        });
        cx.notify();
    }

    /// Closes it. Whether a text field gets the focus back.
    fn close_ids(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.front.close_ids();
        let Some(open) = self.ids.take() else {
            return false;
        };
        open.dialog
            .update(cx, |dialog, cx| dialog.close(window, cx));
        cx.notify();
        open.typing
    }

    pub(super) fn ids_layer(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.ids.as_ref()?;
        let ids = self.front.ids()?;
        let c = theme.colors;
        let items = Kind::ALL.map(|kind| {
            let item = Item::new(format!("{kind:?}"), name_of(kind));
            match ids.why_not(kind) {
                Some(reason) => item.disabled(reason),
                None => item,
            }
        });
        let chosen = Kind::ALL.iter().position(|kind| *kind == ids.kind());
        let kinds = Choice::radios("id-kind", tr!("What to generate"), items.into(), chosen)
            .on_choose(cx.processor(|this: &mut Self, at: usize, _, cx| {
                if let Some(kind) = Kind::ALL.get(at) {
                    this.front.generate_id(*kind);
                }
                cx.notify();
            }));
        let stacked = self.class == LayoutClass::Compact;
        let range = (ids.kind() == Kind::Integer).then(|| {
            div()
                .w_full()
                .flex()
                .gap(theme.space.m)
                .when(stacked, gpui::Styled::flex_col)
                .children(open.range.iter().cloned())
        });
        let (said, look, color) = match (ids.value(), ids.problem()) {
            (Some(value), _) => (value.to_owned(), Type::Mono, c.text),
            (None, Some(problem)) => (problem.to_owned(), Type::Small, c.danger),
            (None, None) => (
                tr!("Choose Generate for a number of this range."),
                Type::Small,
                c.text_secondary,
            ),
        };
        let shown = div()
            .id("generated")
            .semantics(Role::Status, said.clone(), States::default())
            .w_full()
            .p(theme.space.s)
            .rounded(theme.radius_control)
            .bg(c.surface)
            .border(theme.hairline)
            .border_color(c.border)
            .child(say(&said, look, color, theme));
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.m)
            .child(kinds)
            .children(range)
            .child(shown);

        let ready = |button: Button| {
            if ids.value().is_some() {
                button
            } else {
                button.disabled(tr!("Nothing is generated yet."))
            }
        };
        let value = ids.value().unwrap_or_default().to_owned();
        let copied = value.clone();
        let close =
            Button::new("close-ids", tr!("Close")).on_click(cx.listener(|this, _, window, cx| {
                this.close_ids(window, cx);
            }));
        let again = Button::new("generate-again", tr!("Generate"))
            .icon(Icon::RefreshCw)
            .on_click(cx.listener(|this, _, _, cx| {
                this.front.generate_another_id();
                cx.notify();
            }));
        let insert = open.typing.then(|| {
            ready(Button::new("insert-id", tr!("Insert into the text field"))).on_click(
                cx.listener(move |this, _, window, cx| {
                    if this.close_ids(window, cx) {
                        window.dispatch_action(Box::new(Insert(value.clone())), cx);
                    }
                }),
            )
        });
        let copy = ready(Button::new("copy-id", tr!("Copy")).kind(Look::Primary)).on_click(
            cx.listener(move |this, _, window, cx| {
                clipboard::write(copied.clone(), cx).detach();
                this.close_ids(window, cx);
                this.say_briefly(tr!("The ID was copied."), window, cx);
            }),
        );
        let actions = [Some(close), Some(again), insert, Some(copy)];
        let actions = actions.into_iter().flatten();
        let layer = dialog::layer(
            &open.dialog,
            Some(body.into_any_element()),
            actions.map(IntoElement::into_any_element).collect(),
        );
        Some(layer.into_any_element())
    }
}
