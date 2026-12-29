//! The dialogs of the application: at most one at a time, the one the state asks for.
//!
//! The state says which dialog is open and what is under way in it; the view keeps what is typed
//! until it is sent.

use firecraft_engine::Going;
use firecraft_engine::commands::data::DataFamily;
use firecraft_engine::connections::view::{ConnectionView, MethodName, Tag as Environment};
use firecraft_engine::firestore::PAGE_SIZES;
use firecraft_i18n::tr;
use firecraft_ui_core::app::confirming::leads_elsewhere;
use firecraft_ui_core::app::data::clear_title;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::accounts::TAGS;
use firecraft_ui_core::app::front::editing::{
    COLOURS, CredentialRemoval, Field, Form, Naming, Quota, REAL_TAGS, Refusal, User, colour_name,
    colour_place, counts_cost, groups, hosts, takes_quota,
};
use firecraft_ui_core::app::front::firestore::collection::TreeDeed;
use firecraft_ui_core::app::front::firestore::writing::{Answer, WriteDeed};
use firecraft_ui_core::app::front::firestore::{Asker, Question, Reading, is_emulator};
use firecraft_ui_core::app::front::leaving::{Leave, Leaving};
use firecraft_ui_core::app::front::marking::OnDatabase;
use firecraft_ui_core::app::front::overview::SwitchStep;
use firecraft_ui_core::app::front::settings::{Scope, reset_words};
use firecraft_ui_core::app::front::tabs::TabQuestion;
use firecraft_ui_core::app::front::vault::Deed;
use firecraft_ui_core::app::google::address;
use firecraft_ui_core::app::home::SavedWith;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::app::{connections, importing, importing::environment_of};
use firecraft_ui_core::dates::number;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::wire;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Entity, FocusHandle, Subscription, Window, div};

use super::AppView;
use super::adding::{Inputs, replace_body};
use super::firestore::{library, writing};
use super::home::guarded;
use super::parts::{
    banner, environment_tag, facts, failure, id_of, labelled, loading, rows_of, say, titled,
};
use super::saving::SaveKey;
use super::settings::dialogs::Passphrase;
use crate::components::Use;
use crate::components::button::{Button, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::components::dialog::{self, Dialog, Dismissed};
use crate::components::field::{self, Breaks, TextField};
use crate::components::select::{self, Select};
use crate::components::tag::Tone;
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

/// What **Expand all** says before it sends more requests than it may without asking: how many are
/// known to be needed, after the `sent` ones.
fn expansion_words(sent: usize, due: usize) -> String {
    let needs = if sent == 0 {
        tr!(
            one: "This needs {count} request, and deeper levels may need more.",
            other: "This needs {count} requests, and deeper levels may need more.",
            count = due
        )
    } else {
        tr!(
            one: "This needs {count} more request, and deeper levels may need more.",
            other: "This needs {count} more requests, and deeper levels may need more.",
            count = due
        )
    };
    tr!(
        "{needs} Each request reads up to a page of documents, or lists the collections below one \
         document.",
        needs = needs
    )
}

/// What a large read is of, and how much of it there would be.
fn read_facts(question: &Question) -> Vec<(String, String, Type)> {
    let (spot, read) = (&question.spot, &question.read);
    if question.targets > 1 {
        return vec![
            (
                tr!("Targets"),
                question.targets.to_string(),
                Type::MonoSmall,
            ),
            (
                tr!("The first pages"),
                tr!(
                    one: "up to {count} document",
                    other: "up to {count} documents",
                    count = read.items
                ),
                Type::Small,
            ),
        ];
    }
    vec![
        (tr!("Database"), spot.database.clone(), Type::MonoSmall),
        (
            tr!("Collection"),
            spot.path().unwrap_or_default().to_owned(),
            Type::MonoSmall,
        ),
        (tr!("Read so far"), number(read.loaded), Type::MonoSmall),
        (
            tr!("The next page"),
            tr!(
                one: "up to {count} document",
                other: "up to {count} documents",
                count = read.items.saturating_sub(read.loaded)
            ),
            Type::Small,
        ),
    ]
}

/// Which dialog is open, and for what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// Adding a connection, or giving one its credential.
    Add,
    /// The new credential is of another principal than the one the connection uses.
    Replace(String),
    Remove(String),
    SignOut(String),
    AddFrom(String, Option<String>),
    Switch(String),
    Credential(String),
    Settings(String),
    /// The change of the settings that must be confirmed.
    Weaken(String),
    Group(String),
    /// The key of a connection, asked for again to save it in the browser.
    SaveKey(String),
    /// Taking the read-only mark of a database away.
    Marking(OnDatabase),
    /// Opening the address of the question with this number in the browser (SEC-032).
    Link(u64),
    /// A read above the limit the user set waits for an answer (PRD-015).
    LargeRead(Asker),
    /// **Expand all** in this tab needs more requests than it sends without asking (UX-208).
    ExpandAll(TabId),
    /// Changes of the app's settings that must be confirmed, as they are said (SEC-131). Others
    /// are another dialog, so that an answer is always to what was read.
    Change(Vec<String>),
    /// Resetting settings, with those of its changes that must be confirmed.
    Reset(Scope, Vec<String>),
    Clear(DataFamily),
    /// What the file of the activity log is to hold.
    ExportLog,
    /// What an exported settings file is to hold.
    ExportSettings,
    Erase,
    Import,
    Passphrase(Deed),
    /// Naming, deleting or answering for a query that is kept.
    Library(library::Kind),
    /// A question about changing documents, by its number.
    Writing(u64),
    /// What is not saved would be lost.
    Leaving(u64),
    /// The title of a tab, its connection or its page size.
    Tab(TabQuestion),
}

/// What is typed and chosen in the open dialog.
pub(super) enum Fields {
    None,
    Adding(Box<Inputs>),
    Project {
        typed: Entity<TextField>,
        tag: Option<usize>,
    },
    Group {
        typed: Entity<TextField>,
        /// The groups there are to choose from; the choice after them is a new one.
        others: Vec<String>,
        chosen: usize,
        error: Option<String>,
    },
    Settings(Box<Settings>),
    /// The word that confirms erasing everything.
    Word(Entity<TextField>),
    Passphrase(Passphrase),
    SaveKey(SaveKey),
    Library(library::Fields),
    Writing(Box<writing::Inputs>),
    /// The title of a tab, or its page size.
    Title(Entity<TextField>),
}

pub(super) struct Settings {
    form: Form,
    name: Entity<TextField>,
    colour: Entity<Select>,
    database: Entity<TextField>,
    quota_project: Entity<TextField>,
    concurrency: Entity<TextField>,
    notes: Entity<TextField>,
    /// The refusal whose field was given the focus.
    told: Option<Refusal>,
}

/// How often a question was asked anew, and what a large read was said to be.
type Round = (u64, Option<(usize, u64)>);

/// The open dialog.
pub(super) struct Shown {
    pub(super) kind: Kind,
    /// Which putting of the question it is: with another one it is opened anew.
    round: Round,
    /// Whether the question was open before and was asked anew.
    again: bool,
    pub(super) dialog: Entity<Dialog>,
    /// Has the focus first where the other button destroys something.
    pub(super) cancel: FocusHandle,
    /// Of the main button, which has the focus again when a question over the form is declined.
    confirm: FocusHandle,
    pub(super) fields: Fields,
    /// The form this question was asked over. It is not drawn meanwhile, and goes on as it was
    /// left when the answer is no.
    form: Option<Box<Shown>>,
    _events: Vec<Subscription>,
}

impl Shown {
    pub(super) const fn of_library(&self) -> Option<&library::Fields> {
        match &self.fields {
            Fields::Library(fields) => Some(fields),
            _ => None,
        }
    }
}

impl AppView {
    /// The dialog the state asks for.
    fn wanted(&self) -> Option<Kind> {
        let front = &self.front;
        // The window waits for the answer, whatever else is open. What was sent before it closes
        // may ask something first.
        if let Some(leaving) = front.leaving().filter(|leaving| leaving.quits()) {
            let asks = self.wanted_of_writing().filter(|_| leaving.waits);
            return Some(asks.map_or(Kind::Leaving(leaving.number), Kind::Writing));
        }
        if let Some(adding) = &front.adding {
            return Some(
                adding
                    .confirms()
                    .map_or(Kind::Add, |(view, _)| Kind::Replace(view.name.clone())),
            );
        }
        if let Some(target) = &front.home.removing.target {
            return Some(Kind::Remove(target.id.clone()));
        }
        if let Some(target) = &front.accounts.sign_out.target {
            return Some(Kind::SignOut(target.id.clone()));
        }
        if let Some((account, project)) = &front.accounts.adding.target {
            let project = project
                .as_ref()
                .map(|project| project.project_id.details.clone());
            return Some(Kind::AddFrom(account.id.clone(), project));
        }
        if let Some(switch) = &front.overview.switch {
            return Some(Kind::Switch(switch.name.clone()));
        }
        let editing = &front.editing;
        if let Some((target, _)) = &editing.credential.target {
            return Some(Kind::Credential(target.id.clone()));
        }
        if let Some(target) = &editing.settings.target {
            return Some(if editing.settings.asks.is_some() {
                Kind::Weaken(target.id.clone())
            } else {
                Kind::Settings(target.id.clone())
            });
        }
        if let Some(naming) = &editing.arranging.naming {
            return Some(Kind::Group(match naming {
                Naming::Into(view) => view.id.clone(),
                Naming::Rename(group) => group.clone(),
            }));
        }
        if let Some(target) = &front.saving.target {
            return Some(Kind::SaveKey(target.id.clone()));
        }
        if let Some(on) = &front.marking.asked {
            return Some(Kind::Marking(on.clone()));
        }
        if let Some(asked) = front.links.asked() {
            return Some(Kind::Link(asked.number));
        }
        // The question before a large read comes when a page has arrived, whatever is open. It
        // waits for what the user has begun, whose fields would otherwise be lost.
        self.wanted_of_settings()
            .or_else(|| self.wanted_of_library().map(Kind::Library))
            .or_else(|| self.wanted_of_writing().map(Kind::Writing))
            .or_else(|| {
                let leaving = self.front.leaving();
                leaving.map(|leaving| Kind::Leaving(leaving.number))
            })
            .or_else(|| self.front.tab_question().map(Kind::Tab))
            .or_else(|| {
                self.large_read()
                    .map(|question| Kind::LargeRead(question.asker))
            })
            .or_else(|| {
                self.expansion_asked()
                    .map(|asked| Kind::ExpandAll(asked.tab))
            })
    }

