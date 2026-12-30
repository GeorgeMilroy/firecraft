//! Editing a connection: its settings, its place in the list, and removing its credential
//! (UX-364, CON-050, CON-055, CON-061, CON-109, SEC-131).
//!
//! Moved from `firecraft-ui`'s `app/editing/` and, for a connection, `app/confirming.rs`, without
//! what draws.

use firecraft_engine::commands::connections::{
    Arrange, ArrangeOutput, ArrangeParams, CredentialUsers, CredentialUsersOutput, Placement,
    RemoveCredential, RemoveCredentialOutput, RemoveCredentialParams, Update, UpdateOutput,
    UpdateParams,
};
use firecraft_engine::connections::view::{
    ConnectionState, ConnectionView, LOCAL_IS_FOR_EMULATORS, MethodName, QuotaProject,
    SETTING_INVALID, Tag, WRONG_KIND,
};
use firecraft_engine::{
    CONFIRMATION_REQUIRED, Given, Going, Invocation, Invoker, LeadsTo, StatedChange,
};
use firecraft_i18n::tr;
use firecraft_model::Error;

use super::home::Outcome;
use crate::app::add::words;
use crate::app::asked::asked;
use crate::app::confirming::{self, overtaken};
use crate::app::connections;
use crate::app::following::{all_ended, ended};
use crate::app::home::{SavedWith, removed_with};
use crate::app::view::{self, Load};
use crate::tokens::data::AUTOMATIC_COUNTS;
use crate::wire;

/// The tags a real project can carry: Local is for emulators (CON-033).
pub const REAL_TAGS: [Tag; 3] = [Tag::Production, Tag::Staging, Tag::Development];

/// A setting of the dialog, to name it where it is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Environment,
    ReadOnly,
    Colour,
    Database,
    Quota,
    Concurrency,
    AutomaticCounts,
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
            (wire!("automatic_counts"), Self::AutomaticCounts),
            (wire!("notes"), Self::Notes),
            (wire!("environment"), Self::Environment),
            (wire!("read_only"), Self::ReadOnly),
        ]
        .into_iter()
        .find_map(|(known, field)| (known == key).then_some(field))
    }

    /// The setting's label, as the dialog shows it.
    pub fn label(self) -> String {
        match self {
            Self::Name => tr!("Name"),
            Self::Environment => tr!("Environment"),
            Self::ReadOnly => tr!("Read-only"),
            Self::Colour => tr!("Colour"),
            Self::Database => tr!("Default database"),
            Self::Quota => tr!("Quota project"),
            Self::Concurrency => tr!("Request concurrency"),
            Self::AutomaticCounts => tr!("Automatic counts"),
            Self::Notes => tr!("Notes"),
        }
    }
}

/// Where the quota project comes from (CON-023).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quota {
    Own,
    Another,
    Nothing,
}

/// What the dialog's fields hold.
#[derive(Clone, Debug)]
pub struct Form {
    pub name: String,
    /// The index of the tag in [`REAL_TAGS`]; unused for an emulator, which stays Local.
    pub tag: usize,
    pub read_only: bool,
    pub colour: u8,
    pub database: String,
    pub quota: Quota,
    pub quota_project: String,
    pub concurrency: String,
    pub automatic_counts: bool,
    pub notes: String,
}

impl Form {
    pub fn of(view: &ConnectionView) -> Self {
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
            automatic_counts: view.automatic_counts,
            notes: view.notes.clone(),
        }
    }

    /// The tag chosen.
    pub fn tag(&self, view: &ConnectionView) -> Tag {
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
    pub fn changes(&self, view: &ConnectionView) -> Result<(UpdateParams, Vec<Field>), Refusal> {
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
        if self.automatic_counts != view.automatic_counts {
            params.automatic_counts = Some(self.automatic_counts);
            fields.push(Field::AutomaticCounts);
        }
        if self.notes != view.notes {
            params.notes = Some(self.notes.clone());
            fields.push(Field::Notes);
        }
        Ok((params, fields))
    }
}

