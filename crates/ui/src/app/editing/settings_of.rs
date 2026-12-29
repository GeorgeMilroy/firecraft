//! A connection's settings (CON-060, spec 005 section 9), from its menu on Home and from its
//! overview: every setting `connections.update` takes, with Save and Cancel.
//!
//! The project and the hosts are shown and cannot be changed (SEC-054). Only what the user
//! changed is sent. A value the interface can judge is judged on Save, next to its field; a value
//! the engine refuses is said with the field it belongs to, which the engine names (the fact
//! `setting`), and that field takes the focus (CON-112).
//!
//! The dialog says in words what a change of tag or of read-only does before it is saved
//! (SEC-050, SEC-051). Save sends the changes without a confirmation; when the engine wants one
//! (SEC-131), the Confirmation component names each change it is about with its old and new
//! value, in the form's place. Confirming sends the same changes with the text the engine asked
//! for; Cancel sends nothing and goes back to the form as it was.

use egui::accesskit::Role;
use egui::{Id, Response, RichText, Ui, UiBuilder, WidgetInfo};
use firecraft_engine::commands::connections::{Update, UpdateOutput, UpdateParams};
use firecraft_engine::connections::view::{
    ConnectionView, LOCAL_IS_FOR_EMULATORS, MethodName, QuotaProject, SETTING_INVALID, Shown, Tag,
    WRONG_KIND,
};
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ui_core::app::add::words::text_refusal;
use firecraft_ui_core::app::confirming;

use super::super::confirming::{Confirming, Statement};
use super::super::kept::ended;
use super::super::screens::Screens;
use super::super::view;
use super::{Outcome, colour, credential};
use crate::components::chip::{Environment, Status, environment_tag};
use crate::components::choice::{checkbox, radio_group};
use crate::components::overlay::{self, Answer, Confirmation, Overlay};
use crate::components::{Button, TextArea, TextField, feedback};
use crate::fonts::Type;
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;
use crate::{a11y, ident, wire};

/// The colors the dialog draws (UX-064).
pub const INKS: &[Ink] = &[TEXT, DATA];
/// A sentence.
const TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);
/// A fixed value: the project and the hosts.
const DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);

/// The tags a real project can carry: Local is for emulators (CON-033).
const REAL_TAGS: [Tag; 3] = [Tag::Production, Tag::Staging, Tag::Development];

/// A setting of the dialog, to name it where it is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Name,
    Environment,
    ReadOnly,
    Colour,
    Database,
    Quota,
    Concurrency,
    Notes,
}

impl Field {
    /// The field of the engine's key `key`, as the fact `setting` of a refusal names it.
    fn of_key(key: &str) -> Option<Self> {
        [
            (wire!("name"), Self::Name),
            (wire!("colour"), Self::Colour),
            (wire!("default_database"), Self::Database),
            (wire!("quota_project"), Self::Quota),
            (wire!("request_concurrency"), Self::Concurrency),
            (wire!("notes"), Self::Notes),
            (wire!("environment"), Self::Environment),
            (wire!("read_only"), Self::ReadOnly),
        ]
        .into_iter()
        .find_map(|(known, field)| (known == key).then_some(field))
    }

    /// The setting's label, as the dialog shows it.
    fn label(self) -> String {
        match self {
            Self::Name => tr!("Name"),
            Self::Environment => tr!("Environment"),
            Self::ReadOnly => tr!("Read-only"),
            Self::Colour => tr!("Colour"),
            Self::Database => tr!("Default database"),
            Self::Quota => tr!("Quota project"),
            Self::Concurrency => tr!("Request concurrency"),
            Self::Notes => tr!("Notes"),
        }
    }
}

/// Where the quota project comes from (CON-023).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quota {
    Own,
    Another,
    Nothing,
}

/// What the dialog's fields hold.
#[derive(Clone, Debug)]
struct Form {
    name: String,
    /// The index of the tag in [`REAL_TAGS`]; unused for an emulator, which stays Local.
    tag: usize,
    read_only: bool,
    colour: u8,
    database: String,
    quota: Quota,
    quota_project: String,
    concurrency: String,
    notes: String,
}

