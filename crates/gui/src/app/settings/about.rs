//! Settings, About: the version and the build, the licenses, what this platform cannot do, and
//! the diagnostics (UX-166, ARC-082, SEC-041, SEC-073).

use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_ports::{PlatformKind, Support};
use firecraft_ui_core::app::about::{
    APACHE, Libraries, MIT, build_facts, bundled, diagnostics_note, full_texts, libraries_unread,
    library_count, origin_note, own_license, trademark_notice, verbose_note,
};
use firecraft_ui_core::app::diagnostics::{Facts, SystemFamily, bundle};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::view::{self, Load};
use firecraft_ui_core::app::{capability, settings::Section};
use firecraft_ui_core::data_views::list::touch;
use firecraft_ui_core::wire;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Entity, Window, div, px};

use super::{Lines, group};
use crate::app::AppView;
use crate::app::parts::{
    caption, card, facts, failure, id_of, loading, long, rows_of, say, titled,
};
use crate::clipboard;
use crate::components::button::{Button, Height, Kind};
use crate::components::popup::list_height;
use crate::components::scroll::ScrollArea;
use crate::components::table::{Cell, Column, Manner, Rows, Table};
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

/// A long text that is opened to be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Text {
    Mit,
    Apache,
    /// The license of the font or the icons at this place of [`bundled`].
    Bundled(usize),
    Diagnostics,
}

struct Listed(Lines);

impl Rows for Listed {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        touch(1);
        let Some([name, version, license]) = self.0.get(row) else {
            return Cell::default();
        };
        match column {
            "name" => Cell::new(name.clone()).manner(Manner::Strong),
            "version" => Cell::new(version.clone()).manner(Manner::Quiet),
            _ => Cell::new(license.clone()),
        }
    }
}

/// The Rust libraries, of which only the rows in view are drawn.
pub(super) fn libraries(cx: &mut Context<AppView>) -> Entity<Table> {
    let read = Libraries::embedded();
    let rows: Lines = Rc::new(
        read.entries
            .iter()
            .map(|one| {
                [
                    one.name.clone().into(),
                    one.version.clone().into(),
                    one.license.clone().into(),
                ]
            })
            .collect(),
    );
    let widths = Theme::of(cx).widths;
    let (name, version) = (widths.filter, widths.label);
    let columns = vec![
        Column::new("name", tr!("Library"), name).pinned(),
        Column::new("version", tr!("Version"), version),
        Column::new("license", tr!("License"), name).fills(),
    ];
    let description = std::iter::once(library_count(&read))
        .chain(libraries_unread(&read))
        .collect::<Vec<_>>()
        .join(" ");
    cx.new(|cx| {
        Table::new(
            tr!("Rust libraries"),
            [
                tr!("Rust libraries, down").into(),
                tr!("Rust libraries, across").into(),
            ],
            columns,
            Rc::new(Listed(rows)),
            cx,
        )
        .description(description)
    })
}

const fn system() -> SystemFamily {
    if cfg!(target_os = "windows") {
        SystemFamily::Windows
    } else if cfg!(target_os = "macos") {
        SystemFamily::Mac
    } else if cfg!(target_family = "unix") {
        SystemFamily::Nix
    } else {
        SystemFamily::Unknown
    }
}

impl AppView {
    fn toggle_text(&mut self, text: Text, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.settings {
            page.open = (page.open != Some(text)).then_some(text);
        }
        cx.notify();
    }

