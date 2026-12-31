//! Settings, Data: what is saved on this device and what clears it, settings files, the
//! passphrase of the web app, and erasing everything (LOC-002, LOC-040, SEC-092, SEC-130).

use firecraft_engine::StoreState;
use firecraft_engine::commands::data::{DataFamily, FamilySummary, SummaryOutput};
use firecraft_engine::commands::vault::VaultStatus;
use firecraft_i18n::tr;
use firecraft_ports::{PlatformKind, PortKind};
use firecraft_ui_core::app::data::{
    below_root, clear_action, copy_kept, erase_says, family_name, family_problems, file_holds,
    file_holds_some, is_nothing_saved, not_cleared, nothing_kept, retention, retention_sentence,
    revoke_says, unknown_kinds,
};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::vault::Deed;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::settings::Section;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::app::{capability, vault};
use firecraft_ui_core::dates::size;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::wire;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Role, Stateful, div};

use super::group;
use crate::app::AppView;
use crate::app::home::guarded;
use crate::app::parts::{
    banner, card, empty, failure, id_of, loading, rows_of, say, titled, words,
};
use crate::components::button::{Button, Height, Kind};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, spoken};
use crate::theme::Theme;

impl AppView {
    /// Where Google sign-ins that went with all data are revoked, until it was read (SEC-092).
    pub(in crate::app) fn revoke_notice(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let page = self.front.data.revoke.as_deref()?;
        let actions = vec![
            self.page(page, theme, cx),
            Button::new("dismiss-revoke", tr!("Dismiss"))
                .height(Height::Compact)
                .on_click(self.on(Action::DismissRevoke, cx))
                .into_any_element(),
        ];
        Some(banner(
            "revoke",
            Status::Warning,
            &revoke_says(page),
            actions,
            theme,
        ))
    }

    /// Why nothing saved can be changed now.
    fn unwritable(&self) -> Option<String> {
        (!matches!(self.front.store_state(), StoreState::Ready { .. }))
            .then(|| tr!("Your saved data cannot be changed now; the notice above says why."))
    }

    pub(super) fn saved_data(
        &self,
        settings: Option<Div>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let front = &self.front;
        let c = theme.colors;
        let page = div().w_full().flex().flex_col().gap(theme.space.l);
        if *front.store_state() == StoreState::Absent {
            let why = if front.is_going_without() {
                vault::going_without()
            } else {
                nothing_kept(front.platform, &front.capabilities, front.not_canonical)
            };
            return page.child(say(&why, Type::Small, c.text, theme));
        }
        let summary = front.data.summary().map(|summary| match summary {
            Load::Loading => {
                loading("summary", &tr!("Reading what is saved"), theme).into_any_element()
            }
            Load::Failed(report) => {
                failure("summary", report, Vec::new(), theme).into_any_element()
            }
            Load::Ready(summary) => self.families(summary, theme, cx).into_any_element(),
        });
        let browser = front.persist.sentences();
        let browser = (!browser.is_empty()).then(|| {
            let rows = browser
                .iter()
                .map(|text| say(text, Type::Small, c.text, theme).into_any_element());
            titled(
                &tr!("Keeping data in this browser"),
                rows_of(rows, theme),
                theme,
            )
        });
        page.children(settings.map(|rows| titled(&tr!("Local history"), rows, theme)))
            .children(summary)
            .children(self.passphrase(theme, cx))
            .children(browser)
            .child(self.files(theme, cx))
            .child(self.erasing(theme, cx))
    }