impl Form {
    fn of(view: &ConnectionView) -> Self {
        let (quota, quota_project) = match &view.quota_project {
            QuotaProject::ConnectionProject => (Quota::Own, String::new()),
            QuotaProject::Project { project_id } => (Quota::Another, project_id.clone()),
            QuotaProject::None => (Quota::Nothing, String::new()),
        };
        Self {
            name: view.name.clone(),
            tag: REAL_TAGS
                .iter()
                .position(|tag| *tag == view.environment)
                .unwrap_or_default(),
            read_only: view.read_only,
            colour: view.colour.unwrap_or_default(),
            database: view.default_database.clone(),
            quota,
            quota_project,
            concurrency: view.request_concurrency.to_string(),
            notes: view.notes.clone(),
        }
    }

    /// The tag chosen.
    fn tag(&self, view: &ConnectionView) -> Tag {
        if view.method == MethodName::Emulator {
            Tag::Local
        } else {
            REAL_TAGS.get(self.tag).copied().unwrap_or(view.environment)
        }
    }

    /// The quota project chosen.
    fn quota(&self) -> QuotaProject {
        match self.quota {
            Quota::Own => QuotaProject::ConnectionProject,
            Quota::Another => QuotaProject::Project {
                project_id: self.quota_project.trim().to_owned(),
            },
            Quota::Nothing => QuotaProject::None,
        }
    }

    /// What to send: only the settings that changed, with the fields they are. A value the
    /// interface can judge itself is refused here, naming its field.
    fn changes(&self, view: &ConnectionView) -> Result<(UpdateParams, Vec<Field>), Refusal> {
        let mut params = UpdateParams {
            connection: view.id.clone(),
            name: None,
            environment: None,
            read_only: None,
            quota_project: None,
            colour: None,
            notes: None,
            default_database: None,
            request_concurrency: None,
            automatic_counts: None,
            principal_label: None,
        };
        let mut fields = Vec::new();
        let name = self.name.trim();
        if name.is_empty() {
            return Err(Refusal::at(Field::Name, tr!("Give the connection a name.")));
        }
        if name != view.name {
            params.name = Some(name.to_owned());
            fields.push(Field::Name);
        }
        let tag = self.tag(view);
        if tag != view.environment {
            params.environment = Some(tag);
            fields.push(Field::Environment);
        }
        if self.read_only != view.read_only {
            params.read_only = Some(self.read_only);
            fields.push(Field::ReadOnly);
        }
        if Some(self.colour).filter(|colour| *colour != 0) != view.colour {
            params.colour = Some(self.colour);
            fields.push(Field::Colour);
        }
        let database = self.database.trim();
        if database.is_empty() {
            return Err(Refusal::at(
                Field::Database,
                tr!("Name the database; the project's first one is called (default)."),
            ));
        }
        if database != view.default_database {
            params.default_database = Some(database.to_owned());
            fields.push(Field::Database);
        }
        if takes_quota(view) {
            if self.quota == Quota::Another && self.quota_project.trim().is_empty() {
                return Err(Refusal::at(
                    Field::Quota,
                    tr!("Type the ID of the project to name as the quota project."),
                ));
            }
            let quota = self.quota();
            if quota != view.quota_project {
                params.quota_project = Some(quota);
                fields.push(Field::Quota);
            }
        }
        // The engine holds the upper bound, and names this field when it refuses a value.
        let concurrency = self
            .concurrency
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|count| *count > 0)
            .ok_or_else(|| {
                Refusal::at(Field::Concurrency, tr!("Type a whole number from 1 to 64."))
            })?;
        if concurrency != view.request_concurrency {
            params.request_concurrency = Some(concurrency);
            fields.push(Field::Concurrency);
        }
        if self.notes != view.notes {
            params.notes = Some(self.notes.clone());
            fields.push(Field::Notes);
        }
        Ok((params, fields))
    }
}

/// Whether the connection's requests carry a quota project, which is so for a user's
/// credentials (CON-023): a Google sign-in, a pasted token, and `gcloud` unless its account is a
/// service account.
fn takes_quota(view: &ConnectionView) -> bool {
    match view.method {
        MethodName::GoogleSignIn | MethodName::PastedToken => true,
        MethodName::Gcloud => !view
            .principal
            .as_ref()
            .is_some_and(|principal| principal.details.ends_with(wire!("gserviceaccount.com"))),
        MethodName::ServiceAccountKey | MethodName::Emulator => false,
    }
}