    fn wanted_of_settings(&self) -> Option<Kind> {
        let front = &self.front;
        if let Some(statement) = front.settings.asked() {
            return Some(Kind::Change(statement.lines()));
        }
        if let Some(scope) = front.resetting.asked {
            let statement = front.resetting.statement(&front.settings);
            return Some(Kind::Reset(scope, statement.lines()));
        }
        if let Some((family, _)) = &front.data.clear {
            return Some(Kind::Clear(*family));
        }
        if front.data.log.is_some() {
            return Some(Kind::ExportLog);
        }
        if front.data.export.is_some() {
            return Some(Kind::ExportSettings);
        }
        if front.data.erase.is_some() {
            return Some(Kind::Erase);
        }
        if front.data.review.is_some() {
            return Some(Kind::Import);
        }
        front.vault.asked.map(Kind::Passphrase)
    }

    fn large_read(&self) -> Option<Question> {
        let tab = self.front.workspace.focused_tab().map(|tab| tab.id());
        self.front.firestore.question(tab)
    }

    /// Whether the question about a credential is about the Google account of a connection.
    fn asks_account(&self) -> bool {
        let adding = self.front.adding.as_deref();
        let asked = adding.and_then(|adding| adding.confirms());
        asked.is_some_and(|(view, _)| view.method == MethodName::GoogleSignIn)
    }

    /// Which putting of its question `kind` is now. One that is put again has other words, and takes
    /// no press that was meant for the one before.
    fn round(&self, kind: &Kind) -> Round {
        match kind {
            Kind::Remove(_)
            | Kind::Credential(_)
            | Kind::SignOut(_)
            | Kind::Switch(_)
            | Kind::Marking(_) => (self.front.asked_anew, None),
            Kind::LargeRead(_) => {
                let question = self.large_read();
                let read = question.map(|question| (question.targets, question.read.items));
                (0, read)
            }
            Kind::ExpandAll(_) => {
                let asked = self.expansion_asked();
                let needs = |due| u64::try_from(due).unwrap_or(u64::MAX);
                (0, asked.map(|asked| (asked.sent, needs(asked.due))))
            }
            _ => (0, None),
        }
    }