    fn families(&self, summary: &SummaryOutput, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let heading = tr!("Saved on this device");
        let mut notes: Vec<String> = Vec::new();
        if summary.below_root {
            notes.push(below_root());
        }
        notes.extend(summary.retention.as_ref().and_then(retention_sentence));
        notes.extend(unknown_kinds(summary));
        let note = (!notes.is_empty()).then(|| notes.join(" "));
        // A passphrase is saved too, though it is no kind of data.
        let is_protected = matches!(self.front.vault.status(), Some(Load::Ready(status))
            if [wire!("locked"), wire!("unlocked")].contains(&status.state));
        if is_nothing_saved(summary) && !is_protected {
            let nothing = empty(
                Icon::Database,
                &tr!("Nothing is saved yet"),
                &tr!("Settings you change are kept here, and connections once you add one."),
                None,
                theme,
            );
            return group(&heading, card(theme).child(nothing), note.as_deref(), theme);
        }
        let mut rows: Vec<AnyElement> = summary
            .families
            .iter()
            .map(|family| self.family(family, summary, theme, cx).into_any_element())
            .collect();
        if let Some(copy) = &summary.copy {
            let family = DataFamily::PremigrationCopy;
            rows.push(
                self.kept(family, &copy_kept(copy), &[], None, theme, cx)
                    .into_any_element(),
            );
        }
        group(&heading, rows_of(rows, theme), note.as_deref(), theme)
    }

    fn family(
        &self,
        summary: &FamilySummary,
        saved: &SummaryOutput,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let says = tr!(
            one: "{count} record, {size}. {kept}",
            other: "{count} records, {size}. {kept}",
            count = summary.records,
            size = size(summary.bytes),
            kept = retention(summary.retention),
        );
        let problems = family_problems(summary, saved);
        let blocked = not_cleared(summary, saved);
        self.kept(summary.family, &says, &problems, blocked, theme, cx)
    }

    /// A kind of saved data, with what clears it.
    fn kept(
        &self,
        family: DataFamily,
        says: &str,
        problems: &[String],
        blocked: Option<String>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = theme.colors;
        let name = family_name(family);
        let reason = self.unwritable().or(blocked).or_else(|| {
            self.front
                .data
                .is_clearing(family)
                .then(|| tr!("It is being cleared."))
        });
        let clear = Button::new(id_of("clear", &name), clear_action(family))
            .height(Height::Compact)
            .on_click(self.on(Action::ClearData(family), cx));
        let compact = self.class == LayoutClass::Compact;
        div()
            .id(id_of("kept", &name))
            .semantics(Role::Group, spoken(&name), States::default())
            .w_full()
            .flex()
            .map(|el| {
                if compact {
                    el.flex_col().items_start().gap(theme.space.s)
                } else {
                    el.items_center().gap(theme.space.m)
                }
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme.space.xxs)
                    .child(words(&name, Type::Button, c.text, theme))
                    .child(say(says, Type::Small, c.text_secondary, theme))
                    .children(
                        problems
                            .iter()
                            .map(|problem| say(problem, Type::Small, c.warning, theme)),
                    ),
            )
            .child(guarded(clear, reason.as_deref()))
    }

    /// Why settings cannot be exported now, and why they cannot be imported.
    pub(in crate::app) fn files_blocked(&self) -> [Option<String>; 2] {
        let front = &self.front;
        let missing = capability::why_not(&front.capabilities, PortKind::FilePicker, None)
            .filter(|_| front.files.is_none())
            .map(|why| capability::unavailable(&tr!("Choosing files"), &why))
            .or_else(|| {
                front
                    .files
                    .is_none()
                    .then(|| tr!("This copy of FireCraft cannot choose files."))
            });
        let closed = (!front.store_state().is_open())
            .then(|| tr!("Your saved data is not open; the notice above says why."));
        let busy = |on: bool| on.then(|| tr!("A file is already being worked on."));
        let export = missing
            .clone()
            .or_else(|| closed.clone())
            .or_else(|| busy(front.data.is_exporting()));
        let import = missing
            .or(closed)
            .or_else(|| self.unwritable())
            .or_else(|| busy(front.data.is_importing()));
        [export, import]
    }