/// Why the settings were not saved, and which setting it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// The setting, when one is known.
    field: Option<Field>,
    sentence: String,
    /// The engine's error, when the engine refused: what the diagnostics count (ARC-050).
    error: Option<Error>,
}

impl Refusal {
    fn at(field: Field, reason: String) -> Self {
        Self {
            field: Some(field),
            sentence: tr!("{field}: {reason}", field = field.label(), reason = reason),
            error: None,
        }
    }

    /// The engine's refusal of `fields`, the settings that were sent.
    fn of(error: &Error, fields: &[Field]) -> Self {
        Self {
            error: Some(error.clone()),
            ..Self::said(error, fields)
        }
    }

    fn said(error: &Error, fields: &[Field]) -> Self {
        let code = error.code();
        let field = if code == WRONG_KIND || code == LOCAL_IS_FOR_EMULATORS {
            Some(Field::Environment)
        } else if code.as_str() == wire!("clients.project_id_invalid") {
            Some(Field::Quota)
        } else if code == SETTING_INVALID {
            // The engine names the setting it refused; an older answer may not.
            let named = error
                .fact(wire!("setting"))
                .and_then(|value| value.as_text())
                .and_then(Field::of_key);
            named.or(match fields {
                [one] => Some(*one),
                _ => None,
            })
        } else {
            None
        };
        if code == CONFIRMATION_REQUIRED {
            return Self {
                field: None,
                error: None,
                sentence: tr!(
                    "One of the changes must be confirmed first, so nothing was saved. Save \
                     again to confirm it."
                ),
            };
        }
        match field {
            Some(Field::Quota) => Self::at(
                Field::Quota,
                tr!("it is not a Google Cloud project ID, so nothing was saved."),
            ),
            Some(Field::Environment) => Self::at(
                Field::Environment,
                tr!("this connection cannot take that tag, so nothing was saved."),
            ),
            Some(field) => Self::at(
                field,
                match text_refusal(error) {
                    Some(refused) => tr!("{failure}, so nothing was saved.", failure = refused),
                    None => tr!("FireCraft does not take this value, so nothing was saved."),
                },
            ),
            None if code == SETTING_INVALID => Self {
                field: None,
                error: None,
                sentence: tr!(
                    "One of the changed settings was refused, so nothing was saved: {fields}. \
                     Change one at a time to see which.",
                    fields = fields
                        .iter()
                        .map(|field| field.label())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            },
            None => Self {
                field: None,
                error: None,
                sentence: tr!(
                    "The settings were not saved: {problem}, code {code}.",
                    problem = view::category_name(error.category()).to_lowercase(),
                    code = code.as_str()
                ),
            },
        }
    }

    /// The sentence, for the field `field` when the refusal is about it.
    fn on(&self, field: Field) -> Option<String> {
        (self.field == Some(field)).then(|| self.sentence.clone())
    }
}

/// The changes that Save sends.
#[derive(Clone, Debug)]
struct Request {
    /// The connection as it was when they were made.
    view: ConnectionView,
    params: UpdateParams,
    /// The fields they are.
    fields: Vec<Field>,
}

/// The settings dialog, while it is open, and the save on its way.
#[derive(Default)]
pub(crate) struct Flow {
    overlay: Overlay,
    /// The connection, as it was when the dialog opened.
    target: Option<ConnectionView>,
    form: Option<Form>,
    /// Where the save stands: sent, or waiting for the user to confirm it (SEC-131).
    save: Confirming<Request>,
    saving: Option<Invocation<UpdateOutput>>,
    /// The connection as it was when the confirmation was made from it.
    asked_of: Option<ConnectionView>,
    /// The confirmation, while it is asked for.
    confirmation: Overlay,
    /// The Save button, which gets the focus back from the confirmation.
    save_button: Option<Id>,
    refusal: Option<Refusal>,
    /// The field the engine refused, which takes the focus at the next frame (CON-112).
    focus: Option<Field>,
}

impl Flow {
    /// Opens the settings of `view`; the control of the ID `opener` gets the focus back when the
    /// dialog closes.
    pub(crate) fn open_for(&mut self, view: &ConnectionView, opener: Option<egui::Id>) {
        self.target = Some(view.clone());
        self.form = Some(Form::of(view));
        self.refusal = None;
        self.focus = None;
        self.overlay.open_for(opener);
    }