    /// A button that opens a text under it, and the text while it is open.
    fn opens_text(
        &self,
        text: Text,
        title: &str,
        body: impl FnOnce() -> String,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self
            .settings
            .as_ref()
            .is_some_and(|page| page.open == Some(text));
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.s)
            .child(
                Button::new(id_of("text", title), title.to_owned())
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .icon(if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    })
                    .expanded(open)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_text(text, cx))),
            )
            .when(open, |el| {
                let body = body();
                el.child(
                    card(theme).h(list_height(theme, window)).child(
                        ScrollArea::new(
                            id_of("text-scroll", title),
                            [
                                tr!("{text}, down", text = title).into(),
                                tr!("{text}, across", text = title).into(),
                            ],
                            div().w_full().p(theme.space.m).child(long(
                                title,
                                &body,
                                Type::MonoSmall,
                                theme.colors.text_secondary,
                            )),
                        )
                        .down_only(),
                    ),
                )
            })
    }

    pub(super) fn about(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let front = &self.front;
        let stacked = self.class == LayoutClass::Compact;
        let text = |text: &str| say(text, Type::Small, c.text, theme);
        let build = match front.info() {
            Some(Load::Ready(info)) => {
                let rows: Vec<_> = build_facts(info, front.platform)
                    .into_iter()
                    .map(|(name, value)| (name, value, Type::MonoSmall))
                    .collect();
                facts(&rows, stacked, theme).into_any_element()
            }
            Some(Load::Failed(report)) => {
                let again = Button::new("info-again", tr!("Try again"))
                    .icon(Icon::RefreshCw)
                    .height(Height::Compact)
                    .on_click(self.on(Action::OpenSettings(Some(Section::About)), cx));
                failure("info", report, vec![again.into_any_element()], theme).into_any_element()
            }
            _ => loading("info", &tr!("Reading the version"), theme).into_any_element(),
        };
        let own = rows_of(
            [
                text(&own_license()).into_any_element(),
                self.opens_text(
                    Text::Mit,
                    &tr!("MIT license"),
                    || MIT.to_owned(),
                    theme,
                    window,
                    cx,
                )
                .into_any_element(),
                self.opens_text(
                    Text::Apache,
                    &tr!("Apache License, Version 2.0"),
                    || APACHE.to_owned(),
                    theme,
                    window,
                    cx,
                )
                .into_any_element(),
            ],
            theme,
        );
        let comes_with: Vec<AnyElement> = bundled()
            .into_iter()
            .enumerate()
            .map(|(at, one)| {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.xs)
                    .child(text(&one.name))
                    .child(self.opens_text(
                        Text::Bundled(at),
                        &one.title,
                        || one.license.to_owned(),
                        theme,
                        window,
                        cx,
                    ))
                    .into_any_element()
            })
            .collect();
        let libraries = self.settings.as_ref().map(|page| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .child(caption(&tr!("Rust libraries"), theme))
                .child(
                    card(theme)
                        .h(list_height(theme, window))
                        .overflow_hidden()
                        .child(page.libraries.clone()),
                )
                .child(say(
                    &full_texts(front.platform),
                    Type::Caption,
                    c.text_secondary,
                    theme,
                ))
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.l)
            .child(build)
            .child(titled(&tr!("License"), own, theme))
            .child(titled(
                &tr!("Fonts and icons"),
                rows_of(comes_with, theme),
                theme,
            ))
            .children(libraries)
            .child(titled(
                &tr!("Trademarks"),
                rows_of([text(&trademark_notice()).into_any_element()], theme),
                theme,
            ))
            .child(self.missing_here(theme))
            .when(front.platform == PlatformKind::Web, |el| {
                el.child(self.served_from(theme))
            })
            .child(self.diagnostics(theme, window, cx))
    }

    /// What this platform cannot do, and why (PRD-003).
    fn missing_here(&self, theme: &Theme) -> Div {
        let c = theme.colors;
        let absent = self
            .front
            .capabilities
            .entries()
            .iter()
            .filter_map(|entry| {
                let Support::Unsupported(code) = entry.support else {
                    return None;
                };
                let name = entry.operation.map_or_else(
                    || capability::capability_name(entry.port),
                    |operation| capability::operation_name(entry.port, operation),
                );
                let said = tr!(
                    "{name}: {reason}.",
                    name = name,
                    reason = capability::reason_text(code)
                );
                Some(say(&said, Type::Small, c.text, theme).into_any_element())
            });
        let mut rows: Vec<AnyElement> = absent.collect();
        if rows.is_empty() {
            let all = tr!("Everything FireCraft does so far works on this platform.");
            rows.push(say(&all, Type::Small, c.text, theme).into_any_element());
        }
        titled(&tr!("What is missing here"), rows_of(rows, theme), theme)
    }

    /// Where the page came from, labelled as what an altered copy could falsify (SEC-073).
    fn served_from(&self, theme: &Theme) -> Div {
        let unknown = || tr!("not reported by this page");
        let origin = self.front.origin.clone().unwrap_or_else(unknown);
        let hash = self
            .front
            .info()
            .and_then(Load::ready)
            .map_or_else(unknown, |info| info.commit.to_owned());
        let rows = [
            (tr!("Served from"), origin, Type::MonoSmall),
            (tr!("Build hash"), hash, Type::MonoSmall),
        ];
        let stacked = self.class == LayoutClass::Compact;
        group(
            &tr!("Where this page came from"),
            facts(&rows, stacked, theme),
            Some(&origin_note()),
            theme,
        )
    }

    fn bundle(&self) -> String {
        let info = self.front.info().and_then(Load::ready);
        bundle(&Facts {
            version: info.map(|info| info.version),
            commit: info.map(|info| info.commit),
            platform: self.front.platform,
            system: system(),
            renderer: Some(self.renderer.as_deref().unwrap_or(wire!("gpui"))),
            capabilities: &self.front.capabilities,
            verbose: self.front.is_verbose(),
            errors: &view::recent_errors(),
        })
    }

    fn copy_diagnostics(&self, cx: &mut Context<Self>) {
        let writing = clipboard::write(self.bundle(), cx);
        cx.spawn(async move |this, cx| {
            let written = writing.await.is_ok();
            let _ = this.update(cx, |this, cx| {
                if let Some(page) = &mut this.settings {
                    page.copied = Some(written);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn diagnostics(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let note = |text: &str| say(text, Type::Small, c.text_secondary, theme);
        let copied = self.settings.as_ref().and_then(|page| page.copied);
        let verbose = Toggle::switch(
            "verbose",
            tr!("Keep a verbose log for this session"),
            self.front.is_verbose(),
        )
        .on_change(cx.processor(|this: &mut Self, _: bool, window, cx| {
            this.perform(Action::ToggleVerboseLogging, window, cx);
        }));
        let copy = Button::new("copy-diagnostics", tr!("Copy diagnostics"))
            .icon(Icon::Copy)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, _, cx| this.copy_diagnostics(cx)));
        let said = copied.map(|copied| {
            if copied {
                tr!("Copied.")
            } else {
                tr!("The browser did not let the page copy it. Show the diagnostics to read them.")
            }
        });
        let rows = [
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.xs)
                .child(verbose)
                .child(note(&verbose_note()))
                .into_any_element(),
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.s)
                .child(note(&diagnostics_note()))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(theme.space.m)
                        .child(copy)
                        .children(said.map(|said| note(&said))),
                )
                .child(self.opens_text(
                    Text::Diagnostics,
                    &tr!("Show the diagnostics"),
                    || self.bundle(),
                    theme,
                    window,
                    cx,
                ))
                .into_any_element(),
        ];
        titled(&tr!("Diagnostics"), rows_of(rows, theme), theme).max_w(px(theme.widths.list))
    }
}