/// What automatic counts do and what each costs (FS-202), where they stand to be turned on.
#[must_use]
pub fn counts_cost(view: &ConnectionView) -> String {
    let does = tr!(
        "FireCraft then counts the documents of the first {number} collections of a database when \
         they are listed or refreshed, and those of a query once it stays unchanged for a second.",
        number = AUTOMATIC_COUNTS
    );
    let costs = if view.method == MethodName::Emulator {
        tr!("Requests to an emulator are not billed.")
    } else {
        counts_billed()
    };
    tr!("{does} {costs}", does = does, costs = costs)
}

fn counts_billed() -> String {
    tr!(
        "Each count is billed as at least one read, and as one read for each 1,000 index entries \
         that it reads."
    )
}

/// Where a connection's requests go.
#[must_use]
pub fn hosts(view: &ConnectionView) -> String {
    if view.method != MethodName::Emulator {
        return tr!("Google's service hosts (googleapis.com)");
    }
    if view.emulators.is_empty() {
        return tr!("The emulators on this machine");
    }
    let addresses = view.emulators.iter().map(|emulator| &emulator.address);
    let addresses = addresses.map(|address| format!("{}:{}", address.host, address.port));
    connections::some_of(&addresses.collect::<Vec<_>>())
}

/// Whether the connection's requests carry a quota project, which is so for a user's
/// credentials (CON-023): a Google sign-in, a pasted token, and `gcloud` unless its account is a
/// service account.
pub fn takes_quota(view: &ConnectionView) -> bool {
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
pub struct Refusal {
    /// The setting, when one is known.
    pub field: Option<Field>,
    pub sentence: String,
    /// The engine's error, when the engine refused: what the diagnostics count (ARC-050).
    pub error: Option<Error>,
}

impl Refusal {
    fn at(field: Field, reason: String) -> Self {
        Self {
            field: Some(field),
            sentence: tr!("{field}: {reason}", field = field.label(), reason = reason),
            error: None,
        }
    }

    /// The connection leads elsewhere than when its settings were opened: what the form shows and
    /// changes was another project's, and is saved for no other.
    fn elsewhere() -> Self {
        Self {
            field: None,
            sentence: tr!(
                "This connection leads elsewhere now, so nothing is saved. Close its settings, look \
                 at the connection, and open them again."
            ),
            error: None,
        }
    }

    /// The engine's refusal of `fields`, the settings that were sent.
    pub fn of(error: &Error, fields: &[Field]) -> Self {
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
        if code.as_str() == wire!("connections.changed_meanwhile") {
            return Self::elsewhere();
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
                match words::text_refusal(error) {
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
    pub fn on(&self, field: Field) -> Option<String> {
        (self.field == Some(field)).then(|| self.sentence.clone())
    }
}

/// A move of one connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Move {
    /// One place up within its group, or past the group above when it is in none.
    Up,
    /// One place down, likewise.
    Down,
    /// Into the group named, at its end; a group that does not exist yet is made.
    Into(String),
    /// Out of its group, just after it.
    Out,
}

/// The connections as Home and the switcher show them (CON-061): each group where its first
/// connection is in the order, with its connections in their order.
fn shown(listed: &[ConnectionView]) -> Vec<Placement> {
    let all: Vec<&ConnectionView> = listed.iter().collect();
    connections::sections(&all)
        .into_iter()
        .flat_map(|(_, members)| members)
        .filter_map(|index| all.get(index))
        .map(|view| Placement {
            connection: view.id.clone(),
            group: view.group.clone(),
        })
        .collect()
}

/// The first and last places of the run of `group` that holds `at`.
fn run_of(order: &[Placement], at: usize) -> (usize, usize) {
    let group = order.get(at).and_then(|placement| placement.group.clone());
    let mut first = at;
    while first > 0
        && order
            .get(first.saturating_sub(1))
            .is_some_and(|placement| placement.group == group)
    {
        first = first.saturating_sub(1);
    }
    let mut last = at;
    while order
        .get(last.saturating_add(1))
        .is_some_and(|placement| placement.group == group)
    {
        last = last.saturating_add(1);
    }
    (first, last)
}

/// The order after `change` of `id`, or `None` when it cannot move that way.
pub fn moved(listed: &[ConnectionView], id: &str, change: &Move) -> Option<Vec<Placement>> {
    let mut order = shown(listed);
    let at = order
        .iter()
        .position(|placement| placement.connection == id)?;
    let group = order.get(at)?.group.clone();
    match change {
        Move::Up => {
            let before = at.checked_sub(1)?;
            if order.get(before)?.group == group {
                order.swap(before, at);
            } else if group.is_some() {
                return None;
            } else {
                // Past the whole group above.
                let (first, _) = run_of(&order, before);
                let placement = order.remove(at);
                order.insert(first, placement);
            }
        }
        Move::Down => {
            let after = at.checked_add(1).filter(|after| *after < order.len())?;
            if order.get(after)?.group == group {
                order.swap(at, after);
            } else if group.is_some() {
                return None;
            } else {
                let (_, last) = run_of(&order, after);
                let placement = order.remove(at);
                order.insert(last, placement);
            }
        }
        Move::Into(target) => {
            let target = target.trim().to_owned();
            if target.is_empty() || group.as_deref() == Some(target.as_str()) {
                return None;
            }
            let mut placement = order.remove(at);
            placement.group = Some(target.clone());
            let end = order
                .iter()
                .rposition(|other| other.group.as_deref() == Some(target.as_str()))
                .map_or(order.len(), |last| last.saturating_add(1));
            order.insert(end, placement);
        }
        Move::Out => {
            group.as_ref()?;
            let (_, last) = run_of(&order, at);
            let mut placement = order.remove(at);
            placement.group = None;
            order.insert(last, placement);
        }
    }
    Some(order)
}

/// The order with the group `from` named `to`.
fn renamed(listed: &[ConnectionView], from: &str, to: &str) -> Vec<Placement> {
    let mut order = shown(listed);
    for placement in &mut order {
        if placement.group.as_deref() == Some(from) {
            placement.group = Some(to.to_owned());
        }
    }
    order
}

/// The order without the group `name`: its connections stay where they are, in no group.
fn ungrouped(listed: &[ConnectionView], name: &str) -> Vec<Placement> {
    let mut order = shown(listed);
    for placement in &mut order {
        if placement.group.as_deref() == Some(name) {
            placement.group = None;
        }
    }
    order
}

/// The groups of `listed`, in the order shown.
pub fn groups(listed: &[ConnectionView]) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for placement in shown(listed) {
        if let Some(group) = placement.group
            && !groups.contains(&group)
        {
            groups.push(group);
        }
    }
    groups
}

/// The colours a connection can have, as the engine numbers them.
pub const COLOURS: [u8; 8] = crate::tokens::CONNECTION_COLOURS;

/// The names of the colours, as people say them, in the order of [`COLOURS`].
const COLOUR_NAMES: [fn() -> String; 8] = [
    || tr!(context: "colour", "Cyan"),
    || tr!(context: "colour", "Violet"),
    || tr!(context: "colour", "Magenta"),
    || tr!(context: "colour", "Pink"),
    || tr!(context: "colour", "Lime"),
    || tr!(context: "colour", "Teal"),
    || tr!(context: "colour", "Sand"),
    || tr!(context: "colour", "Grey"),
];

/// The place of the colour `colour` among [`COLOURS`], or `None` for a number that is not one.
pub fn colour_place(colour: u8) -> Option<usize> {
    COLOURS.iter().position(|choice| *choice == colour)
}

/// The name of the colour `colour`, as people say it; "No colour" for none.
pub fn colour_name(colour: u8) -> String {
    colour_place(colour)
        .and_then(|place| COLOUR_NAMES.get(place))
        .map_or_else(|| tr!(context: "colour", "No colour"), |name| name())
}

/// `before`, the name of a connection as read aloud, followed by its colour when it has one.
pub fn with_colour(before: String, colour: Option<u8>) -> String {
    match colour.filter(|colour| colour_place(*colour).is_some()) {
        Some(colour) => tr!(
            "{before}, colour {colour}",
            before = before,
            colour = colour_name(colour)
        ),
        None => before,
    }
}

/// What a connection's credential is removed by, or `None` when it has none to remove: a
/// `gcloud` connection uses gcloud's own sign-in, an emulator has no credential, and one whose
/// credential must be supplied has nothing here that could be destroyed (CON-109).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialRemoval {
    /// A service account key, destroyed with its connections.
    Key,
    /// A pasted token, discarded with every connection that holds it.
    Token,
    /// A Google sign-in: **Sign out**.
    SignOut,
}

impl CredentialRemoval {
    pub const fn of(view: &ConnectionView) -> Option<Self> {
        if view.credential.is_none()
            || matches!(view.state, ConnectionState::CredentialNeeded { .. })
        {
            return None;
        }
        match view.method {
            MethodName::ServiceAccountKey => Some(Self::Key),
            MethodName::PastedToken => Some(Self::Token),
            MethodName::GoogleSignIn => Some(Self::SignOut),
            MethodName::Gcloud | MethodName::Emulator => None,
        }
    }

    /// What removing the credential does, in a sentence, where the action is offered.
    pub fn explained(self) -> String {
        match self {
            Self::Key => tr!("Removing the key also removes every connection that uses it."),
            Self::Token => {
                tr!("Removing the token discards it, with every connection that holds it.")
            }
            Self::SignOut => tr!(
                "A Google account is removed by signing it out, with every connection that uses it."
            ),
        }
    }

    /// The action's name, in a menu and on a button.
    pub fn action(self) -> String {
        match self {
            Self::Key => tr!("Remove key and its connections"),
            Self::Token => tr!("Remove token and its connections"),
            Self::SignOut => tr!("Sign out"),
        }
    }
}

/// A change that takes a protection away, in words, for the user to confirm (SEC-131).
#[derive(Clone, Debug, PartialEq)]
pub struct Weakening {
    pub changes: Vec<String>,
    /// What the automatic counts cost, when they are on in Production from then on (FS-202).
    pub costs: Option<String>,
    /// The connection as it was when the changes were told from it: a confirmation holds for
    /// that alone.
    before: Box<ConnectionView>,
    /// The changes as the engine compares them with those it is about to save.
    stated: Vec<StatedChange>,
}

/// The change of one thing, as "Read-only: on to off".
fn change(setting: &str, from: &str, to: &str) -> String {
    tr!(
        "{setting}: {from} to {to}",
        setting = setting,
        from = from,
        to = to
    )
}

fn on_off(on: bool) -> String {
    if on { tr!("On") } else { tr!("Off") }
}

impl Weakening {
    /// What the engine asks to confirm of `params`, sent for `before`, or `None` when `error` is
    /// another refusal or asks for something this build cannot say.
    fn of(error: &Error, before: &ConnectionView, params: &UpdateParams) -> Option<Self> {
        if asked(error, wire!("confirm_with"))? != [wire!("connection_name")] {
            return None;
        }
        let changes = facts(error, wire!("change"))?
            .into_iter()
            .map(|what| {
                if what == wire!("environment") {
                    params.environment.map(|to| {
                        let said = change(
                            &tr!("Environment"),
                            &words::environment(before.environment).name(),
                            &words::environment(to).name(),
                        );
                        (said, StatedChange::environment(before.environment, to))
                    })
                } else if what == wire!("read_only") {
                    params.read_only.map(|to| {
                        let said =
                            change(&tr!("Read-only"), &on_off(before.read_only), &on_off(to));
                        (said, StatedChange::read_only(before.read_only, to))
                    })
                } else if what == wire!("automatic_counts") {
                    params.automatic_counts.map(|to| {
                        let was = before.automatic_counts;
                        let said = change(&tr!("Automatic counts"), &on_off(was), &on_off(to));
                        (said, StatedChange::automatic_counts(was, to))
                    })
                } else {
                    None
                }
            })
            .collect::<Option<Vec<_>>>()?;
        let (changes, stated): (Vec<_>, Vec<_>) = changes.into_iter().unzip();
        let tag = params.environment.unwrap_or(before.environment);
        let counts = params.automatic_counts.unwrap_or(before.automatic_counts);
        (!changes.is_empty()).then(|| Self {
            changes,
            costs: (counts && tag == Tag::Production).then(counts_billed),
            before: Box::new(before.clone()),
            stated,
        })
    }

    /// Whether it is about the cost of automatic counts alone, and takes no protection away.
    #[must_use]
    pub fn costs_only(&self) -> bool {
        self.stated == [StatedChange::automatic_counts(false, true)]
    }

    /// What to send for a user who confirmed: the connection's name, for these changes alone.
    fn into_given(self) -> Given {
        let place = LeadsTo::of(&self.before);
        Given::of(vec![self.before.name], self.stated).prepared_for(place)
    }
}

/// The texts of the facts `name` of a request for a confirmation, or `None` for another error
/// or a fact that is no text.
fn facts(error: &Error, name: &str) -> Option<Vec<&'static str>> {
    if error.code() != CONFIRMATION_REQUIRED {
        return None;
    }
    error
        .facts()
        .iter()
        .filter(|fact| fact.name.as_str() == name)
        .map(|fact| fact.value.as_text())
        .collect()
}

