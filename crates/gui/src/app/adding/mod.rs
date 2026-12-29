//! The dialog that adds a connection or gives one its next credential: the choice of a method,
//! a service account key, a pasted token, another project, the test and its result (spec 003).
//!
//! `firecraft-ui-core` decides the step and runs the commands. The view keeps only what is typed:
//! a secret in a masked field of its own, which is dropped, not used again, once its text is
//! taken (SEC-040, CON-012).

mod emulator;
mod gcloud;
mod google;
mod report;

use firecraft_engine::commands::connections::edit::Principals;
use firecraft_engine::commands::connections::{AddOutput, CheckCredentialOutput, NotSaved, OldKey};
use firecraft_engine::connections::view::{ConnectionView, MethodName, QuotaProject, ServiceName};
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;
use firecraft_ui_core::app::add::google::shown_address;
use firecraft_ui_core::app::add::methods::{self, Method};
use firecraft_ui_core::app::add::{
    KEY_FILE_LIMIT, no_page_for, principal_shown, service_accounts_page, words as said,
};
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::emulators::service_name;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::Front;
use firecraft_ui_core::app::front::adding::{
    Adding, Clipboard, Field, Outcome, Page, Place, Secret,
};
use firecraft_ui_core::app::google::client_name;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::old_key::{once_replaced, when_replaced};
use firecraft_ui_core::app::suggest::{Chosen, Suggestions};
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, ExternalPaths, FocusHandle, Focusable,
    SharedString, Subscription, Window, div,
};

use super::AppView;
use super::dialogs::{Fields, Kind, environments};
use super::home::guarded;
use super::parts::{
    banner, card, environment_tag, facts, heading, id_of, labelled, line, loading, rows_of, say,
    titled, words,
};
use super::rows::{self, Rows};
use crate::clipboard;
use crate::components::Use;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::components::dialog::Dialog;
use crate::components::field::{Breaks, Event, TextField};
use crate::components::toggle::Toggle;
use crate::icons::{Draw as _, Icon};
use crate::text::Type;
use crate::theme::Theme;

/// The fields of the open step.
pub(super) struct Inputs {
    place: Place,
    texts: Vec<Input<Field>>,
    secrets: Vec<Input<Secret>>,
    /// The main button, which has the focus once there is nothing left but to close.
    main: FocusHandle,
    methods: Rows,
    /// The services whose details are shown.
    open: Vec<ServiceName>,
}

struct Input<K> {
    of: K,
    shown: Entity<TextField>,
    _events: Subscription,
}

/// The main button of a step.
struct Main {
    label: String,
    icon: Option<Icon>,
    look: Look,
    /// Why it cannot be used.
    reason: Option<String>,
}

impl Main {
    const fn new(label: String, reason: Option<String>) -> Self {
        Self {
            label,
            icon: None,
            look: Look::Primary,
            reason,
        }
    }

    fn icon(self, icon: Icon) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }

    fn look(self, look: Look) -> Self {
        Self { look, ..self }
    }
}

/// The column of a step.
fn column(theme: &Theme) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_start()
        .gap(theme.space.m)
}

fn text(text: &str, theme: &Theme) -> gpui::Stateful<Div> {
    say(text, Type::Small, theme.colors.text, theme)
}

fn note(text: &str, theme: &Theme) -> gpui::Stateful<Div> {
    say(text, Type::Small, theme.colors.text_secondary, theme)
}

/// Data in full: an ID, a path or an address.
fn data(text: &str, theme: &Theme) -> gpui::Stateful<Div> {
    say(text, Type::MonoSmall, theme.colors.text, theme)
}

/// The name a method's row has: what choosing it does.
fn use_method(method: Method) -> String {
    match method {
        Method::ServiceAccountKey => tr!("Use a service account key"),
        Method::PastedToken => tr!("Use a pasted access token"),
        Method::GoogleAccount => tr!("Sign in with a Google account"),
        Method::Gcloud => tr!("Use the Google Cloud CLI sign-in"),
        Method::Emulator => tr!("Connect to the emulators"),
    }
}

pub(super) const fn method_icon(method: Method) -> Icon {
    match method {
        Method::ServiceAccountKey => Icon::FileText,
        Method::PastedToken => Icon::Copy,
        Method::GoogleAccount => Icon::User,
        Method::Gcloud => Icon::Code,
        Method::Emulator => Icon::Laptop,
    }
}

/// The label and the hint of a field in the step `place`.
fn field_words(field: Field, page: &Page<'_>) -> (String, String) {
    match field {
        Field::Project => (
            tr!("Project ID"),
            match page {
                Page::Key => tr!(
                    "The page opens for this project, and it is the one you add. You can leave it \
                     empty: the page then asks for the project, and the key names one."
                ),
                Page::KeyDetails => tr!(
                    "Leave empty to use the project named in the key, or type another project the \
                     service account can reach."
                ),
                Page::Project(_) => {
                    tr!("A project this credential can reach. The test checks it first.")
                }
                Page::Gcloud(_) => tr!(
                    "A project this account can reach. The test checks it before anything is saved."
                ),
                Page::Emulator(_) => tr!(
                    "Leave empty to use the project the emulators run for, which the Emulator UI \
                     or a locator file names. Type it when neither does."
                ),
                _ => String::new(),
            },
        ),
        Field::Name => (tr!("Name"), tr!("Leave empty to use the project ID.")),
        Field::Label => (
            tr!("Principal label (optional)"),
            tr!("Shown in place of “Unknown (pasted token)”. FireCraft does not check it."),
        ),
        Field::ClientId => (
            tr!("Client ID"),
            tr!("It ends in .apps.googleusercontent.com."),
        ),
        Field::ClientName => (
            tr!("Name of the client"),
            tr!("How FireCraft names this client when it asks which one to use."),
        ),
        Field::Location => (
            tr!("Another location"),
            tr!("The full path of the program, if you want another one than the one shown."),
        ),
        Field::Address(service) => (
            tr!("{service} address", service = service_name(service)),
            String::new(),
        ),
    }
}