    /// Opens and closes the dialog as the state asks.
    pub(super) fn sync_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.wanted();
        let shown = self.dialog.as_ref();
        let other = shown.map(|shown| &shown.kind) != wanted.as_ref();
        let anew = wanted.as_ref().map(|kind| self.round(kind)) != shown.map(|shown| shown.round);
        if other || anew {
            let what = |kind: &Kind| std::mem::discriminant(kind);
            let again = anew && shown.map(|shown| what(&shown.kind)) == wanted.as_ref().map(what);
            self.change_dialog(wanted, window, cx);
            if let Some(shown) = &mut self.dialog {
                shown.again = again;
            }
        }
        self.sync_title(cx);
        self.sync_settings(window, cx);
        self.sync_passphrase(cx);
        self.sync_save_key(cx);
        self.sync_adding(window, cx);
        if let Some(fields) = self.dialog.as_ref().and_then(Shown::of_library) {
            self.sync_library_fields(fields, cx);
        }
        if let Some(mut shown) = self.dialog.take() {
            if let Fields::Writing(inputs) = &mut shown.fields {
                self.sync_writing_inputs(inputs, window, cx);
            }
            self.leave_confirm(&shown, window, cx);
            self.dialog = Some(shown);
        }
    }

    /// Names the connection as it is called now in the title of a dialog that stays open when its
    /// connection is renamed meanwhile. A question about it is asked anew instead.
    fn sync_title(&self, cx: &mut Context<Self>) {
        let Some(shown) = &self.dialog else {
            return;
        };
        let about = match &shown.kind {
            Kind::Add => None,
            Kind::Settings(_) => self.edited(),
            Kind::SaveKey(_) => self.front.saving.target.as_ref(),
            _ => return,
        };
        // What took the place of the connection is not what the dialog was opened for.
        let now = about.and_then(|view| Some((view, self.front.connections.get(&view.id)?)));
        if now.is_some_and(|(view, now)| leads_elsewhere(view, now)) {
            return;
        }
        let (title, ..) = self.dialog_words(&shown.kind);
        shown
            .dialog
            .update(cx, |dialog, cx| dialog.retitle(&title, cx));
    }

    /// What `view`, a connection as a dialog was opened for it, is called now.
    fn name_now<'a>(&'a self, view: &'a ConnectionView) -> &'a str {
        let now = self.front.connections.get(&view.id);
        now.unwrap_or(view).name.as_str()
    }

    fn change_dialog(&mut self, wanted: Option<Kind>, window: &mut Window, cx: &mut Context<Self>) {
        let quits = self.front.leaving().is_some_and(Leaving::quits);
        let is_leaving = matches!(wanted, Some(Kind::Leaving(_)));
        let covered = (quits && is_leaving && self.under.is_none())
            .then(|| {
                self.dialog
                    .take_if(|shown| !matches!(shown.kind, Kind::Leaving(_)))
            })
            .flatten();
        if let Some(shown) = covered {
            // What is typed there is not lost by asking.
            shown
                .dialog
                .update(cx, |dialog, cx| dialog.hide(window, cx));
            self.under = Some(shown);
        }
        if let Some(Kind::Weaken(about)) = &wanted
            && let Some(form) = self
                .dialog
                .take_if(|shown| shown.kind == Kind::Settings(about.clone()))
        {
            form.dialog.update(cx, |dialog, cx| dialog.hide(window, cx));
            self.open_dialog(Kind::Weaken(about.clone()), None, window, cx);
            if let Some(shown) = &mut self.dialog {
                shown.form = Some(Box::new(form));
            }
            return;
        }
        // The old one gives the focus back first, so that the new one finds what opened it.
        let close = |shown: Shown, window: &mut Window, cx: &mut Context<Self>| {
            shown
                .dialog
                .update(cx, |dialog, cx| dialog.close(window, cx));
            if let Some(form) = shown.form {
                form.dialog
                    .update(cx, |dialog, cx| dialog.close(window, cx));
            }
            shown.fields
        };
        let mut left = self.dialog.take();
        let form = left.as_mut().and_then(|shown| {
            shown
                .form
                .take_if(|form| wanted.as_ref() == Some(&form.kind))
        });
        let mut old = left.map(|old| close(old, window, cx));
        if let Some(form) = form {
            self.show_again(*form, window, cx);
            return;
        }
        if let Some(mut under) = self.under.take() {
            if wanted.as_ref() == Some(&under.kind) {
                self.show_again(under, window, cx);
                return;
            }
            // The question over it was answered or dropped while the window asked.
            let form = under
                .form
                .take_if(|form| wanted.as_ref() == Some(&form.kind));
            if let Some(form) = form {
                close(under, window, cx);
                self.show_again(*form, window, cx);
                return;
            }
            // The question came while the window asked: the form waits below it.
            if let Some(Kind::Weaken(about)) = &wanted
                && under.kind == Kind::Settings(about.clone())
            {
                self.open_dialog(Kind::Weaken(about.clone()), None, window, cx);
                if let Some(shown) = &mut self.dialog {
                    shown.form = Some(Box::new(under));
                }
                return;
            }
            if quits {
                self.under = Some(under);
            } else {
                old = Some(close(under, window, cx));
            }
        }
        if let Some(kind) = wanted {
            self.open_dialog(kind, old, window, cx);
        }
    }

    /// Moves the focus from the main button of `shown` to Cancel when it cannot be used any more:
    /// its reason would open over the dialog, and take the first Escape.
    fn leave_confirm(&self, shown: &Shown, window: &mut Window, cx: &mut Context<Self>) {
        if shown.confirm.is_focused(window) && self.why_not_answered(&shown.kind).is_some() {
            window.focus(&shown.cancel, cx);
        }
    }

    /// Goes on with a dialog that was hidden, where the focus was.
    fn show_again(&mut self, shown: Shown, window: &mut Window, cx: &mut Context<Self>) {
        shown
            .dialog
            .update(cx, |dialog, cx| dialog.show(window, cx));
        self.leave_confirm(&shown, window, cx);
        self.dialog = Some(shown);
        cx.notify();
    }

    /// The field for the ID of a new document, while it is asked for.
    pub(super) fn writing_id(&self) -> Option<Entity<TextField>> {
        match &self.dialog.as_ref()?.fields {
            Fields::Writing(inputs) => inputs.id(),
            _ => None,
        }
    }

    fn open_dialog(
        &mut self,
        kind: Kind,
        old: Option<Fields>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, text, tone) = self.dialog_words(&kind);
        let dialog = cx.new(|cx| Dialog::open(title, text, window, cx).tone(tone));
        let mut events =
            vec![
                cx.subscribe_in(&dialog, window, |this, _, _: &Dismissed, window, cx| {
                    this.cancel_dialog(window, cx)
                }),
            ];
        let cancel = cx.focus_handle().tab_stop(true);
        let mut first = Some(cancel.clone());
        let fields = match (&kind, old) {
            (Kind::Add | Kind::Replace(_), Some(Fields::Adding(kept))) => Fields::Adding(kept),
            (Kind::Add, _) => self
                .add_inputs(window, cx)
                .map_or(Fields::None, |inputs| Fields::Adding(Box::new(inputs))),
            (Kind::AddFrom(_, project), _) => {
                let typed = cx.new(|cx| {
                    TextField::new(tr!("Project ID"), Breaks::of_path(), window, cx).mono()
                });
                first = project
                    .is_none()
                    .then(|| gpui::Focusable::focus_handle(typed.read(cx), cx));
                events.push(cx.observe(&typed, |_, _, cx| cx.notify()));
                Fields::Project { typed, tag: None }
            }
            (Kind::Group(_), _) => {
                let fields = self.group_fields(window, cx);
                if let Fields::Group { typed, others, .. } = &fields {
                    events.push(self.submits(typed, window, cx));
                    first = others
                        .is_empty()
                        .then(|| gpui::Focusable::focus_handle(typed.read(cx), cx));
                }
                fields
            }
            (Kind::Settings(_), _) => match self.front.editing.settings.target.clone() {
                Some(view) => {
                    let (settings, more) = self.settings_fields(&view, window, cx);
                    first = Some(gpui::Focusable::focus_handle(settings.name.read(cx), cx));
                    events.extend(more);
                    Fields::Settings(Box::new(settings))
                }
                None => Fields::None,
            },
            (Kind::Erase, _) => {
                let label = tr!("Type {word} to confirm", word = wire!("erase"));
                let typed = cx.new(|cx| TextField::new(label, Breaks::AtEnd, window, cx));
                events.push(cx.observe(&typed, |_, _, cx| cx.notify()));
                events.push(self.submits(&typed, window, cx));
                first = Some(gpui::Focusable::focus_handle(typed.read(cx), cx));
                Fields::Word(typed)
            }
            (Kind::Passphrase(deed), _) => {
                let fields = Passphrase::new(*deed, self.front.vault.failures, window, cx);
                for field in fields.all() {
                    events.push(cx.observe(field, |_, _, cx| cx.notify()));
                    events.push(self.submits(field, window, cx));
                }
                first = fields
                    .all()
                    .next()
                    .map(|field| gpui::Focusable::focus_handle(field.read(cx), cx));
                Fields::Passphrase(fields)
            }
            (Kind::SaveKey(_), _) => {
                let fields = SaveKey::new(self.front.saving.failures, window, cx);
                for field in fields.all() {
                    events.push(cx.observe(field, |_, _, cx| cx.notify()));
                    events.push(self.submits(field, window, cx));
                }
                first = Some(gpui::Focusable::focus_handle(fields.key.read(cx), cx));
                Fields::SaveKey(fields)
            }
            (Kind::Library(kind), _) => {
                let (fields, focus, more) = self.library_fields(window, cx, *kind);
                first = focus.or(first);
                events.extend(more);
                Fields::Library(fields)
            }
            (Kind::Writing(number), _) => {
                let (inputs, focus, more) = self.writing_inputs(*number, window, cx);
                first = focus.or(first);
                events.extend(more);
                Fields::Writing(Box::new(inputs))
            }
            (Kind::Tab(TabQuestion::Title(tab)), _) => {
                let tab = *tab;
                let own = self
                    .front
                    .workspace
                    .tab(tab)
                    .and_then(|it| it.custom_title());
                let text = own.map_or_else(|| self.front.automatic_title(tab), str::to_owned);
                let typed = cx.new(|cx| {
                    TextField::new(tr!("Title"), Breaks::of_name(), window, cx)
                        .text(text)
                        .hint(tr!("Leave it empty for the title the tab has of itself."))
                });
                typed.update(cx, |typed, cx| typed.select_from(0, cx));
                events.push(self.submits(&typed, window, cx));
                first = Some(gpui::Focusable::focus_handle(typed.read(cx), cx));
                Fields::Title(typed)
            }
            (Kind::Tab(TabQuestion::PageSize(tab)), _) => {
                let own = self.front.firestore.page_size(*tab);
                let text = own.map(|size| size.to_string()).unwrap_or_default();
                let hint = tr!(
                    "From {least} to {most}. Leave it empty for the number in Settings, {number}.",
                    least = PAGE_SIZES.start(),
                    most = PAGE_SIZES.end(),
                    number = self.front.preferences().page_size
                );
                let typed = cx.new(|cx| {
                    TextField::new(tr!("Documents on a page"), Breaks::AtEnd, window, cx)
                        .mono()
                        .text(text)
                        .hint(hint)
                });
                typed.update(cx, |typed, cx| typed.select_from(0, cx));
                events.push(self.submits(&typed, window, cx));
                first = Some(gpui::Focusable::focus_handle(typed.read(cx), cx));
                Fields::Title(typed)
            }
            _ => Fields::None,
        };
        let adds = kind == Kind::Add;
        self.dialog = Some(Shown {
            round: self.round(&kind),
            again: false,
            kind,
            dialog,
            cancel,
            confirm: cx.focus_handle().tab_stop(true),
            fields,
            form: None,
            _events: events,
        });
        if adds {
            first = self.first_focus(cx);
        }
        if let Some(first) = first {
            window.focus(&first, cx);
        }
        cx.notify();
    }

    /// Enter in `field` does what the dialog's main button does.
    fn submits(
        &self,
        field: &Entity<TextField>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            field,
            window,
            |this, _, event: &field::Event, window, cx| {
                if *event == field::Event::Submitted {
                    this.confirm_dialog(window, cx);
                }
            },
        )
    }

    /// The title, what is said under it, and the tone.
    fn dialog_words(&self, kind: &Kind) -> (String, String, Tone) {
        let front = &self.front;
        let plain = |title| (title, String::new(), Tone::Neutral);
        match kind {
            Kind::Add => plain(
                front
                    .adding
                    .as_ref()
                    .map(|adding| adding.title().to_owned())
                    .unwrap_or_default(),
            ),
            Kind::Replace(name) => (
                if self.asks_account() {
                    tr!("Give {name} this account?", name = name.as_str())
                } else {
                    tr!("Replace the credential of {name}?", name = name.as_str())
                },
                String::new(),
                Tone::Warning,
            ),
            Kind::Remove(_) => {
                let name = front
                    .home
                    .removing
                    .target
                    .as_ref()
                    .map_or("", |target| target.name.as_str());
                (
                    tr!("Remove {name}?", name = name),
                    tr!(
                        "This removes the connection {name} from this device, with its settings.",
                        name = name
                    ),
                    Tone::Danger,
                )
            }
            Kind::SignOut(_) => (
                tr!(
                    "Sign out {address}?",
                    address = front
                        .accounts
                        .sign_out
                        .target
                        .as_ref()
                        .map(address)
                        .unwrap_or_default()
                ),
                String::new(),
                Tone::Danger,
            ),
            Kind::AddFrom(..) => match &front.accounts.adding.target {
                Some((_, Some(project))) => (
                    tr!("Add {project}", project = project.project_id.shown.as_str()),
                    project
                        .display_name
                        .as_ref()
                        .map(|name| name.shown.clone())
                        .unwrap_or_default(),
                    Tone::Neutral,
                ),
                Some((account, None)) => (
                    tr!("Add a project of {address}", address = address(account)),
                    tr!(
                        "A project {address} can reach, which the listing did not show. \
                         FireCraft tests it before it is saved.",
                        address = address(account)
                    ),
                    Tone::Neutral,
                ),
                None => plain(String::new()),
            },
            Kind::Switch(name) => plain(tr!("Use this account for {name}?", name = name.as_str())),
            Kind::Credential(_) => match &front.editing.credential.target {
                Some((target, CredentialRemoval::Token)) => (
                    tr!("Remove the token of {name}?", name = target.name.as_str()),
                    tr!(
                        "The pasted token is discarded, and every connection that holds it is \
                         removed from this device with its settings:"
                    ),
                    Tone::Danger,
                ),
                // Another connection has the same key saved, so it is not said to be destroyed.
                Some((target, _)) if front.editing.credential.key_stays() => (
                    tr!("Remove the key of {name}?", name = target.name.as_str()),
                    tr!(
                        "The credential with the service account key {principal} is removed, and \
                         every connection that uses it is removed with its settings:",
                        principal = connections::principal(target)
                    ),
                    Tone::Danger,
                ),
                Some((target, _)) => (
                    tr!("Remove the key of {name}?", name = target.name.as_str()),
                    tr!(
                        "The service account key {principal} is destroyed on this device, and \
                         every connection that uses it is removed with its settings:",
                        principal = connections::principal(target)
                    ),
                    Tone::Danger,
                ),
                None => plain(String::new()),
            },
            Kind::Settings(_) => plain(tr!(
                "Settings of {name}",
                name = self.edited().map_or("", |view| self.name_now(view))
            )),
            Kind::Weaken(_)
                if (front.editing.settings.asks.as_ref()).is_some_and(|asks| asks.costs_only()) =>
            {
                (
                    tr!(
                        "Turn on automatic counts for {name}?",
                        name = self.edited().map_or("", |view| view.name.as_str())
                    ),
                    tr!("FireCraft then counts documents without being asked, which costs reads:"),
                    Tone::Warning,
                )
            }
            Kind::Weaken(_) => (
                tr!(
                    "Change how {name} is protected?",
                    name = self.edited().map_or("", |view| view.name.as_str())
                ),
                tr!(
                    "Saving changes what warns you of this project, or what refuses changes to it:"
                ),
                Tone::Warning,
            ),
            Kind::LargeRead(_) => (
                tr!("Read more documents?"),
                self.large_read()
                    .map(|question| {
                        let several = front.workspace.focused_tab();
                        let several = several.and_then(|tab| front.firestore.several(tab.id()));
                        let several = several.filter(|_| question.targets > 1);
                        let billed = several.map_or_else(
                            || {
                                let view = front.connections.known(&question.spot.connection);
                                !view.is_some_and(is_emulator)
                            },
                            |several| self.is_billed(several),
                        );
                        let items = question.read.items;
                        if billed {
                            tr!(
                                "The next page would bring this to {items} documents read, each \
                                 billed as one read. FireCraft asks before it reads that many.",
                                items = items
                            )
                        } else {
                            tr!(
                                "The next page would bring this to {items} documents read. \
                                 FireCraft asks before it reads that many.",
                                items = items
                            )
                        }
                    })
                    .unwrap_or_default(),
                Tone::Warning,
            ),
            Kind::ExpandAll(_) => (
                tr!("Load everything below it?"),
                self.expansion_asked()
                    .map(|asked| expansion_words(asked.sent, asked.due))
                    .unwrap_or_default(),
                Tone::Warning,
            ),
            Kind::Change(changes) => (
                tr!(
                    one: "Change this setting?",
                    other: "Change these {count} settings?",
                    count = changes.len(),
                ),
                String::new(),
                Tone::Warning,
            ),
            Kind::Reset(scope, changes) => {
                let tone = if changes.is_empty() {
                    Tone::Neutral
                } else {
                    Tone::Warning
                };
                (reset_words(*scope, false, true).0, String::new(), tone)
            }
            Kind::Clear(family) => (clear_title(*family), String::new(), Tone::Danger),
            Kind::ExportLog => Self::export_words(),
            Kind::ExportSettings => plain(tr!("What should the settings file hold?")),
            Kind::Erase => (tr!("Erase all data?"), String::new(), Tone::Danger),
            Kind::Import => plain(
                front
                    .data
                    .review
                    .as_ref()
                    .map(|review| importing::title(&review.output, review.name()))
                    .unwrap_or_default(),
            ),
            Kind::Passphrase(deed) => Self::passphrase_words(*deed),
            Kind::Library(kind) => self.library_words(*kind),
            Kind::Writing(number) => self.writing_words(*number),
            Kind::Leaving(_) => self.leaving_words(),
            Kind::Tab(question) => self.tab_words(*question),
            Kind::SaveKey(_) => (
                tr!(
                    "Save the key of {name} on this device?",
                    name = (front.saving.target.as_ref()).map_or("", |view| self.name_now(view))
                ),
                tr!(
                    "FireCraft holds the key in a form it cannot read, so it needs the key file \
                     once more. The key is saved in this browser, protected by your passphrase, \
                     and works again after you unlock it."
                ),
                Tone::Neutral,
            ),
            Kind::Marking(_) => {
                let (title, text) = self.marking_words();
                (title, text, Tone::Warning)
            }
            Kind::Link(_) => (
                tr!("Open this address in your browser?"),
                tr!(
                    "It was found in data or in an answer of a server, not written by FireCraft. \
                     The page learns that you opened it."
                ),
                Tone::Warning,
            ),
            Kind::Group(_) => match &front.editing.arranging.naming {
                Some(Naming::Into(view)) => (
                    tr!("Move {name} to a group", name = view.name.as_str()),
                    tr!("Groups are one level deep, and a connection is in one group at most."),
                    Tone::Neutral,
                ),
                Some(Naming::Rename(group)) => (
                    tr!("Rename the group {group}", group = group.as_str()),
                    tr!("Its connections stay in it, in their order."),
                    Tone::Neutral,
                ),
                None => plain(String::new()),
            },
        }
    }

    const fn edited(&self) -> Option<&ConnectionView> {
        self.front.editing.settings.target.as_ref()
    }

    pub(super) fn cancel_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &self.dialog else {
            return;
        };
        if let Kind::Library(kind) = shown.kind {
            self.cancel_library(kind, window, cx);
            return;
        }
        let front = &mut self.front;
        match &shown.kind {
            // Done above.
            Kind::Library(_) => {}
            Kind::Writing(number) => {
                let deed = WriteDeed::Answer(*number, Answer::No);
                let action = Action::Firestore(Reading::Write(deed));
                self.front.perform(action, self.class);
            }
            Kind::Leaving(number) => front.answer_leaving(*number, Leave::Stay),
            Kind::Tab(_) => front.leave_tab_question(),
            Kind::Add => front.leave_adding(),
            Kind::Replace(_) => front.with_adding(|adding, _| adding.keep_credential()),
            Kind::Remove(_) => front.home.cancel_remove(),
            Kind::SignOut(_) => front.accounts.cancel_sign_out(),
            Kind::AddFrom(..) => front.accounts.cancel_add(),
            Kind::Switch(_) => front.overview.cancel_switch(),
            Kind::Credential(_) => front.editing.credential.cancel(),
            Kind::Settings(_) => front.editing.settings.close(),
            Kind::Weaken(_) => front.editing.settings.cancel_confirmation(),
            Kind::Group(_) => front.editing.arranging.naming = None,
            Kind::Marking(_) => front.marking.asked = None,
            Kind::Link(_) => front.links.leave(),
            Kind::SaveKey(_) => front.saving.cancel(),
            Kind::Change(_) => front.cancel_change(),
            Kind::Reset(..) => front.resetting.cancel(),
            Kind::Clear(_) => front.data.clear = None,
            Kind::ExportLog => front.data.log = None,
            Kind::ExportSettings => front.data.export = None,
            Kind::Erase => front.data.erase = None,
            Kind::Import => front.data.review = None,
            Kind::Passphrase(_) => front.vault.cancel(),
            Kind::LargeRead(asker) => {
                let answer = Reading::Answer(asker.clone(), false);
                self.front.perform(Action::Firestore(answer), self.class);
            }
            Kind::ExpandAll(tab) => {
                let answer = Reading::Tree(*tab, TreeDeed::GoOn(false));
                self.front.perform(Action::Firestore(answer), self.class);
            }
        }
        self.settle(window, cx);
    }

    /// Why the question of the dialog cannot be answered with yes now: the connection that it is
    /// about is not there (LOC-015). What was typed and read stays until it is again.
    fn why_not_answered(&self, kind: &Kind) -> Option<String> {
        let front = &self.front;
        let id = match kind {
            Kind::Remove(id) | Kind::Credential(id) | Kind::Settings(id) | Kind::Weaken(id) => id,
            Kind::Marking(on) => &on.connection,
            Kind::Switch(_) => &front.overview.switch.as_ref()?.connection,
            Kind::Group(_) => match front.editing.arranging.naming.as_ref()? {
                Naming::Into(view) => &view.id,
                Naming::Rename(_) => return None,
            },
            _ => return None,
        };
        let why = front.connections.view(id).err()?;
        Some(if front.connections.unread(id).is_some() {
            tr!(
                "{why} This can be done once it can be read again.",
                why = why
            )
        } else {
            why
        })
    }

    /// Does what the main button of the dialog says.
    fn confirm_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.dialog.as_ref();
        if shown.is_some_and(|shown| self.why_not_answered(&shown.kind).is_some()) {
            return;
        }
        // The press, or the key, was meant for the question as it was before.
        if shown.is_some_and(|shown| shown.again) && dialog::is_new(window, cx) {
            return;
        }
        if matches!(&self.dialog, Some(shown) if shown.kind == Kind::Add) {
            self.confirm_adding(window, cx);
            return;
        }
        if matches!(&self.dialog, Some(shown) if matches!(shown.kind, Kind::Library(_))) {
            self.confirm_library(window, cx);
            return;
        }
        let Some(shown) = &mut self.dialog else {
            return;
        };
        let front = &mut self.front;
        let engine = front.engine.clone();
        match (&shown.kind, &mut shown.fields) {
            (Kind::Replace(_), _) => front.with_adding(|adding, front| adding.replace(front)),
            (Kind::Remove(_), _) => front.home.remove(&engine),
            (Kind::SignOut(_), _) => front.accounts.sign_out(&engine),
            (Kind::AddFrom(..), Fields::Project { typed, tag }) => {
                if let Some(tag) = tag.and_then(|tag| TAGS.get(tag)) {
                    let typed = typed.read(cx).value().to_owned();
                    front.accounts.add(&engine, &typed, *tag);
                }
            }
            (Kind::Switch(_), _) => front.overview.confirm_switch(&engine),
            (Kind::Credential(_), _) => front.editing.credential.remove(&engine),
            (Kind::Settings(_), Fields::Settings(settings)) => {
                let form = settings.filled(cx);
                settings.told = None;
                front.editing.settings.save(&engine, &form);
            }
            (Kind::Weaken(_), _) => front.editing.settings.confirm(&engine),
            (Kind::Marking(_), _) => front.marking.confirm(&engine),
            (Kind::Link(number), _) => front.open_link(*number),
            (Kind::SaveKey(_), Fields::SaveKey(fields)) => fields.send(front, window, cx),
            (Kind::Change(shown), _) => {
                front.confirm_change(shown);
            }
            (Kind::Reset(..), _) => front.confirm_reset(),
            (Kind::Clear(_), _) => front.data.confirm_clear(&engine),
            (Kind::ExportLog, _) => front.export_log(),
            (Kind::ExportSettings, _) => front.export_settings(),
            (Kind::Erase, Fields::Word(typed)) => {
                let typed = typed.read(cx).value().to_owned();
                front.data.confirm_erase(&engine, &typed);
            }
            (Kind::Import, _) => front.data.confirm_import(&engine),
            (Kind::Passphrase(deed), Fields::Passphrase(fields)) => {
                fields.send(*deed, &mut front.vault, &engine, window, cx);
            }
            (Kind::Tab(TabQuestion::PageSize(_)), Fields::Title(typed)) => {
                let error = front.set_page_size(typed.read(cx).value()).err();
                typed.update(cx, |typed, cx| typed.set_error(error.map(Into::into), cx));
            }
            (Kind::Tab(TabQuestion::Title(_)), Fields::Title(typed)) => {
                front.rename_tab(typed.read(cx).value());
            }
            (Kind::LargeRead(asker), _) => {
                let answer = Reading::Answer(asker.clone(), true);
                front.perform(Action::Firestore(answer), self.class);
            }
            (Kind::ExpandAll(tab), _) => {
                let answer = Reading::Tree(*tab, TreeDeed::GoOn(true));
                front.perform(Action::Firestore(answer), self.class);
            }
            (
                Kind::Group(_),
                Fields::Group {
                    typed,
                    others,
                    chosen,
                    error,
                },
            ) => {
                let name = others
                    .get(*chosen)
                    .cloned()
                    .unwrap_or_else(|| typed.read(cx).value().trim().to_owned());
                if name.is_empty() {
                    let missing = tr!("Give the group a name.");
                    *error = Some(missing.clone());
                    typed.update(cx, |typed, cx| {
                        typed.set_error(Some(missing.into()), cx);
                        typed.focus(window, cx);
                    });
                } else {
                    front
                        .editing
                        .arranging
                        .name(&engine, front.connections.listed(), &name);
                }
            }
            _ => {}
        }
        self.settle(window, cx);
    }

    /// The open dialog as it is drawn.
    pub(super) fn dialog_layer(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shown = self.dialog.as_ref()?;
        if shown.kind == Kind::Add {
            let content = self.adding_body(theme, window, cx).into_any_element();
            let actions = self.adding_actions(&shown.cancel, cx);
            return Some(
                dialog::layer(&shown.dialog, Some(content), actions)
                    .width(theme.widths.form)
                    .on_files(cx.listener(
                        |this: &mut Self, paths: &gpui::ExternalPaths, window, cx| {
                            this.take_drop(paths, window, cx);
                        },
                    ))
                    .into_any_element(),
            );
        }
        let own = match (&shown.kind, &shown.fields) {
            (Kind::Writing(number), Fields::Writing(inputs)) => {
                Some(self.writing_layer(*number, inputs, &shown.cancel, theme, cx))
            }
            (Kind::Leaving(number), _) => {
                Some(self.leaving_layer(*number, &shown.cancel, theme, cx))
            }
            (Kind::Tab(TabQuestion::Connection(tab)), _) => {
                Some(self.connections_layer(*tab, &shown.cancel, theme, window, cx))
            }
            _ => None,
        };
        if let Some((content, actions)) = own {
            let layer = dialog::layer(&shown.dialog, Some(content.into_any_element()), actions);
            return Some(layer.width(theme.widths.form).into_any_element());
        }
        let (content, confirm) = self.dialog_body(shown, theme, cx);
        let away = self.why_not_answered(&shown.kind);
        let confirm = guarded(confirm, away.as_deref()).focus(shown.confirm.clone());
        let content = content.children(away.as_deref().map(|why| {
            div().id("away").w_full().child(banner(
                "not-answered",
                Status::Warning,
                why,
                Vec::new(),
                theme,
            ))
        }));
        let (kind, round) = (shown.kind.clone(), shown.round);
        let cancel = Button::new("cancel", tr!("Cancel"))
            .focus(shown.cancel.clone())
            .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
        let saves_key = matches!(shown.kind, Kind::SaveKey(_));
        let too_late = saves_key
            .then(|| self.front.saving.cannot_cancel())
            .flatten();
        let actions = vec![
            guarded(cancel, too_late.as_deref()).into_any_element(),
            confirm
                .on_click(cx.listener(move |this, _, window, cx| {
                    // A press on what was drawn before another question took its place, or before
                    // the same one was asked anew, answers nothing.
                    let shown = this.dialog.as_ref();
                    if shown.is_some_and(|shown| shown.kind == kind && shown.round == round) {
                        this.confirm_dialog(window, cx);
                    }
                }))
                .into_any_element(),
        ];
        let layer = dialog::layer(&shown.dialog, Some(content.into_any_element()), actions);
        let form = matches!(
            shown.kind,
            Kind::Settings(_)
                | Kind::AddFrom(..)
                | Kind::Import
                | Kind::Library(
                    library::Kind::Ask(_) | library::Kind::Save(_) | library::Kind::Choose(_)
                )
        );
        Some(
            if form {
                layer.width(theme.widths.form)
            } else {
                layer
            }
            .into_any_element(),
        )
    }

    /// What stands between the title and the buttons, and the main button.
    fn dialog_body(&self, shown: &Shown, theme: &Theme, cx: &mut Context<Self>) -> (Div, Button) {
        let c = theme.colors;
        let front = &self.front;
        let body = || {
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.m)
        };
        let text = |text: &str| say(text, Type::Small, c.text, theme);
        let danger = |label: String| Button::new("confirm", label).kind(Look::Danger);
        let main = |label: String| Button::new("confirm", label).kind(Look::Primary);
        match &shown.kind {
            // Drawn by `adding`, by `writing` and by `tabs`.
            Kind::Add
            | Kind::Writing(_)
            | Kind::Leaving(_)
            | Kind::Tab(TabQuestion::Connection(_)) => (body(), main(String::new())),
            Kind::Tab(question @ (TabQuestion::Title(_) | TabQuestion::PageSize(_))) => {
                let typed = match &shown.fields {
                    Fields::Title(typed) => Some(typed.clone()),
                    _ => None,
                };
                let label = match question {
                    TabQuestion::PageSize(_) => tr!("Set the page size"),
                    _ => tr!("Rename"),
                };
                (body().children(typed), main(label))
            }
            Kind::Replace(_) => {
                let stacked = self.class == LayoutClass::Compact;
                let asked = front.adding.as_ref().and_then(|adding| adding.confirms());
                (
                    asked.map_or_else(body, |(view, check)| {
                        replace_body(view, check, stacked, body(), theme)
                            .children(self.old_key(check.old_key.as_ref(), theme))
                    }),
                    danger(if self.asks_account() {
                        tr!("Test and use this account")
                    } else {
                        tr!("Replace the credential")
                    }),
                )
            }
            Kind::Remove(_) => {
                let removing = &front.home.removing;
                let ready = matches!(removing.statement, Some(Load::Ready(_)));
                let content = body()
                    .children(removing.target.as_ref().map(|target| named(target, theme)))
                    .map(|el| match &removing.statement {
                        None | Some(Load::Loading) => el.child(loading(
                            "statement",
                            &tr!("Reading what removing it would do"),
                            theme,
                        )),
                        Some(Load::Failed(report)) => {
                            el.child(failure("statement", report, Vec::new(), theme))
                        }
                        Some(Load::Ready(removal)) => el
                            .child(text(&removal.sentence()))
                            .child(text(&tr!(
                                "The queries, names and usage remembered for it, and its open \
                                 tabs, go too."
                            )))
                            .children(removal.saved.sentences().iter().map(|said| text(said)))
                            .child(text(&tr!("This cannot be undone.")))
                            .child(
                                Toggle::checkbox(
                                    "delete-activity",
                                    tr!("Delete its entries in the activity log too"),
                                    removing.delete_activity,
                                )
                                .on_change(cx.processor(
                                    |this: &mut Self, on: bool, _, cx| {
                                        this.front.home.removing.delete_activity = on;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(say(
                                &tr!("Otherwise they stay in the log until they expire."),
                                Type::Caption,
                                c.text_secondary,
                                theme,
                            )),
                    });
                let wait = (!ready).then(|| tr!("Wait until it says what is removed."));
                (
                    content,
                    guarded(
                        danger(tr!("Remove connection")).icon(Icon::Trash),
                        wait.as_deref(),
                    ),
                )
            }
            Kind::SignOut(_) => self.sign_out_body(theme, body(), danger(tr!("Sign out"))),
            Kind::AddFrom(..) => self.add_from_body(shown, theme, body(), cx),
            Kind::Switch(name) => {
                let switch = front.overview.switch.as_ref();
                let step = switch.map(|switch| &switch.step);
                let of = switch.and_then(|it| front.connections.known(&it.connection));
                let content = match step {
                    Some(SwitchStep::Confirm { principal, account }) => body()
                        .children(of.map(|view| named(view, theme)))
                        .child(text(&tr!(
                            "{name} was confirmed for the account {principal}, and the Google \
                             Cloud CLI is now signed in to {account}.",
                            name = name.as_str(),
                            principal = principal.shown.as_str(),
                            account = account.shown.as_str()
                        )))
                        .child(facts(
                            &[
                                (
                                    tr!("Connection's account"),
                                    principal.details.clone(),
                                    Type::MonoSmall,
                                ),
                                (
                                    tr!("Google Cloud CLI signed in to"),
                                    account.details.clone(),
                                    Type::MonoSmall,
                                ),
                            ],
                            true,
                            theme,
                        ))
                        .child(text(&tr!(
                            "Using this account makes {account} the connection's account: \
                             FireCraft then uses its tokens, with what that account is allowed to \
                             reach, and no longer uses a token of {principal}. Nothing else of \
                             the connection changes, and FireCraft keeps no credential of either \
                             account.",
                            principal = principal.shown.as_str(),
                            account = account.shown.as_str()
                        ))),
                    Some(SwitchStep::Saving(_)) => {
                        body().child(loading("switching", &tr!("Switching the account"), theme))
                    }
                    _ => body().child(loading("reading", &tr!("Reading both accounts"), theme)),
                };
                let wait = (!matches!(step, Some(SwitchStep::Confirm { .. })))
                    .then(|| tr!("Wait until both accounts are read."));
                (
                    content,
                    guarded(main(tr!("Use this account")), wait.as_deref()),
                )
            }
            Kind::Credential(_) => {
                let flow = &front.editing.credential;
                let removal = flow
                    .target
                    .as_ref()
                    .map_or(CredentialRemoval::Key, |(_, removal)| *removal);
                let ready = flow.is_told();
                let content = body().map(|el| match &flow.users {
                    Some(Load::Failed(report)) => {
                        el.child(failure("statement", report, Vec::new(), theme))
                    }
                    Some(Load::Ready(users)) if ready => el
                        .children(users.iter().map(|user| match user {
                            User::Listed(view) => named(view, theme).into_any_element(),
                            User::Unlisted(going) => {
                                goes(going, &unread(&going.name), theme).into_any_element()
                            }
                        }))
                        .child(text(&if flow.key_stays() {
                            tr!(
                                one: "{count} connection is removed with the credential. This cannot be undone.",
                                other: "{count} connections are removed with the credential. This cannot be undone.",
                                count = users.len(),
                            )
                        } else {
                            tr!(
                                one: "{count} connection is removed, and the credential is destroyed. This cannot be undone.",
                                other: "{count} connections are removed, and the credential is destroyed. This cannot be undone.",
                                count = users.len(),
                            )
                        }))
                        .children(
                            flow.saved
                                .map(SavedWith::sentences)
                                .into_iter()
                                .flatten()
                                .map(|said| text(&said)),
                        ),
                    _ => el.child(loading(
                        "statement",
                        &tr!("Reading what removing it would do"),
                        theme,
                    )),
                });
                let wait = (!ready).then(|| tr!("Wait until it says what is removed."));
                (
                    content,
                    guarded(danger(removal.action()).icon(Icon::Trash), wait.as_deref()),
                )
            }
            Kind::LargeRead(_) => (
                body().map(|el| match self.large_read() {
                    Some(question) => el
                        .children(
                            front
                                .connections
                                .known(&question.spot.connection)
                                .filter(|_| question.targets == 1)
                                .map(|view| named(view, theme)),
                        )
                        .child(facts(
                            &read_facts(&question),
                            self.class == LayoutClass::Compact,
                            theme,
                        ))
                        .child(text(&tr!(
                            "If you go on, FireCraft asks again above {items} documents.",
                            items = question.read.up_to
                        ))),
                    None => el,
                }),
                main(tr!("Read on")),
            ),
            Kind::ExpandAll(_) => (
                body().map(|el| match self.expansion_asked() {
                    Some(asked) => {
                        let spot = front.spot_of(asked.tab);
                        let view = spot.and_then(|spot| front.connections.known(&spot.connection));
                        el.children(view.map(|view| named(view, theme)))
                            .child(text(&tr!(
                                "If you go on, FireCraft asks again before it has sent more than \
                                 {requests} requests for this. You can stop it at any time, and \
                                 what was loaded stays.",
                                requests = number(asked.up_to)
                            )))
                    }
                    None => el,
                }),
                main(tr!("Load everything")),
            ),
            Kind::Settings(_) => {
                let saving = front.editing.settings.is_saving();
                let save = main(tr!("Save")).usable(if saving { Use::Busy } else { Use::Ready });
                (self.settings_body(shown, theme, body(), cx), save)
            }
            Kind::Weaken(_) => {
                let flow = &front.editing.settings;
                let back = tr!("You can change this back in the connection's settings.");
                let others = flow.saved_with_it();
                let note = if others.is_empty() {
                    back
                } else {
                    tr!(
                        "{back} Saved with it: {settings}.",
                        back = back,
                        settings = others.join(", ")
                    )
                };
                let changes = flow.asks.iter().flat_map(|asks| &asks.changes);
                let costs = flow.asks.as_ref().and_then(|asks| asks.costs.as_deref());
                (
                    body()
                        .children(changes.map(|change| say(change, Type::Button, c.text, theme)))
                        .children(self.edited().map(|view| named(view, theme)))
                        .children(costs.map(text))
                        .child(text(&note)),
                    main(tr!("Save settings")),
                )
            }
            Kind::Group(_) => self.group_body(shown, body(), cx),
            Kind::Marking(_) => self.marking_body(body(), theme),
            Kind::Link(_) => self.link_body(body(), theme),
            Kind::SaveKey(_) => match &shown.fields {
                Fields::SaveKey(fields) => self.save_key_body(fields, body(), theme, cx),
                _ => (body(), main(String::new())),
            },
            Kind::Change(_) => self.change_body(body(), theme, cx),
            Kind::Reset(scope, _) => self.reset_body(*scope, body(), theme),
            Kind::Clear(family) => self.clear_body(*family, body(), theme, cx),
            Kind::ExportLog => self.export_body(body(), theme, cx),
            Kind::ExportSettings => self.export_settings_body(body(), theme, cx),
            Kind::Erase => match &shown.fields {
                Fields::Word(typed) => self.erase_body(typed, body(), theme, cx),
                _ => (body(), danger(String::new())),
            },
            Kind::Import => self.import_body(body(), theme, cx),
            Kind::Passphrase(deed) => match &shown.fields {
                Fields::Passphrase(fields) => {
                    self.passphrase_body(*deed, fields, body(), theme, cx)
                }
                _ => (body(), main(String::new())),
            },
            Kind::Library(kind) => match &shown.fields {
                Fields::Library(fields) => self.library_body(*kind, fields, body(), theme, cx),
                _ => (body(), main(String::new())),
            },
        }
    }

    /// Forgets what was typed once an attempt failed, and lets nothing be typed during one.
    fn sync_passphrase(&mut self, cx: &mut Context<Self>) {
        let failures = self.front.vault.failures;
        let working = self.front.vault.is_working();
        if let Some(Fields::Passphrase(fields)) =
            self.dialog.as_mut().map(|shown| &mut shown.fields)
        {
            fields.sync(failures, working, cx);
        }
    }

    /// Empties the fields for the key after a failed attempt, and lets nothing be typed during
    /// one.
    fn sync_save_key(&mut self, cx: &mut Context<Self>) {
        let failures = self.front.saving.failures;
        let working = self.front.saving.is_working();
        let shown = self.dialog.as_mut().map(|shown| &mut shown.fields);
        if let Some(Fields::SaveKey(fields)) = shown {
            fields.sync(failures, working, cx);
        }
    }

    fn sign_out_body(&self, theme: &Theme, body: Div, confirm: Button) -> (Div, Button) {
        let sign_out = &self.front.accounts.sign_out;
        let text = |text: &str| say(text, Type::Small, theme.colors.text, theme);
        let who = sign_out.target.as_ref().map(address).unwrap_or_default();
        let statement = match &sign_out.statement {
            Some(Load::Ready(statement)) if sign_out.going.is_some() => statement,
            other => {
                let body = match other {
                    Some(Load::Failed(report)) => {
                        body.child(failure("statement", report, Vec::new(), theme))
                    }
                    _ => body.child(loading(
                        "statement",
                        &tr!("Reading what signing out would do"),
                        theme,
                    )),
                };
                return (
                    body,
                    confirm.disabled(tr!("Wait until it says what signing out does.")),
                );
            }
        };
        let connections = &self.front.connections;
        let going = sign_out.going.iter().flatten().map(|going| {
            if connections.get(&going.connection).is_some() {
                goes(going, &going.name, theme)
            } else {
                goes(going, &unread(&going.name), theme)
            }
        });
        // What the engine cannot read either is not among them.
        let missed = connections.misses_some().then(|| {
            tr!(
                "Some of the saved connections cannot be read now. One that uses this account is \
                 removed with it as well, or needs a sign-in once it can be read again."
            )
        });
        let google = if statement.revokes {
            tr!(
                "FireCraft asks Google to end its access for {address} first. That \
                 ends every sign-in of this account with any client of the same \
                 Google Cloud project, on any device.",
                address = who.as_str()
            )
        } else {
            tr!(
                "Google has already ended the access of {address}, so nothing is \
                 sent to Google.",
                address = who.as_str()
            )
        };
        let others = (statement.others > 0).then(|| {
            tr!(
                one: "FireCraft holds {count} other sign-in of this account, with \
                      another client: it ends too if its client belongs to the same \
                      Google Cloud project.",
                other: "FireCraft holds {count} other sign-ins of this account, with \
                        other clients: each ends too if its client belongs to the \
                        same Google Cloud project.",
                count = statement.others,
            )
        });
        let removed = if statement.connections == 0 {
            tr!("No connection uses this account.")
        } else {
            tr!(
                one: "{count} connection is removed with it:",
                other: "{count} connections are removed with it:",
                count = statement.connections,
            )
        };
        (
            body.child(text(&google))
                .children(others.map(|others| text(&others)))
                .child(text(&removed))
                .children(going)
                .children(missed.map(|missed| text(&missed)))
                .children(statement.saved.sentences().iter().map(|said| text(said)))
                .child(text(&tr!(
                    "Its sign-in is destroyed on this device whatever Google answers. This \
                     cannot be undone."
                ))),
            confirm,
        )
    }

    fn add_from_body(
        &self,
        shown: &Shown,
        theme: &Theme,
        body: Div,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let c = theme.colors;
        let adding = &self.front.accounts.adding;
        let add = Button::new("confirm", tr!("Add and open")).kind(Look::Primary);
        let (Some((account, project)), Fields::Project { typed, tag }) =
            (&adding.target, &shown.fields)
        else {
            return (body, add);
        };
        let running = adding.is_running();
        let content = body
            .children(
                adding
                    .problem
                    .as_ref()
                    .map(|problem| failure("problem", problem, Vec::new(), theme)),
            )
            .map(|el| match project {
                Some(project) => el
                    .child(say(
                        &project.project_id.details,
                        Type::Mono,
                        c.text_secondary,
                        theme,
                    ))
                    .child(say(
                        &tr!(
                            "It becomes a connection that uses {address}'s sign-in.",
                            address = address(account)
                        ),
                        Type::Small,
                        c.text,
                        theme,
                    )),
                None => el.child(typed.clone()),
            })
            .child(self.tag_choice(&TAGS, *tag, theme, cx))
            .when(running, |el| {
                el.child(loading("adding", &tr!("Adding the project"), theme))
            });
        let missing = if project.is_none() && typed.read(cx).is_blank() {
            Some(tr!("Enter the project ID first."))
        } else if tag.is_none() {
            Some(tr!("Choose an environment tag first."))
        } else {
            None
        };
        let add = if running {
            add.usable(Use::Busy)
        } else {
            guarded(add, missing.as_deref())
        };
        (content, add)
    }

    /// The environment tags to choose from. None is chosen for the user (SEC-051).
    fn tag_choice(
        &self,
        tags: &[Environment],
        chosen: Option<usize>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        labelled(
            &tr!("Environment"),
            environments(
                tags.iter().map(|tag| environment_of(*tag)),
                chosen,
                self.class,
            )
            .on_choose(cx.processor(|this: &mut Self, at: usize, _, cx| {
                match this.dialog.as_mut().map(|shown| &mut shown.fields) {
                    Some(Fields::Project { tag, .. }) => *tag = Some(at),
                    Some(Fields::Settings(settings)) => settings.form.tag = at,
                    _ => {}
                }
                cx.notify();
            })),
            self.class == LayoutClass::Compact,
            theme,
        )
    }

    fn group_fields(&self, window: &mut Window, cx: &mut Context<Self>) -> Fields {
        let naming = self.front.editing.arranging.naming.as_ref();
        let (label, text, others) = match naming {
            Some(Naming::Into(view)) => (
                tr!("Name of the new group"),
                String::new(),
                groups(self.front.connections.listed())
                    .into_iter()
                    .filter(|group| view.group.as_ref() != Some(group))
                    .collect(),
            ),
            Some(Naming::Rename(group)) => (tr!("Name of the group"), group.clone(), Vec::new()),
            None => Default::default(),
        };
        Fields::Group {
            typed: cx.new(|cx| TextField::new(label, Breaks::of_name(), window, cx).text(text)),
            chosen: others.len(),
            others,
            error: None,
        }
    }

    fn group_body(&self, shown: &Shown, body: Div, cx: &mut Context<Self>) -> (Div, Button) {
        let renames = matches!(self.front.editing.arranging.naming, Some(Naming::Rename(_)));
        let confirm = Button::new("confirm", if renames { tr!("Rename") } else { tr!("Move") })
            .kind(Look::Primary);
        let Fields::Group {
            typed,
            others,
            chosen,
            ..
        } = &shown.fields
        else {
            return (body, confirm);
        };
        let choice = (!others.is_empty()).then(|| {
            let items = others
                .iter()
                .enumerate()
                .map(|(at, group)| Item::new(at.to_string(), group.clone()).icon(Icon::Folder))
                .chain([Item::new("new", tr!("A new group")).icon(Icon::Plus)])
                .collect();
            Choice::radios("group-choice", tr!("Group"), items, Some(*chosen)).on_choose(
                cx.processor(|this: &mut Self, at: usize, _, cx| {
                    if let Some(Fields::Group { chosen, .. }) =
                        this.dialog.as_mut().map(|shown| &mut shown.fields)
                    {
                        *chosen = at;
                    }
                    cx.notify();
                }),
            )
        });
        let new = *chosen >= others.len();
        (
            body.children(choice)
                .when(new, |el| el.child(typed.clone())),
            confirm,
        )
    }

    fn settings_fields(
        &self,
        view: &ConnectionView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Settings, Vec<Subscription>) {
        let form = Form::of(view);
        let mut field = |label: String, text: &str, hint: String, breaks: Breaks| {
            let text = text.to_owned();
            cx.new(|cx| {
                TextField::new(label, breaks, window, cx)
                    .text(text)
                    .hint(hint)
                    .beside()
            })
        };
        let name = field(
            Field::Name.label(),
            &form.name,
            String::new(),
            Breaks::of_name(),
        );
        let database = field(
            Field::Database.label(),
            &form.database,
            tr!("The Firestore database opened first."),
            Breaks::of_path(),
        );
        let quota_project = field(
            tr!("Quota project ID"),
            &form.quota_project,
            String::new(),
            Breaks::of_path(),
        );
        let concurrency = field(
            Field::Concurrency.label(),
            &form.concurrency,
            tr!("How many requests it sends at once: 1 to 64."),
            Breaks::AtEnd,
        );
        let notes = cx.new(|cx| {
            TextField::new(Field::Notes.label(), Breaks::Kept, window, cx)
                .text(form.notes.clone())
                .hint(tr!(
                    "Free text, for you. An exported settings file holds it too."
                ))
                .beside()
                .prose()
        });
        let options = std::iter::once(0)
            .chain(COLOURS)
            .map(|colour| select::Choice::new(colour_name(colour)))
            .collect();
        let chosen = colour_place(form.colour).map_or(0, |place| place.saturating_add(1));
        let colour =
            cx.new(|cx| Select::new(Field::Colour.label(), options, Some(chosen), cx).beside());
        let mut events = vec![
            cx.subscribe(&colour, |this, _, event: &select::Chosen, cx| {
                if let Some(Fields::Settings(settings)) =
                    this.dialog.as_mut().map(|shown| &mut shown.fields)
                {
                    settings.form.colour = event
                        .0
                        .checked_sub(1)
                        .and_then(|place| COLOURS.get(place).copied())
                        .unwrap_or_default();
                    cx.notify();
                }
            }),
        ];
        for field in [&name, &database, &quota_project, &concurrency] {
            events.push(self.submits(field, window, cx));
        }
        (
            Settings {
                form,
                name,
                colour,
                database,
                quota_project,
                concurrency,
                notes,
                told: None,
            },
            events,
        )
    }

    /// Puts what was refused, and whether the form can be changed now, on its fields. The one that
    /// is refused takes the focus once (CON-060).
    fn sync_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Fields::Settings(settings)) = self.dialog.as_mut().map(|shown| &mut shown.fields)
        else {
            return;
        };
        let flow = &self.front.editing.settings;
        for (field, shown) in [
            (Field::Name, &settings.name),
            (Field::Database, &settings.database),
            (Field::Quota, &settings.quota_project),
            (Field::Concurrency, &settings.concurrency),
            (Field::Notes, &settings.notes),
        ] {
            let error = flow
                .refusal
                .as_ref()
                .and_then(|refusal| refusal.on(field))
                .map(Into::into);
            let usable = if flow.is_saving() {
                Use::Disabled(tr!("Wait until the settings are saved.").into())
            } else {
                Use::Ready
            };
            shown.update(cx, |shown, cx| {
                shown.set_error(error, cx);
                shown.set_usable(usable, cx);
            });
        }
        if settings.told == flow.refusal {
            return;
        }
        settings.told.clone_from(&flow.refusal);
        let refused = flow.refusal.as_ref().and_then(|refusal| refusal.field);
        let field = match refused {
            Some(Field::Name) => &settings.name,
            Some(Field::Database) => &settings.database,
            Some(Field::Quota) if settings.form.quota == Quota::Another => &settings.quota_project,
            Some(Field::Concurrency) => &settings.concurrency,
            Some(Field::Notes) => &settings.notes,
            // The rest is chosen from what there is.
            _ => return,
        };
        field.update(cx, |field, cx| field.focus(window, cx));
    }

    fn settings_body(
        &self,
        shown: &Shown,
        theme: &Theme,
        body: Div,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = theme.colors;
        let (Some(view), Fields::Settings(settings)) = (self.edited(), &shown.fields) else {
            return body;
        };
        let form = &settings.form;
        let note = |text: &str| say(text, Type::Caption, c.text_secondary, theme);
        let stacked = self.class == LayoutClass::Compact;
        let refusal = self.front.editing.settings.refusal.as_ref().map(|refusal| {
            banner(
                "refusal",
                Status::Danger,
                &refusal.sentence,
                Vec::new(),
                theme,
            )
        });
        let emulator = view.method == MethodName::Emulator;
        let tag = form.tag(view);
        let warned = if tag == view.environment {
            None
        } else if tag == Environment::Production {
            Some(tr!(
                "Saving marks it Production: its tag and colour warn wherever its data is shown."
            ))
        } else if view.environment == Environment::Production {
            Some(tr!(
                "Saving takes away the Production tag: its data is no longer shown with that \
                 warning."
            ))
        } else {
            None
        };
        let unlocked = (view.read_only && !form.read_only).then(|| {
            tr!(
                "Saving turns read-only off: FireCraft then sends the changes you make to this \
                 project."
            )
        });
        let environment = if emulator {
            labelled(
                &tr!("Environment"),
                div()
                    .min_h(theme.control)
                    .flex()
                    .items_center()
                    .child(environment_tag(environment_of(tag))),
                stacked,
                theme,
            )
        } else {
            self.tag_choice(&REAL_TAGS, Some(form.tag), theme, cx)
        };
        let read_only = Toggle::checkbox(
            "read-only",
            tr!("Read-only: refuse every change to this project's data"),
            form.read_only,
        )
        .on_change(cx.processor(|this: &mut Self, on: bool, _, cx| {
            this.edit(|form| form.read_only = on, cx);
        }));
        let mut requests = vec![settings.database.clone().into_any_element()];
        if takes_quota(view) {
            requests.push(
                self.quota_choice(view, form.quota, theme, cx)
                    .into_any_element(),
            );
            if form.quota == Quota::Another {
                requests.push(settings.quota_project.clone().into_any_element());
            }
        }
        requests.push(settings.concurrency.clone().into_any_element());
        let counts = Toggle::checkbox(
            "automatic-counts",
            tr!("Automatic counts: count documents without being asked"),
            form.automatic_counts,
        )
        .on_change(cx.processor(|this: &mut Self, on: bool, _, cx| {
            this.edit(|form| form.automatic_counts = on, cx);
        }));
        requests.push(
            div()
                .flex()
                .flex_col()
                .gap(theme.space.xs)
                .child(counts)
                .child(note(&counts_cost(view)))
                .into_any_element(),
        );
        let connection = [
            settings.name.clone().into_any_element(),
            settings.colour.clone().into_any_element(),
            environment.into_any_element(),
            read_only.into_any_element(),
            settings.notes.clone().into_any_element(),
        ];
        body.gap(theme.space.l)
            .children(refusal)
            .child(
                titled(&tr!("Connection"), rows_of(connection, theme), theme)
                    .when(emulator, |el| {
                        el.child(note(&tr!("An emulator connection is always Local.")))
                    })
                    .children(warned.map(|warned| note(&warned)))
                    .children(unlocked.map(|unlocked| note(&unlocked))),
            )
            .child(
                titled(&tr!("Requests"), rows_of(requests, theme), theme).when(
                    takes_quota(view),
                    |el| {
                        el.child(note(&tr!(
                            "Requests made with a user's credentials name a project that Google \
                             counts them against."
                        )))
                    },
                ),
            )
            .child(
                titled(
                    &tr!("Fixed"),
                    facts(
                        &[
                            (tr!("Project"), view.project_id.clone(), Type::MonoSmall),
                            (tr!("Hosts"), hosts(view), Type::MonoSmall),
                        ],
                        stacked,
                        theme,
                    ),
                    theme,
                )
                .child(note(&tr!(
                    "The project and the hosts are fixed when a connection is created, so that its \
                     requests never go anywhere else. To reach another project, add a connection \
                     for it."
                ))),
            )
    }

    fn edit(&mut self, change: impl FnOnce(&mut Form), cx: &mut Context<Self>) {
        if let Some(Fields::Settings(settings)) =
            self.dialog.as_mut().map(|shown| &mut shown.fields)
        {
            change(&mut settings.form);
            cx.notify();
        }
    }

    fn quota_choice(
        &self,
        view: &ConnectionView,
        chosen: Quota,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut quotas = vec![
            (
                Quota::Own,
                tr!(
                    "This connection's project ({project})",
                    project = view.project_id.as_str()
                ),
            ),
            (Quota::Another, tr!("Another project")),
        ];
        if view.method == MethodName::GoogleSignIn {
            quotas.push((Quota::Nothing, tr!("None: send no quota project")));
        }
        let at = quotas.iter().position(|(quota, _)| *quota == chosen);
        let kinds: Vec<Quota> = quotas.iter().map(|(quota, _)| *quota).collect();
        let items = quotas
            .into_iter()
            .enumerate()
            .map(|(at, (_, label))| Item::new(at.to_string(), label))
            .collect();
        labelled(
            &Field::Quota.label(),
            Choice::radios("quota-choice", Field::Quota.label(), items, at).on_choose(
                cx.processor(move |this: &mut Self, at: usize, _, cx| {
                    if let Some(quota) = kinds.get(at) {
                        this.edit(|form| form.quota = *quota, cx);
                    }
                }),
            ),
            self.class == LayoutClass::Compact,
            theme,
        )
    }
}