/// The settings that were sent, and what they were sent for.
#[derive(Clone, Debug)]
struct Request {
    view: ConnectionView,
    params: UpdateParams,
    fields: Vec<Field>,
}

fn saved(output: &UpdateOutput) -> Outcome {
    Outcome::Done(tr!(
        "The settings of {name} were saved.",
        name = output.connection.name.as_str()
    ))
}

/// The settings of a connection being changed. The view holds the form.
#[derive(Default)]
pub struct SettingsFlow {
    pub target: Option<ConnectionView>,
    pub refusal: Option<Refusal>,
    /// The change that must be confirmed before it is saved.
    pub asks: Option<Weakening>,
    sent: Option<Request>,
    saving: Option<Invocation<UpdateOutput>>,
    /// The changes of forms that were closed, still being saved.
    left: Vec<(Request, Invocation<UpdateOutput>)>,
}

impl SettingsFlow {
    pub fn open(&mut self, view: &ConnectionView) {
        self.close();
        self.target = Some(view.clone());
    }

    #[must_use]
    pub const fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Closes the form. What was sent runs on, and how it ended is said on Home.
    pub fn close(&mut self) {
        self.target = None;
        self.refusal = None;
        self.asks = None;
        if let (Some(request), Some(saving)) = (self.sent.take(), self.saving.take()) {
            self.left.push((request, saving));
        }
    }