fn secret_words(secret: Secret, page: &Page<'_>) -> (String, String) {
    match secret {
        Secret::Key => (
            tr!("Key file text"),
            tr!("What you paste stays hidden and is erased once the key is used."),
        ),
        Secret::Token => (
            tr!("Access token"),
            if matches!(page, Page::Token) {
                tr!(
                    "For example what gcloud auth application-default print-access-token prints. \
                     It stays hidden, is kept in memory only, and is erased from this field once \
                     it is used."
                )
            } else {
                tr!(
                    "It stays hidden, is kept in memory only, and is erased from this field once \
                     it is used."
                )
            },
        ),
        Secret::ClientFile => (
            tr!("Client file text"),
            tr!("What you paste stays hidden and is erased once it is used."),
        ),
        Secret::ClientSecret => (
            tr!("Client secret"),
            tr!("It stays hidden and is erased from this field once it is used."),
        ),
    }
}

impl Inputs {
    fn text(&self, field: Field) -> Option<Entity<TextField>> {
        self.texts
            .iter()
            .find(|input| input.of == field)
            .map(|input| input.shown.clone())
    }

    fn secret(&self, secret: Secret) -> Option<Entity<TextField>> {
        self.secrets
            .iter()
            .find(|input| input.of == secret)
            .map(|input| input.shown.clone())
    }

    fn is_blank(&self, secret: Secret, cx: &App) -> bool {
        self.secret(secret)
            .is_none_or(|field| field.read(cx).is_blank())
    }
}

impl AppView {
    /// Does `act` on the open dialog's state.
    fn on_adding(
        &mut self,
        act: impl FnOnce(&mut Adding, &mut Front),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.front.with_adding(act);
        self.settle(window, cx);
    }

