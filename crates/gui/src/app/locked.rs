//! The unlock screen (SEC-129): all that a tab shows while a passphrase protects what is saved in
//! the browser and the tab was not given it.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::shell::Region;
use firecraft_ui_core::app::vault;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Role, Subscription, Window, div, px, svg};

use super::AppView;
use super::home::guarded;
use super::parts::{card, failure, heading, line, loading, region, say};
use super::settings::dialogs::{in_use, secret_field};
use crate::components::Use;
use crate::components::button::{Button, Height, Kind};
use crate::components::field::{Event, TextField};
use crate::components::scroll::ScrollArea;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

/// What the screen keeps while it is shown.
pub(super) struct Lock {
    passphrase: Entity<TextField>,
    /// How many attempts had failed when the field was last emptied.
    failures: u64,
    _events: [Subscription; 2],
}

impl AppView {
    /// Opens and closes the screen as the saved data asks, and empties its field after an attempt
    /// that failed.
    pub(super) fn sync_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.front.is_locked() {
            self.lock = None;
            return;
        }
        if self.lock.is_none() {
            let passphrase = secret_field(tr!("Passphrase"), window, cx);
            let events = [
                cx.observe(&passphrase, |_, _, cx| cx.notify()),
                cx.subscribe_in(&passphrase, window, |this, _, event: &Event, window, cx| {
                    if *event == Event::Submitted {
                        this.unlock(window, cx);
                    }
                }),
            ];
            passphrase.update(cx, |field, cx| field.focus(window, cx));
            // Nothing of the application stays open over it.
            self.menu = None;
            self.switcher = None;
            self.palette = None;
            self.picker = None;
            self.front.close_going();
            self.going = None;
            self.chooser = None;
            self.copying = None;
            self.previewing = None;
            self.saved_views = None;
            self.expanded = None;
            self.front.close_ids();
            self.ids = None;
            self.front.firestore.close_peek();
            self.sync_peek(window, cx);
            self.finding = None;
            self.lock = Some(Lock {
                passphrase,
                failures: self.front.vault.failures,
                _events: events,
            });
        }
        let (failures, working) = (self.front.vault.failures, self.front.vault.is_working());
        let Some(lock) = &mut self.lock else {
            return;
        };
        let failed = std::mem::replace(&mut lock.failures, failures) != failures;
        lock.passphrase.update(cx, |field, cx| {
            field.set_usable(in_use(working), cx);
            if failed {
                let _ = field.take_secret(cx);
                field.focus(window, cx);
            }
        });
    }

    /// Takes the passphrase out of its field and gives it to the engine.
    fn unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lock) = &self.lock else {
            return;
        };
        if self.front.vault.is_working() || lock.passphrase.read(cx).is_blank() {
            return;
        }
        let passphrase = lock
            .passphrase
            .update(cx, |field, cx| field.take_secret(cx));
        self.front.unlock(&passphrase);
        self.settle(window, cx);
    }

    pub(super) fn unlock_screen(
        &self,
        lock: &Lock,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let flow = &self.front.vault;
        let working = flow.is_working();
        let blank = lock.passphrase.read(cx).is_blank();
        let unlock = Button::new("unlock", tr!("Unlock"))
            .kind(Kind::Primary)
            .on_click(cx.listener(|this, _, window, cx| this.unlock(window, cx)));
        let unlock = if working {
            unlock.usable(Use::Busy)
        } else {
            guarded(
                unlock,
                blank.then(|| tr!("Type your passphrase first.")).as_deref(),
            )
        };
        let wait = working.then(|| tr!("Wait until the passphrase was tried."));
        let without = Button::new("without", tr!("Continue without saved data"))
            .height(Height::Compact)
            .on_click(self.on(Action::GoOnWithoutSavedData, cx));
        let erase = Button::new("erase", tr!("Erase all data"))
            .kind(Kind::Secondary)
            .icon(Icon::Trash)
            .height(Height::Compact)
            .on_click(self.on(Action::EraseAllData, cx));
        let part = || {
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.m)
                .p(theme.space.l)
        };
        let small = |text: &str, color| say(text, Type::Small, color, theme);
        let problem = flow
            .problem
            .as_ref()
            .map(|problem| failure("problem", problem, Vec::new(), theme));
        // An erasure that failed is said here too, since nothing else is drawn.
        let ended = self.app_outcomes(theme, cx);
        let form = part()
            .child(lock.passphrase.clone())
            .children(problem)
            .when(working, |el| {
                let text = tr!("Working out the key. This takes a few seconds.");
                el.child(loading("deriving", &text, theme))
            })
            .child(unlock);
        let forgotten = part()
            .child(heading(
                &tr!("If you forgot the passphrase"),
                Type::Button,
                theme,
            ))
            .child(small(&vault::forgotten(), c.text_secondary))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(theme.space.s)
                    .child(guarded(without, wait.as_deref()))
                    .child(guarded(erase, wait.as_deref())),
            );
        let column = div()
            .w_full()
            .max_w(px(theme.widths.start))
            .flex()
            .flex_col()
            .items_center()
            .gap(theme.space.m)
            .child(
                svg()
                    .data(super::bar::MARK)
                    .size(px(theme.widths.start_mark))
                    .text_color(c.text),
            )
            .child(heading(&tr!("Unlock FireCraft"), Type::Display, theme).text_center())
            .child(
                small(&vault::locked(), c.text_secondary)
                    .text_center()
                    .pb(theme.space.m),
            )
            .children(ended)
            .child(card(theme).child(form).child(line(theme)).child(forgotten));
        region("unlock", Region::Workspace, Role::Main)
            .size_full()
            .flex()
            .flex_col()
            .child(
                ScrollArea::new(
                    "unlock-scroll",
                    [
                        tr!("Unlock screen").into(),
                        tr!("Unlock screen, across").into(),
                    ],
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .px(theme.space.m)
                        .py(theme.space.xxxl)
                        .child(column),
                )
                .down_only(),
            )
            .into_any_element()
    }
}