    /// How the changes of closed forms ended.
    fn follow_left(&mut self) -> Vec<Outcome> {
        let mut said = Vec::new();
        self.left.retain_mut(|(request, saving)| {
            let result = ended(saving);
            let runs = result.is_none();
            said.extend(result.map(|result| match result {
                Ok(output) => saved(&output),
                Err(error) => {
                    let refusal = Refusal::of(&error, &request.fields);
                    Outcome::Failed(view::stated(
                        &error,
                        tr!(
                            "The settings of {name} were not saved. {reason}",
                            name = request.view.name.as_str(),
                            reason = refusal.sentence
                        ),
                    ))
                }
            }));
            runs
        });
        said
    }

    /// The other settings that are saved with the change that must be confirmed.
    #[must_use]
    pub fn saved_with_it(&self) -> Vec<String> {
        let mut asked = self.asks.iter().flat_map(|asks| &asks.stated);
        let counts = asked.any(|it| *it == StatedChange::automatic_counts(false, true));
        self.sent
            .iter()
            .flat_map(|sent| &sent.fields)
            .filter(|field| !matches!(field, Field::Environment | Field::ReadOnly))
            .filter(|field| !(counts && **field == Field::AutomaticCounts))
            .map(|field| field.label())
            .collect()
    }

    /// Goes back from the confirmation to the form.
    pub fn cancel_confirmation(&mut self) {
        self.asks = None;
    }