    /// Does `act` on the open dialog's state when a button is pressed.
    fn adds(
        &self,
        act: impl Fn(&mut Adding, &mut Front) + 'static,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.on_adding(|adding, front| act(adding, front), window, cx);
        })
    }

    fn inputs(&self) -> Option<&Inputs> {
        match self.dialog.as_ref().map(|shown| &shown.fields) {
            Some(Fields::Adding(inputs)) => Some(inputs),
            _ => None,
        }
    }

    fn inputs_mut(&mut self) -> Option<&mut Inputs> {
        match self.dialog.as_mut().map(|shown| &mut shown.fields) {
            Some(Fields::Adding(inputs)) => Some(inputs),
            _ => None,
        }
    }

    /// Files dropped on the window: a key for the open dialog, or for a new one. Another dialog
    /// does not take them.
    pub(super) fn take_drop(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() && self.front.adding.is_none() {
            return;
        }
        self.drop_opened = self.front.drop_files(paths.paths().to_vec());
        self.settle(window, cx);
    }

    /// Whether a file was opened of what was dropped since this was last asked. A host that holds
    /// dropped files for the interface lets go of them where none was.
    pub fn opened_of_drop(&mut self) -> bool {
        std::mem::take(&mut self.drop_opened)
    }

    pub(super) fn add_inputs(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Inputs> {
        let adding = self.front.adding.as_deref()?;
        let page = adding.page();
        let (texts, secrets) = adding.asks();
        Some(Inputs {
            place: adding.place(),
            texts: texts
                .into_iter()
                .map(|of| {
                    let (label, hint) = field_words(of, &page);
                    let shown = cx.new(|cx| {
                        let breaks = match of {
                            Field::Name | Field::Label | Field::ClientName => Breaks::of_name(),
                            Field::Project | Field::ClientId | Field::Location => Breaks::of_path(),
                            Field::Address(_) => Breaks::AtEnd,
                        };
                        let field = TextField::new(label, breaks, window, cx)
                            .text(adding.text(of))
                            .hint(hint)
                            .beside();
                        // The checkbox beside an emulator's address names it.
                        let field = if matches!(of, Field::Address(_)) {
                            field.label_hidden()
                        } else {
                            field
                        };
                        match of {
                            Field::Name | Field::Label | Field::ClientName => field,
                            _ => field.mono(),
                        }
                    });
                    Input {
                        of,
                        _events: self.watch_text(of, &shown, window, cx),
                        shown,
                    }
                })
                .collect(),
            secrets: secrets
                .into_iter()
                .map(|of| self.secret_input(of, &page, window, cx))
                .collect(),
            main: cx.focus_handle().tab_stop(true),
            methods: Rows::default(),
            open: Vec::new(),
        })
    }

    fn watch_text(
        &self,
        of: Field,
        shown: &Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            shown,
            window,
            move |this, field, event, window, cx| match event {
                Event::Changed => {
                    let text = field.read(cx).value().to_owned();
                    this.on_adding(|adding, _| adding.set_text(of, text), window, cx);
                }
                Event::Submitted => match of {
                    Field::Location => this.on_adding(
                        |adding, front| adding.on_gcloud(|flow, _| flow.use_location(front)),
                        window,
                        cx,
                    ),
                    Field::ClientId => this.supply(Secret::ClientSecret, window, cx),
                    _ => this.confirm_adding(window, cx),
                },
                _ => {}
            },
        )
    }

    /// An empty masked field. It cannot be revealed: a key says nothing to the eye, and what is
    /// not drawn cannot be seen over a shoulder or in a picture.
    fn secret_input(
        &self,
        of: Secret,
        page: &Page<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input<Secret> {
        let (label, hint) = secret_words(of, page);
        let shown = cx.new(|cx| {
            TextField::new(label, Breaks::Kept, window, cx)
                .masked(None)
                .limit(KEY_FILE_LIMIT)
                .hint(hint)
                .beside()
        });
        let events =
            cx.subscribe_in(
                &shown,
                window,
                move |this, field, event, window, cx| match event {
                    Event::Submitted if of == Secret::Token => this.confirm_adding(window, cx),
                    Event::Submitted => this.supply(of, window, cx),
                    Event::TooLong => {
                        let error = tr!(
                            "What you pasted was not taken: it is longer than {limit} bytes, the \
                         most it may be.",
                            limit = KEY_FILE_LIMIT.to_string()
                        );
                        field.update(cx, |field, cx| field.set_error(Some(error.into()), cx));
                    }
                    Event::Changed => {
                        field.update(cx, |field, cx| field.set_error(None, cx));
                        cx.notify();
                    }
                    _ => {}
                },
            );
        Input {
            of,
            shown,
            _events: events,
        }
    }

    /// Hands the text of a masked field over and puts a new, empty field in its place.
    fn supply(&mut self, secret: Secret, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inputs) = self.inputs() else {
            return;
        };
        let id = secret == Secret::ClientSecret
            && inputs
                .text(Field::ClientId)
                .is_none_or(|field| field.read(cx).is_blank());
        if inputs.is_blank(secret, cx) || id || self.waits() {
            return;
        }
        let Some(field) = inputs.secret(secret) else {
            return;
        };
        let taken = field.update(cx, TextField::take_secret);
        let fresh = self
            .front
            .adding
            .as_deref()
            .map(|adding| self.secret_input(secret, &adding.page(), window, cx));
        if let (Some(inputs), Some(fresh)) = (self.inputs_mut(), fresh)
            && let Some(input) = inputs.secrets.iter_mut().find(|input| input.of == secret)
        {
            *input = fresh;
        }
        self.on_adding(
            |adding, front| adding.supply(secret, taken, front),
            window,
            cx,
        );
    }

    /// Whether a key or a client is being read or checked, or nothing can be added at all.
    fn waits(&self) -> bool {
        self.front.adding_blocked().is_some()
            || self.front.adding.as_deref().is_some_and(is_reading)
    }

    /// Makes the fields those of the step, and puts on them what the state says.
    pub(super) fn sync_adding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(adding), Some(inputs)) = (self.front.adding.as_deref(), self.inputs()) else {
            return;
        };
        if inputs.place != adding.place() {
            let fresh = self.add_inputs(window, cx);
            if let (Some(fresh), Some(inputs)) = (fresh, self.inputs_mut()) {
                *inputs = fresh;
            }
            if let Some(shown) = &self.dialog {
                shown.dialog.update(cx, |dialog, cx| dialog.next_step(cx));
            }
            // The question about the replacement keeps the focus on its own way back.
            let asks =
                matches!(&self.dialog, Some(shown) if matches!(shown.kind, Kind::Replace(_)));
            let first = self.first_focus(cx).filter(|_| !asks);
            if let Some(first) = first {
                window.focus(&first, cx);
            }
        }
        self.sync_inputs(cx);
    }

    /// What has the focus when a step begins: the field where there is one thing to type, the
    /// way back where something would run, the main button at the end, else the dialog.
    pub(super) fn first_focus(&self, cx: &App) -> Option<FocusHandle> {
        let shown = self.dialog.as_ref()?;
        let adding = self.front.adding.as_deref()?;
        let Fields::Adding(inputs) = &shown.fields else {
            return None;
        };
        let handle = |field: &Entity<TextField>| field.read(cx).focus_handle(cx);
        if adding.finished() {
            return Some(inputs.main.clone());
        }
        match adding.page() {
            Page::Token => inputs.secrets.first().map(|input| handle(&input.shown)),
            Page::KeyDetails | Page::Project(_) => {
                inputs.texts.first().map(|input| handle(&input.shown))
            }
            Page::Google(_) if inputs.secrets.is_empty() => {
                inputs.texts.first().map(|input| handle(&input.shown))
            }
            Page::Gcloud(flow) if gcloud::asks_first(flow) => Some(shown.cancel.clone()),
            _ => None,
        }
        .or_else(|| {
            let dialog: &Dialog = shown.dialog.read(cx);
            Some(dialog.focus_handle(cx))
        })
    }

    fn sync_inputs(&self, cx: &mut Context<Self>) {
        let (Some(adding), Some(inputs)) = (self.front.adding.as_deref(), self.inputs()) else {
            return;
        };
        let blocked = self.front.adding_blocked();
        for input in &inputs.secrets {
            let usable = blocked
                .clone()
                .map_or(Use::Ready, |reason| Use::Disabled(reason.into()));
            input
                .shown
                .update(cx, |field, cx| field.set_usable(usable, cx));
        }
        for input in &inputs.texts {
            let wanted = adding.text(input.of);
            let (error, usable) = match (input.of, adding.page()) {
                (Field::Address(service), Page::Emulator(flow)) => {
                    if flow.is_on(service) {
                        (flow.address_error(service, &adding.form), Use::Ready)
                    } else {
                        let reason = tr!(
                            "Choose {service} to use it.",
                            service = service_name(service)
                        );
                        (None, Use::Disabled(reason.into()))
                    }
                }
                (Field::Project, Page::Key) => (no_page_for(wanted), Use::Ready),
                _ => (None, Use::Ready),
            };
            input.shown.update(cx, |field, cx| {
                if field.value() != wanted {
                    field.set(wanted, cx);
                }
                field.set_error(error.map(Into::into), cx);
                field.set_usable(usable, cx);
            });
        }
    }

    fn adding_main(&self, inputs: &Inputs, cx: &App) -> Option<Main> {
        let adding = self.front.adding.as_deref()?;
        if adding.finished() {
            return Some(Main::new(tr!("Done"), None));
        }
        let blocked = self.front.adding_blocked();
        let blank = inputs.is_blank(Secret::Token, cx);
        match adding.page() {
            Page::Methods | Page::Key | Page::Testing => None,
            Page::KeyDetails | Page::Token | Page::Project(_) => Some(Main::new(
                tr!("Add and test"),
                blocked.or_else(|| adding.missing(blank)),
            )),
            Page::Credential(view) => (view.method == MethodName::PastedToken).then(|| {
                Main::new(
                    tr!("Use this token"),
                    blocked.or_else(|| blank.then(|| tr!("Paste the token first."))),
                )
            }),
            Page::Account(_) => Some(Main::new(
                tr!("Test and use this account"),
                blocked.or_else(|| {
                    adding
                        .chosen_account(&self.front)
                        .is_none()
                        .then(|| tr!("Choose an account first."))
                }),
            )),
            Page::Result(_) => Some(Main::new(
                tr!("Try again"),
                adding
                    .needs_project()
                    .then(|| tr!("Enter the project ID first.")),
            )),
            Page::Google(flow) => google::main(flow, blocked),
            Page::Emulator(flow) => emulator::main(flow, blocked),
            Page::Gcloud(flow) => gcloud::main(flow, &adding.form, blocked),
        }
    }

    /// Does what the main button of the step says.
    pub(super) fn confirm_adding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(adding) = self.front.adding.as_deref() else {
            return;
        };
        let ready = self
            .inputs()
            .and_then(|inputs| self.adding_main(inputs, cx))
            .is_some_and(|main| main.reason.is_none());
        if !ready {
            return;
        }
        if adding.finished() {
            self.front.finish_adding();
            self.settle(window, cx);
            return;
        }
        if matches!(adding.page(), Page::Token | Page::Credential(_)) {
            self.supply(Secret::Token, window, cx);
            return;
        }
        self.on_adding(
            |adding, front| match adding.place() {
                Place::Google(_) => adding.on_google(|flow| google::confirm(flow, front)),
                Place::Emulator(_) => {
                    adding.on_emulators(|flow, form| emulator::confirm(flow, form, front));
                }
                Place::Gcloud(_) => {
                    adding.on_gcloud(|flow, form| gcloud::confirm(flow, form, front));
                }
                Place::Account => adding.use_account(front),
                _ => adding.add(front),
            },
            window,
            cx,
        );
    }

    /// The buttons at the foot of the dialog.
    pub(super) fn adding_actions(
        &self,
        cancel: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (Some(adding), Some(inputs)) = (self.front.adding.as_deref(), self.inputs()) else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        if !adding.finished() {
            actions.push(
                Button::new("cancel", tr!("Cancel"))
                    .focus(cancel.clone())
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)))
                    .into_any_element(),
            );
            let beside = match adding.page() {
                Page::Testing => Some(
                    Button::new("cancel-test", tr!("Cancel the test"))
                        .stops()
                        .on_click(self.adds(|adding, _| adding.cancel_test(), cx)),
                ),
                Page::Google(flow) => self.google_beside(flow, cx).or_else(|| {
                    adding.signs_in_another().then(|| {
                        Button::new("back-to-accounts", tr!("Back to the accounts"))
                            .on_click(self.adds(Adding::back_to_accounts, cx))
                    })
                }),
                Page::Emulator(flow) => self.emulator_beside(flow, cx),
                Page::Gcloud(flow) => self.gcloud_beside(flow, cx),
                _ => None,
            };
            actions.extend(beside.map(IntoElement::into_any_element));
        }
        if let Some(main) = self.adding_main(inputs, cx) {
            let mut button = Button::new("confirm", main.label)
                .kind(main.look)
                .focus(inputs.main.clone())
                .on_click(cx.listener(|this, _, window, cx| this.confirm_adding(window, cx)));
            if let Some(icon) = main.icon {
                button = button.icon(icon);
            }
            actions.push(guarded(button, main.reason.as_deref()).into_any_element());
        }
        actions
    }

    /// What the open step shows.
    pub(super) fn adding_body(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (Some(adding), Some(inputs)) = (self.front.adding.as_deref(), self.inputs()) else {
            return column(theme);
        };
        let blocked = self.front.adding_blocked();
        let body = column(theme)
            .children(
                blocked
                    .as_ref()
                    .map(|reason| banner("blocked", Status::Info, reason, Vec::new(), theme)),
            )
            .children(
                adding
                    .problem()
                    .map(|problem| banner("problem", Status::Danger, problem, Vec::new(), theme)),
            )
            .children(self.clipboard_offer(adding, theme, cx));
        let step = match adding.page() {
            Page::Methods => self.methods(body, adding, inputs, theme, window, cx),
            Page::Key => self.key_step(body, adding, inputs, theme, cx),
            Page::KeyDetails => self.key_details(body, adding, inputs, theme, cx),
            Page::Token => body
                .child(rows_of(any(inputs.secret(Secret::Token)), theme))
                .map(|el| {
                    let first = [Field::Project, Field::Label];
                    self.common_settings(el, &first, adding, inputs, theme, cx)
                })
                .child(note(&said::read_only_by_engine(), theme)),
            Page::Project(from) => body
                .child(text(
                    &tr!(
                        "Another project with the credential of {name}: {principal}.",
                        name = from.name.as_str(),
                        principal = connections::principal(from)
                    ),
                    theme,
                ))
                .map(|el| self.common_settings(el, &[Field::Project], adding, inputs, theme, cx)),
            Page::Credential(view) => self.credential_step(body, view, adding, inputs, theme, cx),
            Page::Account(view) => self.choose_account_step(body, view, adding, theme, cx),
            Page::Testing => body
                .child(loading(
                    "testing",
                    &tr!("Testing the connection to each service"),
                    theme,
                ))
                .child(note(
                    &tr!(
                        "FireCraft sends one small request per service. Nothing is saved until \
                         the test ends."
                    ),
                    theme,
                )),
            Page::Result(outcome) => self.result_step(body, outcome, adding, inputs, theme, cx),
            Page::Google(flow) => self.google_step(body, flow, inputs, theme, cx),
            Page::Emulator(flow) => self.emulator_step(body, flow, &adding.form, inputs, theme, cx),
            Page::Gcloud(flow) => self.gcloud_step(body, flow, adding, inputs, theme, cx),
        };
        // Said once: in the choice of a method, or here where that was skipped (CON-107).
        step.when(adding.says_rules(), |el| {
            el.child(note(&said::rules_do_not_apply(), theme))
        })
    }

    fn methods(
        &self,
        body: Div,
        adding: &Adding,
        inputs: &Inputs,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        inputs.methods.clear();
        let c = theme.colors;
        let front = &self.front;
        let blocked = front.adding_blocked();
        let mut list = card(theme);
        for (at, method) in Method::ALL.into_iter().enumerate() {
            let reason =
                methods::availability(method, front.platform, &front.capabilities).reason();
            let usable = reason.is_none() && blocked.is_none();
            let label = use_method(method);
            let content = |el: gpui::Stateful<Div>| {
                el.items_start()
                    .gap(theme.space.m)
                    .p(theme.space.s)
                    .child(
                        div()
                            .flex_none()
                            .pt(theme.space.xxs)
                            .child(method_icon(method).draw(theme.icon_m, c.text_secondary)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme.space.xxs)
                            // A row that can be pressed is named as a whole.
                            .child(if usable {
                                words(&method.name(), Type::Button, c.text, theme)
                                    .into_any_element()
                            } else {
                                say(&method.name(), Type::Button, c.text_secondary, theme)
                                    .into_any_element()
                            })
                            .child(note(&method.needs(), theme))
                            .children(reason.as_ref().map(|reason| note(reason, theme))),
                    )
            };
            let row = if usable {
                content(rows::row(
                    id_of("method", &label),
                    &label,
                    &inputs.methods,
                    theme,
                    window,
                    cx,
                ))
                .child(
                    div()
                        .flex_none()
                        .self_center()
                        .child(Icon::ChevronRight.draw(theme.icon_s, c.text_muted)),
                )
                .on_click(self.adds(move |adding, front| adding.choose(method, front), cx))
            } else {
                content(div().id(id_of("method", &label)).w_full().flex())
            };
            list = list
                .when(at > 0, |el| el.child(line(theme)))
                .child(div().w_full().p(theme.space.xs).child(row));
        }
        body.children(self.safer(theme))
            .children(self.suggested(adding.suggestions(), blocked.as_deref(), theme, cx))
            .child(list)
            .child(note(&said::rules_do_not_apply(), theme))
            .child(note(&said::firebase_cli_not_used(front.platform), theme))
    }

    /// What was found on this computer without running or reading it (CON-129).
    pub(super) fn suggested(
        &self,
        found: &Suggestions,
        blocked: Option<&str>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !found.any() {
            return None;
        }
        let offer = |about: String, path: &str, id, label: String, chosen: Chosen| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.s)
                .child(text(&about, theme))
                .child(data(path, theme))
                .child(guarded(
                    Button::new(id, label)
                        .height(Height::Compact)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let chosen = chosen.clone();
                            if this.front.adding.is_some() {
                                let choose = |adding: &mut Adding, front: &mut Front| {
                                    adding.choose_found(chosen, front);
                                };
                                this.on_adding(choose, window, cx);
                            } else {
                                this.perform(Action::AddFound(chosen), window, cx);
                            }
                        })),
                    blocked,
                ))
        };
        Some(
            card(theme)
                .p(theme.space.l)
                .gap(theme.space.m)
                .child(heading(&tr!("Found on this computer"), Type::Button, theme))
                .child(note(
                    &tr!(
                        "Nothing of these was run or read: each is used only once you confirm it \
                         in the next step."
                    ),
                    theme,
                ))
                .children(found.gcloud().map(|path| {
                    offer(
                        tr!("The Google Cloud CLI, with its application default sign-in, at:"),
                        path,
                        "use-gcloud",
                        tr!("Use the Google Cloud CLI found"),
                        Chosen::Gcloud,
                    )
                }))
                .children(found.key_file().map(|path| {
                    offer(
                        tr!(
                            "The service account key file that GOOGLE_APPLICATION_CREDENTIALS \
                             names:"
                        ),
                        path,
                        "use-key",
                        tr!("Use the key file found"),
                        Chosen::KeyFile(path.to_owned()),
                    )
                })),
        )
    }

    fn key_step(
        &self,
        body: Div,
        adding: &Adding,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let suggested = adding.suggested_key().map(|path| {
            let reason = self
                .front
                .adding_blocked()
                .or_else(|| {
                    let cannot = self.front.files.is_none();
                    cannot.then(|| tr!("This platform cannot open a file."))
                })
                .or_else(|| {
                    adding
                        .is_busy()
                        .then(|| tr!("Wait for the key being read."))
                });
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.s)
                .child(text(
                    &tr!(
                        "The key file that GOOGLE_APPLICATION_CREDENTIALS names. It has not been \
                         read: FireCraft reads it when you choose Read this key file."
                    ),
                    theme,
                ))
                .child(data(path, theme))
                .child(guarded(
                    Button::new("read-suggested", tr!("Read this key file"))
                        .icon(Icon::File)
                        .on_click(self.adds(|adding, front| adding.read_suggested(front), cx)),
                    reason.as_deref(),
                ))
                .child(rule(theme))
        });
        body.child(self.long_lived(theme))
            .children(suggested)
            .map(|el| self.key_input(el, adding, inputs, theme, cx))
            .child(rule(theme))
            .child(note(
                &tr!(
                    "To create a key: open Service accounts in the Google Cloud console and \
                     choose the project; choose a service account, or create one with the \
                     least-privileged role it needs; under Keys, choose Add key, then Create new \
                     key, as JSON. Then bring the file here."
                ),
                theme,
            ))
            .child(rows_of(any(inputs.text(Field::Project)), theme))
            .child(self.page(
                &service_accounts_page(adding.form.project().as_deref()),
                theme,
                cx,
            ))
    }

    fn long_lived(&self, theme: &Theme) -> gpui::Stateful<Div> {
        banner(
            "long-lived",
            Status::Warning,
            &said::long_lived(),
            Vec::new(),
            theme,
        )
    }

    /// The ways to give a key: a file chosen or dropped, or its text.
    fn key_input(
        &self,
        body: Div,
        adding: &Adding,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        body.map(|el| {
            self.file_input(
                el,
                (tr!("Choose a key file"), tr!("Reading the key")),
                adding
                    .is_busy()
                    .then(|| tr!("Wait for the key being read.")),
                theme,
                cx,
            )
        })
        .child(note(
            &tr!("Or drop the key file on this window, or paste its text:"),
            theme,
        ))
        .children(
            self.paste(
                Secret::Key,
                tr!("Use the pasted key"),
                tr!("Paste the key first."),
                adding
                    .is_busy()
                    .then(|| tr!("Wait for the key being read.")),
                inputs,
                theme,
                cx,
            ),
        )
    }

    /// The button that chooses a file, or that one is being read.
    fn file_input(
        &self,
        body: Div,
        (choose, reading): (String, String),
        wait: Option<String>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let reason = self
            .front
            .adding_blocked()
            .or_else(|| {
                let cannot = self.front.files.is_none();
                cannot.then(|| tr!("This platform cannot show a file picker."))
            })
            .or_else(|| wait.clone());
        body.children(wait.map(|_| loading("reading-file", &reading, theme)))
            .child(guarded(
                Button::new("choose-file", choose)
                    .icon(Icon::File)
                    .on_click(self.adds(|adding, front| adding.pick(front), cx)),
                reason.as_deref(),
            ))
    }

    /// A masked field with the button that uses what was pasted into it.
    #[expect(clippy::too_many_arguments, reason = "the words of two similar steps")]
    fn paste(
        &self,
        secret: Secret,
        label: String,
        empty: String,
        wait: Option<String>,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let reason = self
            .front
            .adding_blocked()
            .or(wait)
            .or_else(|| inputs.is_blank(secret, cx).then_some(empty));
        inputs.secret(secret).map(|field| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.s)
                .child(rows_of([field.into_any_element()], theme))
                .child(guarded(
                    Button::new(id_of("use-pasted", &label), label).on_click(
                        cx.listener(move |this, _, window, cx| this.supply(secret, window, cx)),
                    ),
                    reason.as_deref(),
                ))
        })
    }

    fn key_details(
        &self,
        body: Div,
        adding: &Adding,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let names = adding.key_names().map(|names| {
            facts(
                &[
                    (
                        tr!("Project in the key"),
                        names.project_id.shown.clone(),
                        Type::MonoSmall,
                    ),
                    (
                        tr!("Service account"),
                        names.principal.shown.clone(),
                        Type::MonoSmall,
                    ),
                ],
                self.class == LayoutClass::Compact,
                theme,
            )
        });
        body.child(banner(
            "accepted",
            Status::Success,
            &tr!("The key was accepted. Nothing is saved until you add the connection."),
            Vec::new(),
            theme,
        ))
        .children(names)
        .children(adding.other_project().map(|said| note(&said, theme)))
        .child(
            Button::new("another-key", tr!("Use another key"))
                .height(Height::Compact)
                .on_click(self.adds(|adding, _| adding.forget_key(), cx)),
        )
        .map(|el| self.common_settings(el, &[Field::Project], adding, inputs, theme, cx))
        .when(self.front.platform == PlatformKind::Web, |el| {
            let reason = self.front.cannot_save_keys();
            let on = adding.save_key && reason.is_none();
            let save = Toggle::checkbox("save", tr!("Save on this device"), on);
            let save = match reason {
                Some(reason) => save.disabled(reason),
                None => save.on_change(cx.processor(|this: &mut Self, on: bool, window, cx| {
                    this.on_adding(|adding, _| adding.save_key = on, window, cx);
                })),
            };
            el.child(save).when(on, |el| {
                el.child(note(
                    &tr!(
                        "FireCraft does not keep the text of the key. It asks for the key and your \
                         passphrase once the connection is added."
                    ),
                    theme,
                ))
            })
        })
    }

    /// The fields of `first`, the name, the environment and whether it is read-only.
    fn common_settings(
        &self,
        body: Div,
        first: &[Field],
        adding: &Adding,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let chosen = Some(adding.form.tag).filter(|at| *at < said::TAGS.len());
        let environment = labelled(
            &tr!("Environment"),
            environments(
                said::TAGS.iter().map(|tag| said::environment(*tag)),
                chosen,
                self.class,
            )
            .on_choose(cx.processor(|this: &mut Self, at: usize, window, cx| {
                this.on_adding(|adding, _| adding.form.tag = at, window, cx);
            })),
            self.class == LayoutClass::Compact,
            theme,
        );
        let rows = first
            .iter()
            .chain(&[Field::Name])
            .filter_map(|field| inputs.text(*field))
            .map(IntoElement::into_any_element)
            .chain([
                environment.into_any_element(),
                self.read_only(adding.form.read_only, cx).into_any_element(),
            ]);
        body.child(titled(&tr!("Connection"), rows_of(rows, theme), theme))
            .child(note(
                &tr!("Local is the tag of emulator connections, so it is not offered here."),
                theme,
            ))
    }

    fn read_only(&self, on: bool, cx: &mut Context<Self>) -> Toggle {
        Toggle::checkbox(
            "read-only",
            tr!("Read-only: refuse every change to this project's data"),
            on,
        )
        .on_change(cx.processor(|this: &mut Self, on: bool, window, cx| {
            this.on_adding(|adding, _| adding.form.read_only = on, window, cx);
        }))
    }

    fn credential_step(
        &self,
        body: Div,
        view: &ConnectionView,
        adding: &Adding,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        if view.method == MethodName::PastedToken {
            return body
                .child(text(
                    &tr!(
                        "{name} needs the next access token. Its settings stay as they are.",
                        name = view.name.as_str()
                    ),
                    theme,
                ))
                .child(rows_of(any(inputs.secret(Secret::Token)), theme));
        }
        body.child(text(
            &tr!(
                "A new key for {name}, for example after the old one was rotated. Its settings \
                 stay as they are.",
                name = view.name.as_str()
            ),
            theme,
        ))
        .children(self.old_key(adding.old_key(), theme))
        .child(self.long_lived(theme))
        .child(self.page(&service_accounts_page(Some(&view.project_id)), theme, cx))
        .map(|el| self.key_input(el, adding, inputs, theme, cx))
    }

    /// The choice of a Google account for the connection `view`, which has none any more: one that
    /// is signed in, or another that signs in first (LOC-041, CON-106).
    fn choose_account_step(
        &self,
        body: Div,
        view: &ConnectionView,
        adding: &Adding,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let accounts = &self.front.accounts;
        let items: Vec<Item> = accounts
            .listed()
            .iter()
            .enumerate()
            .map(|(at, account)| {
                Item::new(
                    named("account", &account.id, at),
                    tr!(
                        "{address} (client {client})",
                        address = shown_address(account.address.as_ref()),
                        client = client_name(account)
                    ),
                )
            })
            .collect();
        let before = connections::account_before(view);
        let body = body
            .child(super::dialogs::named(view, theme))
            .child(text(
                &tr!(
                    "This connection has no Google account on this device. Choose the one it uses from \
                     now on. FireCraft tests the project with it, and keeps it only when it reaches \
                     the project. The settings of the connection stay as they are."
                ),
                theme,
            ))
            .children(before.map(|before| note(&before, theme)))
            .child(facts(
                &allowed(view),
                self.class == LayoutClass::Compact,
                theme,
            ));
        let sign_in = if items.is_empty() {
            use_method(Method::GoogleAccount)
        } else {
            tr!("Sign in with another account")
        };
        let body = if !items.is_empty() {
            body.child(labelled(
                &tr!("Google account"),
                Choice::radios(
                    "account-choice",
                    tr!("Google account"),
                    items,
                    adding.chosen_account(&self.front),
                )
                .on_choose(cx.processor(
                    |this: &mut Self, at: usize, window, cx| {
                        this.on_adding(
                            |adding, front| adding.choose_account(at, front),
                            window,
                            cx,
                        );
                    },
                )),
                self.class == LayoutClass::Compact,
                theme,
            ))
        } else if accounts.read() {
            body.child(note(
                &tr!("No Google account is signed in on this device."),
                theme,
            ))
        } else {
            body.child(loading(
                "accounts",
                &tr!("Reading the signed-in accounts"),
                theme,
            ))
        };
        let cannot = Adding::cannot_sign_in(&self.front);
        body.children(adding.client_needed(&self.front).map(|_| {
            guarded(
                Button::new("supply-client", tr!("Supply the client"))
                    .on_click(self.adds(|adding, front| adding.supply_client(front), cx)),
                self.front.adding_blocked().as_deref(),
            )
        }))
        .child(guarded(
            Button::new("sign-in-another", sign_in)
                .icon(Icon::User)
                .on_click(self.adds(|adding, front| adding.sign_in_another(front), cx)),
            self.front
                .adding_blocked()
                .or_else(|| cannot.clone())
                .as_deref(),
        ))
        .children(cannot.map(|cannot| note(&cannot, theme)))
        .children(
            adding
                .refused()
                .map(|(test, address)| self.report(test, address, &view.project_id, theme, cx)),
        )
    }

    /// Whether replacing the key `key` deletes it here, or who keeps it (SEC-076, SEC-007).
    pub(in crate::app) fn old_key(
        &self,
        key: Option<&OldKey>,
        theme: &Theme,
    ) -> Option<gpui::Stateful<Div>> {
        let said = when_replaced(key?, self.front.platform)?;
        Some(text(&said, theme))
    }

    /// After a paste, what the clipboard may still hold, and the offer to empty it (CON-012).
    fn clipboard_offer(
        &self,
        adding: &Adding,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        // An account is chosen after its client was supplied: no key is pasted there.
        let client =
            matches!(adding.place(), Place::Google(_)) || matches!(adding.page(), Page::Account(_));
        let status = match adding.clipboard() {
            Clipboard::Nothing => return None,
            Clipboard::Emptied => Status::Info,
            Clipboard::Offered | Clipboard::Refused => Status::Warning,
        };
        let sentence = match (adding.clipboard(), client) {
            (Clipboard::Emptied, false) => tr!(
                "The clipboard was emptied. A clipboard history your system keeps may still hold \
                 the key: clear it there."
            ),
            (Clipboard::Emptied, true) => tr!(
                "The clipboard was emptied. A clipboard history your system keeps may still hold \
                 the secret: clear it there."
            ),
            (Clipboard::Refused, false) => tr!(
                "The clipboard could not be emptied: the browser refused, so it still holds the \
                 key. Copy something else over it, and clear the clipboard history if your system \
                 keeps one."
            ),
            (Clipboard::Refused, true) => tr!(
                "The clipboard could not be emptied: the browser refused, so it may still hold \
                 the secret. Copy something else over it, and clear the clipboard history if your \
                 system keeps one."
            ),
            (_, false) => {
                said::notice(firecraft_engine::commands::connections::Notice::ClearClipboard)
            }
            (_, true) => tr!(
                "If you pasted the client file or its secret, it is still in the clipboard, and \
                 in its history where your system keeps one."
            ),
        };
        let offer = adding.offer();
        let clear = (adding.clipboard() == Clipboard::Offered).then(|| {
            Button::new("clear-clipboard", tr!("Clear the clipboard"))
                .height(Height::Compact)
                .on_click(cx.listener(move |_, _, window, cx| {
                    let writing = clipboard::write(String::new(), cx);
                    cx.spawn_in(window, async move |this, cx| {
                        let done = writing.await.is_ok();
                        // The view may be gone by the time the browser answers.
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.on_adding(|adding, _| adding.emptied(offer, done), window, cx);
                        });
                    })
                    .detach();
                }))
                .into_any_element()
        });
        Some(banner(
            "clipboard",
            status,
            &sentence,
            clear.into_iter().collect(),
            theme,
        ))
    }

    fn result_step(
        &self,
        body: Div,
        outcome: &Outcome,
        adding: &Adding,
        inputs: &Inputs,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let not_needed = adding.file_not_needed().map(|name| {
            let sentence = if name.is_empty() {
                tr!(
                    "FireCraft no longer needs the key file: it holds the key itself, keeps no \
                     reference to the file and never reads it again. The file was not changed or \
                     deleted; delete it, or keep it where only you can read it."
                )
            } else {
                tr!(
                    "FireCraft no longer needs the file {name}: it holds the key itself, keeps no \
                     reference to the file and never reads it again. The file was not changed or \
                     deleted; delete it, or keep it where only you can read it.",
                    name = name
                )
            };
            banner("file", Status::Info, &sentence, Vec::new(), theme)
        });
        match outcome {
            Outcome::Credential(view, key, test) => body
                .child(banner(
                    "saved",
                    Status::Success,
                    &tr!(
                        "{name} uses the new credential. Its settings are as they were.",
                        name = view.name.as_str()
                    ),
                    Vec::new(),
                    theme,
                ))
                .children(
                    key.as_ref()
                        .and_then(|key| once_replaced(key, self.front.platform))
                        .map(|said| text(&said, theme)),
                )
                .child(facts(
                    &[(
                        tr!("Principal"),
                        connections::principal(view),
                        Type::MonoSmall,
                    )],
                    self.class == LayoutClass::Compact,
                    theme,
                ))
                .children(test.as_ref().map(|test| {
                    let principal = connections::principal(view);
                    self.report(test, &principal, &view.project_id, theme, cx)
                }))
                .children(not_needed),
            Outcome::Added(output) => {
                let unknown = output.connection.is_none()
                    && output.not_saved == Some(NotSaved::ProjectUnknown);
                body.when(unknown, |el| {
                    let project = adding
                        .form
                        .project()
                        .unwrap_or_else(|| tr!("the project named in the key"));
                    el.child(banner(
                        "project-unknown",
                        Status::Warning,
                        &tr!(
                            "Google does not know the project {project} for this credential, so \
                             nothing was saved. Check the project ID, or type another one and try \
                             again.",
                            project = project
                        ),
                        Vec::new(),
                        theme,
                    ))
                    .children(adding.other_project().map(|said| note(&said, theme)))
                    .child(rows_of(any(inputs.text(Field::Project)), theme))
                })
                .map(|el| self.saved(el, output, adding.form.project.trim(), theme, cx))
                .children(not_needed)
                .children(adding.notices().iter().map(|notice| note(notice, theme)))
            }
        }
    }

    /// The connection that was saved, if one was, and what its test found.
    fn saved(
        &self,
        body: Div,
        output: &AddOutput,
        project: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let (principal, project) = output.connection.as_ref().map_or_else(
            || (tr!("Unknown"), project.to_owned()),
            |view| (connections::principal(view), view.project_id.clone()),
        );
        body.children(output.connection.as_ref().map(|view| {
            banner(
                "saved",
                Status::Success,
                &tr!("Connection saved: {name}.", name = view.name.as_str()),
                Vec::new(),
                theme,
            )
        }))
        .children(output.connection.as_ref().map(|view| {
            facts(
                &[
                    (tr!("Project"), view.project_id.clone(), Type::MonoSmall),
                    (tr!("Principal"), principal.clone(), Type::MonoSmall),
                ],
                self.class == LayoutClass::Compact,
                theme,
            )
        }))
        .children(output.connection.as_ref().map(|view| marks(view, theme)))
        .children(
            output
                .test
                .as_ref()
                .map(|test| self.report(test, &principal, &project, theme, cx)),
        )
    }
}

