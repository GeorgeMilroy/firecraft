//! Settings, Privacy: the whole privacy statement (SEC-093).

use firecraft_i18n::tr;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::privacy::{self, Block, HostRow};
use gpui::prelude::*;
use gpui::{AnyElement, Div, div, px};

use crate::app::parts::{heading, rows_of, say, words};
use crate::text::Type;
use crate::theme::Theme;

/// The statement as it is read: its texts in a column no wider than reads well, and the hosts
/// in a group of rows.
pub(in crate::app) fn statement(class: LayoutClass, theme: &Theme) -> Div {
    let c = theme.colors;
    let mut page = div().w_full().flex().flex_col().gap(theme.space.m);
    let mut hosts: Vec<AnyElement> = Vec::new();
    for block in privacy::statement() {
        if let Block::Host(row) = block {
            hosts.push(host(&row, class, theme));
            continue;
        }
        if !hosts.is_empty() {
            page = page.child(rows_of(std::mem::take(&mut hosts), theme));
        }
        let part = match block {
            Block::Heading(text) => heading(&text, Type::Button, theme).pt(theme.space.s),
            Block::Item(text) => say(&text, Type::Small, c.text, theme)
                .pl(theme.space.m)
                .border_l(theme.ring)
                .border_color(c.border),
            Block::Paragraph(text) => say(&text, Type::Small, c.text, theme),
            Block::Host(_) => continue,
        };
        page = page.child(part);
    }
    page.when(!hosts.is_empty(), |page| page.child(rows_of(hosts, theme)))
}

fn host(row: &HostRow, class: LayoutClass, theme: &Theme) -> AnyElement {
    let c = theme.colors;
    let stacked = class == LayoutClass::Compact;
    let said = tr!(
        "{hosts}. Sent: {sent} When: {when}",
        hosts = row.hosts.as_str(),
        sent = row.sent.as_str(),
        when = row.when.as_str()
    );
    let part = |name: String, text: &str| {
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(words(&name, Type::Caption, c.text_muted, theme))
            .child(words(text, Type::Small, c.text_secondary, theme))
    };
    div()
        .id(crate::app::parts::id_of("host", &said))
        .map(|el| {
            use crate::semantics::{Describe as _, States};
            el.semantics(
                gpui::Role::Label,
                crate::text::spoken(&said),
                States::default(),
            )
        })
        .w_full()
        .flex()
        .map(|el| {
            if stacked {
                el.flex_col().gap(theme.space.xs)
            } else {
                el.items_start().gap(theme.space.l)
            }
        })
        .child(words(&row.hosts, Type::MonoSmall, c.text, theme).map(|el| {
            if stacked {
                el.w_full()
            } else {
                el.flex_none().w(px(theme.widths.label))
            }
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .child(part(tr!("What is sent"), &row.sent))
                .child(part(tr!("When"), &row.when)),
        )
        .into_any_element()
}