    /// Saves what `form` changes; without a change, or when it is refused here, nothing is sent.
    pub fn save(&mut self, engine: &Invoker, form: &Form) {
        let Some(view) = self.target.clone().filter(|_| self.saving.is_none()) else {
            return;
        };
        match form.changes(&view) {
            Err(refusal) => self.refusal = Some(refusal),
            Ok((_, fields)) if fields.is_empty() => self.close(),
            Ok((params, fields)) => {
                self.refusal = None;
                let given = Given::default().prepared_for(LeadsTo::of(&view));
                self.saving = Some(engine.call_confirming::<Update>(params.clone(), given));
                self.sent = Some(Request {
                    view,
                    params,
                    fields,
                });
            }
        }
    }

    /// Saves the change the user confirmed.
    pub fn confirm(&mut self, engine: &Invoker) {
        if let (Some(asks), Some(sent)) = (self.asks.take(), &self.sent) {
            self.saving =
                Some(engine.call_confirming::<Update>(sent.params.clone(), asks.into_given()));
        }
    }

    fn follow(&mut self, listed: &[ConnectionView]) -> Option<Outcome> {
        // The connection is not what the question says any more: back to the form, nothing saved.
        if let Some(asks) = &self.asks {
            let now = listed.iter().find(|one| one.id == asks.before.id);
            if !confirming::still_holds(&asks.before, now) {
                self.asks = None;
                self.refusal = Some(Refusal {
                    field: None,
                    sentence: confirming::no_longer_holds(),
                    error: None,
                });
            }
        }
        let of = self.target.as_ref();
        let now = of.and_then(|of| listed.iter().find(|one| one.id == of.id));
        let is_elsewhere = of.zip(now);
        if is_elsewhere.is_some_and(|(of, now)| confirming::leads_elsewhere(of, now)) {
            self.asks = None;
            if self.saving.is_none() {
                self.refusal = Some(Refusal::elsewhere());
            }
        }
        let result = ended(self.saving.as_mut()?)?;
        self.saving = None;
        let request = self.sent.clone()?;
        let error = match result {
            Ok(output) => {
                self.close();
                return Some(saved(&output));
            }
            Err(error) => error,
        };
        // What the change weakens is told against the connection as it is now.
        let now = listed.iter().find(|one| one.id == request.view.id);
        let now = now.unwrap_or(&request.view);
        self.asks = Weakening::of(&error, now, &request.params)
            .filter(|_| !confirming::leads_elsewhere(&request.view, now));
        if self.asks.is_none() {
            self.refusal = Some(Refusal::of(&error, &request.fields));
        }
        None
    }
}