/// Whether the dialog waits for a key or a client to be read or checked.
fn is_reading(adding: &Adding) -> bool {
    match adding.page() {
        Page::Google(flow) => flow.is_reading(),
        _ => adding.is_busy(),
    }
}

/// The tag of a connection, and that it is read-only.
fn marks(view: &ConnectionView, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(theme.space.s)
        .child(environment_tag(connections::environment(view)))
        .when(view.read_only, |el| {
            el.child(note(&tr!("Read-only"), theme))
        })
}

/// What there is of `shown`, as rows of a form.
fn any(shown: impl IntoIterator<Item = Entity<TextField>>) -> Vec<AnyElement> {
    shown
        .into_iter()
        .map(IntoElement::into_any_element)
        .collect()
}

/// A line with room around it, between two parts of a step.
fn rule(theme: &Theme) -> Div {
    div().w_full().py(theme.space.xs).child(line(theme))
}

/// What is asked before a credential is replaced by that of another principal.
pub(super) fn replace_body(
    view: &ConnectionView,
    check: &CheckCredentialOutput,
    stacked: bool,
    body: Div,
    theme: &Theme,
) -> Div {
    if check.old_method == MethodName::GoogleSignIn && view.method == MethodName::GoogleSignIn {
        return account_body(view, check, stacked, body, theme);
    }
    let name = view.name.as_str();
    let claim = check
        .claimed
        .as_ref()
        .map(|account| connections::claim(name, &account.shown));
    let old = principal_shown(&check.old).unwrap_or_else(|| match claim {
        Some(_) => tr!("Not known"),
        None => connections::principal(view),
    });
    let sentence = match check.principals {
        _ if claim.is_some() => tr!(
            "{claim} Replace the credential anyway?",
            claim = claim.unwrap_or_default()
        ),
        Principals::OldUnknown => tr!(
            "The principal {name} uses now is not known ({old}). The new key belongs to a \
             service account. Replace the credential anyway?",
            name = name,
            old = old.as_str()
        ),
        Principals::NewUnknown => tr!(
            "{name} uses {old} now. The principal of the new credential is not known. Replace \
             the credential anyway?",
            name = name,
            old = old.as_str()
        ),
        Principals::NeitherKnown => tr!(
            "Neither the principal {name} uses now nor that of the new credential is known. \
             Replace the credential anyway?",
            name = name
        ),
        _ => tr!(
            "{name} uses {old} now. The new key belongs to another service account, so what the \
             connection can reach may change. Its settings stay.",
            name = name,
            old = old.as_str()
        ),
    };
    let mut rows = vec![(tr!("Now"), old, Type::MonoSmall)];
    rows.extend(
        check
            .new
            .address
            .as_ref()
            .map(|address| (tr!("New key"), address.shown.clone(), Type::MonoSmall)),
    );
    body.child(text(&sentence, theme))
        .child(facts(&rows, stacked, theme))
}

