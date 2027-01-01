//! Settings (UX-164): one searchable screen. Its sections are beside each other's names, and a
//! search shows what it finds of all of them, one below the other.

mod about;
mod data;
pub(super) mod dialogs;
mod keys;
pub(super) mod privacy;

use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::home::Outcome;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::settings::{
    Section, Setting, motion_unread, on_off, percent, time_zone_now, visible,
};
use firecraft_ui_core::app::shell::Destination;
use firecraft_ui_core::app::{preferences::Preferences, stored};
use firecraft_ui_core::appearance::Appearance;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, Entity, Role, ScrollHandle, Stateful, Subscription, Window, div, px,
};

use super::AppView;
use super::firestore::previewing::Of;
use super::home::guarded;
use super::parts::{banner, empty, failure, heading, id_of, rows_of, say, titled, words};
use crate::components::Use;
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item};
use crate::components::field::{self, Breaks, TextField};
use crate::components::table::Table;
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

/// What the screen keeps itself while it is open.
pub(super) struct Page {
    pub(super) section: Section,
    /// Another one for each section, which so begins at its top.
    pub(super) scroll: ScrollHandle,
    pub(super) search: Entity<TextField>,
    /// The field of each setting that is a number, and the number it was given last.
    numbers: Vec<(Setting, Entity<TextField>, u32)>,
    /// The same of each setting that is a text.
    texts: Vec<(Setting, Entity<TextField>, String)>,
    libraries: Entity<Table>,
    /// Which license or statement is open to be read.
    open: Option<about::Text>,
    /// Whether the diagnostics were copied; none before that is tried.
    copied: Option<bool>,
    _events: Vec<Subscription>,
}

impl Page {
    fn turn_to(&mut self, section: Section) {
        if section != self.section {
            self.section = section;
            self.scroll = ScrollHandle::new();
        }
    }
}