/// A connection that removing a credential removes too: as listed, or as the engine names it when
/// it is not listed.
#[derive(Clone, Debug)]
pub enum User {
    Listed(Box<ConnectionView>),
    Unlisted(Going),
}

impl User {
    fn name(&self) -> String {
        match self {
            Self::Listed(view) => view.name.clone(),
            Self::Unlisted(going) => going.name.clone(),
        }
    }

    /// What the question says of it, for the answer to state.
    fn going(&self) -> Going {
        match self {
            Self::Listed(view) => Going::of(view),
            Self::Unlisted(going) => going.clone(),
        }
    }

    fn all(output: &CredentialUsersOutput, listed: &[ConnectionView]) -> Vec<Self> {
        let is_user = |id: &String| output.connections.contains(id);
        let known = listed
            .iter()
            .filter(|view| is_user(&view.id))
            .map(|view| Self::Listed(Box::new(view.clone())));
        let unknown = output
            .going
            .iter()
            .filter(|going| !listed.iter().any(|view| view.id == going.connection))
            .map(|going| Self::Unlisted(going.clone()));
        known.chain(unknown).collect()
    }
}

/// Removing a credential with every connection that uses it (CON-055, CON-109).
#[derive(Default)]
pub struct CredentialFlow {
    pub target: Option<(ConnectionView, CredentialRemoval)>,
    pub users: Option<Load<Vec<User>>>,
    /// What was saved for those connections and goes with them, once it is known.
    pub saved: Option<SavedWith>,
    asking: Option<Invocation<CredentialUsersOutput>>,
    asking_saved: Option<Invocation<RemoveCredentialOutput>>,
    running: Vec<(Vec<String>, Invocation<RemoveCredentialOutput>)>,
}

impl CredentialFlow {
    /// Asks which connections use the credential of `view`, for the dialog that confirms its
    /// removal.
    pub fn ask(&mut self, engine: &Invoker, view: &ConnectionView, removal: CredentialRemoval) {
        let params = || RemoveCredentialParams {
            connection: Some(view.id.clone()),
            account: None,
        };
        let given = || Given::default().prepared_for(LeadsTo::of(view));
        self.asking = Some(engine.call_confirming::<CredentialUsers>(params(), given()));
        // Without a confirmation nothing is removed: the engine says what would be.
        self.asking_saved = Some(engine.call_confirming::<RemoveCredential>(params(), given()));
        self.saved = None;
        self.target = Some((view.clone(), removal));
        self.users = Some(Load::Loading);
    }

    pub fn cancel(&mut self) {
        self.target = None;
        self.users = None;
        self.asking = None;
        self.saved = None;
        self.asking_saved = None;
    }