/// What the settings of `view` let the account that it is given do: whether it can change data, and
/// the quota project when it is not the connection's own (SEC-050, CON-023).
fn allowed(view: &ConnectionView) -> Vec<(String, String, Type)> {
    let changes = if view.read_only {
        tr!("Refused, the connection is read-only")
    } else {
        tr!("Allowed, the connection is not read-only")
    };
    let mut rows = vec![(tr!("Changes"), changes, Type::Small)];
    rows.extend(match &view.quota_project {
        QuotaProject::ConnectionProject => None,
        QuotaProject::Project { project_id } => {
            Some((tr!("Quota project"), project_id.clone(), Type::MonoSmall))
        }
        QuotaProject::None => Some((
            tr!("Quota project"),
            tr!("None, the requests name no project"),
            Type::Small,
        )),
    });
    rows
}

/// What is asked before a connection is given a Google account that is not known to be the one it
/// used before (CON-101).
fn account_body(
    view: &ConnectionView,
    check: &CheckCredentialOutput,
    stacked: bool,
    body: Div,
    theme: &Theme,
) -> Div {
    let unknown = || tr!("Not known");
    let old = principal_shown(&check.old).unwrap_or_else(unknown);
    let new = principal_shown(&check.new).unwrap_or_else(unknown);
    let sentence = if let Some(account) = &check.claimed {
        tr!(
            "{claim} So it cannot be told whose access it had. Its project and its settings stay.",
            claim = connections::claim(&view.name, &account.shown)
        )
    } else if check.principals == Principals::BothKnownDiffer {
        tr!(
            "You chose another account than the one this connection used before, so what it can \
             reach may change. Its project and its settings stay."
        )
    } else {
        tr!(
            "It cannot be told whether this is the account that the connection used before, so \
             what it can reach may change. Its project and its settings stay."
        )
    };
    let mut rows = vec![
        (tr!("Account before"), old, Type::MonoSmall),
        (tr!("Account chosen"), new, Type::MonoSmall),
    ];
    rows.extend(allowed(view));
    body.child(super::dialogs::named(view, theme))
        .child(text(&sentence, theme))
        .child(facts(&rows, stacked, theme))
}

/// The name of an account or a client, or of something else that is told apart by it.
fn named(id: &'static str, name: &str, at: usize) -> SharedString {
    SharedString::from(format!("{id}-{at}-{name}"))
}