    /// Closes the dialog and forgets what its fields hold.
    fn close(&mut self, ctx: &egui::Context) {
        self.overlay.close(ctx);
        self.target = None;
        self.form = None;
        self.refusal = None;
    }

    /// Takes in a save that ended: closes the dialog once saved, asks for the confirmation the
    /// engine wants, or says the refusal. `listed` are the connections as Home lists them, whose
    /// values are the ones a change starts from.
    pub(crate) fn follow(
        &mut self,
        ctx: &egui::Context,
        listed: &[ConnectionView],
    ) -> Option<Outcome> {
        let result = ended(self.saving.as_mut()?)?;
        self.saving = None;
        let Request {
            view,
            params,
            fields,
        } = self.save.sent()?.clone();
        let now = listed.iter().find(|one| one.id == view.id);
        let asks = result.as_ref().err().and_then(|error| {
            Statement::of_refused_connection(error, now.unwrap_or(&view), &params)
        });
        // With the dialog closed there is no form to go back to: nothing is asked, and the
        // refusal is said.
        let asks = asks.filter(|_| self.overlay.is_open());
        let asking = asks.is_some();
        self.save.answered(asks);
        if asking {
            self.asked_of = Some(now.unwrap_or(&view).clone());
            self.confirmation.open_for(self.save_button);
            ctx.request_repaint();
            return None;
        }
        match result {
            Ok(output) => {
                self.close(ctx);
                Some(Outcome::Done(tr!(
                    "The settings of {name} were saved.",
                    name = output.connection.name.as_str()
                )))
            }
            Err(error) => {
                let refusal = Refusal::of(&error, &fields);
                if self.overlay.is_open() {
                    self.focus = refusal.field;
                    self.refusal = Some(refusal);
                    None
                } else {
                    Some(Outcome::Failed(view::stated(
                        &error,
                        tr!(
                            "The settings of {name} were not saved. {reason}",
                            name = view.name.as_str(),
                            reason = refusal.sentence
                        ),
                    )))
                }
            }
        }
    }
}

/// A sentence of the dialog.
fn sentence(ui: &mut Ui, text: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Small.wrapped(text).color(TEXT.color(&palette)));
}

/// A value that cannot be changed, under its label: read aloud as one, "label: value".
fn fixed(ui: &mut Ui, label: &str, value: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let title = ui.label(Type::Small.wrapped(label).color(TEXT.color(&palette)));
    a11y::node(&title, egui::accesskit::Node::set_hidden);
    let shown = ui.label(
        RichText::new(value)
            .text_style(Type::Mono.style())
            .color(DATA.color(&palette)),
    );
    let name = tr!("{label}: {value}", label = label, value = value);
    // A label's name comes from its value, so both carry the sentence.
    a11y::node(&shown, |node| {
        node.set_label(name.as_str());
        node.set_value(name.as_str());
    });
    ui.add_space(space::S);
}

/// The hosts of the connection, in words: Google's, or the emulators' addresses.
fn hosts(view: &ConnectionView) -> String {
    if view.method == MethodName::Emulator {
        let addresses: Vec<String> = view
            .emulators
            .iter()
            .map(|emulator| format!("{}:{}", emulator.address.host, emulator.address.port))
            .collect();
        if addresses.is_empty() {
            tr!("The emulators on this machine")
        } else {
            addresses.join(", ")
        }
    } else {
        tr!("Google's service hosts (googleapis.com)")
    }
}