    /// Whether everything is said that the removal does.
    #[must_use]
    pub const fn is_told(&self) -> bool {
        matches!(self.users, Some(Load::Ready(_))) && self.saved.is_some()
    }

    /// Whether another connection has the same key saved by itself, which stays on the device, or
    /// may have it.
    #[must_use]
    pub fn key_stays(&self) -> bool {
        self.saved.is_some_and(SavedWith::key_stays)
    }

    /// Removes the credential of the open dialog, once its connections were named.
    pub fn remove(&mut self, engine: &Invoker) {
        if let (Some((target, _)), Some(Load::Ready(users)), true) =
            (&self.target, &self.users, self.is_told())
        {
            let texts = vec![target.name.clone()];
            // Those the question named go, where they led and with the tags they had, and no others.
            let going: Vec<Going> = users.iter().map(User::going).collect();
            let given = Given::of(texts, vec![StatedChange::removed_with_credential(&going)]);
            let running = engine.call_confirming::<RemoveCredential>(
                RemoveCredentialParams {
                    connection: Some(target.id.clone()),
                    account: None,
                },
                given
                    .prepared_for(LeadsTo::of(target))
                    .tagged(target.environment),
            );
            self.running
                .push((users.iter().map(User::name).collect(), running));
            self.cancel();
        }
    }

    fn follow(&mut self, listed: &[ConnectionView]) -> Vec<Outcome> {
        if let Some(asking) = &mut self.asking
            && let Some(result) = ended(asking)
        {
            self.asking = None;
            self.users = Some(match result {
                Ok(output) => Load::Ready(User::all(&output, listed)),
                Err(error) => Load::Failed(view::report(
                    &error,
                    &tr!("What removing the credential would do could not be read."),
                )),
            });
        }
        if let Some(asking) = &mut self.asking_saved
            && let Some(result) = ended(asking)
        {
            self.asking_saved = None;
            self.saved = result.as_ref().err().and_then(SavedWith::of);
            if let (None, Err(error)) = (self.saved, &result) {
                self.asking = None;
                self.users = Some(Load::Failed(view::report(
                    error,
                    &tr!("What removing the credential would do could not be read."),
                )));
            }
        }
        let told =
            |(names, result): (Vec<String>, Result<RemoveCredentialOutput, Error>)| match result {
                Ok(output) => Outcome::Done(removed_with(&output, connections::some_of(&names))),
                Err(error) => Outcome::Failed(match overtaken(&error) {
                    Some(overtaken) => view::stated_alone(&error, overtaken),
                    None => view::stated(
                        &error,
                        tr!(
                            "The credential was not removed: {problem}, code {code}.",
                            problem = view::category_name(error.category()).to_lowercase(),
                            code = error.code().as_str()
                        ),
                    ),
                }),
            };
        all_ended(&mut self.running).into_iter().map(told).collect()
    }
}

/// What a group's name is asked for.
#[derive(Clone, Debug)]
pub enum Naming {
    /// To move a connection into it.
    Into(Box<ConnectionView>),
    /// To give the group a new name.
    Rename(String),
}

/// Moving connections and naming groups (CON-061).
#[derive(Default)]
pub struct Arranging {
    pub naming: Option<Naming>,
    running: Option<(String, Invocation<ArrangeOutput>)>,
    /// A change was asked for while another was being written.
    refused: bool,
}

impl Arranging {
    fn send(&mut self, engine: &Invoker, order: Vec<Placement>, done: String) {
        if self.running.is_none() {
            self.running = Some((done, engine.call::<Arrange>(ArrangeParams { order })));
        } else {
            // Its order was made from the list before the change that is being written, and would
            // undo that one.
            self.refused = true;
        }
    }

    /// Moves `id`, unless it cannot move that way.
    pub fn apply(&mut self, engine: &Invoker, listed: &[ConnectionView], id: &str, change: &Move) {
        let (Some(order), Some(view)) = (
            moved(listed, id, change),
            listed.iter().find(|view| view.id == id),
        ) else {
            return;
        };
        let name = view.name.as_str();
        let done = match change {
            Move::Up => tr!("{name} was moved up.", name = name),
            Move::Down => tr!("{name} was moved down.", name = name),
            Move::Into(group) => tr!(
                "{name} was moved to the group {group}.",
                name = name,
                group = group.trim()
            ),
            Move::Out => tr!("{name} was taken out of its group.", name = name),
        };
        self.send(engine, order, done);
    }