    /// Why nothing can be erased now.
    pub(in crate::app) fn erase_blocked(&self) -> Option<String> {
        match self.front.store_state() {
            StoreState::HeldElsewhere => Some(tr!(
                "Another FireCraft is using your saved data; this window changes nothing saved."
            )),
            StoreState::Absent => Some(tr!("Nothing is saved.")),
            StoreState::Opening | StoreState::Closed => {
                Some(tr!("Your saved data is being opened."))
            }
            _ if self.front.data.is_erasing() => Some(tr!("Erasing.")),
            _ => None,
        }
    }

    fn files(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let front = &self.front;
        let c = theme.colors;
        let [export, import] = self.files_blocked();
        let button = |id, label: String, action, reason: Option<String>| {
            guarded(
                Button::new(id, label)
                    .height(Height::Compact)
                    .on_click(self.on(action, cx)),
                reason.as_deref(),
            )
        };
        let holds = if front.connections.load().is_none() || front.connections.is_whole() {
            file_holds(front.connections.listed().len())
        } else {
            file_holds_some()
        };
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .child(say(&holds, Type::Small, c.text_secondary, theme))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(theme.space.s)
                    .child(button(
                        "export",
                        tr!("Export settings"),
                        Action::ExportSettings,
                        export,
                    ))
                    .child(button(
                        "import",
                        tr!("Import settings"),
                        Action::ImportSettings,
                        import,
                    )),
            );
        titled(
            &tr!("Export and import"),
            rows_of([body.into_any_element()], theme),
            theme,
        )
    }

    fn erasing(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let reason = self.erase_blocked();
        let button = Button::new("erase", tr!("Erase all data"))
            .kind(Kind::Danger)
            .icon(Icon::Trash)
            .height(Height::Compact)
            .on_click(self.on(Action::EraseAllData, cx));
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.s)
            .child(say(
                &erase_says(),
                Type::Small,
                theme.colors.text_secondary,
                theme,
            ))
            .child(guarded(button, reason.as_deref()));
        titled(
            &tr!("Erase all data"),
            rows_of([body.into_any_element()], theme),
            theme,
        )
    }

    /// The passphrase, on the web alone (SEC-129).
    fn passphrase(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.front.platform != PlatformKind::Web {
            return None;
        }
        let row = match self.front.vault.status()? {
            Load::Loading => {
                loading("passphrase", &tr!("Reading whether one is set"), theme).into_any_element()
            }
            Load::Failed(report) => {
                let again = Button::new("passphrase-again", tr!("Try again"))
                    .icon(Icon::RefreshCw)
                    .height(Height::Compact)
                    .on_click(self.on(Action::OpenSettings(Some(Section::Data)), cx));
                failure("passphrase", report, vec![again.into_any_element()], theme)
                    .into_any_element()
            }
            Load::Ready(status) => self.passphrase_row(status, theme, cx).into_any_element(),
        };
        Some(titled(&tr!("Passphrase"), rows_of([row], theme), theme))
    }

    fn passphrase_row(&self, status: &VaultStatus, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let c = theme.colors;
        let set = status.state != wire!("no_passphrase");
        let reason = self
            .unwritable()
            .or_else(|| status.below_root.then(vault::not_at_root));
        let button = |id, label: String, deed| {
            guarded(
                Button::new(id, label)
                    .height(Height::Compact)
                    .on_click(self.on(Action::AskPassphrase(deed), cx)),
                reason.as_deref(),
            )
        };
        let buttons = if set {
            vec![
                button("change-passphrase", tr!("Change passphrase"), Deed::Change),
                button("remove-passphrase", tr!("Remove passphrase"), Deed::Remove),
            ]
        } else {
            vec![button("set-passphrase", tr!("Set a passphrase"), Deed::Set)]
        };
        let says = if set {
            vault::protected()
        } else {
            vault::unprotected()
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.s)
            .child(say(&says, Type::Small, c.text, theme))
            .children(
                status
                    .below_root
                    .then(|| say(&vault::not_at_root(), Type::Small, c.text_secondary, theme)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(theme.space.s)
                    .children(buttons),
            )
    }
}