/// The colour choice: no colour, or one of the eight, each by its name beside its mark.
fn colour_choice(ui: &mut Ui, chosen: &mut u8, disabled: Option<&str>) {
    let label = Field::Colour.label();
    let _ = ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::RadioGroup)
            .accessibility_label(label.as_str()),
        |ui| {
            sentence(ui, &label);
            sentence(
                ui,
                &tr!("Shown beside the environment tag, never in its place."),
            );
            // One option is one group: its swatch, its radio and its name sit close together,
            // and the options are set further apart, so that a swatch is read with its own
            // name and never with the one before it. Each group asks for its own width, which
            // it measured at the frame before, so that the row wraps between groups, never
            // inside one.
            let mut option = |ui: &mut Ui, value: u8| {
                let id = ui.scope_id().with((ident!("colour-option"), value));
                let size = ui
                    .data(|data| data.get_temp::<egui::Vec2>(id))
                    .unwrap_or_default();
                let group = ui.allocate_ui_with_layout(
                    size,
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = space::XS;
                        if value != 0 {
                            colour::swatch(ui, value);
                        }
                        let name = colour::name(value);
                        let selected = *chosen == value;
                        let response = ui.add_enabled(
                            disabled.is_none(),
                            egui::RadioButton::new(selected, name.as_str()),
                        );
                        response.widget_info(|| {
                            WidgetInfo::selected(
                                Role::RadioButton,
                                disabled.is_none(),
                                selected,
                                &name,
                            )
                        });
                        if response.clicked() {
                            *chosen = value;
                        }
                    },
                );
                let measured = group.response.rect.size();
                if measured != size {
                    ui.data_mut(|data| data.insert_temp(id, measured));
                    // Placed again at the next frame, by the width just measured.
                    ui.ctx().request_repaint();
                }
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = space::L;
                option(ui, 0);
                for value in colour::CHOICES {
                    option(ui, value);
                }
            });
        },
    );
}