impl AppView {
    /// Opens and closes what the screen keeps, and gives each field the number that is kept now.
    pub(super) fn sync_settings_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.front.destination != Destination::Settings {
            self.settings = None;
            return;
        }
        let asked = self.front.section.take();
        let sought = self.front.setting.take();
        if self.settings.is_none() {
            self.settings = Some(self.settings_page(window, cx));
        }
        let Some(page) = &mut self.settings else {
            return;
        };
        if let Some(section) = asked {
            page.turn_to(section);
            let text = sought.map(Setting::label).unwrap_or_default();
            page.search.update(cx, |search, cx| search.set(text, cx));
        }
        let preferences = self.front.preferences();
        for (setting, field, given) in &mut page.numbers {
            let usable = stored::why_fixed(*setting, self.front.store_state())
                .map_or(Use::Ready, |why| Use::Disabled(why.into()));
            field.update(cx, |field, cx| field.set_usable(usable, cx));
            let number = setting.number(preferences).unwrap_or_default();
            if number != *given {
                *given = number;
                field.update(cx, |field, cx| {
                    field.set(number.to_string(), cx);
                    field.set_error(None, cx);
                });
            }
        }
        for (setting, field, given) in &mut page.texts {
            let text = setting.text(preferences).unwrap_or_default();
            if text != *given {
                given.clone_from(&text);
                field.update(cx, |field, cx| {
                    field.set(text, cx);
                    field.set_error(None, cx);
                });
            }
        }
    }

    fn settings_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Page {
        let search = cx.new(|cx| {
            TextField::new(tr!("Search settings"), Breaks::AtEnd, window, cx)
                .label_hidden()
                .placeholder(tr!("Search settings"))
                .search()
        });
        let mut events = vec![cx.observe(&search, |_, _, cx| cx.notify())];
        let preferences = self.front.preferences().clone();
        let numbers = Setting::ALL
            .into_iter()
            .filter_map(|setting| {
                let number = setting.number(&preferences)?;
                let field = cx.new(|cx| {
                    TextField::new(setting.label(), Breaks::AtEnd, window, cx)
                        .label_hidden()
                        .mono()
                        .text(number.to_string())
                });
                events.push(cx.subscribe_in(
                    &field,
                    window,
                    move |this, _, event: &field::Event, window, cx| {
                        if matches!(event, field::Event::Submitted | field::Event::Blurred) {
                            this.take_number(setting, window, cx);
                        }
                    },
                ));
                Some((setting, field, number))
            })
            .collect();
        let texts = Setting::ALL
            .into_iter()
            .filter_map(|setting| {
                let text = setting.text(&preferences)?;
                let field = cx.new(|cx| {
                    let field = TextField::new(setting.label(), Breaks::AtEnd, window, cx)
                        .label_hidden()
                        .mono()
                        .text(text.clone());
                    if setting == Setting::IdLength {
                        field.placeholder(setting.value_text(&Preferences::default()))
                    } else {
                        field
                    }
                });
                events.push(cx.subscribe_in(
                    &field,
                    window,
                    move |this, _, event: &field::Event, window, cx| {
                        if matches!(event, field::Event::Submitted | field::Event::Blurred) {
                            this.take_text(setting, window, cx);
                        }
                    },
                ));
                Some((setting, field, text))
            })
            .collect();
        Page {
            section: Section::Appearance,
            scroll: ScrollHandle::new(),
            search,
            numbers,
            texts,
            libraries: about::libraries(cx),
            open: None,
            copied: None,
            _events: events,
        }
    }

    /// Takes the number typed for `setting`, or says why it cannot be taken.
    fn take_number(&mut self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, field, _)) = self
            .settings
            .as_ref()
            .and_then(|page| page.numbers.iter().find(|(of, ..)| *of == setting))
        else {
            return;
        };
        let read = setting.read_number_in(field.read(cx).value(), self.front.preferences());
        let error = read.as_ref().err().map(|error| error.clone().into());
        field.update(cx, |field, cx| field.set_error(error, cx));
        if let Ok(number) = read {
            self.change_settings(
                |preferences| setting.set_number(preferences, number),
                window,
                cx,
            );
        }
    }

    /// Takes the text typed for `setting`, or says why it cannot be taken.
    fn take_text(&mut self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.settings.as_ref();
        let Some((_, field, _)) =
            page.and_then(|page| page.texts.iter().find(|(of, ..)| *of == setting))
        else {
            return;
        };
        let typed = field.read(cx).value().to_owned();
        let mut preferences = self.front.preferences().clone();
        let taken = setting.set_text(&mut preferences, &typed);
        let error = taken.as_ref().err().map(|error| error.clone().into());
        field.update(cx, |field, cx| field.set_error(error, cx));
        if taken.is_ok() {
            self.change_settings(|kept| *kept = preferences, window, cx);
        }
    }

    /// Changes what is shown, and saves it where settings are kept.
    pub(super) fn change_settings(
        &mut self,
        change: impl FnOnce(&mut Preferences),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut preferences = self.front.preferences().clone();
        change(&mut preferences);
        self.front.set_preferences(preferences);
        self.settle(window, cx);
    }

    fn reset_setting(&mut self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(why) = setting.why_not_default(self.front.preferences()) {
            let numbers = self.settings.iter().flat_map(|page| &page.numbers);
            for (_, field, _) in numbers.filter(|(of, ..)| *of == setting) {
                field.update(cx, |field, cx| {
                    field.set_error(Some(why.clone().into()), cx)
                });
            }
            return;
        }
        // A text that was refused goes too, though the number under it stays what it was.
        if let Some(page) = &mut self.settings {
            for (of, _, given) in &mut page.numbers {
                if *of == setting {
                    *given = 0;
                }
            }
        }
        let default = setting.text(&Preferences::default());
        for (of, field, given) in self.settings.iter_mut().flat_map(|page| &mut page.texts) {
            if *of == setting
                && let Some(default) = &default
            {
                given.clone_from(default);
                field.update(cx, |field, cx| {
                    field.set(default.clone(), cx);
                    field.set_error(None, cx);
                });
            }
        }
        self.change_settings(|preferences| setting.reset(preferences), window, cx);
    }

    pub(super) fn settings(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(page) = &self.settings else {
            return div().into_any_element();
        };
        let compact = self.class == LayoutClass::Compact;
        let query = page.search.read(cx).value().trim().to_lowercase();
        let search = div()
            .map(|el| {
                if compact {
                    el.w_full()
                } else {
                    el.w(px(theme.widths.filter))
                }
            })
            .child(page.search.clone());
        let reset = Button::new("reset-all", tr!("Reset all settings"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(self.on(Action::ResetSettings(None), cx));
        let head = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.m)
            .child(heading(&tr!("Settings"), Type::Title, theme).flex_1())
            .child(reset)
            .child(search);
        let content = if query.is_empty() {
            let settings = page.section.settings();
            div().child(self.section(page.section, settings, "", theme, window, cx))
        } else {
            self.found_settings(&query, theme, window, cx)
        };
        let places = query
            .is_empty()
            .then(|| self.places(page.section, theme, cx));
        let beside = !matches!(self.class, LayoutClass::Compact | LayoutClass::Medium);
        let content = div()
            .flex_1()
            .min_w_0()
            .max_w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xl)
            .child(content);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.l)
            .child(head)
            .children(self.web_notices(theme))
            .children(self.settings_notices(theme))
            .child(
                div()
                    .w_full()
                    .flex()
                    .map(|el| {
                        if beside {
                            el.items_start().gap(theme.space.xl)
                        } else {
                            el.flex_col().gap(theme.space.l)
                        }
                    })
                    .children(places)
                    .child(content),
            )
            .into_any_element()
    }

    /// The names of the sections: down the side, or in lines above the section.
    fn places(&self, here: Section, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let beside = !matches!(self.class, LayoutClass::Compact | LayoutClass::Medium);
        div()
            .flex_none()
            .flex()
            .map(|el| {
                if beside {
                    el.w(px(theme.widths.label)).flex_col().gap(theme.space.xs)
                } else {
                    el.w_full().flex_wrap().gap(theme.space.xs)
                }
            })
            .children(Section::ALL.map(|section| {
                let place = Button::new(id_of("section", &section.title()), section.title())
                    .kind(Kind::Quiet)
                    .place(section == here);
                let place = if beside {
                    place.starts()
                } else {
                    place.height(Height::Compact)
                };
                place.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(page) = &mut this.settings {
                        if section == Section::Data && page.section != section {
                            this.front.data_opens();
                        }
                        page.turn_to(section);
                    }
                    cx.notify();
                }))
            }))
    }

    /// What there is to say above the settings: that they last for the session, or that the saved
    /// ones cannot be read.
    fn settings_notices(&self, theme: &Theme) -> Vec<Stateful<Div>> {
        let front = &self.front;
        let session = stored::session_sentence(front.store_state(), front.platform)
            .map(|text| banner("session-only", Status::Info, &text, Vec::new(), theme));
        let unreadable = front.settings.unreadable().then(|| {
            let text = firecraft_ui_core::app::data::settings_unreadable();
            banner(
                "settings-unreadable",
                Status::Warning,
                &text,
                Vec::new(),
                theme,
            )
        });
        session.into_iter().chain(unreadable).collect()
    }

    /// What a reset, a clearing, a file or the passphrase came to, over whatever the workspace
    /// shows and outside of what scrolls: it may end when the user is elsewhere.
    pub(super) fn app_outcomes(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let front = &self.front;
        let outcomes = [
            &front.resetting.outcomes,
            &front.data.outcomes,
            &front.vault.outcomes,
            &front.saving.outcomes,
        ];
        let mut said = Vec::new();
        for (at, outcome) in outcomes.into_iter().flatten().enumerate() {
            let id = ("settings-outcome", at);
            said.push(match outcome {
                Outcome::Done(text) => banner(id, Status::Success, text, Vec::new(), theme),
                Outcome::Failed(report) => failure(id, report, Vec::new(), theme),
            });
        }
        if front.data.imported_connections {
            let home = Button::new("see-projects", tr!("Show projects"))
                .height(Height::Compact)
                .on_click(self.on(Action::GoHome, cx));
            said.push(banner(
                "imported",
                Status::Info,
                &tr!("Projects lists each imported connection with what it still needs."),
                vec![home.into_any_element()],
                theme,
            ));
        }
        (!said.is_empty()).then(|| {
            div()
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .p(theme.space.s)
                .children(said)
        })
    }

    /// What a search finds, section by section.
    fn found_settings(
        &self,
        query: &str,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut found = Vec::new();
        for section in Section::ALL {
            let shown = visible(section, &section.summary(), section.settings(), query);
            let keys = section == Section::Behavior && self.has_shortcut(query);
            if shown.is_none() && !keys {
                continue;
            }
            let whole = shown
                .as_ref()
                .is_some_and(|shown| shown.len() == section.settings().len());
            let titled = section.title().to_lowercase().contains(query)
                || section.summary().to_lowercase().contains(query);
            let query = if whole && titled { "" } else { query };
            let shown = shown.unwrap_or_default();
            found.push(self.section(section, &shown, query, theme, window, cx));
        }
        let page = div().w_full().flex().flex_col().gap(theme.space.xl);
        if found.is_empty() {
            return page.child(empty(
                Icon::Search,
                &tr!("No setting was found"),
                &tr!("Search for a name, a section, a value or a shortcut."),
                None,
                theme,
            ));
        }
        page.children(found)
    }

    /// One section: its settings `shown`, and, unless a search narrows it, all else it holds.
    fn section(
        &self,
        section: Section,
        shown: &[Setting],
        query: &str,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let resets = !section.kept_as().is_empty() && query.is_empty();
        let fixed = stored::why_not_reset(section.settings(), self.front.store_state());
        let summary = section.summary();
        let head = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space.m)
            .child(heading(&section.title(), Type::Heading, theme).flex_1())
            .when(resets, |el| {
                let label = tr!("Reset section");
                let reset = Button::new(id_of("reset-section", &section.title()), label)
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .on_click(self.on(Action::ResetSettings(Some(section)), cx));
                el.child(guarded(reset, fixed.as_deref()))
            });
        let rows: Vec<AnyElement> = shown
            .iter()
            .map(|setting| self.setting(*setting, theme, cx))
            .collect();
        let settings = (!rows.is_empty()).then(|| rows_of(rows, theme));
        div()
            .id(id_of("section-body", &section.title()))
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.m)
            .child(head)
            .when(!summary.is_empty(), |el| {
                el.child(say(
                    &summary,
                    Type::Small,
                    theme.colors.text_secondary,
                    theme,
                ))
            })
            .map(|el| match section {
                Section::Appearance | Section::Safety => el.children(settings),
                Section::Behavior => el
                    .children(settings)
                    .children(self.shortcut_list(query, theme)),
                Section::Privacy => el.child(privacy::statement(self.class, theme)),
                Section::Data if query.is_empty() => el.child(self.saved_data(settings, theme, cx)),
                Section::Data => el.children(settings),
                Section::About => el.child(self.about(theme, window, cx)),
            })
    }

    /// A setting with its control, its default and what resets it.
    fn setting(&self, setting: Setting, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors;
        let front = &self.front;
        let preferences = front.preferences();
        let compact = self.class == LayoutClass::Compact;
        let quiet = |text: &str| say(text, Type::Caption, c.text_muted, theme);
        let name = setting.label();
        let mut about = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.xxs)
            .child(words(&name, Type::Button, c.text, theme));
        if let Some(why) = setting.why_not_here(front.platform) {
            return about
                .id(id_of("setting", &name))
                .semantics(Role::Group, spoken(&name), States::default())
                .child(say(&why, Type::Small, c.text_secondary, theme))
                .into_any_element();
        }
        about = about
            .child(say(
                &setting.description(),
                Type::Small,
                c.text_secondary,
                theme,
            ))
            .when(setting == Setting::TimeZone, |el| {
                el.child(quiet(&time_zone_now(front.system_offset())))
            })
            .when(
                setting == Setting::Motion && self.system.motion.is_none(),
                |el| el.child(quiet(&motion_unread())),
            )
            .children(front.settings.refusal(setting).map(|error| {
                let reason = stored::refusal_reason(error, front.store_state(), front.platform);
                let text = tr!("This was not saved: {reason}", reason = reason);
                say(&text, Type::Small, c.danger, theme)
            }));
        let default = setting.value_text(&Preferences::default());
        let is_default = setting.is_default(preferences);
        let reset = Button::icon_only(
            id_of("reset", &setting.label()),
            Icon::Undo,
            setting.reset_label(),
        )
        .height(Height::Compact)
        .on_click(cx.listener(move |this, _, window, cx| this.reset_setting(setting, window, cx)));
        let foot = div()
            .flex()
            .items_center()
            .gap(theme.space.xs)
            .child(quiet(&tr!("Default: {value}", value = default)))
            .child(guarded(
                reset,
                stored::why_fixed(setting, front.store_state())
                    .or_else(|| is_default.then(|| tr!("It has its default.")))
                    .as_deref(),
            ));
        let control = div()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .map(|el| {
                if compact {
                    el.w_full().items_start()
                } else {
                    el.flex_none().max_w_full().items_end()
                }
            })
            .child(self.control(setting, cx))
            .child(foot);
        div()
            .id(id_of("setting", &name))
            .semantics(Role::Group, spoken(&name), States::default())
            .w_full()
            .flex()
            .map(|el| {
                if compact {
                    el.flex_col().gap(theme.space.s)
                } else {
                    el.items_start().gap(theme.space.l)
                }
            })
            .child(about)
            .child(control)
            .into_any_element()
    }

    fn control(&self, setting: Setting, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx);
        let preferences = self.front.preferences();
        let label = setting.label();
        if let Some((_, field, _)) = self
            .settings
            .as_ref()
            .and_then(|page| page.numbers.iter().find(|(of, ..)| *of == setting))
        {
            return div()
                .w(px(theme.widths.label))
                .max_w_full()
                .child(field.clone())
                .into_any_element();
        }
        let texts = self.settings.iter().flat_map(|page| &page.texts);
        if let Some((_, field, _)) = texts.into_iter().find(|(of, ..)| *of == setting) {
            return div()
                .w(px(theme.widths.field))
                .max_w_full()
                .child(field.clone())
                .into_any_element();
        }
        if let Some(chosen) = setting.chosen(preferences) {
            let items = setting
                .choice_names()
                .into_iter()
                .enumerate()
                .map(|(at, name)| Item::new(at.to_string(), name))
                .collect();
            let id = id_of("choice", &label);
            let choice = if self.class == LayoutClass::Compact {
                Choice::radios(id, label, items, Some(chosen))
            } else {
                Choice::segments(id, label, items, chosen)
            };
            return choice
                .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                    this.change_settings(|kept| setting.choose(kept, at), window, cx);
                }))
                .into_any_element();
        }
        if setting == Setting::Scale {
            return self.scale_control(&theme, cx).into_any_element();
        }
        if setting == Setting::RecordPreview {
            let button = Button::new("change-preview", tr!("Change…"))
                .tip(tr!("Change the preview of a document"))
                .height(Height::Compact)
                .expanded(self.previewing.is_some())
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_preview(Of::App, window, cx)),
                );
            return div()
                .flex()
                .items_center()
                .gap(theme.space.s)
                .child(say(
                    &setting.value_text(preferences),
                    Type::Small,
                    theme.colors.text_secondary,
                    &theme,
                ))
                .child(button)
                .into_any_element();
        }
        // What is left is on or off.
        let on = setting.is_on(preferences).unwrap_or_default();
        let usable = stored::why_fixed(setting, self.front.store_state())
            .map_or(Use::Ready, |why| Use::Disabled(why.into()));
        div()
            .flex()
            .items_center()
            .gap(theme.space.s)
            .child(words(
                &on_off(on),
                Type::Small,
                theme.colors.text_secondary,
                &theme,
            ))
            .child(
                Toggle::switch(id_of("switch", &label), label, on)
                    .label_hidden()
                    .usable(usable)
                    .on_change(cx.processor(move |this: &mut Self, on: bool, window, cx| {
                        this.change_settings(|kept| setting.turn(kept, on), window, cx);
                    })),
            )
            .into_any_element()
    }

    fn scale_control(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let scale = self.front.preferences().scale;
        let at = |change: fn(&mut Appearance)| {
            let mut appearance = Appearance {
                scale,
                ..Appearance::default()
            };
            change(&mut appearance);
            percent(appearance.scale) == percent(scale)
        };
        let smallest = at(Appearance::zoom_out).then(|| tr!("This is the smallest scale."));
        let largest = at(Appearance::zoom_in).then(|| tr!("This is the largest scale."));
        let shown = percent(scale);
        let button = |id, icon, name: String, action| {
            Button::icon_only(id, icon, name)
                .kind(Kind::Secondary)
                .height(Height::Compact)
                .on_click(self.on(action, cx))
        };
        div()
            .flex()
            .items_center()
            .gap(theme.space.s)
            .child(guarded(
                button(
                    "scale-down",
                    Icon::Minus,
                    tr!("Smaller interface"),
                    Action::ZoomOut,
                ),
                smallest.as_deref(),
            ))
            .child(say(&shown, Type::Mono, theme.colors.text, theme))
            .child(guarded(
                button(
                    "scale-up",
                    Icon::Plus,
                    tr!("Larger interface"),
                    Action::ZoomIn,
                ),
                largest.as_deref(),
            ))
    }
}

/// A group under its small label, with a sentence below it.
fn group(title: &str, body: Div, note: Option<&str>, theme: &Theme) -> Div {
    titled(title, body, theme)
        .children(note.map(|note| say(note, Type::Caption, theme.colors.text_secondary, theme)))
}

/// The rows of a table that are texts, by column.
type Lines = Rc<Vec<[gpui::SharedString; 3]>>;
