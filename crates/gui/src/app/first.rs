//! The first start (UX-165): what FireCraft keeps and sends, and the way on to a first project.
//! It stands in Home's place until the user leaves it, by adding a project or by going past it.

use firecraft_engine::StoreState;
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;
use firecraft_ui_core::app::add::methods::Method;
use firecraft_ui_core::app::capability::safer_choice;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::privacy;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, Context, div, px, svg};

use super::AppView;
use super::home::guarded;
use super::parts::{banner, heading, rows_of, say, titled};
use super::settings::privacy::statement;
use crate::components::button::{Button, Height, Kind};
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

impl AppView {
    pub(super) fn first_start(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors;
        let front = &self.front;
        let blocked = front.blocked();
        let text = |text: &str| say(text, Type::Small, c.text, theme);
        let quiet = |text: &str| say(text, Type::Small, c.text_secondary, theme);
        let ways = div()
            .w_full()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(theme.space.s)
            .child(guarded(
                Button::new("first-add", tr!("Add project"))
                    .icon(Icon::Plus)
                    .kind(Kind::Primary)
                    .on_click(self.on(Action::AddConnection, cx)),
                blocked.as_deref(),
            ))
            .child(guarded(
                Button::new("first-emulators", tr!("Try it with the emulators"))
                    .on_click(self.on(Action::AddWith(Method::Emulator), cx)),
                blocked.as_deref(),
            ))
            .child(
                Button::new("first-skip", tr!("Skip"))
                    .kind(Kind::Quiet)
                    .on_click(self.on(Action::LeaveFirstStart, cx)),
            );
        let open = self.whole_statement;
        let whole = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.m)
            .child(
                Button::new("whole-statement", tr!("Read the whole privacy statement"))
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .icon(if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    })
                    .expanded(open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.whole_statement = !this.whole_statement;
                        cx.notify();
                    })),
            )
            .when(open, |el| el.child(statement(self.class, theme)));
        let sent = privacy::short_statement()
            .into_iter()
            .chain([privacy::release_check_sentence()])
            .map(|sentence| text(&sentence).into_any_element())
            .chain([whole.into_any_element()]);
        let found = self.suggested(&front.suggestions, blocked.as_deref(), theme, cx);
        let emulators = (!front.connections.found().is_empty())
            .then(|| self.found_emulators(blocked.as_deref(), theme, cx));
        let web = front.platform == PlatformKind::Web;
        let notices = self.web_notices(theme);
        let told = *front.store_state() == StoreState::Absent && !notices.is_empty();
        let column = div()
            .w_full()
            .max_w(px(theme.widths.form))
            .flex()
            .flex_col()
            .items_center()
            .gap(theme.space.l)
            .py(theme.space.xl)
            .children(notices)
            .children(
                blocked
                    .as_deref()
                    .filter(|_| !told)
                    .map(|why| banner("blocked", Status::Info, why, Vec::new(), theme)),
            )
            .child(
                div()
                    .w_full()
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
                    .child(
                        heading(&tr!("Welcome to FireCraft"), Type::Display, theme).text_center(),
                    )
                    .child(
                        quiet(&tr!(
                            "Browse and edit the data of your Firebase projects. The emulators run \
                             on this computer with data of their own, so they are the risk-free \
                             way to try it."
                        ))
                        .text_center(),
                    ),
            )
            .children(self.outcomes(theme, cx))
            .child(ways)
            .children(found)
            // Those that run are listed; otherwise it says how to get them.
            .children(emulators.is_none().then(|| {
                quiet(&tr!(
                    "To try the emulators, install the Firebase CLI and start them in your \
                     Firebase project's folder with firebase emulators:start."
                ))
                .text_center()
            }))
            .children(emulators.into_iter().flatten())
            .when(web, |el| el.child(quiet(&safer_choice())))
            .child(titled(
                &tr!("What FireCraft keeps and sends"),
                rows_of(sent, theme),
                theme,
            ));
        div()
            .id("first-start")
            .w_full()
            .flex()
            .justify_center()
            .child(column)
            .into_any_element()
    }
}