/// The dialog's body. Returns whether removing the credential was asked for.
fn body(
    ui: &mut Ui,
    view: &ConnectionView,
    form: &mut Form,
    refusal: Option<&Refusal>,
    busy: bool,
    focus: &mut Option<Field>,
) -> bool {
    let busy_reason = busy.then(|| tr!("Wait until the settings are saved."));
    let disabled = busy_reason.as_deref();
    if let Some(refusal) = refusal {
        if let Some(error) = &refusal.error {
            view::note(ui.ctx(), error);
        }
        feedback::banner(ui, Status::Danger, &refusal.sentence, None);
        ui.add_space(space::S);
    }
    // The field the engine refused takes the focus once, as it is drawn (CON-112).
    let mut focus_on = |field: Field, response: &Response| {
        if *focus == Some(field) {
            response.request_focus();
            *focus = None;
        }
    };
    fixed(ui, &tr!("Project"), &view.project_id);
    fixed(ui, &tr!("Hosts"), &hosts(view));
    sentence(
        ui,
        &tr!(
            "The project and the hosts are fixed when a connection is created, so that its \
             requests never go anywhere else. To reach another project, add a connection for it."
        ),
    );
    ui.add_space(space::M);

    let mut name = TextField::new(Field::Name.label(), &mut form.name)
        .error(refusal.and_then(|refusal| refusal.on(Field::Name)));
    if let Some(reason) = disabled {
        name = name.disabled(reason);
    }
    let shown = name.show(ui);
    focus_on(Field::Name, &shown);
    ui.add_space(space::S);

    if view.method == MethodName::Emulator {
        sentence(ui, &Field::Environment.label());
        let _ = environment_tag(ui, Environment::Local);
        sentence(ui, &tr!("An emulator connection is always Local."));
    } else {
        let options: Vec<String> = REAL_TAGS
            .iter()
            .map(|tag| super::environment_of(*tag).name())
            .collect();
        let _ = radio_group(
            ui,
            &Field::Environment.label(),
            &mut form.tag,
            &options,
            disabled,
        );
        let chosen = form.tag(view);
        if chosen != view.environment {
            if chosen == Tag::Production {
                sentence(
                    ui,
                    &tr!(
                        "Saving marks it Production: its tag and colour warn wherever its data \
                         is shown."
                    ),
                );
            } else if view.environment == Tag::Production {
                sentence(
                    ui,
                    &tr!(
                        "Saving takes away the Production tag: its data is no longer shown \
                         with that warning."
                    ),
                );
            }
        }
    }
    // The tag as it will be shown, with the colour beside it, never in its place (SEC-051).
    ui.horizontal_wrapped(|ui| {
        let _ = environment_tag(ui, super::environment_of(form.tag(view)));
        let _ = colour::mark(ui, Some(form.colour));
    });
    ui.add_space(space::S);

    let _ = checkbox(
        ui,
        &mut form.read_only,
        &tr!("Read-only: refuse every change to this project's data"),
        false,
        disabled,
    );
    if view.read_only && !form.read_only {
        sentence(
            ui,
            &tr!(
                "Saving turns read-only off: FireCraft then sends the changes you make to this \
                 project."
            ),
        );
    }
    ui.add_space(space::S);

    colour_choice(ui, &mut form.colour, disabled);
    ui.add_space(space::S);

    let mut database = TextField::new(Field::Database.label(), &mut form.database)
        .hint(tr!("The Firestore database opened first."))
        .error(refusal.and_then(|refusal| refusal.on(Field::Database)));
    if let Some(reason) = disabled {
        database = database.disabled(reason);
    }
    let shown = database.show(ui);
    focus_on(Field::Database, &shown);
    ui.add_space(space::S);

    if takes_quota(view) {
        let google = view.method == MethodName::GoogleSignIn;
        let mut choices = vec![
            (
                Quota::Own,
                tr!(
                    "This connection's project ({project})",
                    project = view.project_id.as_str()
                ),
            ),
            (Quota::Another, tr!("Another project")),
        ];
        if google {
            choices.push((Quota::Nothing, tr!("None: send no quota project")));
        }
        let options: Vec<String> = choices.iter().map(|(_, label)| label.clone()).collect();
        let mut index = choices
            .iter()
            .position(|(quota, _)| *quota == form.quota)
            .unwrap_or_default();
        let _ = radio_group(ui, &Field::Quota.label(), &mut index, &options, disabled);
        form.quota = choices.get(index).map_or(Quota::Own, |(quota, _)| *quota);
        sentence(
            ui,
            &tr!(
                "Requests made with a user's credentials name a project that Google counts \
                 them against."
            ),
        );
        if form.quota == Quota::Another {
            let mut project = TextField::new(tr!("Quota project ID"), &mut form.quota_project)
                .error(refusal.and_then(|refusal| refusal.on(Field::Quota)));
            if let Some(reason) = disabled {
                project = project.disabled(reason);
            }
            let shown = project.show(ui);
            focus_on(Field::Quota, &shown);
        } else if let Some(text) = refusal.and_then(|refusal| refusal.on(Field::Quota)) {
            sentence(ui, &text);
        }
        ui.add_space(space::S);
    }

    let mut concurrency = TextField::number(Field::Concurrency.label(), &mut form.concurrency)
        .hint(tr!("How many requests it sends at once: 1 to 64."))
        .error(refusal.and_then(|refusal| refusal.on(Field::Concurrency)));
    if let Some(reason) = disabled {
        concurrency = concurrency.disabled(reason);
    }
    let shown = concurrency.show(ui);
    focus_on(Field::Concurrency, &shown);
    ui.add_space(space::S);

    let mut notes = TextArea::new(Field::Notes.label(), &mut form.notes)
        .hint(tr!("Free text, for you."))
        .error(refusal.and_then(|refusal| refusal.on(Field::Notes)));
    if let Some(reason) = disabled {
        notes = notes.disabled(reason);
    }
    let shown = notes.show(ui);
    focus_on(Field::Notes, &shown);

    // Removing the credential with every connection that uses it (CON-109).
    let Some(removal) = credential::Removal::of(view) else {
        return false;
    };
    ui.add_space(space::M);
    sentence(ui, &tr!("Credential"));
    sentence(ui, &credential::Removal::explained(removal));
    Button::danger(removal.action())
        .icon(Icon::Trash)
        .disabled_if(busy_reason)
        .show(ui)
        .clicked()
}