    /// Does what the group's name was asked for, and closes the question.
    pub fn name(&mut self, engine: &Invoker, listed: &[ConnectionView], name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        match self.naming.take() {
            Some(Naming::Into(view)) => {
                self.apply(engine, listed, &view.id, &Move::Into(name.to_owned()));
            }
            Some(Naming::Rename(group)) if group != name => {
                let done = tr!(
                    "The group {group} is now called {name}.",
                    group = group.as_str(),
                    name = name
                );
                self.send(engine, renamed(listed, &group, name), done);
            }
            _ => {}
        }
    }

    /// Takes every connection out of the group `name`.
    pub fn ungroup(&mut self, engine: &Invoker, listed: &[ConnectionView], name: &str) {
        let done = tr!(
            "The group {group} was removed; its connections are kept, in no group.",
            group = name
        );
        self.send(engine, ungrouped(listed, name), done);
    }

    /// The word for a change that was not made because another was being written.
    fn follow_refused(&mut self) -> Option<Outcome> {
        std::mem::take(&mut self.refused).then(|| {
            Outcome::Failed(view::said(tr!(
                "The last change of the order was not made, because the one before it was still \
                 being saved. Make it again."
            )))
        })
    }

    fn follow(&mut self) -> Option<Outcome> {
        let (done, running) = self.running.as_mut()?;
        let result = ended(running)?;
        let done = done.clone();
        self.running = None;
        Some(match result {
            Ok(_) => Outcome::Done(done),
            Err(error) => Outcome::Failed(view::stated(
                &error,
                words::text_refusal(&error).map_or_else(
                    || {
                        tr!(
                            "The order was not changed: {problem}, code {code}.",
                            problem = view::category_name(error.category()).to_lowercase(),
                            code = error.code().as_str()
                        )
                    },
                    |refused| tr!("Nothing was changed: {failure}.", failure = refused),
                ),
            )),
        })
    }
}

/// See the module documentation.
#[derive(Default)]
pub struct Editing {
    pub settings: SettingsFlow,
    pub credential: CredentialFlow,
    pub arranging: Arranging,
    /// How the last changes ended, shown until the next one: more than one when they ended after
    /// each other's start.
    pub outcomes: Vec<Outcome>,
}

impl Editing {
    /// Takes in what has ended.
    pub fn follow(&mut self, listed: &[ConnectionView]) {
        let settings = self.settings.follow(listed);
        self.outcomes.extend(self.settings.follow_left());
        self.outcomes.extend(settings);
        self.outcomes.extend(self.credential.follow(listed));
        self.outcomes.extend(self.arranging.follow());
        self.outcomes.extend(self.arranging.follow_refused());
    }
}

#[cfg(test)]
mod tests {
    use firecraft_engine::connections::emulators::{AddressView, EmulatorView, Running};
    use firecraft_engine::connections::view::{MethodName, ServiceName};

    use super::hosts;
    use crate::app::connections::tests::refused;
    use crate::tokens::data::SHOWN_CHARACTERS;

    /// Four hosts, each as long as a host may be, are not all in the sentence that names where the
    /// requests go, which says how many more there are (SEC-128).
    #[test]
    fn the_hosts_of_a_connection_are_as_many_as_a_sentence_has_room_for() {
        firecraft_testkit::covers!("SEC-128");
        let mut view = refused("test.refused", None);
        view.method = MethodName::Emulator;
        let emulator = |host: String| EmulatorView {
            service: ServiceName::Firestore,
            address: AddressView {
                scheme: "http",
                host,
                port: 8080,
                not_encrypted: true,
            },
            running: Running::Unknown,
            code: None,
        };
        let long = format!("{}example.com", "a.".repeat(117));
        view.emulators = vec![emulator(long.clone()); 4];
        let said = hosts(&view);
        assert_eq!(said, format!("{long}:8080 and 3 more"));
        assert!(said.chars().count() < SHOWN_CHARACTERS);
        view.emulators = vec![emulator("127.0.0.1".to_owned()); 2];
        assert_eq!(hosts(&view), "127.0.0.1:8080, 127.0.0.1:8080");
    }
}
