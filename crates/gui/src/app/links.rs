//! The question before a web address of the user's data is opened (SEC-032): the whole address,
//! which is the one that is opened, and where it leads.

use firecraft_i18n::tr;
use gpui::prelude::*;
use gpui::{Context, Div, Window};

use super::AppView;
use super::parts::{say, whole};
use crate::components::button::{Button, Kind};
use crate::components::tag::Tone;
use crate::components::toast::Toast;
use crate::text::Type;
use crate::theme::Theme;

impl AppView {
    /// Says that an address was not opened, and why.
    pub(super) fn say_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(report) = self.front.links.problem.take() else {
            return;
        };
        let said = [report.message, report.next_step].join(" ");
        let toast = Toast::new(Tone::Danger, said.trim().to_owned());
        let toasts = &self.held.toasts;
        toasts.update(cx, |toasts, cx| toasts.show(toast, window, cx));
    }

    pub(super) fn link_body(&self, body: Div, theme: &Theme) -> (Div, Button) {
        let c = theme.colors;
        let Some(asked) = self.front.links.asked() else {
            return (body, Button::new("confirm", String::new()));
        };
        // Where it leads comes first: an address can be long enough to put it out of sight.
        let leads = tr!("It leads to {host}", host = asked.host.as_str());
        let body = body
            .child(say(&leads, Type::Button, c.text, theme))
            .child(whole(&asked.address, Type::MonoSmall, c.text, theme))
            .children(asked.written.as_deref().map(|written| {
                let said = tr!(
                    "It is written differently where it was found, with letters or signs that a \
                     browser changes: {written}",
                    written = written
                );
                say(&said, Type::Small, c.warning, theme)
            }));
        let open = Button::new("confirm", tr!("Open in the browser")).kind(Kind::Primary);
        (body, open)
    }
}
