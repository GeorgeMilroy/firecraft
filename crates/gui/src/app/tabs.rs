//! The dialogs about one tab: its title (UX-307), how much it reads at once (FS-009), and
//! the connection it is to show its place with (UX-309).

use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::tabs::{Choice, TabQuestion};
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::status::Environment;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, FocusHandle, Window, div};

use super::AppView;
use super::parts::{caption, environment_tag, id_of, words};
use super::rows::{self, Rows};
use crate::components::button::Button;
use crate::components::tag::Tone;
use crate::text::Type;
use crate::theme::Theme;

/// The part of the list that `choice` is in: 0 for the connections of the same project, 1 for the
/// other local ones, 2 for the rest.
fn part_of(choice: &Choice<'_>) -> usize {
    if choice.same_project {
        0
    } else if connections::environment(choice.view) == Environment::Local {
        1
    } else {
        2
    }
}

impl AppView {
    /// The title of the dialog, what is said under it, and the tone.
    pub(super) fn tab_words(&self, question: TabQuestion) -> (String, String, Tone) {
        let title = |tab| self.front.tab_title(tab);
        match question {
            TabQuestion::Title(tab) => (
                tr!("Rename the tab {title}", title = title(tab)),
                String::new(),
                Tone::Neutral,
            ),
            TabQuestion::PageSize(tab) => (
                tr!("Page size of {title}", title = title(tab)),
                tr!(
                    "How many documents this tab reads at once, from the next page on. Each one \
                     is billed as a read."
                ),
                Tone::Neutral,
            ),
            TabQuestion::Connection(tab) => (
                tr!("Change the connection of {title}", title = title(tab)),
                tr!(
                    "The tab keeps its path, its query and its view. What it has read goes, and \
                     so does its local filter. Nothing is read before you load it."
                ),
                Tone::Neutral,
            ),
        }
    }

    /// The connections that `tab` can change to. Choosing one is the answer.
    pub(super) fn connections_layer(
        &self,
        tab: TabId,
        cancel: &FocusHandle,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Div, Vec<AnyElement>) {
        let c = theme.colors;
        let titles = [
            tr!("Of the same project"),
            tr!("On this computer"),
            tr!("Other connections"),
        ];
        let list = Rows::default();
        let mut body = div().w_full().flex().flex_col().gap(theme.space.xxs);
        let mut last = None;
        for choice in self.front.connections_for(tab) {
            let part = part_of(&choice);
            if last.replace(part) != Some(part) {
                body = body.children(titles.get(part).map(|title| {
                    caption(title, theme)
                        .px(theme.space.s)
                        .pt(theme.space.s)
                        .pb(theme.space.xs)
                }));
            }
            let view = choice.view;
            let environment = connections::environment(view);
            let name = tr!(
                "{name}, {project}",
                name = connections::short_name(view),
                project = view.project_id.as_str()
            );
            let id = view.id.clone();
            body = body.child(
                rows::row(
                    id_of("change-to", &view.id),
                    &name,
                    &list,
                    theme,
                    window,
                    cx,
                )
                .gap(theme.space.m)
                .px(theme.space.s)
                .py(theme.space.s)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(words(&view.name, Type::Button, c.text, theme).truncate())
                        .child(
                            words(&view.project_id, Type::MonoSmall, c.text_secondary, theme)
                                .truncate(),
                        ),
                )
                .child(div().flex_none().child(environment_tag(environment)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.front.leave_tab_question();
                    this.perform(Action::SetConnection(tab, id.clone()), window, cx);
                })),
            );
        }
        let actions = vec![
            Button::new("cancel", tr!("Cancel"))
                .focus(cancel.clone())
                .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)))
                .into_any_element(),
        ];
        (body, actions)
    }
}