/// What the confirmation of `request` says: each change of `statement` with its values, what is
/// saved with them, and that they can be changed back (SEC-131, UX-162).
fn confirmation(request: &Request, statement: &Statement) -> Confirmation {
    let name = Shown::of(&request.view.name).shown;
    let others: Vec<String> = request
        .fields
        .iter()
        .filter(|field| !matches!(field, Field::Environment | Field::ReadOnly))
        .map(|field| field.label())
        .collect();
    let back = tr!("You can change this back in the connection's settings.");
    Confirmation {
        title: tr!("Change how {name} is protected?", name = name.as_str()),
        message: tr!(
            "Saving changes what warns you of this project, or what refuses changes to it:"
        ),
        changes: statement.lines(),
        note: Some(if others.is_empty() {
            back
        } else {
            tr!(
                "{back} Saved with it: {settings}.",
                back = back,
                settings = others.join(", ")
            )
        }),
        target: Some(name),
        environment: Some(super::environment_of(request.view.environment)),
        confirm: tr!("Save settings"),
        icon: None,
    }
}

/// The confirmation, while the engine wants one. Returns whether it is still asked: the form is
/// not drawn then.
fn confirm(ctx: &egui::Context, screens: &mut Screens) -> bool {
    let flow = &mut screens.editing.settings;
    let Some((request, statement)) = flow.save.asked() else {
        return false;
    };
    // The connection is not what the question says any more: back to the form, nothing saved.
    let listed = screens.connections.listed();
    if let Some(asked) = &flow.asked_of
        && !confirming::still_holds(asked, listed.iter().find(|one| one.id == asked.id))
    {
        flow.save.cancel();
        flow.confirmation.close(ctx);
        flow.refusal = Some(Refusal {
            field: None,
            sentence: confirming::no_longer_holds(),
            error: None,
        });
        ctx.request_repaint();
        return false;
    }
    let answer = overlay::confirmation(
        ctx,
        Id::unique(ident!("connection-settings-confirmation")),
        &confirmation(request, statement),
        &mut flow.confirmation,
    );
    match answer {
        Answer::Waiting => return true,
        Answer::Cancelled => flow.save.cancel(),
        Answer::Confirmed => {
            if let Some((request, given)) = flow.save.confirm() {
                flow.saving = Some(
                    screens
                        .engine
                        .call_confirming::<Update>(request.params, given),
                );
            }
        }
    }
    ctx.request_repaint();
    false
}

/// The settings dialog, drawn every frame while it is open.
pub(crate) fn dialog(ctx: &egui::Context, screens: &mut Screens) {
    if confirm(ctx, screens) {
        return;
    }
    let flow = &mut screens.editing.settings;
    let (Some(target), Some(mut form)) = (flow.target.clone(), flow.form.clone()) else {
        return;
    };
    let busy = flow.saving.is_some();
    let refusal = flow.refusal.clone();
    let mut focus = flow.focus;
    let mut remove = false;
    let mut save_button = None;
    let answer = overlay::dialog(
        ctx,
        Id::unique(ident!("connection-settings")),
        &tr!("Settings of {name}", name = target.name.as_str()),
        &mut flow.overlay,
        |ui| remove = body(ui, &target, &mut form, refusal.as_ref(), busy, &mut focus),
        |ui| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            let save = Button::primary(tr!("Save")).busy(busy).show(ui);
            save_button = Some(save.id);
            (save.clicked() && !busy, cancel.clicked())
        },
    );
    flow.form = Some(form.clone());
    flow.focus = focus;
    if !busy {
        // While it is busy it is drawn as another control.
        flow.save_button = save_button;
    }
    if remove {
        // The settings close; the confirmation of the removal takes their place.
        flow.close(ctx);
        credential::start(ctx, screens, &target, None);
        return;
    }
    let Some((saved, cancelled)) = answer else {
        // Escape or the backdrop closed it: nothing is saved.
        if !flow.overlay.is_open() {
            flow.target = None;
            flow.form = None;
            flow.refusal = None;
        }
        return;
    };
    if cancelled {
        flow.close(ctx);
        return;
    }
    if saved {
        match form.changes(&target) {
            Err(refusal) => flow.refusal = Some(refusal),
            Ok((_, fields)) if fields.is_empty() => {
                // Nothing changed: there is nothing to send.
                flow.close(ctx);
            }
            Ok((params, fields)) => {
                flow.refusal = None;
                flow.save.send(Request {
                    view: target.clone(),
                    params: params.clone(),
                    fields,
                });
                flow.saving = Some(screens.engine.call::<Update>(params));
            }
        }
        ctx.request_repaint();
    }
}