/// The environments to choose from: side by side, or one below the other in Compact.
pub(super) fn environments(
    from: impl Iterator<Item = firecraft_ui_core::status::Environment>,
    chosen: Option<usize>,
    class: LayoutClass,
) -> Choice {
    let items = from
        .enumerate()
        .map(|(at, environment)| {
            Item::new(at.to_string(), environment.name()).icon(environment.icon())
        })
        .collect();
    let (id, name) = ("environment-choice", tr!("Environment"));
    if class == LayoutClass::Compact {
        Choice::radios(id, name, items, chosen)
    } else {
        Choice::segments(id, name, items, chosen.unwrap_or(usize::MAX))
    }
}

impl Settings {
    /// The form with what is typed in the fields.
    fn filled(&self, cx: &gpui::App) -> Form {
        let text = |field: &Entity<TextField>| field.read(cx).value().to_owned();
        Form {
            name: text(&self.name),
            database: text(&self.database),
            quota_project: text(&self.quota_project),
            concurrency: text(&self.concurrency),
            notes: text(&self.notes),
            ..self.form.clone()
        }
    }
}

/// A connection by its name, project and tag.
pub(super) fn named(view: &ConnectionView, theme: &Theme) -> gpui::Stateful<Div> {
    goes(&Going::of(view), &view.name, theme)
}

/// The name of a connection that the list cannot show, as a question tells it.
fn unread(name: &str) -> String {
    tr!("{name} (cannot be read now)", name = name)
}

/// A connection that a question names, as it is called there, with its project and tag.
fn goes(going: &Going, name: &str, theme: &Theme) -> gpui::Stateful<Div> {
    let c = theme.colors;
    let environment = connections::environment_of(going.environment);
    div()
        .id(id_of("named", &going.connection))
        // A long name goes on below its first line rather than out of the dialog.
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(theme.space.s)
        .child(say(name, Type::Button, c.text, theme))
        // A connection can have the name of its project.
        .child(div().id("project").child(say(
            going.leads.project(),
            Type::MonoSmall,
            c.text_secondary,
            theme,
        )))
        .child(environment_tag(environment))
}
